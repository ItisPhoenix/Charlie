import type {
  NotificationDelivery,
  NotificationMessage,
  NotificationProvider,
} from "@rakazo/adapter-kit";
import type { PrismaClient, ThreadEvents } from "@rakazo/db";
import { runAsSystem } from "@rakazo/db";
import { getLogger } from "@rakazo/logging";
import { configuredChiefBotId } from "./charlie-executive-identity.js";

const MAX_NOTIFICATIONS_PER_PASS = 20;
const MAX_DELIVERY_ATTEMPTS = 5;

export type GoalNotificationState = "pending" | "delivered" | "suppressed" | "exhausted";

type PendingGoalNotification = {
  id: string;
  eventId: string;
  goalId: string;
  spaceId: string;
  userId: string;
  seq: number;
  kind: string;
  attempts: number;
};

/**
 * Fixed, server-authored copy. The objective, evidence, tool arguments and
 * model output never enter a notification, so a completed-but-unverified node
 * cannot be described as verified and no secret can leak through a push.
 */
export function goalNotificationCopy(
  kind: string,
  goalId: string,
): { kind: NotificationMessage["kind"]; title: string; body: string } | null {
  const goal = `Goal ${goalId.slice(0, 8)}`;
  switch (kind) {
    case "verification":
      return {
        kind: "help",
        title: "Goal needs your verification",
        body: `${goal} has work waiting for owner verification.`,
      };
    case "failure":
      return {
        kind: "failure",
        title: "Goal work needs attention",
        body: `${goal} has failed or uncertain work. Nothing was verified automatically.`,
      };
    case "completion":
      return {
        kind: "completion",
        title: "Goal completed",
        body: `${goal} is complete with verified work.`,
      };
    case "state":
      return {
        kind: "help",
        title: "Goal state changed",
        body: `${goal} was paused, resumed or cancelled. Open it to review the durable history.`,
      };
    default:
      return null;
  }
}

/** Keep a bounded, useful reason without ever storing a token or message body. */
export function redactDeliveryError(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  return message
    .replace(/\s+/g, " ")
    .replace(/[A-Za-z0-9+/=_-]{24,}/g, "[redacted]")
    .slice(0, 300);
}

/** Existing per-Space preferences gate goal notices like other owner alerts. */
function preferenceEnabled(preference: { help: boolean; finish: boolean } | null, kind: string) {
  if (!preference) return true;
  return kind === "completion" ? preference.finish : preference.help;
}

/** Conditional writes: another reconciler may have claimed this event already. */
async function settle(
  prisma: PrismaClient,
  row: Pick<PendingGoalNotification, "id" | "attempts">,
  state: Exclude<GoalNotificationState, "pending">,
  reason?: string,
) {
  return await prisma.charlieGoalNotification.updateMany({
    where: { id: row.id, state: "pending" },
    data: {
      state,
      attempts: row.attempts + 1,
      // Only an accepted push is ever recorded as delivered.
      ...(state === "delivered" ? { deliveredAt: new Date(), lastError: null } : {}),
      ...(state !== "delivered" && reason ? { lastError: redactDeliveryError(reason) } : {}),
    },
  });
}

async function recordFailure(
  prisma: PrismaClient,
  row: Pick<PendingGoalNotification, "id" | "attempts">,
  error: unknown,
) {
  const attempts = row.attempts + 1;
  return await prisma.charlieGoalNotification.updateMany({
    where: { id: row.id, state: "pending" },
    data: {
      attempts,
      lastError: redactDeliveryError(error),
      // Exhaustion is terminal but is never a delivery: deliveredAt stays null.
      ...(attempts >= MAX_DELIVERY_ATTEMPTS
        ? { state: "exhausted" satisfies GoalNotificationState }
        : {}),
    },
  });
}

/**
 * Delivers owner notifications from the durable goal-event ledger. The
 * leader-elected Worker calls this in its existing goal reconciliation pass.
 * A unique ledger key and a stable event-derived delivery id make replay safe;
 * after a provider accepts a push, a crash before the ledger write is retried
 * as at-least-once delivery rather than being reported as exactly-once.
 */
export async function dispatchGoalNotifications({
  prisma,
  notifications,
  events,
}: {
  prisma: PrismaClient;
  notifications: NotificationProvider | undefined;
  events: Pick<ThreadEvents, "publishChatAlert"> | undefined;
}) {
  await runAsSystem("goal notification delivery", async () => {
    const pending = await prisma.charlieGoalNotification.findMany({
      where: { state: "pending" },
      orderBy: { createdAt: "asc" },
      take: MAX_NOTIFICATIONS_PER_PASS,
      select: {
        id: true,
        eventId: true,
        goalId: true,
        spaceId: true,
        userId: true,
        seq: true,
        kind: true,
        attempts: true,
      },
    });
    for (const row of pending as PendingGoalNotification[]) {
      const copy = goalNotificationCopy(row.kind, row.goalId);
      if (!copy) {
        await settle(prisma, row, "suppressed", "No owner-facing copy for this event");
        continue;
      }
      try {
        const [preference, bot] = await Promise.all([
          prisma.notificationPreference.findFirst({
            where: { spaceId: row.spaceId, userId: row.userId },
            select: { help: true, finish: true },
          }),
          ownerBotForGoal(prisma, row),
        ]);
        if (!preferenceEnabled(preference, row.kind)) {
          await settle(prisma, row, "suppressed", "Disabled by the Space notification preference");
          continue;
        }
        if (!bot?.thread?.id) {
          await settle(prisma, row, "suppressed", "No owner-scoped chat in this Space");
          continue;
        }
        const deliveryId = row.eventId;
        const message: NotificationMessage = {
          kind: copy.kind,
          title: copy.title,
          body: copy.body,
          botId: bot.id,
          threadId: bot.thread.id,
          goalId: row.goalId,
          deliveryId,
        };
        const context = {
          operationId: "notify",
          traceId: row.goalId,
          spaceId: row.spaceId,
          userId: row.userId,
          botId: bot.id,
          signal: new AbortController().signal,
        };
        let outcome: NotificationDelivery | "suppressed" = "suppressed";
        if (notifications) {
          outcome = notifications.deliver
            ? await notifications.deliver(message, context)
            : await notifications.send(message, context).then(() => "delivered" as const);
        }
        // Publish before the ledger write, for accepted and undeliverable pushes
        // alike. A crash in between retries the push; the stable delivery id
        // replaces the duplicate alert on the client.
        void Promise.resolve(
          events?.publishChatAlert?.(row.userId, {
            kind: copy.kind,
            title: copy.title,
            body: copy.body,
            spaceId: row.spaceId,
            botId: bot.id,
            threadId: bot.thread.id,
            goalId: row.goalId,
            deliveryId,
          }),
        ).catch((error: unknown) => getLogger().error("goal in-app alert", error));
        if (outcome === "undeliverable") {
          await settle(prisma, row, "suppressed", "No deliverable push token for this owner");
          continue;
        }
        if (outcome === "suppressed") {
          await settle(prisma, row, "suppressed", "No notification provider configured");
          continue;
        }
        await settle(prisma, row, "delivered");
      } catch (error) {
        getLogger().error("goal notification delivery", error);
        await recordFailure(prisma, row, error);
      }
    }
  });
}

async function ownerBotForGoal(
  prisma: PrismaClient,
  row: Pick<PendingGoalNotification, "spaceId" | "userId">,
) {
  const configured = configuredChiefBotId();
  if (configured) {
    const chief = await prisma.bot.findFirst({
      where: {
        id: configured,
        spaceId: row.spaceId,
        userId: row.userId,
        archivedAt: null,
        thread: { isNot: null },
      },
      select: { id: true, thread: { select: { id: true } } },
    });
    if (chief) return chief;
  }
  // A goal can outlive its Chief configuration; any owner-scoped chat in that
  // Space is a safe navigation target because the goal id is server-authorized.
  return await prisma.bot.findFirst({
    where: {
      spaceId: row.spaceId,
      userId: row.userId,
      archivedAt: null,
      thread: { isNot: null },
    },
    select: { id: true, thread: { select: { id: true } } },
    orderBy: { createdAt: "asc" },
  });
}

import { randomUUID } from "node:crypto";
import type { Prisma, PrismaClient } from "./client.js";

export type GoalNotificationKind = "verification" | "failure" | "state" | "completion";

/**
 * The journal stays append-only; only an allowlisted set of durable events
 * becomes an owner notification. Never derive notification copy from payload
 * text: tool arguments, evidence and model output are not notification data.
 */
export function goalNotificationKind(type: string, payload: unknown): GoalNotificationKind | null {
  if (type === "goal.node.run_terminal") {
    const outcome =
      payload && typeof payload === "object" && !Array.isArray(payload)
        ? (payload as Record<string, unknown>).outcome
        : undefined;
    if (outcome === "awaiting_verification") return "verification";
    if (outcome === "failed" || outcome === "uncertain") return "failure";
    return null;
  }
  if (type === "goal.node.uncertain") return "failure";
  if (type === "goal.completed") return "completion";
  if (type === "goal.resumed" || type === "goal.cancelled") return "state";
  // A terminal blocker is already reported by the failed or uncertain node
  // event; notifying both would duplicate the same durable fact.
  if (type === "goal.paused") {
    const reason =
      payload && typeof payload === "object" && !Array.isArray(payload)
        ? (payload as Record<string, unknown>).reason
        : undefined;
    return reason === "terminal_node_blocker" ? null : "state";
  }
  return null;
}

type EventWriter = Pick<PrismaClient, "charlieGoalEvent" | "charlieGoalNotification">;

export type AppendGoalEventInput = {
  goalId: string;
  spaceId: string;
  userId: string;
  seq: number;
  type: string;
  payload: Prisma.InputJsonValue;
};

/**
 * Writes a durable goal event and its optional notification delivery row in
 * one transaction. The notification row is keyed by the event, so replaying a
 * goal transition cannot notify the owner twice.
 */
export async function appendGoalEvent(tx: EventWriter, input: AppendGoalEventInput) {
  const id = randomUUID();
  await tx.charlieGoalEvent.create({
    data: {
      id,
      goalId: input.goalId,
      spaceId: input.spaceId,
      userId: input.userId,
      seq: input.seq,
      type: input.type,
      payload: input.payload,
    },
  });
  const kind = goalNotificationKind(input.type, input.payload);
  if (kind) {
    await tx.charlieGoalNotification.create({
      data: {
        eventId: id,
        goalId: input.goalId,
        spaceId: input.spaceId,
        userId: input.userId,
        seq: input.seq,
        kind,
      },
    });
  }
}

import type { NotificationProvider } from "@rakazo/adapter-kit";
import { describe, expect, it, vi } from "vitest";
import { dispatchGoalNotifications, goalNotificationCopy } from "./goal-notifications.js";

function pendingRow(overrides: Record<string, unknown> = {}) {
  return {
    id: "notice-1",
    goalId: "goal-123456789",
    spaceId: "space-1",
    userId: "owner-1",
    seq: 7,
    kind: "verification",
    attempts: 0,
    ...overrides,
  };
}

function harness(rows: unknown[]) {
  const state = { rows: [...rows], sent: [] as unknown[], alerts: [] as unknown[] };
  const prisma = {
    charlieGoalNotification: {
      findMany: vi.fn(async () => state.rows),
      updateMany: vi.fn(
        async ({
          where,
          data,
        }: {
          where: { id: string; deliveredAt?: unknown };
          data: Record<string, unknown>;
        }) => {
          if (data.deliveredAt) {
            state.rows = state.rows.filter((row) => (row as { id: string }).id !== where.id);
          }
          return { count: 1 };
        },
      ),
    },
    notificationPreference: {
      findFirst: vi.fn(async () => ({ help: true, finish: true })),
    },
    bot: {
      findFirst: vi.fn(async () => ({ id: "chief-1", thread: { id: "thread-1" } })),
    },
  };
  const notifications = {
    send: vi.fn(async (message: unknown) => {
      state.sent.push(message);
    }),
  } as unknown as NotificationProvider;
  return {
    state,
    prisma,
    notifications,
    events: {
      publishChatAlert: vi.fn(async (_userId: string, alert: unknown) => {
        state.alerts.push(alert);
      }),
    },
  };
}

describe("goalNotificationCopy", () => {
  it("never calls completed-but-unverified work verified", () => {
    expect(goalNotificationCopy("verification", "goal-1")?.body).toContain("owner verification");
    expect(goalNotificationCopy("completion", "goal-1")?.body).toContain("verified work");
    expect(goalNotificationCopy("run_terminal", "goal-1")).toBeNull();
  });
});

describe("dispatchGoalNotifications", () => {
  it("sends owner-specific navigation data and marks the durable event delivered", async () => {
    const h = harness([pendingRow()]);
    await dispatchGoalNotifications({
      prisma: h.prisma as never,
      notifications: h.notifications,
      events: h.events,
    });
    expect(h.state.sent).toHaveLength(1);
    expect(h.state.sent[0]).toMatchObject({
      kind: "help",
      goalId: "goal-123456789",
      botId: "chief-1",
      threadId: "thread-1",
    });
    expect((h.state.sent[0] as { body: string }).body).not.toContain("tool");
    expect(h.state.alerts[0]).toMatchObject({ goalId: "goal-123456789", spaceId: "space-1" });
    expect(h.prisma.charlieGoalNotification.updateMany).toHaveBeenCalledOnce();
  });

  it("does not send when the Space preference disables this notice", async () => {
    const h = harness([pendingRow()]);
    h.prisma.notificationPreference.findFirst.mockResolvedValueOnce({ help: false, finish: true });
    await dispatchGoalNotifications({
      prisma: h.prisma as never,
      notifications: h.notifications,
      events: h.events,
    });
    expect(h.state.sent).toHaveLength(0);
    expect(h.prisma.charlieGoalNotification.updateMany).toHaveBeenCalledOnce();
  });

  it("leaves a failed delivery pending for a later retry", async () => {
    const h = harness([pendingRow({ kind: "completion" })]);
    h.notifications.send = vi.fn(async () => {
      throw new Error("push unavailable");
    });
    await dispatchGoalNotifications({
      prisma: h.prisma as never,
      notifications: h.notifications,
      events: h.events,
    });
    expect(h.prisma.charlieGoalNotification.updateMany).toHaveBeenCalledWith(
      expect.objectContaining({
        data: expect.objectContaining({ attempts: 1 }),
      }),
    );
    expect(h.state.rows).toHaveLength(1);
    // A retry must not repeat an alert that was never paired with a delivered push.
    expect(h.state.alerts).toHaveLength(0);
  });
});

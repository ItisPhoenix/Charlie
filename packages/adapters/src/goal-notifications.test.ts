import type {
  NotificationDelivery,
  NotificationMessage,
  NotificationProvider,
} from "@rakazo/adapter-kit";
import { describe, expect, it, vi } from "vitest";
import { dispatchGoalNotifications, goalNotificationCopy } from "./goal-notifications.js";

type Row = {
  id: string;
  eventId: string;
  goalId: string;
  spaceId: string;
  userId: string;
  seq: number;
  kind: string;
  attempts: number;
  state: string;
  deliveredAt?: Date | null;
  lastError?: string | null;
};

function pendingRow(overrides: Partial<Row> = {}): Row {
  return {
    id: "notice-1",
    eventId: "event-1",
    goalId: "goal-123456789",
    spaceId: "space-1",
    userId: "owner-1",
    seq: 7,
    kind: "verification",
    attempts: 0,
    state: "pending",
    deliveredAt: null,
    lastError: null,
    ...overrides,
  };
}

function harness(rows: Row[]) {
  const state = { rows, sent: [] as unknown[], alerts: [] as unknown[] };
  const prisma = {
    charlieGoalNotification: {
      findMany: vi.fn(async ({ where }: { where: { state: string } }) =>
        state.rows.filter((row) => row.state === where.state),
      ),
      updateMany: vi.fn(
        async ({
          where,
          data,
        }: {
          where: { id: string; state: string };
          data: Record<string, unknown>;
        }) => {
          const row = state.rows.find(
            (candidate) => candidate.id === where.id && candidate.state === where.state,
          );
          if (!row) return { count: 0 };
          Object.assign(row, data);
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
  const deliver = vi.fn(
    async (_message: NotificationMessage, _context: unknown) => "delivered" as NotificationDelivery,
  );
  const notifications = {
    deliver,
    send: vi.fn(async () => undefined),
  } as unknown as NotificationProvider;
  const events = {
    publishChatAlert: vi.fn(async (_userId: string, alert: unknown) => {
      state.alerts.push(alert);
    }),
  };
  const dispatch = () =>
    dispatchGoalNotifications({
      prisma: prisma as never,
      notifications,
      events,
    });
  return { state, prisma, notifications, deliver, events, dispatch };
}

describe("goalNotificationCopy", () => {
  it("never describes completed-but-unverified work as verified", () => {
    expect(goalNotificationCopy("verification", "goal-1")?.body).toContain("owner verification");
    expect(goalNotificationCopy("completion", "goal-1")?.body).toContain("verified work");
    expect(goalNotificationCopy("run_terminal", "goal-1")).toBeNull();
  });
});

describe("dispatchGoalNotifications", () => {
  it("records an accepted push with a stable event-derived delivery id", async () => {
    const h = harness([pendingRow()]);
    await h.dispatch();
    expect(h.deliver).toHaveBeenCalledOnce();
    expect(h.state.sent).toHaveLength(0);
    expect(h.state.alerts[0]).toMatchObject({ goalId: "goal-123456789", deliveryId: "event-1" });
    const message = h.deliver.mock.calls[0]![0];
    expect(message.deliveryId).toBe("event-1");
    expect(h.state.rows[0]).toMatchObject({ state: "delivered", attempts: 1 });
    expect(h.state.rows[0]?.deliveredAt).toBeInstanceOf(Date);
  });

  it.each(["missing push token", "unregistered device"])(
    "suppresses %s without claiming delivery",
    async () => {
      const h = harness([pendingRow()]);
      h.deliver.mockResolvedValueOnce("undeliverable");
      await h.dispatch();
      expect(h.state.rows[0]).toMatchObject({ state: "suppressed", attempts: 1 });
      expect(h.state.rows[0]?.deliveredAt).toBeNull();
      expect(h.state.alerts[0]).toMatchObject({ deliveryId: "event-1" });
    },
  );

  it("suppresses notices turned off by the Space preference", async () => {
    const h = harness([pendingRow()]);
    h.prisma.notificationPreference.findFirst.mockResolvedValueOnce({ help: false, finish: true });
    await h.dispatch();
    expect(h.deliver).not.toHaveBeenCalled();
    expect(h.state.rows[0]).toMatchObject({ state: "suppressed", attempts: 1 });
    expect(h.state.alerts).toHaveLength(0);
  });

  it("keeps provider failures pending with a redacted reason and the same delivery id", async () => {
    const h = harness([pendingRow()]);
    h.deliver.mockRejectedValue(new Error("Expo rejected ghp_this_is_a_long_synthetic_token_1234"));
    for (let attempt = 1; attempt <= 4; attempt += 1) {
      await h.dispatch();
      expect(h.state.rows[0]).toMatchObject({ state: "pending", attempts: attempt });
      expect(h.state.rows[0]?.deliveredAt).toBeNull();
    }
    expect(h.state.rows[0]?.lastError).toContain("[redacted]");
    expect(h.state.rows[0]?.lastError).not.toContain("ghp_");
    const ids = h.deliver.mock.calls.map((args) => args[0].deliveryId);
    expect(new Set(ids)).toEqual(new Set(["event-1"]));
    expect(h.state.alerts).toHaveLength(0);
  });

  it("leaves a temporary session lookup failure pending and retries it", async () => {
    const h = harness([pendingRow()]);
    h.deliver.mockRejectedValueOnce(new Error("database unavailable during push session lookup"));
    await h.dispatch();
    expect(h.state.rows[0]).toMatchObject({ state: "pending", attempts: 1 });
    expect(h.state.rows[0]?.deliveredAt).toBeNull();
    expect(h.state.rows[0]?.lastError).toContain("database unavailable");

    await h.dispatch();
    expect(h.state.rows[0]).toMatchObject({ state: "delivered", attempts: 2 });
    expect(h.state.rows[0]?.deliveredAt).toBeInstanceOf(Date);
    const ids = h.deliver.mock.calls.map((args) => args[0].deliveryId);
    expect(new Set(ids)).toEqual(new Set(["event-1"]));
  });

  it("exhausts after five failures and never retries an exhausted row", async () => {
    const h = harness([pendingRow()]);
    h.deliver.mockRejectedValue(new Error("Expo push failed (503)"));
    for (let attempt = 0; attempt < 5; attempt += 1) await h.dispatch();
    expect(h.state.rows[0]).toMatchObject({ state: "exhausted", attempts: 5 });
    expect(h.state.rows[0]?.deliveredAt).toBeNull();
    expect(h.deliver).toHaveBeenCalledTimes(5);
    await h.dispatch();
    expect(h.deliver).toHaveBeenCalledTimes(5);
  });

  it("treats a void send provider as an accepted delivery", async () => {
    const h = harness([pendingRow()]);
    const provider = { send: vi.fn(async () => undefined) } as unknown as NotificationProvider;
    await dispatchGoalNotifications({
      prisma: h.prisma as never,
      notifications: provider,
      events: h.events,
    });
    expect(h.state.rows[0]).toMatchObject({ state: "delivered", attempts: 1 });
  });
});

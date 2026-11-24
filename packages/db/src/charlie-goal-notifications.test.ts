import { describe, expect, it, vi } from "vitest";
import { appendGoalEvent, goalNotificationKind } from "./charlie-goal-notifications.js";

function writer() {
  return {
    charlieGoalEvent: { create: vi.fn(async () => undefined) },
    charlieGoalNotification: { create: vi.fn(async () => undefined) },
    charlieGoalEventCreateArgs() {
      return (
        this.charlieGoalEvent.create.mock.calls[0] as unknown as [{ data: Record<string, unknown> }]
      )[0].data;
    },
  };
}

const scope = { goalId: "goal-1", spaceId: "space-1", userId: "owner-1", seq: 4 };

describe("goalNotificationKind", () => {
  it("maps only owner-relevant durable events", () => {
    expect(
      goalNotificationKind("goal.node.run_terminal", { outcome: "awaiting_verification" }),
    ).toBe("verification");
    expect(goalNotificationKind("goal.node.run_terminal", { outcome: "failed" })).toBe("failure");
    expect(goalNotificationKind("goal.node.run_terminal", { outcome: "completed" })).toBeNull();
    expect(goalNotificationKind("goal.paused", { reason: "terminal_node_blocker" })).toBeNull();
    expect(goalNotificationKind("goal.paused", { reason: "owner_requested" })).toBe("state");
    expect(goalNotificationKind("goal.completed", {})).toBe("completion");
  });
});

describe("appendGoalEvent", () => {
  it("writes one ledger row bound to the durable event id", async () => {
    const tx = writer();
    await appendGoalEvent(tx as never, {
      ...scope,
      type: "goal.node.run_terminal",
      payload: { outcome: "awaiting_verification", runId: "run-1" },
    });
    const event = tx.charlieGoalEventCreateArgs();
    expect(event).toMatchObject({ ...scope, type: "goal.node.run_terminal" });
    expect(tx.charlieGoalNotification.create).toHaveBeenCalledWith({
      data: {
        eventId: event.id,
        goalId: scope.goalId,
        spaceId: scope.spaceId,
        userId: scope.userId,
        seq: scope.seq,
        kind: "verification",
      },
    });
  });

  it("never notifies for inert transitions", async () => {
    const tx = writer();
    await appendGoalEvent(tx as never, {
      ...scope,
      type: "goal.node.dispatched",
      payload: { key: "collect" },
    });
    expect(tx.charlieGoalNotification.create).not.toHaveBeenCalled();
  });
});

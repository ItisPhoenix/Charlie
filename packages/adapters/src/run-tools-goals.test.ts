import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@rakazo/db", () => {
  class GoalTransitionError extends Error {}
  class GoalRequestConflictError extends Error {}
  class InvalidGoalPlanError extends Error {}
  return {
    activateGoalDraft: vi.fn(),
    cancelCharlieGoal: vi.fn(),
    createGoalDraft: vi.fn(),
    GoalRequestConflictError,
    GoalTransitionError,
    InvalidGoalPlanError,
    listGoalDrafts: vi.fn(),
    pauseCharlieGoal: vi.fn(),
    readGoalDraft: vi.fn(),
    resumeCharlieGoal: vi.fn(),
  };
});

import {
  activateGoalDraft,
  cancelCharlieGoal,
  createGoalDraft,
  GoalTransitionError,
} from "@rakazo/db";
import type { RunContext } from "./run-context.js";
import type { ToolCall } from "./run-tool-gate.js";
import { goalTools } from "./run-tools-goals.js";

// Synthetic ids only: the real production bot id is supplied by deployment config.
const CHIEF_ID = "chief-synthetic-id-000000000001";
const OTHER_ID = "other-synthetic-id-00000000002";
const OWNER_ID = "owner-synthetic-id-00000000001";
const OTHER_USER_ID = "member-synthetic-id-00000000002";

const prisma = {
  bot: {
    findMany: vi.fn(async ({ where }: { where: { id: { in: string[] } } }) =>
      where.id.in.map((id) => ({ id, thread: { userId: actor.userId } })),
    ),
  },
};
const actor = { spaceId: "space-1", userId: OWNER_ID };

function context(overrides: Record<string, unknown> = {}) {
  return {
    deps: { prisma },
    run: { id: "run-1", spaceId: actor.spaceId, userId: actor.userId },
    runId: "run-1",
    bot: { id: CHIEF_ID, name: "Chief", userId: OWNER_ID },
    thread: { id: "thread-1", groupId: null },
    source: { ownerStartedRun: true, messagingChannelRun: false },
    ...overrides,
  } as unknown as RunContext;
}

function call(args: Record<string, unknown>, name = "goal_create"): ToolCall {
  return { name, args, finish: async (result: unknown) => result } as unknown as ToolCall;
}

const validPlan = () => ({
  objective: "Inspect the production runtime and report verified findings",
  maxConcurrent: 2,
  nodes: [
    {
      key: "inspect",
      prompt: "Inspect API and Worker health using read-only checks",
      dependsOn: [],
      assigneeBotId: "gordon-synthetic-bot",
      verificationCriteria: "Compare live health endpoints and container state",
    },
  ],
});

describe("Charlie Goal Fabric handlers", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.stubEnv("CHARLIE_GOALS_DISPATCH_ENABLED", "true");
    vi.stubEnv("CHARLIE_OWNER_CHIEF_BOT_ID", CHIEF_ID);
  });

  afterEach(() => {
    vi.unstubAllEnvs();
  });

  it("creates and activates an owner-scoped graph with server-derived identity and idempotency", async () => {
    vi.mocked(createGoalDraft).mockResolvedValue({
      id: "goal-1",
      status: "draft",
      revision: 1,
      planDigest: "a".repeat(64),
      created: true,
      nodeCount: 1,
    });
    vi.mocked(activateGoalDraft).mockResolvedValue({
      id: "goal-1",
      status: "active",
      revision: 1,
    });

    const result = (await goalTools.goal_create!(context(), call(validPlan()))) as Record<
      string,
      unknown
    >;

    expect(createGoalDraft).toHaveBeenCalledWith(
      prisma,
      actor,
      expect.objectContaining({
        objective: validPlan().objective,
        requestKey: expect.stringMatching(/^goal-[a-f0-9]{48}$/),
        originRunId: "run-1",
        nodes: [
          {
            key: "inspect",
            prompt: validPlan().nodes[0]!.prompt,
            dependsOn: [],
            assigneeBotId: "gordon-synthetic-bot",
            verification: {
              mode: "owner",
              criteria: validPlan().nodes[0]!.verificationCriteria,
            },
          },
        ],
      }),
    );
    expect(activateGoalDraft).toHaveBeenCalledWith(prisma, actor, "goal-1");
    // The id returned to the model is the genuinely persisted id from the tool result.
    expect(result).toMatchObject({ ok: true, goalId: "goal-1", status: "active", nodeCount: 1 });
  });

  it("retries preserve idempotency: the same run reuses the same request key and goal", async () => {
    const draft = {
      id: "goal-idem",
      status: "draft",
      revision: 1,
      planDigest: "d".repeat(64),
      created: true,
      nodeCount: 1,
    };
    vi.mocked(createGoalDraft)
      .mockResolvedValueOnce(draft)
      .mockResolvedValueOnce({ ...draft, created: false });
    vi.mocked(activateGoalDraft).mockResolvedValue({
      id: "goal-idem",
      status: "active",
      revision: 1,
    });

    const first = (await goalTools.goal_create!(context(), call(validPlan()))) as Record<
      string,
      unknown
    >;
    const second = (await goalTools.goal_create!(context(), call(validPlan()))) as Record<
      string,
      unknown
    >;

    const calls = vi.mocked(createGoalDraft).mock.calls;
    expect(calls).toHaveLength(2);
    expect(calls[0]?.[2].requestKey).toBe(calls[1]?.[2].requestKey);
    expect(calls[0]?.[2].originRunId).toBe("run-1");
    expect(calls[1]?.[2].originRunId).toBe("run-1");
    expect(first.goalId).toBe("goal-idem");
    expect(second.goalId).toBe("goal-idem");
    expect(second.created).toBe(false);
  });

  it("can activate a previously persisted draft after an interrupted create/activate turn", async () => {
    vi.mocked(activateGoalDraft).mockResolvedValue({
      id: "goal-recovered",
      status: "active",
      revision: 2,
    });
    const result = await goalTools.goal_activate!(
      context(),
      call({ goalId: "goal-recovered" }, "goal_activate"),
    );
    expect(activateGoalDraft).toHaveBeenCalledWith(prisma, actor, "goal-recovered");
    expect(result).toMatchObject({ id: "goal-recovered", status: "active", revision: 2 });
  });

  it("defaults an unassigned node to the configured Chief id", async () => {
    vi.mocked(createGoalDraft).mockResolvedValue({
      id: "goal-2",
      status: "draft",
      revision: 1,
      planDigest: "b".repeat(64),
      created: true,
      nodeCount: 1,
    });
    vi.mocked(activateGoalDraft).mockResolvedValue({ id: "goal-2", status: "active", revision: 1 });
    const plan = validPlan();
    delete (plan.nodes[0] as { assigneeBotId?: string }).assigneeBotId;
    await goalTools.goal_create!(context(), call(plan));
    expect(vi.mocked(createGoalDraft).mock.calls[0]?.[2].nodes[0]?.assigneeBotId).toBe(CHIEF_ID);
  });

  it("rejects unavailable or cross-owner specialist assignments before persisting a draft", async () => {
    vi.mocked(prisma.bot.findMany).mockResolvedValueOnce([
      { id: "gordon-synthetic-bot", thread: { userId: "someone-else" } },
    ] as never);
    const result = await goalTools.goal_create!(context(), call(validPlan()));
    expect(result).toMatchObject({ error: expect.stringContaining("No goal draft was created") });
    expect(createGoalDraft).not.toHaveBeenCalled();
  });

  it("fails closed for an incorrect id even when the bot is named Charlie", async () => {
    const result = await goalTools.goal_create!(
      context({ bot: { id: OTHER_ID, name: "Charlie", userId: OWNER_ID } }),
      call(validPlan()),
    );
    expect(result).toMatchObject({ error: expect.stringContaining("configured Chief") });
    expect(createGoalDraft).not.toHaveBeenCalled();
  });

  it("allows the actual owner with the configured Chief id", async () => {
    vi.mocked(createGoalDraft).mockResolvedValue({
      id: "goal-owner",
      status: "draft",
      revision: 1,
      planDigest: "e".repeat(64),
      created: true,
      nodeCount: 1,
    });
    vi.mocked(activateGoalDraft).mockResolvedValue({
      id: "goal-owner",
      status: "active",
      revision: 1,
    });
    const result = await goalTools.goal_create!(context(), call(validPlan()));
    expect(result).toMatchObject({ ok: true, goalId: "goal-owner", status: "active" });
    expect(createGoalDraft).toHaveBeenCalled();
  });

  it("denies the correct Chief id when the authenticated run user is not the bot owner", async () => {
    const result = await goalTools.goal_create!(
      context({ run: { id: "run-1", spaceId: actor.spaceId, userId: OTHER_USER_ID } }),
      call(validPlan()),
    );
    expect(result).toMatchObject({ error: expect.stringContaining("configured Chief") });
    expect(createGoalDraft).not.toHaveBeenCalled();
  });

  it("denies a different Space member even on a user-written follow-up", async () => {
    const result = await goalTools.goal_create!(
      context({
        run: { id: "run-1", spaceId: actor.spaceId, userId: OTHER_USER_ID },
        source: { ownerStartedRun: true, messagingChannelRun: false },
      }),
      call(validPlan()),
    );
    expect(result).toMatchObject({ error: expect.stringContaining("configured Chief") });
    expect(createGoalDraft).not.toHaveBeenCalled();
  });

  it("fails closed when the owner identity is absent or blank", async () => {
    for (const overrides of [
      { run: { id: "run-1", spaceId: actor.spaceId, userId: undefined } },
      { bot: { id: CHIEF_ID, name: "Chief", userId: undefined } },
      { run: { id: "run-1", spaceId: actor.spaceId, userId: "" } },
      { bot: { id: CHIEF_ID, name: "Chief", userId: "   " } },
    ]) {
      const result = await goalTools.goal_create!(context(overrides), call(validPlan()));
      expect(result).toMatchObject({ error: expect.stringContaining("configured Chief") });
      expect(createGoalDraft).not.toHaveBeenCalled();
    }
  });

  it("fails closed when the Chief id environment variable is unset or blank", async () => {
    // Truly unset (no stub at all), then blank and whitespace-only values.
    vi.unstubAllEnvs();
    vi.stubEnv("CHARLIE_GOALS_DISPATCH_ENABLED", "true");
    for (const value of [undefined, "", "   "]) {
      if (value === undefined) vi.unstubAllEnvs();
      else vi.stubEnv("CHARLIE_OWNER_CHIEF_BOT_ID", value);
      if (value === undefined) vi.stubEnv("CHARLIE_GOALS_DISPATCH_ENABLED", "true");
      const result = await goalTools.goal_create!(context(), call(validPlan()));
      expect(result).toMatchObject({ error: expect.stringContaining("configured Chief") });
      expect(createGoalDraft).not.toHaveBeenCalled();
    }
  });

  it("bypassing model tool selection cannot bypass handler authorization", async () => {
    // Direct handler invocation, with no selection filter at all. A group run,
    // a messaging-channel run and a non-owner run must all be denied even when
    // the configured Chief id is present.
    for (const overrides of [
      { thread: { id: "thread-2", groupId: "synthetic-group" } },
      { source: { ownerStartedRun: true, messagingChannelRun: true } },
      { source: { ownerStartedRun: false, messagingChannelRun: false } },
      { run: { id: "run-1", spaceId: actor.spaceId, userId: OTHER_USER_ID } },
    ]) {
      const denied = await goalTools.goal_create!(context(overrides), call(validPlan()));
      expect(denied).toMatchObject({ error: expect.stringContaining("configured Chief") });
    }
    expect(createGoalDraft).not.toHaveBeenCalled();
  });

  it("fails closed while dispatch is disabled and keeps cancellation available", async () => {
    vi.stubEnv("CHARLIE_GOALS_DISPATCH_ENABLED", "false");
    const denied = await goalTools.goal_create!(context(), call(validPlan()));
    expect(denied).toMatchObject({ error: expect.stringContaining("disabled") });
    expect(createGoalDraft).not.toHaveBeenCalled();

    vi.mocked(cancelCharlieGoal).mockResolvedValue({
      id: "goal-3",
      status: "cancelled",
      cancelledRuns: 0,
      uncertainNodes: 0,
    });
    const cancelled = await goalTools.goal_cancel!(
      context(),
      call({ goalId: "goal-3" }, "goal_cancel"),
    );
    expect(cancelCharlieGoal).toHaveBeenCalledWith(prisma, actor, "goal-3");
    expect(cancelled).toMatchObject({ status: "cancelled" });
  });

  it("leaves a persisted draft inert and not active when activation fails", async () => {
    vi.mocked(createGoalDraft).mockResolvedValue({
      id: "goal-4",
      status: "draft",
      revision: 1,
      planDigest: "c".repeat(64),
      created: true,
      nodeCount: 1,
    });
    vi.mocked(activateGoalDraft).mockRejectedValue(new GoalTransitionError("specialist unavailable"));
    const result = (await goalTools.goal_create!(context(), call(validPlan()))) as Record<
      string,
      unknown
    >;
    expect(result).toMatchObject({
      ok: false,
      goalId: "goal-4",
      status: "draft",
      error: "specialist unavailable",
      note: expect.stringContaining("No task dispatch"),
    });
    expect(result.status).not.toBe("active");
  });
});

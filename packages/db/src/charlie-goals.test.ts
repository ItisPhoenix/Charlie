import { describe, expect, it, vi } from "vitest";
import type { GoalDraftInput } from "./charlie-goals.js";
import {
  createGoalDraft,
  GoalRequestConflictError,
  InvalidGoalPlanError,
  normalizeGoalDraft,
  readGoalDraft,
} from "./charlie-goals.js";

const actor = { spaceId: "space-a", userId: "user-a" };

function plan(overrides: Partial<GoalDraftInput> = {}): GoalDraftInput {
  return {
    objective: "Inspect server reliability",
    requestKey: "owner-goal-1",
    nodes: [
      {
        key: "inspect",
        prompt: "Collect read-only evidence",
        dependsOn: [],
        assigneeBotId: "gordon",
        verification: {
          mode: "independent",
          criteria: "Recheck service and log evidence",
          verifierBotId: "ivy",
        },
      },
      {
        key: "report",
        prompt: "Summarize verified findings",
        dependsOn: ["inspect"],
        verification: { mode: "owner", criteria: "Reviewed accurate report" },
      },
    ],
    ...overrides,
  };
}

function fakeDb(existing?: { planDigest: string; status: string }) {
  const calls: { nodes?: unknown[]; edges?: unknown[]; event?: Record<string, unknown> } = {};
  const tx = {
    spaceMember: { findFirst: vi.fn(async () => ({ id: "membership", role: "owner" })) },
    run: { findFirst: vi.fn(async () => ({ id: "run" })) },
    bot: { findMany: vi.fn(async () => [{ id: "gordon" }, { id: "ivy" }]) },
    charlieGoal: {
      create: vi.fn(async (args: { data: Record<string, unknown> }) => ({
        id: "goal-1",
        status: "draft",
        revision: 1,
        planDigest: args.data.planDigest,
      })),
    },
    charlieGoalNode: {
      createMany: vi.fn(async (args: { data: unknown[] }) => {
        calls.nodes = args.data;
        return { count: args.data.length };
      }),
    },
    charlieGoalEdge: {
      createMany: vi.fn(async (args: { data: unknown[] }) => {
        calls.edges = args.data;
        return { count: args.data.length };
      }),
    },
    charlieGoalEvent: {
      create: vi.fn(async (args: { data: Record<string, unknown> }) => {
        calls.event = args.data;
        return { id: "event-1" };
      }),
    },
  };
  const prisma = {
    spaceMember: { findFirst: vi.fn(async () => ({ id: "membership", role: "owner" })) },
    charlieGoal: {
      findFirst: vi.fn(async () =>
        existing
          ? { id: "goal-1", status: existing.status, revision: 1, planDigest: existing.planDigest }
          : null,
      ),
    },
    $transaction: vi.fn(async (callback: (transaction: typeof tx) => Promise<unknown>) =>
      callback(tx),
    ),
  };
  return { prisma, tx, calls };
}

describe("Phase 5 goal draft normalization", () => {
  it("is independent of node and dependency ordering", () => {
    const initial = normalizeGoalDraft(plan());
    const reversed = normalizeGoalDraft(
      plan({
        nodes: [...plan().nodes].reverse(),
      }),
    );
    expect(reversed.planDigest).toBe(initial.planDigest);
    expect(initial.ready).toEqual(["inspect"]);
  });

  it("rejects missing or self-assigned independent verifiers", () => {
    const original = plan();
    const first = original.nodes[0]!;
    expect(() =>
      normalizeGoalDraft(
        plan({
          nodes: [
            {
              ...first,
              verification: {
                mode: "independent",
                criteria: "Check actual evidence",
              },
            },
            original.nodes[1]!,
          ],
        }),
      ),
    ).toThrow(/verifier/);

    expect(() =>
      normalizeGoalDraft(
        plan({
          nodes: [
            {
              ...first,
              verification: {
                mode: "independent",
                criteria: "Check actual evidence",
                verifierBotId: "gordon",
              },
            },
            original.nodes[1]!,
          ],
        }),
      ),
    ).toThrow(/verifier/);

    const changed = normalizeGoalDraft(
      plan({
        nodes: [
          {
            ...first,
            verification: {
              mode: "independent",
              criteria: "Check actual evidence",
              verifierBotId: "another-reviewer",
            },
          },
          original.nodes[1]!,
        ],
      }),
    );
    expect(changed.planDigest).not.toBe(normalizeGoalDraft(original).planDigest);
  });

  it("rejects cycles, missing edges and duplicate logical keys", () => {
    const source = plan();
    const inspect = source.nodes[0]!;
    const report = source.nodes[1]!;
    expect(() =>
      normalizeGoalDraft(plan({ nodes: [{ ...inspect, dependsOn: ["report"] }, report] })),
    ).toThrow(InvalidGoalPlanError);
    expect(() =>
      normalizeGoalDraft(plan({ nodes: [{ ...report, dependsOn: ["missing"] }, inspect] })),
    ).toThrow("missing_dependency");
    expect(() => normalizeGoalDraft(plan({ nodes: [inspect, inspect] }))).toThrow("duplicate_id");
  });

  it("rejects missing verification, oversized text and invalid budgets", () => {
    const base = plan();
    expect(() =>
      normalizeGoalDraft(
        plan({ nodes: [{ ...base.nodes[0]!, verification: undefined as never }] }),
      ),
    ).toThrow(InvalidGoalPlanError);
    expect(() => normalizeGoalDraft(plan({ objective: "x".repeat(5001) }))).toThrow();
    expect(() => normalizeGoalDraft(plan({ maxConcurrent: 99 }))).toThrow();
    expect(() => normalizeGoalDraft(plan({ requestKey: "invalid key" }))).toThrow();
  });

  it("keeps original owner authority separate from planner data", () => {
    const normalized = normalizeGoalDraft(plan());
    expect(normalized.nodes).not.toHaveProperty("userId");
    expect(normalized).not.toHaveProperty("spaceId");
    expect(normalized).not.toHaveProperty("status");
  });
});

describe("Phase 5 draft transaction", () => {
  it("persists goal, nodes, dependencies and first audit event once", async () => {
    const db = fakeDb();
    const result = await createGoalDraft(db.prisma as never, actor, plan());
    expect(result).toMatchObject({ id: "goal-1", status: "draft", created: true, nodeCount: 2 });
    expect(db.tx.charlieGoal.create).toHaveBeenCalledWith({
      data: expect.objectContaining({
        spaceId: "space-a",
        userId: "user-a",
        clientNonce: "owner-goal-1",
      }),
    });
    expect(db.calls.nodes).toHaveLength(2);
    expect(db.calls.edges).toHaveLength(1);
    expect(db.calls.event).toMatchObject({
      goalId: "goal-1",
      seq: 1,
      type: "goal.drafted",
      spaceId: "space-a",
      userId: "user-a",
    });
  });

  it("replays an identical request without starting another transaction", async () => {
    const normalized = normalizeGoalDraft(plan());
    const db = fakeDb({ planDigest: normalized.planDigest, status: "active" });
    const result = await createGoalDraft(db.prisma as never, actor, plan());
    expect(result).toMatchObject({ id: "goal-1", status: "active", created: false });
    expect(db.prisma.$transaction).not.toHaveBeenCalled();
  });

  it("rejects request key reuse for a different plan", async () => {
    const db = fakeDb({ planDigest: "old-digest", status: "draft" });
    await expect(createGoalDraft(db.prisma as never, actor, plan())).rejects.toBeInstanceOf(
      GoalRequestConflictError,
    );
    expect(db.prisma.$transaction).not.toHaveBeenCalled();
  });

  it("refuses revoked membership and unavailable assigned agents", async () => {
    const revoked = fakeDb();
    revoked.prisma.spaceMember.findFirst.mockResolvedValueOnce(null as never);
    await expect(createGoalDraft(revoked.prisma as never, actor, plan())).rejects.toThrow(
      "Resource not found",
    );
    expect(revoked.prisma.$transaction).not.toHaveBeenCalled();
    expect(revoked.tx.charlieGoal.create).not.toHaveBeenCalled();

    const absent = fakeDb();
    absent.tx.bot.findMany.mockResolvedValueOnce([]);
    await expect(createGoalDraft(absent.prisma as never, actor, plan())).rejects.toThrow(
      "assigned specialist",
    );
    expect(absent.tx.charlieGoal.create).not.toHaveBeenCalled();
  });

  it("denies a current Space member who is not its owner", async () => {
    const db = fakeDb();
    db.prisma.spaceMember.findFirst.mockResolvedValueOnce({ id: "membership", role: "member" });
    await expect(createGoalDraft(db.prisma as never, actor, plan())).rejects.toThrow(
      "Resource not found",
    );
    expect(db.prisma.$transaction).not.toHaveBeenCalled();
  });

  it("refuses origin runs outside the actor's scope", async () => {
    const db = fakeDb();
    db.tx.run.findFirst.mockResolvedValueOnce(null as never);
    await expect(
      createGoalDraft(db.prisma as never, actor, plan({ originRunId: "run-1" })),
    ).rejects.toThrow("Origin run");
    expect(db.tx.charlieGoal.create).not.toHaveBeenCalled();
  });

  it("scopes reads to authenticated user and Space", async () => {
    const query = vi.fn(async () => null);
    const db = {
      spaceMember: { findFirst: vi.fn(async () => ({ id: "membership", role: "owner" })) },
      charlieGoal: { findFirst: query },
    };
    await expect(readGoalDraft(db as never, actor, "goal-1")).rejects.toThrow("Resource not found");
    expect(query).toHaveBeenCalledWith(
      expect.objectContaining({
        where: { id: "goal-1", spaceId: "space-a", userId: "user-a" },
      }),
    );
  });
});

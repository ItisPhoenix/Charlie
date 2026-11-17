import { randomUUID } from "node:crypto";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import type { PrismaClient } from "./client.js";
import { createDb } from "./client.js";
import {
  createGoalDraft,
  GoalRequestConflictError,
  readGoalDraft,
  listGoalDrafts,
} from "./charlie-goals.js";
import { asSystem, runAsTenant } from "./row-security.js";

const enabled = process.env.VERIFY_DATABASE === "1" && Boolean(process.env.DATABASE_URL);
const runPostgres = enabled ? describe : describe.skip;

runPostgres("Charlie Phase 5 goal drafts (real PostgreSQL)", () => {
  const nonce = randomUUID();
  const organizationId = `p5-org-${nonce}`;
  const spaceId = `p5-space-${nonce}`;
  const userId = `p5-owner-${nonce}`;
  const secondUserId = `p5-other-${nonce}`;
  const actor = { userId, spaceId };
  const other = { userId: secondUserId, spaceId };
  let prisma: PrismaClient;
  let system: PrismaClient;
  let close: () => Promise<void>;

  const plan = (key: string) => ({
    objective: "Audit systemd timers and confirm actual backup evidence",
    requestKey: key,
    nodes: [
      {
        key: "collect",
        prompt: "Gather service and historical journal evidence without modification",
        dependsOn: [],
        verification: { mode: "independent" as const, criteria: "Log timestamp and scope checked" },
      },
      {
        key: "report",
        prompt: "Report the verified result",
        dependsOn: ["collect"],
        verification: { mode: "owner" as const, criteria: "Owner reviewed the report" },
      },
    ],
  });

  beforeAll(async () => {
    const db = createDb(process.env.DATABASE_URL!);
    prisma = db.prisma;
    system = asSystem(prisma);
    close = async () => {
      await prisma.$disconnect();
      await db.pool.end();
    };
    await system.user.createMany({
      data: [
        { id: userId, name: "P5 owner", email: `p5-${nonce}@example.test` },
        { id: secondUserId, name: "P5 other", email: `p5-other-${nonce}@example.test` },
      ],
    });
    await system.organization.create({
      data: {
        id: organizationId,
        name: "Phase5 isolated test",
        slug: organizationId,
        createdAt: new Date(),
      },
    });
    await system.space.create({ data: { id: spaceId, organizationId, name: "private" } });
    await system.member.createMany({
      data: [userId, secondUserId].map((id) => ({
        id: `member-${id}`,
        organizationId,
        userId: id,
        role: "owner",
        createdAt: new Date(),
      })),
    });
    await system.spaceMember.createMany({
      data: [userId, secondUserId].map((id) => ({
        id: `space-member-${id}`,
        spaceId,
        organizationId,
        userId: id,
        role: "owner",
        createdAt: new Date(),
      })),
    });
  });

  afterAll(async () => {
    try {
      if (system) {
        await system.organization.deleteMany({ where: { id: organizationId } });
        await system.user.deleteMany({ where: { id: { in: [userId, secondUserId] } } });
      }
    } finally {
      await close?.();
    }
  });

  it("persists one goal, two nodes, one edge and one immutable creation event", async () => {
    const created = await createGoalDraft(prisma, actor, plan("p5-create-1"));
    expect(created).toMatchObject({ status: "draft", created: true, nodeCount: 2 });

    const state = await readGoalDraft(prisma, actor, created.id);
    expect(state.nodes.map((node) => node.key)).toEqual(["collect", "report"]);
    expect(state.edges).toHaveLength(1);
    expect(state.events).toHaveLength(1);
    expect(state.events[0]?.type).toBe("goal.drafted");
    expect(state.events[0]?.seq).toBe(1);
    expect(state.status).toBe("draft");
  });

  it("is idempotent for replay and rejects an altered request key", async () => {
    const [first, second] = await Promise.all([
      createGoalDraft(prisma, actor, plan("p5-replay-2")),
      createGoalDraft(prisma, actor, plan("p5-replay-2")),
    ]);
    expect(first.id).toBe(second.id);
    expect([first.created, second.created].sort()).toEqual([false, true]);
    await expect(
      createGoalDraft(prisma, actor, {
        ...plan("p5-replay-2"),
        objective: "Different plan must not replace the existing one",
      }),
    ).rejects.toBeInstanceOf(GoalRequestConflictError);
    expect(await system.charlieGoal.count({
      where: { spaceId, userId, clientNonce: "p5-replay-2" },
    })).toBe(1);
  });

  it("enforces owner-private isolation even between members of one Space", async () => {
    const created = await createGoalDraft(prisma, actor, plan("p5-private-3"));
    await expect(readGoalDraft(prisma, other, created.id)).rejects.toThrow("Resource not found");
    const own = await listGoalDrafts(prisma, actor);
    const others = await listGoalDrafts(prisma, other);
    expect(own.map((goal) => goal.id)).toContain(created.id);
    expect(others.map((goal) => goal.id)).not.toContain(created.id);

    const leaked = await runAsTenant(other, () => prisma.charlieGoal.findMany({
      where: { id: created.id },
    }));
    expect(leaked).toEqual([]);
  });

  it("rejects a graph edge referencing nodes from another goal", async () => {
    const first = await createGoalDraft(prisma, actor, plan("p5-edge-a"));
    const second = await createGoalDraft(prisma, actor, plan("p5-edge-b"));
    const [source] = await system.charlieGoalNode.findMany({
      where: { goalId: second.id }, take: 1,
    });
    const [target] = await system.charlieGoalNode.findMany({
      where: { goalId: first.id }, take: 1,
    });
    expect(source).toBeDefined();
    expect(target).toBeDefined();
    await expect(system.charlieGoalEdge.create({
      data: { goalId: first.id, sourceId: source!.id, targetId: target!.id },
    })).rejects.toThrow();
  });

  it("does not allow tenant code to rewrite the append-only goal history", async () => {
    const created = await createGoalDraft(prisma, actor, plan("p5-events-immutable"));
    await expect(
      runAsTenant(actor, () =>
        prisma.charlieGoalEvent.updateMany({
          where: { goalId: created.id },
          data: { type: "goal.forged" },
        }),
      ),
    ).rejects.toThrow();
    const rows = await system.charlieGoalEvent.findMany({
      where: { goalId: created.id },
    });
    expect(rows).toHaveLength(1);
    expect(rows[0]?.type).toBe("goal.drafted");
  });

  it("denies goal access after owner membership revocation", async () => {
    const created = await createGoalDraft(prisma, actor, plan("p5-revoked-4"));
    await system.spaceMember.deleteMany({ where: { spaceId, userId } });
    await expect(readGoalDraft(prisma, actor, created.id)).rejects.toThrow("Resource not found");
    await expect(createGoalDraft(prisma, actor, plan("p5-revoked-4"))).rejects.toThrow(
      "Resource not found",
    );
  });
});

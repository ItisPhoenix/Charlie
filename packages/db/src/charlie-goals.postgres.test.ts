import { execFile } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { GoalRunEvidenceSchema } from "@rakazo/contracts";
import { DESKTOP_PROTECTION_GUARD, desktopProtectionGuardMessage } from "@rakazo/core";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  assertGoalArtifactInspections,
  GOAL_ARTIFACT_FULL_VIEW_BYTES,
  GOAL_ARTIFACT_PREVIEW_BYTES,
  goalEvidencePagesDigest,
  readGoalArtifactIdentity,
  readGoalRunEvidence,
  recordGoalArtifactInspection,
} from "./charlie-goal-evidence.js";
import { appendGoalEvent } from "./charlie-goal-notifications.js";
import {
  activateGoalDraft,
  attestGoalNode,
  cancelCharlieGoal,
  pauseCharlieGoal,
  reconcileActiveGoalNodes,
  reconcileGoalEffectNonExecution,
  resumeCharlieGoal,
  retryFailedGoalNode,
} from "./charlie-goal-orchestration.js";
import { effectEvidenceDigest } from "./charlie-goal-refusal.js";
import {
  createGoalDraft,
  GoalRequestConflictError,
  listGoalDrafts,
  readGoalDraft,
} from "./charlie-goals.js";
import type { Prisma, PrismaClient } from "./client.js";
import { createDb } from "./client.js";
import { asSystem, runAsSystem, runAsTenant } from "./row-security.js";

const execFileAsync = promisify(execFile);
const processResultPrefix = "PHASE5_PROCESS_RESULT=";

async function runReconcilerInFreshProcess() {
  const { stdout } = await execFileAsync(
    process.execPath,
    [
      "--import",
      "tsx",
      fileURLToPath(new URL("./charlie-goal-process-runner.ts", import.meta.url)),
    ],
    {
      cwd: process.cwd(),
      env: { ...process.env, CHARLIE_GOAL_RESTART_TEST: "true" },
      timeout: 30_000,
      maxBuffer: 256 * 1024,
    },
  );
  const record = stdout.split("\n").find((line) => line.startsWith(processResultPrefix));
  if (!record) throw new Error("Goal coordinator child process returned no result marker.");
  const parsed: unknown = JSON.parse(record.slice(processResultPrefix.length));
  if (
    !parsed ||
    typeof parsed !== "object" ||
    !("pid" in parsed) ||
    typeof parsed.pid !== "number" ||
    !("runIds" in parsed) ||
    !Array.isArray(parsed.runIds) ||
    parsed.runIds.some((id) => typeof id !== "string")
  ) {
    throw new Error("Goal coordinator child process returned malformed data.");
  }
  return parsed as { pid: number; runIds: string[] };
}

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
        verification: { mode: "owner" as const, criteria: "Owner checked log timestamp and scope" },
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
    expect(
      await system.charlieGoal.count({
        where: { spaceId, userId, clientNonce: "p5-replay-2" },
      }),
    ).toBe(1);
  });

  it("queues one owner notification per durable event and refuses a replayed sequence", async () => {
    const created = await createGoalDraft(prisma, actor, plan(`p5-notify-${nonce}`));
    const append = (seq: number) =>
      runAsTenant(actor, () =>
        prisma.$transaction((tx) =>
          appendGoalEvent(tx, {
            goalId: created.id,
            ...actor,
            seq,
            type: "goal.node.run_terminal",
            payload: { outcome: "awaiting_verification", runId: "fixture-run" },
          }),
        ),
      );
    await append(2);
    const rows = await system.charlieGoalNotification.findMany({
      where: { goalId: created.id },
      select: { id: true, eventId: true, kind: true, seq: true, state: true, deliveredAt: true },
    });
    expect(rows).toMatchObject([
      {
        eventId: expect.any(String),
        kind: "verification",
        seq: 2,
        state: "pending",
        deliveredAt: null,
      },
    ]);
    await expect(append(2)).rejects.toThrow();
    const delivered = await runAsSystem("test notification delivery", () =>
      prisma.charlieGoalNotification.updateMany({
        where: { id: rows[0]!.id, state: "pending" },
        data: { state: "delivered", deliveredAt: new Date() },
      }),
    );
    expect(delivered.count).toBe(1);
  });

  it("keeps exhausted goal notifications terminal and never records them as delivered", async () => {
    const created = await createGoalDraft(prisma, actor, plan(`p5-notify-exhaust-${nonce}`));
    await runAsTenant(actor, () =>
      prisma.$transaction((tx) =>
        appendGoalEvent(tx, {
          goalId: created.id,
          ...actor,
          seq: 2,
          type: "goal.node.run_terminal",
          payload: { outcome: "failed", runId: "fixture-run" },
        }),
      ),
    );
    const [row] = await system.charlieGoalNotification.findMany({
      where: { goalId: created.id },
      select: { id: true },
    });
    await runAsSystem("test exhausted notification", () =>
      prisma.charlieGoalNotification.update({
        where: { id: row!.id },
        data: {
          state: "exhausted",
          attempts: 5,
          lastError: "Expo push failed (503) after 5 attempts",
        },
      }),
    );
    const pending = await runAsSystem("test pending notification query", () =>
      prisma.charlieGoalNotification.findMany({
        where: { state: "pending", goalId: created.id },
        select: { id: true },
      }),
    );
    expect(pending).toEqual([]);
    const [stored] = await system.charlieGoalNotification.findMany({
      where: { goalId: created.id },
      select: { state: true, deliveredAt: true, lastError: true, attempts: true },
    });
    expect(stored).toMatchObject({ state: "exhausted", deliveredAt: null, attempts: 5 });
    expect(stored?.lastError).toContain("503");
    await expect(
      runAsSystem("test invalid notification state", () =>
        prisma.charlieGoalNotification.update({
          where: { id: row!.id },
          data: { state: "verified" },
        }),
      ),
    ).rejects.toThrow();
  });

  it("enforces owner-private isolation even between members of one Space", async () => {
    const created = await createGoalDraft(prisma, actor, plan("p5-private-3"));
    await expect(readGoalDraft(prisma, other, created.id)).rejects.toThrow("Resource not found");
    const own = await listGoalDrafts(prisma, actor);
    const others = await listGoalDrafts(prisma, other);
    expect(own.map((goal) => goal.id)).toContain(created.id);
    expect(others.map((goal) => goal.id)).not.toContain(created.id);

    const leaked = await runAsTenant(other, () =>
      prisma.charlieGoal.findMany({
        where: { id: created.id },
      }),
    );
    expect(leaked).toEqual([]);
  });

  it("rejects a graph edge referencing nodes from another goal", async () => {
    const first = await createGoalDraft(prisma, actor, plan("p5-edge-a"));
    const second = await createGoalDraft(prisma, actor, plan("p5-edge-b"));
    const [source] = await system.charlieGoalNode.findMany({
      where: { goalId: second.id },
      take: 1,
    });
    const [target] = await system.charlieGoalNode.findMany({
      where: { goalId: first.id },
      take: 1,
    });
    expect(source).toBeDefined();
    expect(target).toBeDefined();
    await expect(
      system.charlieGoalEdge.create({
        data: { goalId: first.id, sourceId: source!.id, targetId: target!.id },
      }),
    ).rejects.toThrow();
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

  it("dispatches once and gates each dependent wave on explicit owner evidence", async () => {
    const bot = await system.bot.create({
      data: { spaceId, userId, name: "Gordon staged", color: "blue" },
    });
    await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
    const assigned = plan("p5-dispatch-2wave");
    const draft = await createGoalDraft(prisma, actor, {
      ...assigned,
      nodes: assigned.nodes.map((node) => ({ ...node, assigneeBotId: bot.id })),
    });
    // A real session Actor includes view/config metadata that must never be
    // spread into Prisma filters or event rows.
    const fullActor = {
      ...actor,
      email: "owner@example.test",
      isDeploymentOwner: false,
      maxUploadSizeBytes: 10_485_760,
    };
    await activateGoalDraft(prisma, fullActor, draft.id);

    const concurrent = await Promise.all([
      runAsSystem("Phase 5 worker leader A", () => reconcileActiveGoalNodes(prisma)),
      runAsSystem("Phase 5 worker leader B", () => reconcileActiveGoalNodes(prisma)),
    ]);
    const firstWave = concurrent.flat();
    expect(firstWave).toHaveLength(1);
    // Lost queue notifications or duplicate reconciler passes cannot dispatch twice.
    expect(
      await runAsSystem("Phase 5 duplicate check", () => reconcileActiveGoalNodes(prisma)),
    ).toEqual([]);

    const first = await system.charlieGoalNode.findFirstOrThrow({
      where: { goalId: draft.id, key: "collect" },
    });
    const downstream = await system.charlieGoalNode.findFirstOrThrow({
      where: { goalId: draft.id, key: "report" },
    });
    expect(first).toMatchObject({ status: "running", runId: firstWave[0] });
    expect(downstream.status).toBe("pending");

    await system.run.update({
      where: { id: firstWave[0]! },
      data: { status: "completed" },
    });
    expect(
      await runAsSystem("Phase 5 outcome scan", () => reconcileActiveGoalNodes(prisma)),
    ).toEqual([]);
    const unverified = await system.charlieGoalNode.findFirstOrThrow({
      where: { goalId: draft.id, key: "collect" },
    });
    expect(unverified.status).toBe("awaiting_verification");
    expect(
      (
        await system.charlieGoalNode.findFirstOrThrow({
          where: { goalId: draft.id, key: "report" },
        })
      ).runId,
    ).toBeNull();

    const review = {
      runId: firstWave[0]!,
      evidenceSummary:
        "The owner reviewed the completed run, compared the collected service journal timestamps against the configured timer unit, and checked that the evidence supports the claim.",
    };
    await attestGoalNode(prisma, fullActor, draft.id, "collect", review);
    await attestGoalNode(prisma, fullActor, draft.id, "collect", review);

    const secondWave = await runAsSystem("Phase 5 second wave", () =>
      reconcileActiveGoalNodes(prisma),
    );
    expect(secondWave).toHaveLength(1);
    expect(secondWave[0]).not.toBe(firstWave[0]);
    expect(
      (
        await system.charlieGoalNode.findFirstOrThrow({
          where: { goalId: draft.id, key: "report" },
        })
      ).status,
    ).toBe("running");

    await system.run.update({ where: { id: secondWave[0]! }, data: { status: "completed" } });
    await runAsSystem("Phase 5 terminal scan", () => reconcileActiveGoalNodes(prisma));
    await attestGoalNode(prisma, fullActor, draft.id, "report", {
      runId: secondWave[0]!,
      evidenceSummary:
        "The owner reviewed the final report, checked each assertion against the persisted service journal evidence, and found the conclusions consistent with the observed system state.",
    });
    await runAsSystem("Phase 5 completion scan", () => reconcileActiveGoalNodes(prisma));
    expect((await system.charlieGoal.findUniqueOrThrow({ where: { id: draft.id } })).status).toBe(
      "completed",
    );
    expect(
      await system.run.count({
        where: { spaceId, clientNonce: { startsWith: `charlie-goal:${draft.id}:` } },
      }),
    ).toBe(2);
    const events = await system.charlieGoalEvent.findMany({
      where: { goalId: draft.id },
      orderBy: { seq: "asc" },
    });
    expect(events.map((event) => event.type)).toEqual([
      "goal.drafted",
      "goal.activated",
      "goal.node.dispatched",
      "goal.node.run_terminal",
      "goal.node.owner_verified",
      "goal.node.dispatched",
      "goal.node.run_terminal",
      "goal.node.owner_verified",
      "goal.completed",
    ]);
  });

  it("never treats owner review as independent verification", async () => {
    const bot = await system.bot.create({
      data: { spaceId, userId, name: "Independent evidence staged", color: "blue" },
    });
    await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
    const verifier = await system.bot.create({
      data: { spaceId, userId, name: "Independent reviewer staged", color: "blue" },
    });
    await system.thread.create({
      data: { spaceId, userId, botId: verifier.id },
    });
    const draftPlan = plan("p5-independent-gate");
    const draft = await createGoalDraft(prisma, actor, {
      ...draftPlan,
      nodes: draftPlan.nodes.map((node) => ({
        ...node,
        assigneeBotId: bot.id,
        verification:
          node.key === "collect"
            ? {
                mode: "independent" as const,
                criteria: "Independently observe service state",
                verifierBotId: verifier.id,
              }
            : node.verification,
      })),
    });
    await activateGoalDraft(prisma, actor, draft.id);
    const [first] = await runAsSystem("Independent gate dispatch", () =>
      reconcileActiveGoalNodes(prisma),
    );
    expect(first).toBeDefined();
    await system.run.update({ where: { id: first! }, data: { status: "completed" } });
    await runAsSystem("Independent gate outcome scan", () => reconcileActiveGoalNodes(prisma));
    await expect(
      attestGoalNode(prisma, actor, draft.id, "collect", {
        runId: first!,
        evidenceSummary:
          "The owner inspected service logs and checked timestamps against the expected outcome; this note must not satisfy an independent evidence requirement.",
      }),
    ).rejects.toThrow("independent verification");
    const nodes = await system.charlieGoalNode.findMany({ where: { goalId: draft.id } });
    expect(nodes.find((node) => node.key === "collect")?.status).toBe("awaiting_verification");
    expect(nodes.find((node) => node.key === "report")?.runId).toBeNull();
    expect(
      await runAsSystem("Independent gate second wave", () => reconcileActiveGoalNodes(prisma)),
    ).toEqual([]);
    await cancelCharlieGoal(prisma, actor, draft.id);
  });

  it("stages one separate verifier Run without granting verification", async () => {
    const specialist = await system.bot.create({
      data: { spaceId, userId, name: "Verifier source staged", color: "blue" },
    });
    await system.thread.create({
      data: { spaceId, userId, botId: specialist.id },
    });

    const verifier = await system.bot.create({
      data: { spaceId, userId, name: "Separate verifier staged", color: "blue" },
    });
    await system.thread.create({
      data: { spaceId, userId, botId: verifier.id },
    });

    const original = plan("p5-durable-verifier-run");
    const draft = await createGoalDraft(prisma, actor, {
      ...original,
      nodes: original.nodes.map((node) => ({
        ...node,
        assigneeBotId: specialist.id,
        verification:
          node.key === "collect"
            ? {
                mode: "independent" as const,
                verifierBotId: verifier.id,
                criteria: "Check service state against independently observed evidence",
              }
            : node.verification,
      })),
    });

    await activateGoalDraft(prisma, actor, draft.id);

    const [sourceRunId] = await runAsSystem("Verifier source dispatch", () =>
      reconcileActiveGoalNodes(prisma),
    );
    expect(sourceRunId).toBeDefined();

    await system.run.update({
      where: { id: sourceRunId! },
      data: { status: "completed" },
    });

    await runAsSystem("Verifier source completion", () => reconcileActiveGoalNodes(prisma));

    // Production-default mode must not create a verifier Run.
    expect(
      await system.run.count({
        where: {
          spaceId,
          clientNonce: { startsWith: `charlie-verify:${draft.id}:` },
        },
      }),
    ).toBe(0);

    const [verifierRunId] = await runAsSystem("Test-only verifier dispatch", () =>
      reconcileActiveGoalNodes(prisma, { stageVerifierDispatch: true }),
    );
    expect(verifierRunId).toBeDefined();
    expect(verifierRunId).not.toBe(sourceRunId);

    const verificationRun = await system.run.findUniqueOrThrow({
      where: { id: verifierRunId! },
    });
    expect(verificationRun).toMatchObject({
      botId: verifier.id,
      status: "queued",
      clientNonce: `charlie-verify:${draft.id}:collect:g1`,
    });

    const verificationTask = await system.task.findUniqueOrThrow({
      where: { id: verificationRun.taskId },
    });
    expect(verificationTask.prompt).toContain(sourceRunId!);

    const events = await system.charlieGoalEvent.findMany({
      where: { goalId: draft.id, type: "goal.node.verifier_dispatched" },
    });
    expect(events).toHaveLength(1);
    expect(events[0]?.payload).toMatchObject({
      sourceRunId,
      verifierRunId,
      verifierBotId: verifier.id,
    });

    // Repeated reconciliation cannot create another verifier.
    expect(
      await runAsSystem("Verifier duplicate check", () =>
        reconcileActiveGoalNodes(prisma, { stageVerifierDispatch: true }),
      ),
    ).toEqual([]);

    await system.run.update({
      where: { id: verifierRunId! },
      data: { status: "completed" },
    });

    // Completion alone must never mark the specialist's output verified.
    expect(
      await runAsSystem("Verifier completed but untrusted", () =>
        reconcileActiveGoalNodes(prisma, { stageVerifierDispatch: true }),
      ),
    ).toEqual([]);

    const sourceNode = await system.charlieGoalNode.findFirstOrThrow({
      where: { goalId: draft.id, key: "collect" },
    });
    expect(sourceNode.status).toBe("awaiting_verification");
    expect(
      (
        await system.charlieGoalNode.findFirstOrThrow({
          where: { goalId: draft.id, key: "report" },
        })
      ).runId,
    ).toBeNull();

    await cancelCharlieGoal(prisma, actor, draft.id);
  });

  it("shares global capacity between verifier and specialist Runs under parallel reconcilers", async () => {
    const specialist = await system.bot.create({
      data: { spaceId, userId, name: "Capacity specialist", color: "blue" },
    });
    await system.thread.create({
      data: { spaceId, userId, botId: specialist.id },
    });
    const verifier = await system.bot.create({
      data: { spaceId, userId, name: "Capacity verifier", color: "blue" },
    });
    await system.thread.create({
      data: { spaceId, userId, botId: verifier.id },
    });

    const independent = await createGoalDraft(prisma, actor, {
      objective: "Independently verify staged system evidence",
      requestKey: "p5-verifier-global-capacity",
      nodes: [
        {
          key: "inspect",
          prompt: "Collect staged system evidence",
          dependsOn: [],
          assigneeBotId: specialist.id,
          verification: {
            mode: "independent",
            verifierBotId: verifier.id,
            criteria: "Check evidence independently",
          },
        },
      ],
    });
    await activateGoalDraft(prisma, actor, independent.id);

    const [sourceId] = await runAsSystem("Capacity initial source", () =>
      reconcileActiveGoalNodes(prisma),
    );
    expect(sourceId).toBeDefined();

    await system.run.update({
      where: { id: sourceId! },
      data: { status: "completed" },
    });
    await runAsSystem("Capacity source terminal", () => reconcileActiveGoalNodes(prisma));

    const competingGoals: string[] = [];
    for (const key of ["a", "b"]) {
      const goal = await createGoalDraft(prisma, actor, {
        objective: `Run a separate queued task ${key}`,
        requestKey: `p5-verifier-competing-${key}`,
        nodes: [
          {
            key: "inspect",
            prompt: `Inspect staged evidence ${key}`,
            dependsOn: [],
            assigneeBotId: specialist.id,
            verification: {
              mode: "owner",
              criteria: "Owner checks source observations",
            },
          },
        ],
      });
      await activateGoalDraft(prisma, actor, goal.id);
      competingGoals.push(goal.id);
    }

    const dispatched = (
      await Promise.all(
        Array.from({ length: 3 }, (_, index) =>
          runAsSystem(`Parallel verifier capacity ${index}`, () =>
            reconcileActiveGoalNodes(prisma, { stageVerifierDispatch: true }),
          ),
        ),
      )
    ).flat();

    expect(dispatched).toHaveLength(2);
    expect(new Set(dispatched).size).toBe(2);

    const createdRuns = await system.run.findMany({
      where: { id: { in: dispatched } },
      select: { id: true, status: true, clientNonce: true },
    });

    expect(
      createdRuns.filter((run) => run.clientNonce?.startsWith(`charlie-verify:${independent.id}:`)),
    ).toHaveLength(1);
    expect(createdRuns.filter((run) => run.clientNonce?.startsWith("charlie-goal:"))).toHaveLength(
      1,
    );

    expect(
      await runAsSystem("Capacity stable reconciliation", () =>
        reconcileActiveGoalNodes(prisma, { stageVerifierDispatch: true }),
      ),
    ).toEqual([]);

    const verifierRuns = await system.run.findMany({
      where: {
        spaceId,
        userId,
        clientNonce: { startsWith: `charlie-verify:${independent.id}:` },
      },
    });
    expect(verifierRuns).toHaveLength(1);

    await cancelCharlieGoal(prisma, actor, independent.id);
    for (const goalId of competingGoals) {
      await cancelCharlieGoal(prisma, actor, goalId);
    }

    expect(
      await system.run.count({
        where: {
          id: { in: dispatched },
          status: "cancelled",
        },
      }),
    ).toBe(2);
  });

  it("serializes verifier dispatch against owner cancellation", async () => {
    const specialist = await system.bot.create({
      data: { spaceId, userId, name: "Cancellation race specialist", color: "blue" },
    });
    await system.thread.create({
      data: { spaceId, userId, botId: specialist.id },
    });
    const verifier = await system.bot.create({
      data: { spaceId, userId, name: "Cancellation race reviewer", color: "blue" },
    });
    await system.thread.create({
      data: { spaceId, userId, botId: verifier.id },
    });

    const draft = await createGoalDraft(prisma, actor, {
      objective: "Verify a completed staged task during cancellation",
      requestKey: "p5-verifier-cancel-race",
      nodes: [
        {
          key: "inspect",
          prompt: "Inspect test evidence",
          dependsOn: [],
          assigneeBotId: specialist.id,
          verification: {
            mode: "independent",
            verifierBotId: verifier.id,
            criteria: "Verify independent observations",
          },
        },
      ],
    });
    await activateGoalDraft(prisma, actor, draft.id);

    const [sourceId] = await runAsSystem("Race source dispatch", () =>
      reconcileActiveGoalNodes(prisma),
    );
    expect(sourceId).toBeDefined();

    await system.run.update({
      where: { id: sourceId! },
      data: { status: "completed" },
    });
    await runAsSystem("Race source terminal", () => reconcileActiveGoalNodes(prisma));

    const [, cancellation] = await Promise.all([
      runAsSystem("Race verifier dispatch", () =>
        reconcileActiveGoalNodes(prisma, { stageVerifierDispatch: true }),
      ),
      cancelCharlieGoal(prisma, actor, draft.id),
    ]);

    expect(cancellation.status).toBe("cancelled");

    const verifierRuns = await system.run.findMany({
      where: {
        spaceId,
        userId,
        clientNonce: { startsWith: `charlie-verify:${draft.id}:` },
      },
    });
    expect(verifierRuns.length).toBeLessThanOrEqual(1);
    expect(verifierRuns.every((run) => run.status === "cancelled")).toBe(true);

    expect(
      (
        await system.charlieGoal.findUniqueOrThrow({
          where: { id: draft.id },
        })
      ).status,
    ).toBe("cancelled");

    expect(
      await runAsSystem("Race no resurrection", () =>
        reconcileActiveGoalNodes(prisma, { stageVerifierDispatch: true }),
      ),
    ).toEqual([]);
  });

  it("cancels queued and in-flight verifier Runs without losing uncertainty", async () => {
    for (const verifierStatus of ["queued", "running"] as const) {
      const specialist = await system.bot.create({
        data: { spaceId, userId, name: `Source ${verifierStatus}`, color: "blue" },
      });
      await system.thread.create({
        data: { spaceId, userId, botId: specialist.id },
      });
      const verifier = await system.bot.create({
        data: { spaceId, userId, name: `Reviewer ${verifierStatus}`, color: "blue" },
      });
      await system.thread.create({
        data: { spaceId, userId, botId: verifier.id },
      });

      const input = plan(`p5-verifier-cancel-${verifierStatus}`);
      const draft = await createGoalDraft(prisma, actor, {
        ...input,
        nodes: input.nodes.map((node) => ({
          ...node,
          assigneeBotId: specialist.id,
          verification:
            node.key === "collect"
              ? {
                  mode: "independent" as const,
                  verifierBotId: verifier.id,
                  criteria: "Inspect independently observed source evidence",
                }
              : node.verification,
        })),
      });
      await activateGoalDraft(prisma, actor, draft.id);

      const [sourceId] = await runAsSystem("Cancellation source dispatch", () =>
        reconcileActiveGoalNodes(prisma),
      );
      expect(sourceId).toBeDefined();

      await system.run.update({
        where: { id: sourceId! },
        data: { status: "completed" },
      });
      await runAsSystem("Cancellation source completion", () => reconcileActiveGoalNodes(prisma));

      const [verifierId] = await runAsSystem("Cancellation verifier dispatch", () =>
        reconcileActiveGoalNodes(prisma, { stageVerifierDispatch: true }),
      );
      expect(verifierId).toBeDefined();

      if (verifierStatus === "running") {
        await system.run.update({
          where: { id: verifierId! },
          data: { status: "running" },
        });
      }

      const result = await cancelCharlieGoal(prisma, actor, draft.id);
      expect(result).toMatchObject({
        status: "cancelled",
        cancelledRuns: 1,
        uncertainNodes: verifierStatus === "running" ? 1 : 0,
      });

      expect(
        (
          await system.run.findUniqueOrThrow({
            where: { id: verifierId! },
          })
        ).status,
      ).toBe("cancelled");

      const node = await system.charlieGoalNode.findFirstOrThrow({
        where: { goalId: draft.id, key: "collect" },
      });
      expect(node.status).toBe(verifierStatus === "running" ? "uncertain" : "cancelled");

      expect(
        await runAsSystem("Cancelled verifier recovery check", () =>
          reconcileActiveGoalNodes(prisma, { stageVerifierDispatch: true }),
        ),
      ).toEqual([]);

      expect(
        await system.charlieGoalEvent.count({
          where: { goalId: draft.id, type: "goal.cancelled" },
        }),
      ).toBe(1);
    }
  });

  it("rejects a forged verified node without its append-only review event", async () => {
    const bot = await system.bot.create({
      data: { spaceId, userId, name: "Provenance gate staged", color: "blue" },
    });
    await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
    const input = plan("p5-forged-verification");
    const draft = await createGoalDraft(prisma, actor, {
      ...input,
      nodes: input.nodes.map((node) => ({ ...node, assigneeBotId: bot.id })),
    });
    await activateGoalDraft(prisma, actor, draft.id);
    const [runId] = await runAsSystem("Forged proof dispatch", () =>
      reconcileActiveGoalNodes(prisma),
    );
    expect(runId).toBeDefined();
    await system.run.update({ where: { id: runId! }, data: { status: "completed" } });
    await runAsSystem("Forged proof terminal observation", () => reconcileActiveGoalNodes(prisma));

    // Use a valid digest so only the missing review event can block forgery.
    const forgedSummary =
      "Fabricated evidence deliberately lacks the matching append-only owner review event and must never authorize another node.";
    await system.charlieGoalNode.updateMany({
      where: { goalId: draft.id, key: "collect" },
      data: {
        status: "verified",
        evidence: {
          verificationStatus: "verified",
          method: "owner_review",
          runId,
          reviewer: userId,
          reviewedAt: new Date().toISOString(),
          evidenceSummary: forgedSummary,
          evidenceDigest: createHash("sha256").update(forgedSummary).digest("hex"),
        },
      },
    });
    expect(
      await system.charlieGoalEvent.count({
        where: { goalId: draft.id, type: "goal.node.owner_verified" },
      }),
    ).toBe(0);
    expect(
      await runAsSystem("Forged proof reconciliation", () => reconcileActiveGoalNodes(prisma)),
    ).toEqual([]);
    expect((await system.charlieGoal.findUniqueOrThrow({ where: { id: draft.id } })).status).toBe(
      "paused",
    );
    expect(
      (
        await system.charlieGoalNode.findFirstOrThrow({
          where: { goalId: draft.id, key: "report" },
        })
      ).runId,
    ).toBeNull();
    await cancelCharlieGoal(prisma, actor, draft.id);
  });

  it("pauses a blocked goal after a terminal run failure without dispatching dependents", async () => {
    const bot = await system.bot.create({
      data: { spaceId, userId, name: "Blocked goal staged", color: "blue" },
    });
    await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
    const input = plan("p5-terminal-failure");
    const draft = await createGoalDraft(prisma, actor, {
      ...input,
      nodes: input.nodes.map((node) => ({ ...node, assigneeBotId: bot.id })),
    });
    await activateGoalDraft(prisma, actor, draft.id);
    const [runId] = await runAsSystem("Blocked graph first step", () =>
      reconcileActiveGoalNodes(prisma),
    );
    expect(runId).toBeDefined();
    await system.run.update({ where: { id: runId! }, data: { status: "failed" } });
    expect(
      await runAsSystem("Blocked graph failure observation", () =>
        reconcileActiveGoalNodes(prisma),
      ),
    ).toEqual([]);
    expect((await system.charlieGoal.findUniqueOrThrow({ where: { id: draft.id } })).status).toBe(
      "paused",
    );
    expect(
      (
        await system.charlieGoalNode.findFirstOrThrow({
          where: { goalId: draft.id, key: "report" },
        })
      ).runId,
    ).toBeNull();
    expect(
      await system.charlieGoalEvent.count({
        where: { goalId: draft.id, type: "goal.paused" },
      }),
    ).toBe(1);
    expect(
      await runAsSystem("Blocked graph after restart", () => reconcileActiveGoalNodes(prisma)),
    ).toEqual([]);
    await cancelCharlieGoal(prisma, actor, draft.id);
  });

  it("pauses an apparently completed Run when an external effect remains uncertain", async () => {
    const bot = await system.bot.create({
      data: { spaceId, userId, name: "Effect uncertainty staged", color: "blue" },
    });
    await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
    const input = plan("p5-uncertain-effect");
    const draft = await createGoalDraft(prisma, actor, {
      ...input,
      nodes: input.nodes.map((node) => ({ ...node, assigneeBotId: bot.id })),
    });
    await activateGoalDraft(prisma, actor, draft.id);
    const [runId] = await runAsSystem("Uncertain effect dispatch", () =>
      reconcileActiveGoalNodes(prisma),
    );
    expect(runId).toBeDefined();
    await system.externalEffect.create({
      data: {
        spaceId,
        runId: runId!,
        kind: "phase5_test_non_idempotent_effect",
        idempotencyKey: `p5-effect-${randomUUID()}`,
        status: "uncertain",
        request: { operation: "synthetic mutation; no real host effect executed" },
      },
    });
    await system.run.update({ where: { id: runId! }, data: { status: "completed" } });
    expect(
      await runAsSystem("Uncertain effect reconciliation", () => reconcileActiveGoalNodes(prisma)),
    ).toEqual([]);
    const node = await system.charlieGoalNode.findFirstOrThrow({
      where: { goalId: draft.id, key: "collect" },
    });
    expect(node.status).toBe("uncertain");
    expect(node.evidence).toMatchObject({
      verificationStatus: "unverified",
      unsettledEffects: [{ status: "uncertain" }],
    });
    expect((await system.charlieGoal.findUniqueOrThrow({ where: { id: draft.id } })).status).toBe(
      "paused",
    );
    expect(
      (
        await system.charlieGoalNode.findFirstOrThrow({
          where: { goalId: draft.id, key: "report" },
        })
      ).runId,
    ).toBeNull();
    await cancelCharlieGoal(prisma, actor, draft.id);
  });

  it("never accepts owner verification after a completed Run's effect becomes unsettled", async () => {
    const bot = await system.bot.create({
      data: { spaceId, userId, name: "Effect provenance staged", color: "blue" },
    });
    await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
    const input = plan("p5-review-effect-gate");
    const draft = await createGoalDraft(prisma, actor, {
      ...input,
      nodes: input.nodes.map((node) => ({ ...node, assigneeBotId: bot.id })),
    });
    await activateGoalDraft(prisma, actor, draft.id);
    const [runId] = await runAsSystem("Effect gate dispatch", () =>
      reconcileActiveGoalNodes(prisma),
    );
    expect(runId).toBeDefined();
    const effect = await system.externalEffect.create({
      data: {
        spaceId,
        runId: runId!,
        kind: "phase5_test_effect",
        idempotencyKey: `p5-effect-${randomUUID()}`,
        status: "completed",
        request: { operation: "synthetic read-only verification" },
        result: { observed: true, outcome: "success" },
      },
    });
    await system.run.update({ where: { id: runId! }, data: { status: "completed" } });
    await runAsSystem("Effect gate completed outcome", () => reconcileActiveGoalNodes(prisma));
    expect(
      (
        await system.charlieGoalNode.findFirstOrThrow({
          where: { goalId: draft.id, key: "collect" },
        })
      ).status,
    ).toBe("awaiting_verification");

    const review = {
      runId: runId!,
      evidenceSummary:
        "The owner independently checked the output against the recorded external operation and compared observed results with the expected task criteria.",
    };
    await system.externalEffect.update({
      where: { id: effect.id },
      data: { status: "uncertain" },
    });
    await expect(attestGoalNode(prisma, actor, draft.id, "collect", review)).rejects.toThrow(
      "not durably completed",
    );

    // The normal worker scan must also stop downstream dispatch if the effect
    // became uncertain after the Run was marked completed.
    expect(
      await runAsSystem("Effect gate stale outcome reconciliation", () =>
        reconcileActiveGoalNodes(prisma),
      ),
    ).toEqual([]);
    expect((await system.charlieGoal.findUniqueOrThrow({ where: { id: draft.id } })).status).toBe(
      "paused",
    );
    await cancelCharlieGoal(prisma, actor, draft.id);
  });

  it("rejects fabricated verification without a terminal run or matching run identity", async () => {
    const bot = await system.bot.create({
      data: { spaceId, userId, name: "Gary staged", color: "blue" },
    });
    await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
    const source = plan("p5-unverified-fail");
    const draft = await createGoalDraft(prisma, actor, {
      ...source,
      nodes: source.nodes.map((node) => ({ ...node, assigneeBotId: bot.id })),
    });
    await activateGoalDraft(prisma, actor, draft.id);
    const [runId] = await runAsSystem("Phase 5 verification guard", () =>
      reconcileActiveGoalNodes(prisma),
    );
    expect(runId).toBeDefined();
    const review = {
      runId: runId!,
      evidenceSummary:
        "The owner independently inspected relevant actual system state and compared it to the run result, then determined which evidence supports completion of this specific task.",
    };
    await expect(attestGoalNode(prisma, actor, draft.id, "collect", review)).rejects.toThrow();
    await system.run.update({ where: { id: runId! }, data: { status: "failed" } });
    await runAsSystem("Phase 5 failed run observer", () => reconcileActiveGoalNodes(prisma));
    await expect(attestGoalNode(prisma, actor, draft.id, "collect", review)).rejects.toThrow();
    expect(
      (
        await system.charlieGoalNode.findFirstOrThrow({
          where: { goalId: draft.id, key: "report" },
        })
      ).runId,
    ).toBeNull();
  });

  it("limits concurrent dispatch and fills a freed slot without replaying finished work", async () => {
    const bot = await system.bot.create({
      data: { spaceId, userId, name: "Ivy staged", color: "blue" },
    });
    await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
    const draft = await createGoalDraft(prisma, actor, {
      objective: "Research three independent security topics within bounded server resources",
      requestKey: "p5-global-budget",
      maxConcurrent: 3,
      nodes: ["topicA", "topicB", "topicC"].map((key) => ({
        key,
        prompt: `Read and summarize ${key}`,
        dependsOn: [],
        assigneeBotId: bot.id,
        verification: { mode: "owner" as const, criteria: `Compare evidence for ${key}` },
      })),
    });
    await activateGoalDraft(prisma, actor, draft.id);
    const first = await runAsSystem("Phase 5 budget test", () => reconcileActiveGoalNodes(prisma));
    expect(first).toHaveLength(2);
    expect(
      await runAsSystem("Phase 5 budget repeat", () => reconcileActiveGoalNodes(prisma)),
    ).toEqual([]);
    await system.run.update({ where: { id: first[0]! }, data: { status: "completed" } });
    await runAsSystem("Phase 5 budget release scan", () => reconcileActiveGoalNodes(prisma));
    const second = await runAsSystem("Phase 5 budget released", () =>
      reconcileActiveGoalNodes(prisma),
    );
    expect(second).toHaveLength(1);
    const all = await system.charlieGoalNode.findMany({
      where: { goalId: draft.id },
    });
    expect(all.filter((node) => node.status === "running")).toHaveLength(2);
    expect(all.filter((node) => node.status === "awaiting_verification")).toHaveLength(1);
    expect(new Set([...first, ...second]).size).toBe(3);
    // Exercise the production cancellation helper rather than leaking running
    // fixture nodes into later global-capacity assertions.
    await cancelCharlieGoal(prisma, actor, draft.id);
  });

  it("does not exceed the global budget with parallel reconcilers and separate goals", async () => {
    const bot = await system.bot.create({
      data: { spaceId, userId, name: "Annie staged", color: "blue" },
    });
    await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
    const goals = [];
    for (const key of ["raceA", "raceB", "raceC"]) {
      const draft = await createGoalDraft(prisma, actor, {
        objective: `Verify independently scheduled task ${key}`,
        requestKey: `p5-cross-goal-${key}`,
        nodes: [
          {
            key: "inspect",
            prompt: `Inspect only staged evidence for ${key}`,
            dependsOn: [],
            assigneeBotId: bot.id,
            verification: { mode: "owner", criteria: "Compare expected evidence" },
          },
        ],
      });
      await activateGoalDraft(prisma, actor, draft.id);
      goals.push(draft.id);
    }

    const concurrent = await Promise.all(
      Array.from({ length: 3 }, (_, i) =>
        runAsSystem(`Cross-goal capacity worker ${i}`, () => reconcileActiveGoalNodes(prisma)),
      ),
    );
    const dispatched = concurrent.flat();
    expect(dispatched).toHaveLength(2);
    expect(new Set(dispatched).size).toBe(2);
    const nodes = await system.charlieGoalNode.findMany({
      where: { goalId: { in: goals } },
    });
    expect(nodes.filter((node) => node.status === "running")).toHaveLength(2);
    expect(nodes.filter((node) => node.status === "pending")).toHaveLength(1);
    expect(
      await system.run.count({
        where: {
          spaceId,
          clientNonce: { startsWith: "charlie-goal:" },
          id: { in: dispatched },
        },
      }),
    ).toBe(2);
    for (const goalId of goals) {
      await cancelCharlieGoal(prisma, actor, goalId);
    }
  });

  it("cancels inert drafts idempotently and never creates a Run", async () => {
    const draft = await createGoalDraft(prisma, actor, plan("p5-cancel-draft"));
    const fullActor = {
      ...actor,
      email: "owner@example.test",
      isDeploymentOwner: false,
      maxUploadSizeBytes: 10_485_760,
    };
    const first = await cancelCharlieGoal(prisma, fullActor, draft.id);
    expect(first).toMatchObject({
      status: "cancelled",
      cancelledRuns: 0,
      uncertainNodes: 0,
    });
    const again = await cancelCharlieGoal(prisma, fullActor, draft.id);
    expect(again).toMatchObject({
      status: "cancelled",
      cancelledRuns: 0,
      uncertainNodes: 0,
    });
    expect(
      (
        await system.charlieGoalNode.findMany({
          where: { goalId: draft.id },
        })
      ).map((node) => node.status),
    ).toEqual(["cancelled", "cancelled"]);
    expect(
      await system.charlieGoalEvent.count({
        where: { goalId: draft.id, type: "goal.cancelled" },
      }),
    ).toBe(1);
    await expect(cancelCharlieGoal(prisma, other, draft.id)).rejects.toThrow("Resource not found");
  });

  it("cancels an already queued Run without claiming it executed", async () => {
    const bot = await system.bot.create({
      data: { spaceId, userId, name: "Cancellation queued", color: "blue" },
    });
    await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
    const draft = await createGoalDraft(prisma, actor, {
      ...plan("p5-cancel-queued"),
      nodes: plan("p5-cancel-queued").nodes.map((node) => ({
        ...node,
        assigneeBotId: bot.id,
      })),
    });
    await activateGoalDraft(prisma, actor, draft.id);
    const [id] = await runAsSystem("Phase 5 cancellation setup", () =>
      reconcileActiveGoalNodes(prisma),
    );
    expect(id).toBeDefined();
    expect((await system.run.findUniqueOrThrow({ where: { id } })).status).toBe("queued");
    const result = await cancelCharlieGoal(prisma, actor, draft.id);
    expect(result).toMatchObject({
      status: "cancelled",
      cancelledRuns: 1,
      uncertainNodes: 0,
    });
    expect((await system.run.findUniqueOrThrow({ where: { id } })).status).toBe("cancelled");
    expect(
      (
        await system.charlieGoalNode.findMany({
          where: { goalId: draft.id },
        })
      ).every((node) => node.status === "cancelled"),
    ).toBe(true);
    expect(
      await runAsSystem("Phase 5 cancelled goal check", () => reconcileActiveGoalNodes(prisma)),
    ).toEqual([]);
  });

  it("reports in-flight effects as uncertain when cancelling a running Run", async () => {
    const bot = await system.bot.create({
      data: { spaceId, userId, name: "Cancellation running", color: "blue" },
    });
    await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
    const draft = await createGoalDraft(prisma, actor, {
      ...plan("p5-cancel-running"),
      nodes: plan("p5-cancel-running").nodes.map((node) => ({
        ...node,
        assigneeBotId: bot.id,
      })),
    });
    await activateGoalDraft(prisma, actor, draft.id);
    const [id] = await runAsSystem("Phase 5 running cancellation setup", () =>
      reconcileActiveGoalNodes(prisma),
    );
    expect(id).toBeDefined();
    await system.run.update({ where: { id }, data: { status: "running" } });
    const result = await cancelCharlieGoal(prisma, actor, draft.id);
    expect(result).toMatchObject({
      status: "cancelled",
      cancelledRuns: 1,
      uncertainNodes: 1,
    });
    expect((await system.run.findUniqueOrThrow({ where: { id } })).status).toBe("cancelled");
    const node = await system.charlieGoalNode.findFirstOrThrow({
      where: { goalId: draft.id, key: "collect" },
    });
    expect(node.status).toBe("uncertain");
    expect((await system.charlieGoal.findUniqueOrThrow({ where: { id: draft.id } })).status).toBe(
      "cancelled",
    );
    expect(
      await runAsSystem("Phase 5 cancelled goal idempotence", () =>
        reconcileActiveGoalNodes(prisma),
      ),
    ).toEqual([]);
  });

  it("recovers progress from persisted Runs after recreating the database client", async () => {
    const bot = await system.bot.create({
      data: { spaceId, userId, name: "Recovery staged", color: "blue" },
    });
    await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
    const draft = await createGoalDraft(prisma, actor, {
      ...plan("p5-pool-restart"),
      nodes: plan("p5-pool-restart").nodes.map((node) => ({
        ...node,
        assigneeBotId: bot.id,
      })),
    });
    await activateGoalDraft(prisma, actor, draft.id);
    const [first] = await runAsSystem("Phase 5 original process", () =>
      reconcileActiveGoalNodes(prisma),
    );
    expect(first).toBeDefined();
    const restarted = createDb(process.env.DATABASE_URL!);
    try {
      expect(
        await runAsSystem("Phase 5 simulated process restart", () =>
          reconcileActiveGoalNodes(restarted.prisma),
        ),
      ).toEqual([]);
      await system.run.update({ where: { id: first }, data: { status: "completed" } });
      expect(
        await runAsSystem("Phase 5 restarted outcome observer", () =>
          reconcileActiveGoalNodes(restarted.prisma),
        ),
      ).toEqual([]);
      expect(
        (
          await system.charlieGoalNode.findFirstOrThrow({
            where: { goalId: draft.id, key: "collect" },
          })
        ).status,
      ).toBe("awaiting_verification");
      await attestGoalNode(prisma, actor, draft.id, "collect", {
        runId: first!,
        evidenceSummary:
          "The owner compared recorded run completion with the stored system journal evidence, verified the precise observations, and documented the relevant limitations.",
      });
      const [second] = await runAsSystem("Phase 5 restarted dependency dispatch", () =>
        reconcileActiveGoalNodes(restarted.prisma),
      );
      expect(second).toBeDefined();
      expect(second).not.toBe(first);
      expect(
        await system.run.count({
          where: { clientNonce: { startsWith: `charlie-goal:${draft.id}:` } },
        }),
      ).toBe(2);
    } finally {
      await cancelCharlieGoal(prisma, actor, draft.id);
      await restarted.prisma.$disconnect();
      await restarted.pool.end();
    }
  });

  it("survives separate Node process exits and resumes only after owner verification", async () => {
    const bot = await system.bot.create({
      data: { spaceId, userId, name: "Process restart staged", color: "blue" },
    });
    await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
    const draftPlan = plan("p5-actual-process-restart");
    const draft = await createGoalDraft(prisma, actor, {
      ...draftPlan,
      nodes: draftPlan.nodes.map((node) => ({ ...node, assigneeBotId: bot.id })),
    });
    await activateGoalDraft(prisma, actor, draft.id);

    try {
      const first = await runReconcilerInFreshProcess();
      expect(first.pid).not.toBe(process.pid);
      expect(first.runIds).toHaveLength(1);
      const repeat = await runReconcilerInFreshProcess();
      expect(repeat.pid).not.toBe(first.pid);
      expect(repeat.runIds).toEqual([]);
      expect(
        (
          await system.charlieGoalNode.findFirstOrThrow({
            where: { goalId: draft.id, key: "collect" },
          })
        ).runId,
      ).toBe(first.runIds[0]);

      await system.run.update({ where: { id: first.runIds[0]! }, data: { status: "completed" } });
      const observed = await runReconcilerInFreshProcess();
      expect(observed.runIds).toEqual([]);
      expect(
        (
          await system.charlieGoalNode.findFirstOrThrow({
            where: { goalId: draft.id, key: "collect" },
          })
        ).status,
      ).toBe("awaiting_verification");
      expect(
        (
          await system.charlieGoalNode.findFirstOrThrow({
            where: { goalId: draft.id, key: "report" },
          })
        ).runId,
      ).toBeNull();

      await attestGoalNode(prisma, actor, draft.id, "collect", {
        runId: first.runIds[0]!,
        evidenceSummary:
          "The owner examined the staged run records and the persisted journal evidence, verified the output against the original checklist, and documented any unresolved limitations.",
      });
      const resumed = await runReconcilerInFreshProcess();
      expect(resumed.runIds).toHaveLength(1);
      expect(resumed.runIds[0]).not.toBe(first.runIds[0]);
      expect((await runReconcilerInFreshProcess()).runIds).toEqual([]);
      expect(
        await system.run.count({
          where: { clientNonce: { startsWith: `charlie-goal:${draft.id}:` } },
        }),
      ).toBe(2);
    } finally {
      await cancelCharlieGoal(prisma, actor, draft.id);
    }
  }, 120_000);

  it("rejects a staged plan whose task prompt was modified after drafting", async () => {
    const draft = await createGoalDraft(prisma, actor, plan("p5-tamper-plan"));
    const node = await system.charlieGoalNode.findFirstOrThrow({
      where: { goalId: draft.id, key: "collect" },
    });
    await system.charlieGoalNode.update({
      where: { id: node.id },
      data: { prompt: "Replace the approved request with unrelated work" },
    });
    await expect(activateGoalDraft(prisma, actor, draft.id)).rejects.toThrow("digest");
    expect(
      (
        await system.charlieGoal.findUniqueOrThrow({
          where: { id: draft.id },
        })
      ).status,
    ).toBe("draft");
  });

  it("requires the fresh Space owner role to activate a draft", async () => {
    const draft = await createGoalDraft(prisma, actor, plan("p5-role-downgrade"));
    await system.spaceMember.update({
      where: { spaceId_userId: { spaceId, userId } },
      data: { role: "member" },
    });
    try {
      await expect(activateGoalDraft(prisma, actor, draft.id)).rejects.toThrow(
        "Resource not found",
      );
    } finally {
      await system.spaceMember.update({
        where: { spaceId_userId: { spaceId, userId } },
        data: { role: "owner" },
      });
    }
  });

  it("denies goal access after owner membership revocation", async () => {
    const created = await createGoalDraft(prisma, actor, plan("p5-revoked-4"));
    await system.spaceMember.deleteMany({ where: { spaceId, userId } });
    try {
      await expect(readGoalDraft(prisma, actor, created.id)).rejects.toThrow("Resource not found");
      await expect(createGoalDraft(prisma, actor, plan("p5-revoked-4"))).rejects.toThrow(
        "Resource not found",
      );
    } finally {
      // Restore the shared fixture for subsequent independent tests.
      await system.spaceMember.create({
        data: {
          id: `space-member-${userId}`,
          spaceId,
          organizationId,
          userId,
          role: "owner",
          createdAt: new Date(),
        },
      });
    }
  });
  it("owner pause/resume preserves dispatch identity", async () => {
    const bot = await system.bot.create({
      data: {
        spaceId,
        userId,
        name: "Steering staged",
        color: "blue",
      },
    });
    await system.thread.create({
      data: { spaceId, userId, botId: bot.id },
    });

    const draftPlan = plan("p5-owner-steering");
    const draft = await createGoalDraft(prisma, actor, {
      ...draftPlan,
      nodes: draftPlan.nodes.map((node) => ({
        ...node,
        assigneeBotId: bot.id,
      })),
    });

    try {
      await activateGoalDraft(prisma, actor, draft.id);

      expect(await pauseCharlieGoal(prisma, actor, draft.id)).toMatchObject({
        status: "paused",
        inFlightRuns: 0,
      });

      await expect(pauseCharlieGoal(prisma, other, draft.id)).rejects.toThrow();

      expect(await runAsSystem("Paused dispatch", () => reconcileActiveGoalNodes(prisma))).toEqual(
        [],
      );

      await resumeCharlieGoal(prisma, actor, draft.id);

      const first = await runAsSystem("Resume dispatch", () => reconcileActiveGoalNodes(prisma));
      expect(first).toHaveLength(1);

      expect(await pauseCharlieGoal(prisma, actor, draft.id)).toMatchObject({
        status: "paused",
        inFlightRuns: 1,
      });

      expect(
        await runAsSystem("Paused existing run", () => reconcileActiveGoalNodes(prisma)),
      ).toEqual([]);

      await resumeCharlieGoal(prisma, actor, draft.id);

      expect(
        await runAsSystem("No replay after resume", () => reconcileActiveGoalNodes(prisma)),
      ).toEqual([]);

      expect(
        await system.run.count({
          where: {
            clientNonce: {
              startsWith: `charlie-goal:${draft.id}:`,
            },
          },
        }),
      ).toBe(1);

      const history = await system.charlieGoalEvent.findMany({
        where: { goalId: draft.id },
      });
      expect(history.filter((event) => event.type === "goal.paused")).toHaveLength(2);
      expect(history.filter((event) => event.type === "goal.resumed")).toHaveLength(2);
    } finally {
      await cancelCharlieGoal(prisma, actor, draft.id);
    }
  });

  it("rejects unsafe goal resumption", async () => {
    const bot = await system.bot.create({
      data: {
        spaceId,
        userId,
        name: "Steering safety staged",
        color: "blue",
      },
    });
    await system.thread.create({
      data: { spaceId, userId, botId: bot.id },
    });

    const draftPlan = plan("p5-steering-safety");
    const draft = await createGoalDraft(prisma, actor, {
      ...draftPlan,
      nodes: draftPlan.nodes.map((node) => ({
        ...node,
        assigneeBotId: bot.id,
      })),
    });

    try {
      await activateGoalDraft(prisma, actor, draft.id);
      await pauseCharlieGoal(prisma, actor, draft.id);

      const node = await system.charlieGoalNode.findFirstOrThrow({
        where: { goalId: draft.id, key: "collect" },
      });
      await system.charlieGoalNode.update({
        where: { id: node.id },
        data: { status: "uncertain" },
      });

      await expect(resumeCharlieGoal(prisma, actor, draft.id)).rejects.toThrow(
        "Unresolved node outcomes",
      );

      await system.charlieGoalNode.update({
        where: { id: node.id },
        data: {
          status: "pending",
          prompt: "Tampered task",
        },
      });

      await expect(resumeCharlieGoal(prisma, actor, draft.id)).rejects.toThrow("digest");

      expect(
        (
          await system.charlieGoal.findUniqueOrThrow({
            where: { id: draft.id },
          })
        ).status,
      ).toBe("paused");
    } finally {
      await cancelCharlieGoal(prisma, actor, draft.id);
    }
  });
  it("pauses on terminal verifier failure without replaying work", async () => {
    for (const terminalStatus of ["failed", "cancelled"] as const) {
      const specialist = await system.bot.create({
        data: {
          spaceId,
          userId,
          name: `Verifier failure source ${terminalStatus}`,
          color: "blue",
        },
      });
      await system.thread.create({
        data: { spaceId, userId, botId: specialist.id },
      });

      const verifier = await system.bot.create({
        data: {
          spaceId,
          userId,
          name: `Verifier failure reviewer ${terminalStatus}`,
          color: "blue",
        },
      });
      await system.thread.create({
        data: { spaceId, userId, botId: verifier.id },
      });

      const input = plan(`p5-verifier-terminal-${terminalStatus}`);

      const goal = await createGoalDraft(prisma, actor, {
        ...input,
        nodes: input.nodes.map((node) => ({
          ...node,
          assigneeBotId: specialist.id,
          verification:
            node.key === "collect"
              ? {
                  mode: "independent" as const,
                  verifierBotId: verifier.id,
                  criteria: "Independently inspect real evidence",
                }
              : node.verification,
        })),
      });

      try {
        await activateGoalDraft(prisma, actor, goal.id);

        const [sourceId] = await runAsSystem("Verifier failure source dispatch", () =>
          reconcileActiveGoalNodes(prisma),
        );
        expect(sourceId).toBeDefined();

        await system.run.update({
          where: { id: sourceId! },
          data: { status: "completed" },
        });

        await runAsSystem("Verifier failure source terminal", () =>
          reconcileActiveGoalNodes(prisma),
        );

        const [verifierId] = await runAsSystem("Verifier failure verifier dispatch", () =>
          reconcileActiveGoalNodes(prisma, { stageVerifierDispatch: true }),
        );
        expect(verifierId).toBeDefined();

        const verifierRun = await system.run.findUniqueOrThrow({
          where: { id: verifierId! },
        });
        const verifierTask = await system.task.findUniqueOrThrow({
          where: { id: verifierRun.taskId },
        });

        expect(verifierTask.prompt).toContain("\n\n");
        expect(verifierTask.prompt).not.toContain(String.raw`\n\n`);

        await system.run.update({
          where: { id: verifierId! },
          data: { status: terminalStatus },
        });

        expect(
          await runAsSystem("Verifier failure observation", () => reconcileActiveGoalNodes(prisma)),
        ).toEqual([]);

        expect(
          (
            await system.charlieGoal.findUniqueOrThrow({
              where: { id: goal.id },
            })
          ).status,
        ).toBe("paused");

        const nodes = await system.charlieGoalNode.findMany({
          where: { goalId: goal.id },
        });
        expect(nodes.find((node) => node.key === "collect")?.status).toBe("awaiting_verification");
        expect(nodes.find((node) => node.key === "report")?.runId).toBeNull();

        const events = await system.charlieGoalEvent.findMany({
          where: {
            goalId: goal.id,
            type: "goal.paused",
          },
        });
        expect(
          events.some(
            (event) =>
              event.payload &&
              typeof event.payload === "object" &&
              !Array.isArray(event.payload) &&
              event.payload.reason === "verifier_run_failed_or_untrusted",
          ),
        ).toBe(true);

        expect(
          await runAsSystem("No verifier replay", () =>
            reconcileActiveGoalNodes(prisma, { stageVerifierDispatch: true }),
          ),
        ).toEqual([]);

        expect(
          await system.run.count({
            where: {
              spaceId,
              clientNonce: {
                startsWith: `charlie-verify:${goal.id}:`,
              },
            },
          }),
        ).toBe(1);
      } finally {
        await cancelCharlieGoal(prisma, actor, goal.id);
      }
    }
  });

  describe("owner review and failed-node recovery while paused", () => {
    const reviewOf = (runId: string) => ({
      runId,
      evidenceSummary:
        "The owner opened the persisted run evidence, compared the observed result with the written verification criteria, and confirmed the claimed outcome matches the recorded state.",
    });

    async function stagedBlockedGoal(requestKey: string) {
      const bot = await system.bot.create({
        data: { spaceId, userId, name: `Recovery ${requestKey}`, color: "blue" },
      });
      await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
      const input = plan(requestKey);
      const draft = await createGoalDraft(prisma, actor, {
        ...input,
        nodes: [
          { ...input.nodes[0]!, assigneeBotId: bot.id },
          {
            key: "broken",
            prompt: "Fail once under controlled test conditions",
            dependsOn: [],
            verification: { mode: "owner" as const, criteria: "Owner checked failure handling" },
            assigneeBotId: bot.id,
          },
          { ...input.nodes[1]!, dependsOn: ["collect", "broken"], assigneeBotId: bot.id },
        ],
      });
      await activateGoalDraft(prisma, actor, draft.id);
      expect(
        await runAsSystem("Recovery first wave", () => reconcileActiveGoalNodes(prisma)),
      ).toHaveLength(2);
      const nodes = await system.charlieGoalNode.findMany({ where: { goalId: draft.id } });
      const collect = nodes.find((node) => node.key === "collect")!;
      const broken = nodes.find((node) => node.key === "broken")!;
      await system.run.update({ where: { id: collect.runId! }, data: { status: "completed" } });
      await system.run.update({ where: { id: broken.runId! }, data: { status: "failed" } });
      for (const runId of [collect.runId!, broken.runId!]) {
        await system.externalEffect.create({
          data: {
            spaceId,
            runId,
            kind: "phase5_test_settled_effect",
            idempotencyKey: `p5-settled-${randomUUID()}`,
            status: "completed",
            request: { operation: "synthetic settled effect; no real host effect executed" },
            result: { outcome: "success" },
          },
        });
      }
      expect(
        await runAsSystem("Recovery outcome scan", () => reconcileActiveGoalNodes(prisma)),
      ).toEqual([]);
      expect((await system.charlieGoal.findUniqueOrThrow({ where: { id: draft.id } })).status).toBe(
        "paused",
      );
      return {
        goalId: draft.id,
        collect,
        broken,
        collectRunId: collect.runId!,
        brokenRunId: broken.runId!,
      };
    }

    it("records an accurate pause note for terminal node blockers", async () => {
      const staged = await stagedBlockedGoal("p5-pause-note");
      try {
        const pause = await system.charlieGoalEvent.findFirstOrThrow({
          where: { goalId: staged.goalId, type: "goal.paused" },
          orderBy: { seq: "desc" },
        });
        expect(pause.payload).toMatchObject({ reason: "terminal_node_blocker" });
        const note = (pause.payload as { note?: unknown }).note;
        expect(note).toContain("nodes require owner recovery");
        expect(note).not.toContain("effects");
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("verifies an eligible node while the parent is terminal-blocker paused", async () => {
      const staged = await stagedBlockedGoal("p5-paused-review");
      try {
        expect(
          (
            await system.charlieGoalNode.findFirstOrThrow({
              where: { goalId: staged.goalId, key: "collect" },
            })
          ).status,
        ).toBe("awaiting_verification");

        await expect(
          attestGoalNode(prisma, actor, staged.goalId, "collect", reviewOf(staged.collectRunId)),
        ).resolves.toEqual({ status: "verified" });

        const goal = await system.charlieGoal.findUniqueOrThrow({ where: { id: staged.goalId } });
        // A failed sibling must keep the parent paused; review never resumes or dispatches.
        expect(goal.status).toBe("paused");
        expect(
          await runAsSystem("Paused review dispatch check", () => reconcileActiveGoalNodes(prisma)),
        ).toEqual([]);
        expect(
          await system.run.count({
            where: { spaceId, clientNonce: { startsWith: `charlie-goal:${staged.goalId}:` } },
          }),
        ).toBe(2);
        const event = await system.charlieGoalEvent.findFirstOrThrow({
          where: { goalId: staged.goalId, type: "goal.node.owner_verified" },
        });
        expect(event.payload).toMatchObject({
          nodeKey: "collect",
          runId: staged.collectRunId,
          whilePaused: true,
        });
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("rejects owner verification for safety pause reasons other than a terminal blocker", async () => {
      const bot = await system.bot.create({
        data: { spaceId, userId, name: "Safety pause staged", color: "blue" },
      });
      await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
      const input = plan("p5-safety-pause-review");
      const draft = await createGoalDraft(prisma, actor, {
        ...input,
        nodes: input.nodes.map((node) => ({ ...node, assigneeBotId: bot.id })),
      });
      await activateGoalDraft(prisma, actor, draft.id);
      const [runId] = await runAsSystem("Safety pause dispatch", () =>
        reconcileActiveGoalNodes(prisma),
      );
      await system.run.update({ where: { id: runId! }, data: { status: "completed" } });
      await runAsSystem("Safety pause outcome", () => reconcileActiveGoalNodes(prisma));
      await pauseCharlieGoal(prisma, actor, draft.id);
      try {
        await expect(
          attestGoalNode(prisma, actor, draft.id, "collect", reviewOf(runId!)),
        ).rejects.toThrow("does not allow owner verification");
      } finally {
        await cancelCharlieGoal(prisma, actor, draft.id);
      }
    });

    it("rejects wrong owner, wrong run ID and unsettled effects during paused verification", async () => {
      const staged = await stagedBlockedGoal("p5-paused-review-guards");
      try {
        const review = reviewOf(staged.collectRunId);
        await expect(
          attestGoalNode(prisma, other, staged.goalId, "collect", review),
        ).rejects.toThrow();
        await expect(
          attestGoalNode(prisma, actor, staged.goalId, "collect", reviewOf(staged.brokenRunId)),
        ).rejects.toThrow("does not match a completed node run");

        const effect = await system.externalEffect.findFirstOrThrow({
          where: { runId: staged.collectRunId },
        });
        await system.externalEffect.update({
          where: { id: effect.id },
          data: { status: "uncertain" },
        });
        await expect(
          attestGoalNode(prisma, actor, staged.goalId, "collect", review),
        ).rejects.toThrow("Unsettled external effects");
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("retries only a failed node with settled effects and a distinct generation nonce", async () => {
      const staged = await stagedBlockedGoal("p5-retry-success");
      try {
        await expect(
          retryFailedGoalNode(prisma, actor, staged.goalId, "broken"),
        ).resolves.toMatchObject({
          nodeKey: "broken",
          status: "pending",
          generation: 2,
          previousRunId: staged.brokenRunId,
          goalStatus: "active",
        });

        const retried = await system.charlieGoalNode.findFirstOrThrow({
          where: { goalId: staged.goalId, key: "broken" },
        });
        expect(retried).toMatchObject({ status: "pending", generation: 2, runId: null });
        expect(retried.evidence).toMatchObject({
          reason: "owner_retried_failed_node",
          previousRunId: staged.brokenRunId,
        });
        expect(
          await system.run.findUniqueOrThrow({ where: { id: staged.brokenRunId } }),
        ).toMatchObject({ status: "failed" });

        const dispatched = await runAsSystem("Retry dispatch", () =>
          reconcileActiveGoalNodes(prisma),
        );
        expect(dispatched).toHaveLength(1);
        const nextRun = await system.run.findUniqueOrThrow({ where: { id: dispatched[0]! } });
        expect(nextRun.clientNonce).toBe(`charlie-goal:${staged.goalId}:broken:g2`);
        expect(nextRun.id).not.toBe(staged.brokenRunId);
        // A duplicate owner request cannot produce a second Run.
        await expect(retryFailedGoalNode(prisma, actor, staged.goalId, "broken")).rejects.toThrow();
        expect(
          await system.run.count({
            where: { spaceId, clientNonce: `charlie-goal:${staged.goalId}:broken:g2` },
          }),
        ).toBe(1);

        const events = await system.charlieGoalEvent.findMany({
          where: { goalId: staged.goalId },
          orderBy: { seq: "asc" },
        });
        expect(events.some((event) => event.type === "goal.node.retry_requested")).toBe(true);
        expect(events.some((event) => event.type === "goal.node.run_terminal")).toBe(true);
        expect(events.some((event) => event.type === "goal.paused")).toBe(true);
        expect(events.some((event) => event.type === "goal.resumed")).toBe(true);
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("keeps the parent paused while another failed node is unresolved", async () => {
      const bot = await system.bot.create({
        data: { spaceId, userId, name: "Two failures staged", color: "blue" },
      });
      await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
      const input = plan("p5-retry-two-failures");
      const draft = await createGoalDraft(prisma, actor, {
        ...input,
        maxConcurrent: 2,
        nodes: [
          { ...input.nodes[0]!, assigneeBotId: bot.id },
          {
            key: "broken",
            prompt: "Fail once under controlled test conditions",
            dependsOn: [],
            verification: { mode: "owner" as const, criteria: "Owner checked failure handling" },
            assigneeBotId: bot.id,
          },
          {
            key: "also-broken",
            prompt: "Fail independently under controlled test conditions",
            dependsOn: [],
            verification: { mode: "owner" as const, criteria: "Owner checked second failure" },
            assigneeBotId: bot.id,
          },
        ],
      });
      await activateGoalDraft(prisma, actor, draft.id);
      const runs = await runAsSystem("Two failures dispatch", () =>
        reconcileActiveGoalNodes(prisma),
      );
      expect(runs).toHaveLength(2);
      const nodes = await system.charlieGoalNode.findMany({ where: { goalId: draft.id } });
      const broken = nodes.find((node) => node.key === "broken")!;
      const also = nodes.find((node) => node.key === "also-broken")!;
      for (const runId of [broken.runId!, also.runId!]) {
        await system.run.update({ where: { id: runId }, data: { status: "failed" } });
      }
      await runAsSystem("Two failures observation", () => reconcileActiveGoalNodes(prisma));
      try {
        await expect(retryFailedGoalNode(prisma, actor, draft.id, "broken")).resolves.toMatchObject(
          {
            goalStatus: "paused",
          },
        );
        expect(
          (await system.charlieGoal.findUniqueOrThrow({ where: { id: draft.id } })).status,
        ).toBe("paused");
        expect(
          await runAsSystem("Paused after partial retry", () => reconcileActiveGoalNodes(prisma)),
        ).toEqual([]);
      } finally {
        await cancelCharlieGoal(prisma, actor, draft.id);
      }
    });

    it("rejects retry for uncertain, cancelled, running and unsettled-effect nodes", async () => {
      const staged = await stagedBlockedGoal("p5-retry-guards");
      try {
        for (const status of ["uncertain", "cancelled"] as const) {
          await system.charlieGoalNode.update({
            where: { id: staged.broken.id },
            data: { status },
          });
          await expect(retryFailedGoalNode(prisma, actor, staged.goalId, "broken")).rejects.toThrow(
            "Only a failed node",
          );
        }
        await system.charlieGoalNode.update({
          where: { id: staged.broken.id },
          data: { status: "running" },
        });
        await expect(retryFailedGoalNode(prisma, actor, staged.goalId, "broken")).rejects.toThrow(
          "Only a failed node",
        );
        await system.charlieGoalNode.update({
          where: { id: staged.broken.id },
          data: { status: "failed" },
        });
        const effect = await system.externalEffect.findFirstOrThrow({
          where: { runId: staged.brokenRunId },
        });
        await system.externalEffect.update({
          where: { id: effect.id },
          data: { status: "uncertain" },
        });
        await expect(retryFailedGoalNode(prisma, actor, staged.goalId, "broken")).rejects.toThrow(
          "not durably settled",
        );
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("enforces a bounded number of retries per node", async () => {
      const staged = await stagedBlockedGoal("p5-retry-limit");
      try {
        const latest = await system.charlieGoalEvent.findFirstOrThrow({
          where: { goalId: staged.goalId },
          orderBy: { seq: "desc" },
        });
        for (let attempt = 0; attempt < 3; attempt += 1) {
          await system.charlieGoalEvent.create({
            data: {
              goalId: staged.goalId,
              spaceId,
              userId,
              seq: latest.seq + attempt + 1,
              type: "goal.node.retry_requested",
              payload: { nodeKey: "broken", actor: userId },
            },
          });
        }
        await expect(retryFailedGoalNode(prisma, actor, staged.goalId, "broken")).rejects.toThrow(
          "Retry limit reached",
        );
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    async function setBrokenEffectResult(
      staged: Awaited<ReturnType<typeof stagedBlockedGoal>>,
      result: Prisma.InputJsonValue,
    ) {
      const effect = await system.externalEffect.findFirstOrThrow({
        where: { runId: staged.brokenRunId },
      });
      await system.externalEffect.update({
        where: { id: effect.id },
        data: { status: "completed", result },
      });
    }

    it.each([
      ["an explicit uncertain outcome", { outcome: "uncertain" }],
      ["a legacy uncertain marker", { error: "outcome unknown", uncertain: true }],
      ["a stale success marker beside uncertainty", { outcome: "success", uncertain: true }],
    ])("blocks retry when a completed effect carries %s", async (_label, result) => {
      const staged = await stagedBlockedGoal(`p5-retry-effect-${Date.now()}`);
      try {
        await setBrokenEffectResult(staged, result);
        await expect(retryFailedGoalNode(prisma, actor, staged.goalId, "broken")).rejects.toThrow(
          "not durably settled",
        );
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    // Production shape: a completed failure row holding the guard's own
    // refusal. New rows carry an attestation bound to the refused operation;
    // historical rows carry only the message and need audited reconciliation.
    const guardReason = "protected command pkill";
    const refusedCommand = "pkill chromium";
    const guardRefusalMessage = desktopProtectionGuardMessage(guardReason);
    const refusedCommandDigest = createHash("sha256").update(refusedCommand).digest("hex");
    const attestedGuardRefusal = {
      error: guardRefusalMessage,
      nonExecution: {
        guard: DESKTOP_PROTECTION_GUARD,
        tool: "shell",
        reason: guardReason,
        operationDigest: refusedCommandDigest,
      },
      outcome: "failure",
    };
    const legacyGuardRefusal = { error: guardRefusalMessage, outcome: "failure" };

    async function stageBrokenGuardRefusal(
      staged: Awaited<ReturnType<typeof stagedBlockedGoal>>,
      result: Prisma.InputJsonValue,
      options?: { status?: string; kind?: string; request?: Prisma.InputJsonValue },
    ): Promise<string> {
      const effect = await system.externalEffect.findFirstOrThrow({
        where: { runId: staged.brokenRunId },
      });
      await system.externalEffect.update({
        where: { id: effect.id },
        data: {
          status: options?.status ?? "completed",
          kind: options?.kind ?? "shell",
          request: options?.request ?? { command: refusedCommand },
          result,
        },
      });
      return effect.id;
    }

    it("retries a failed node after corroborated guard refusals prove non-execution", async () => {
      const staged = await stagedBlockedGoal("p5-retry-proven-non-execution");
      try {
        // Five refusals on the failed run, as in the production failure set;
        // the successful run's settled effects are left untouched.
        await stageBrokenGuardRefusal(staged, attestedGuardRefusal);
        for (let index = 0; index < 4; index += 1) {
          await system.externalEffect.create({
            data: {
              spaceId,
              runId: staged.brokenRunId,
              kind: "shell",
              idempotencyKey: `p5-refusal-${randomUUID()}`,
              status: "completed",
              request: { command: refusedCommand },
              result: attestedGuardRefusal,
            },
          });
        }
        await expect(
          retryFailedGoalNode(prisma, actor, staged.goalId, "broken"),
        ).resolves.toMatchObject({
          nodeKey: "broken",
          status: "pending",
          generation: 2,
          previousRunId: staged.brokenRunId,
        });
        // Nothing historical is rewritten: the failed run and all effects stay.
        expect(
          await system.run.findUniqueOrThrow({ where: { id: staged.brokenRunId } }),
        ).toMatchObject({ status: "failed" });
        expect(await system.externalEffect.count({ where: { runId: staged.brokenRunId } })).toBe(5);
        expect(
          await system.charlieGoalNode.findFirstOrThrow({
            where: { goalId: staged.goalId, key: "broken" },
          }),
        ).toMatchObject({ status: "pending", generation: 2, runId: null });
        const retryEvent = await system.charlieGoalEvent.findFirstOrThrow({
          where: { goalId: staged.goalId, type: "goal.node.retry_requested" },
        });
        expect(retryEvent.payload).toMatchObject({
          previousRunId: staged.brokenRunId,
          generation: 2,
        });
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("reconciles six historical guard refusals with an audited decision", async () => {
      const staged = await stagedBlockedGoal("p5-retry-six-legacy-refusals");
      try {
        const ids = [await stageBrokenGuardRefusal(staged, legacyGuardRefusal)];
        for (let index = 0; index < 5; index += 1) {
          const effect = await system.externalEffect.create({
            data: {
              spaceId,
              runId: staged.brokenRunId,
              kind: "shell",
              idempotencyKey: `p5-legacy-refusal-${randomUUID()}`,
              status: "completed",
              request: { command: refusedCommand },
              result: legacyGuardRefusal,
            },
          });
          ids.push(effect.id);
        }
        // A message alone is not proof: every refusal blocks until reconciled.
        await expect(retryFailedGoalNode(prisma, actor, staged.goalId, "broken")).rejects.toThrow(
          "not durably settled",
        );
        expect(ids).toHaveLength(6);
        for (const id of ids) {
          await expect(
            reconcileGoalEffectNonExecution(prisma, actor, staged.goalId, id, {
              runId: staged.brokenRunId,
              evidenceDigest: effectEvidenceDigest({
                goalId: staged.goalId,
                runId: staged.brokenRunId,
                effectId: id,
                kind: "shell",
                status: "completed",
                operationDigest: refusedCommandDigest,
                result: legacyGuardRefusal,
                reconciliation: "none",
              }),
              note: "Owner inspected the guard refusal and confirmed no command ran.",
            }),
          ).resolves.toMatchObject({ effectId: id, reason: guardReason });
        }
        const audit = await system.charlieGoalEvent.findMany({
          where: { goalId: staged.goalId, type: "goal.effect.non_execution_reconciled" },
        });
        expect(audit).toHaveLength(6);
        for (const event of audit) {
          expect(event.payload).toMatchObject({
            reason: guardReason,
            message: guardRefusalMessage,
            operationDigest: refusedCommandDigest,
            reconciledBy: userId,
          });
        }
        // No historical effect row was rewritten by the audited decision.
        expect(
          await system.externalEffect.findFirstOrThrow({ where: { id: ids[0]! } }),
        ).toMatchObject({ result: legacyGuardRefusal, status: "completed" });
        await expect(
          retryFailedGoalNode(prisma, actor, staged.goalId, "broken"),
        ).resolves.toMatchObject({ generation: 2 });
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it.each([
      [
        "an executing effect carrying an attestation",
        attestedGuardRefusal,
        { status: "executing" },
      ],
      [
        "conflicting uncertainty and non-execution markers",
        { ...attestedGuardRefusal, uncertain: true },
        {},
      ],
      [
        "a fabricated refusal prefix on a non-guard operation",
        legacyGuardRefusal,
        { kind: "fixture_send_message", request: { to: "owner" } },
      ],
      ["a null result", null, {}],
      ["a malformed result", { outcome: "unknown", error: 42 }, {}],
    ])("keeps blocking retry after %s", async (_label, result, options) => {
      const staged = await stagedBlockedGoal(`p5-retry-negative-${Date.now()}`);
      try {
        await stageBrokenGuardRefusal(staged, result as Prisma.InputJsonValue, options);
        await expect(retryFailedGoalNode(prisma, actor, staged.goalId, "broken")).rejects.toThrow(
          "not durably settled",
        );
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("refuses to audit a legacy refusal without a corroboratable operation", async () => {
      const staged = await stagedBlockedGoal("p5-reconcile-unproven");
      try {
        const effectId = await stageBrokenGuardRefusal(staged, legacyGuardRefusal, {
          kind: "fixture_send_message",
          request: { to: "owner" },
        });
        await expect(
          reconcileGoalEffectNonExecution(prisma, actor, staged.goalId, effectId, {
            runId: staged.brokenRunId,
            evidenceDigest: effectEvidenceDigest({
              goalId: staged.goalId,
              runId: staged.brokenRunId,
              effectId,
              kind: "fixture_send_message",
              status: "completed",
              operationDigest: undefined,
              result: legacyGuardRefusal,
              reconciliation: "none",
            }),
            note: "Owner inspected the refusal evidence before reconciling.",
          }),
        ).rejects.toThrow("stored operation cannot be corroborated");
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("inspects, reconciles and retries a legacy refusal end to end", async () => {
      const staged = await stagedBlockedGoal("p5-refusal-workflow");
      try {
        const effectId = await stageBrokenGuardRefusal(staged, legacyGuardRefusal);
        const before = await readGoalRunEvidence(prisma, actor, staged.goalId, staged.brokenRunId);
        const shown = before.effects.find((effect) => effect.id === effectId);
        expect(shown).toMatchObject({
          status: "completed",
          outcome: "failure",
          refusalReason: guardReason,
          reconciliation: "none",
        });
        expect(shown?.evidenceDigest).toMatch(/^[0-9a-f]{64}$/);
        const note = "Owner inspected the recorded command and guard refusal before reconciling.";
        const confirmation = {
          runId: staged.brokenRunId,
          evidenceDigest: shown!.evidenceDigest,
          note,
        };

        // A changed effect invalidates the digest the owner inspected.
        await system.externalEffect.update({
          where: { id: effectId },
          data: { result: { ...legacyGuardRefusal, note: "changed" } },
        });
        await expect(
          reconcileGoalEffectNonExecution(prisma, actor, staged.goalId, effectId, confirmation),
        ).rejects.toThrow("inspected evidence changed");
        await system.externalEffect.update({
          where: { id: effectId },
          data: { result: legacyGuardRefusal },
        });

        // A different signed-in owner cannot use the reconciliation route.
        await expect(
          reconcileGoalEffectNonExecution(prisma, other, staged.goalId, effectId, confirmation),
        ).rejects.toThrow();

        await expect(
          reconcileGoalEffectNonExecution(prisma, actor, staged.goalId, effectId, confirmation),
        ).resolves.toMatchObject({ effectId, reconciled: true, reason: guardReason });
        const after = await readGoalRunEvidence(prisma, actor, staged.goalId, staged.brokenRunId);
        const reconciled = after.effects.find((effect) => effect.id === effectId);
        expect(reconciled).toMatchObject({ reconciliation: "audited", refusalReason: guardReason });
        expect(reconciled?.evidenceDigest).not.toBe(shown!.evidenceDigest);
        const audit = await system.charlieGoalEvent.findFirstOrThrow({
          where: { goalId: staged.goalId, type: "goal.effect.non_execution_reconciled" },
        });
        expect(audit.payload).toMatchObject({ effectId, note, reconciledBy: userId });
        expect(
          await system.externalEffect.findFirstOrThrow({ where: { id: effectId } }),
        ).toMatchObject({ result: legacyGuardRefusal, status: "completed" });
        await expect(
          retryFailedGoalNode(prisma, actor, staged.goalId, "broken"),
        ).resolves.toMatchObject({ generation: 2 });
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("keeps an uncertain refusal fail-closed through inspection and reconciliation", async () => {
      const staged = await stagedBlockedGoal("p5-refusal-uncertain");
      try {
        const effectId = await stageBrokenGuardRefusal(staged, {
          ...legacyGuardRefusal,
          uncertain: true,
          outcome: "uncertain",
        });
        const inspected = await readGoalRunEvidence(
          prisma,
          actor,
          staged.goalId,
          staged.brokenRunId,
        );
        const shown = inspected.effects.find((effect) => effect.id === effectId);
        expect(shown?.outcome).toBe("uncertain");
        await expect(
          reconcileGoalEffectNonExecution(prisma, actor, staged.goalId, effectId, {
            runId: staged.brokenRunId,
            evidenceDigest: shown!.evidenceDigest,
            note: "Owner inspected an uncertain refusal and recorded the decision.",
          }),
        ).rejects.toThrow("not a proven desktop-protection refusal");
        await expect(retryFailedGoalNode(prisma, actor, staged.goalId, "broken")).rejects.toThrow(
          "not durably settled",
        );
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("rejects a confirmation bound to an operation that changed after inspection", async () => {
      const staged = await stagedBlockedGoal("p5-confirm-changed-operation");
      try {
        const effectId = await stageBrokenGuardRefusal(staged, legacyGuardRefusal);
        const inspected = await readGoalRunEvidence(
          prisma,
          actor,
          staged.goalId,
          staged.brokenRunId,
        );
        const shown = inspected.effects.find((effect) => effect.id === effectId)!;
        await system.externalEffect.update({
          where: { id: effectId },
          data: { request: { command: "pkill firefox" } },
        });
        const current = await readGoalRunEvidence(prisma, actor, staged.goalId, staged.brokenRunId);
        expect(current.effects.find((effect) => effect.id === effectId)?.evidenceDigest).not.toBe(
          shown.evidenceDigest,
        );
        await expect(
          reconcileGoalEffectNonExecution(prisma, actor, staged.goalId, effectId, {
            runId: staged.brokenRunId,
            evidenceDigest: shown.evidenceDigest,
            note: "Owner inspected the original refused command before it changed.",
          }),
        ).rejects.toThrow("inspected evidence changed");
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("treats a reconciliation of a changed operation as stale and blocks recovery", async () => {
      const staged = await stagedBlockedGoal("p5-stale-reconciliation");
      try {
        const effectId = await stageBrokenGuardRefusal(staged, legacyGuardRefusal);
        const inspected = await readGoalRunEvidence(
          prisma,
          actor,
          staged.goalId,
          staged.brokenRunId,
        );
        const shown = inspected.effects.find((effect) => effect.id === effectId)!;
        await expect(
          reconcileGoalEffectNonExecution(prisma, actor, staged.goalId, effectId, {
            runId: staged.brokenRunId,
            evidenceDigest: shown.evidenceDigest,
            note: "Owner checked the recorded command and the guard's refusal reason.",
          }),
        ).resolves.toMatchObject({ reconciled: true });
        expect(
          (
            await readGoalRunEvidence(prisma, actor, staged.goalId, staged.brokenRunId)
          ).effects.find((effect) => effect.id === effectId)?.reconciliation,
        ).toBe("audited");

        // The stored operation drifts after the audit; the old record must not
        // keep vouching for a different operation.
        await system.externalEffect.update({
          where: { id: effectId },
          data: { request: { command: "pkill firefox" } },
        });
        const after = await readGoalRunEvidence(prisma, actor, staged.goalId, staged.brokenRunId);
        expect(after.effects.find((effect) => effect.id === effectId)).toMatchObject({
          reconciliation: "none",
          operationSummary: "shell · pkill command",
          refusalReason: guardReason,
        });
        await expect(retryFailedGoalNode(prisma, actor, staged.goalId, "broken")).rejects.toThrow(
          "not durably settled",
        );
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("invalidates an audited record when the inspected result changes", async () => {
      const staged = await stagedBlockedGoal("p5-audit-result-change");
      try {
        const effectId = await stageBrokenGuardRefusal(staged, legacyGuardRefusal);
        const inspected = await readGoalRunEvidence(
          prisma,
          actor,
          staged.goalId,
          staged.brokenRunId,
        );
        const shown = inspected.effects.find((effect) => effect.id === effectId)!;
        await expect(
          reconcileGoalEffectNonExecution(prisma, actor, staged.goalId, effectId, {
            runId: staged.brokenRunId,
            evidenceDigest: shown.evidenceDigest,
            note: "Owner checked the stored operation and the guard refusal reason.",
          }),
        ).resolves.toMatchObject({ reconciled: true });

        // The refusal message stays canonical, but an added result field means
        // the audit no longer vouches for the result the owner inspected.
        await system.externalEffect.update({
          where: { id: effectId },
          data: { result: { ...legacyGuardRefusal, note: "added after the audit" } },
        });
        const after = await readGoalRunEvidence(prisma, actor, staged.goalId, staged.brokenRunId);
        expect(after.effects.find((effect) => effect.id === effectId)?.reconciliation).toBe("none");
        await expect(retryFailedGoalNode(prisma, actor, staged.goalId, "broken")).rejects.toThrow(
          "not durably settled",
        );
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("exposes six production-shaped refusals across paged evidence", async () => {
      const gary = await stagedBlockedGoal("p5-gary-138-effects");
      const gordon = await stagedBlockedGoal("p5-gordon-6-effects");
      try {
        // Gary: 133 settled effects and five guard refusals on one Run.
        for (let index = 0; index < 137; index += 1) {
          const refused = index < 5;
          await system.externalEffect.create({
            data: {
              spaceId,
              runId: gary.collectRunId,
              kind: refused ? "shell" : "phase5_test_settled_effect",
              idempotencyKey: `p5-gary-${randomUUID()}`,
              status: "completed",
              request: refused ? { command: refusedCommand } : { operation: "synthetic settled" },
              result: refused
                ? { error: guardRefusalMessage, outcome: "failure" }
                : { outcome: "success" },
            },
          });
        }
        // Gordon: five settled effects and one guard refusal.
        for (let index = 0; index < 5; index += 1) {
          const refused = index === 0;
          await system.externalEffect.create({
            data: {
              spaceId,
              runId: gordon.collectRunId,
              kind: refused ? "shell" : "phase5_test_settled_effect",
              idempotencyKey: `p5-gordon-${randomUUID()}`,
              status: "completed",
              request: refused ? { command: refusedCommand } : { operation: "synthetic settled" },
              result: refused
                ? { error: guardRefusalMessage, outcome: "failure" }
                : { outcome: "success" },
            },
          });
        }

        const collectRefusals = async (
          goalId: string,
          runId: string,
        ): Promise<
          Array<{ id: string; refusalReason: string | null; operationSummary: string }>
        > => {
          const found = [];
          let cursors: { effects?: string } = {};
          for (let page = 0; page < 5; page += 1) {
            const shown = await readGoalRunEvidence(prisma, actor, goalId, runId, cursors);
            found.push(...shown.effects);
            if (!shown.cursors.effects) break;
            cursors = { effects: shown.cursors.effects };
          }
          return found.filter((effect) => effect.refusalReason !== null);
        };

        const garyRefusals = await collectRefusals(gary.goalId, gary.collectRunId);
        const gordonRefusals = await collectRefusals(gordon.goalId, gordon.collectRunId);
        expect(garyRefusals).toHaveLength(5);
        expect(gordonRefusals).toHaveLength(1);
        for (const refusal of [...garyRefusals, ...gordonRefusals]) {
          expect(refusal.refusalReason).toBe(guardReason);
          expect(refusal.operationSummary).toBe("shell · pkill command");
        }
      } finally {
        await cancelCharlieGoal(prisma, actor, gary.goalId);
        await cancelCharlieGoal(prisma, actor, gordon.goalId);
      }
    });

    it("resumes an owner-paused goal after a guard refusal proves non-execution", async () => {
      const bot = await system.bot.create({
        data: { spaceId, userId, name: "Resume refusal staged", color: "blue" },
      });
      await system.thread.create({ data: { spaceId, userId, botId: bot.id } });
      const input = plan("p5-resume-non-execution");
      const draft = await createGoalDraft(prisma, actor, {
        ...input,
        nodes: input.nodes.map((node) => ({ ...node, assigneeBotId: bot.id })),
      });
      try {
        await activateGoalDraft(prisma, actor, draft.id);
        const [runId] = await runAsSystem("Resume refusal dispatch", () =>
          reconcileActiveGoalNodes(prisma),
        );
        const effect = await system.externalEffect.create({
          data: {
            spaceId,
            runId: runId!,
            kind: "shell",
            idempotencyKey: `p5-resume-refusal-${randomUUID()}`,
            status: "completed",
            request: { command: refusedCommand },
            result: attestedGuardRefusal,
          },
        });
        await system.run.update({ where: { id: runId! }, data: { status: "completed" } });
        expect(
          await runAsSystem("Resume refusal reconciliation", () =>
            reconcileActiveGoalNodes(prisma),
          ),
        ).toEqual([]);
        expect(
          await system.charlieGoalNode.findFirstOrThrow({
            where: { goalId: draft.id, key: "collect" },
          }),
        ).toMatchObject({ status: "awaiting_verification" });

        expect(await pauseCharlieGoal(prisma, actor, draft.id)).toMatchObject({ status: "paused" });
        // An unproven failure on the same row keeps the goal fail-closed.
        await system.externalEffect.update({
          where: { id: effect.id },
          data: { result: { error: "computer disconnected", outcome: "failure" } },
        });
        await expect(resumeCharlieGoal(prisma, actor, draft.id)).rejects.toThrow(
          "Unsettled external effects block resumption",
        );
        await system.externalEffect.update({
          where: { id: effect.id },
          data: { result: attestedGuardRefusal },
        });
        await expect(resumeCharlieGoal(prisma, actor, draft.id)).resolves.toMatchObject({
          status: "active",
        });
      } finally {
        await cancelCharlieGoal(prisma, actor, draft.id);
      }
    });

    it("permits paused owner verification after a guard refusal proves non-execution", async () => {
      const staged = await stagedBlockedGoal("p5-paused-review-non-execution");
      try {
        const effect = await system.externalEffect.findFirstOrThrow({
          where: { runId: staged.collectRunId },
        });
        await system.externalEffect.update({
          where: { id: effect.id },
          data: {
            status: "completed",
            kind: "shell",
            request: { command: refusedCommand },
            result: attestedGuardRefusal,
          },
        });
        await expect(
          attestGoalNode(prisma, actor, staged.goalId, "collect", reviewOf(staged.collectRunId)),
        ).resolves.toEqual({ status: "verified" });
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("rejects paused owner verification after an unproven failure", async () => {
      const staged = await stagedBlockedGoal("p5-paused-review-unproven-failure");
      try {
        const effect = await system.externalEffect.findFirstOrThrow({
          where: { runId: staged.collectRunId },
        });
        await system.externalEffect.update({
          where: { id: effect.id },
          data: { status: "completed", result: { error: "computer disconnected" } },
        });
        await expect(
          attestGoalNode(prisma, actor, staged.goalId, "collect", reviewOf(staged.collectRunId)),
        ).rejects.toThrow("Unsettled external effects block owner verification");
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("rejects paused owner verification for uncertain effects anywhere in the goal", async () => {
      const staged = await stagedBlockedGoal("p5-paused-review-effect");
      try {
        const effect = await system.externalEffect.findFirstOrThrow({
          where: { runId: staged.collectRunId },
        });
        await system.externalEffect.update({
          where: { id: effect.id },
          data: { status: "completed", result: { outcome: "uncertain" } },
        });
        await expect(
          attestGoalNode(prisma, actor, staged.goalId, "collect", reviewOf(staged.collectRunId)),
        ).rejects.toThrow("Unsettled external effects block owner verification");
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("keeps historical retry runs covered by readiness checks", async () => {
      const staged = await stagedBlockedGoal("p5-historical-retry-effects");
      try {
        await expect(
          retryFailedGoalNode(prisma, actor, staged.goalId, "broken"),
        ).resolves.toMatchObject({ generation: 2 });
        await runAsSystem("Historical retry dispatch", () => reconcileActiveGoalNodes(prisma));
        const nextRun = await system.run.findFirstOrThrow({
          where: { spaceId, clientNonce: `charlie-goal:${staged.goalId}:broken:g2` },
        });
        expect(nextRun.id).not.toBe(staged.brokenRunId);
        await setBrokenEffectResult(staged, { outcome: "uncertain" });
        await pauseCharlieGoal(prisma, actor, staged.goalId);
        await expect(resumeCharlieGoal(prisma, actor, staged.goalId)).rejects.toThrow(
          "Unsettled external effects block resumption",
        );
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("rejects a retry whose previous run has the wrong nonce", async () => {
      const staged = await stagedBlockedGoal("p5-retry-wrong-nonce");
      try {
        await system.run.update({
          where: { id: staged.brokenRunId },
          data: { clientNonce: `charlie-goal:${staged.goalId}:other:g1` },
        });
        await expect(retryFailedGoalNode(prisma, actor, staged.goalId, "broken")).rejects.toThrow(
          "Previous run provenance does not match",
        );
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("rejects a retry whose previous run was not dispatched to the assigned specialist", async () => {
      const staged = await stagedBlockedGoal("p5-retry-wrong-bot");
      try {
        const otherBot = await system.bot.create({
          data: { spaceId, userId, name: "Wrong specialist", color: "red" },
        });
        await system.run.update({
          where: { id: staged.brokenRunId },
          data: { botId: otherBot.id },
        });
        await expect(retryFailedGoalNode(prisma, actor, staged.goalId, "broken")).rejects.toThrow(
          "Previous run provenance does not match",
        );
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    it("returns actual run evidence only to the goal owner and redacts secret values", async () => {
      const staged = await stagedBlockedGoal("p5-run-evidence");
      try {
        const run = await system.run.findUniqueOrThrow({ where: { id: staged.collectRunId } });
        await system.message.create({
          data: {
            threadId: run.threadId,
            seq: 900_001,
            role: "bot",
            botId: run.botId,
            runId: run.id,
            blocks: [
              { kind: "text", text: "Backup verified at 03:14 UTC" },
              {
                kind: "steps",
                steps: [{ label: "Read journal", count: 1, outcomes: { succeeded: 1 } }],
              },
              {
                kind: "text",
                text: "Do not print https://example.test/cb?api_key=s3cr3t-should-not-leak",
              },
            ],
          },
        });
        await system.artifact.create({
          data: {
            spaceId,
            userId,
            runId: run.id,
            name: "journal.txt",
            mimeType: "text/plain",
            size: 42,
            hash: "test-hash",
            storageKey: "test-storage-key",
          },
        });
        const evidence = await readGoalRunEvidence(
          prisma,
          actor,
          staged.goalId,
          staged.collectRunId,
        );
        expect(evidence).toMatchObject({
          goalId: staged.goalId,
          runId: staged.collectRunId,
          nodeKey: "collect",
          generation: 1,
          runKind: "specialist",
        });
        const text = evidence.messages.map((message) => message.text).join("\n");
        expect(text).toContain("Backup verified at 03:14 UTC");
        expect(text).not.toContain("s3cr3t-should-not-leak");
        expect(evidence.messages.flatMap((message) => message.toolSteps)).toEqual([
          expect.objectContaining({ label: "Read journal", succeeded: 1 }),
        ]);
        expect(evidence.artifacts.map((artifact) => artifact.name)).toContain("journal.txt");
        expect(evidence.effects.map((effect) => effect.outcome)).toContain("success");
        await expect(
          readGoalRunEvidence(prisma, other, staged.goalId, staged.collectRunId),
        ).rejects.toThrow();
        await expect(
          readGoalRunEvidence(
            prisma,
            { spaceId: "p5-other-space", userId },
            staged.goalId,
            staged.collectRunId,
          ),
        ).rejects.toThrow();
      } finally {
        await cancelCharlieGoal(prisma, actor, staged.goalId);
      }
    });

    describe("complete evidence for owner review", () => {
      const evidenceKey = (name: string) => `p5-${name}-${Date.now()}-${randomUUID().slice(0, 8)}`;

      async function addMessages(runId: string, threadId: string, botId: string, count: number) {
        const before = await system.message.findMany({
          where: { threadId },
          orderBy: { seq: "desc" },
          take: 1,
          select: { seq: true },
        });
        for (let index = 1; index <= count; index += 1) {
          await system.message.create({
            data: {
              threadId,
              seq: (before[0]?.seq ?? 0) + index,
              role: "bot",
              botId,
              runId,
              blocks: [{ kind: "text", text: `Synthetic message ${index}` }],
            },
          });
        }
      }

      it("paginates unequal streams without repeating exhausted records", async () => {
        const staged = await stagedBlockedGoal(evidenceKey("pagination-unequal"));
        try {
          const run = await system.run.findUniqueOrThrow({
            where: { id: staged.collectRunId },
          });
          // Messages need two pages; effects and artifacts fit in one.
          await addMessages(staged.collectRunId, run.threadId, run.botId, 103);
          await system.externalEffect.create({
            data: {
              spaceId,
              runId: staged.collectRunId,
              kind: "phase5_test_settled_effect",
              idempotencyKey: `p5-pagination-effect-${randomUUID()}`,
              status: "completed",
              request: { operation: "synthetic settled effect; no real host effect executed" },
              result: { outcome: "success" },
            },
          });
          await system.artifact.create({
            data: {
              spaceId,
              userId,
              runId: staged.collectRunId,
              name: "journal.txt",
              mimeType: "text/plain",
              size: 42,
              hash: "test-hash",
              storageKey: "test-storage-key",
            },
          });

          const first = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
          );
          expect(first.counts).toMatchObject({ messages: 103, effects: 2, artifacts: 1 });
          expect(first.messages).toHaveLength(100);
          expect(first.effects).toHaveLength(2);
          expect(first.artifacts).toHaveLength(1);
          expect(first.cursors).toMatchObject({
            messages: expect.any(String),
            effects: null,
            artifacts: null,
          });
          expect(first.complete).toBe(false);

          const second = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
            {
              messages: first.cursors.messages!,
            },
          );
          expect(second.messages).toHaveLength(3);
          expect(second.effects).toEqual([]);
          expect(second.artifacts).toEqual([]);
          expect(second.cursors).toEqual({ messages: null, effects: null, artifacts: null });
          expect(second.counts).toMatchObject({ messages: 103, effects: 2, artifacts: 1 });
          expect(second.complete).toBe(true);
          const seen = [...first.messages, ...second.messages].map((message) => message.id);
          expect(new Set(seen).size).toBe(seen.length);
          expect(
            new Set([...first.effects, ...second.effects].map((effect) => effect.id)).size,
          ).toBe(2);
          expect(
            new Set([...first.artifacts, ...second.artifacts].map((artifact) => artifact.id)).size,
          ).toBe(1);
        } finally {
          await cancelCharlieGoal(prisma, actor, staged.goalId);
        }
      });

      it("exposes allowlisted actual tool result fields and redacts secrets", async () => {
        const staged = await stagedBlockedGoal(evidenceKey("tool-result"));
        try {
          const effect = await system.externalEffect.findFirstOrThrow({
            where: { runId: staged.collectRunId },
          });
          await system.externalEffect.update({
            where: { id: effect.id },
            data: {
              result: {
                outcome: "success",
                status: "completed",
                name: "journal.txt",
                summary: "Read 42 journal lines",
                error: "api_key=[test-key] token=[test-token]",
                arguments: { token: "must-not-appear" },
                details: { reasoning: "must-not-appear" },
              },
            },
          });
          const evidence = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
          );
          const shown = evidence.effects.map((item) => item.summary).join("\n");
          expect(shown).toContain("Read 42 journal lines");
          expect(shown).toContain("journal.txt");
          expect(shown).not.toContain("must-not-appear");
          expect(shown).not.toContain("[test-key]");
          expect(shown).not.toContain("[test-token]");
        } finally {
          await cancelCharlieGoal(prisma, actor, staged.goalId);
        }
      });

      it("distinguishes failed, uncertain and still-executing results", async () => {
        const staged = await stagedBlockedGoal(evidenceKey("result-states"));
        try {
          await system.externalEffect.create({
            data: {
              spaceId,
              runId: staged.collectRunId,
              kind: "fixture_failure",
              idempotencyKey: `p5-failure-${randomUUID()}`,
              status: "completed",
              result: { outcome: "failure", error: "Synthetic tool failure" },
              request: {},
            },
          });
          await system.externalEffect.create({
            data: {
              spaceId,
              runId: staged.collectRunId,
              kind: "fixture_uncertain",
              idempotencyKey: `p5-uncertain-${randomUUID()}`,
              status: "uncertain",
              result: { error: "Outcome unknown", uncertain: true },
              request: {},
            },
          });
          await system.externalEffect.create({
            data: {
              spaceId,
              runId: staged.collectRunId,
              kind: "fixture_executing",
              idempotencyKey: `p5-executing-${randomUUID()}`,
              status: "executing",
              request: {},
            },
          });
          const evidence = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
          );
          const byKind = new Map(evidence.effects.map((item) => [item.kind, item.outcome]));
          expect(byKind.get("fixture_failure")).toBe("failure");
          expect(byKind.get("fixture_uncertain")).toBe("uncertain");
          expect(byKind.get("fixture_executing")).toBe("executing");
          expect(
            evidence.effects.some(
              (item) => item.outcome === "success" && item.status !== "completed",
            ),
          ).toBe(false);
        } finally {
          await cancelCharlieGoal(prisma, actor, staged.goalId);
        }
      });

      it("authorizes artifact previews and preserves historical artifact access", async () => {
        const staged = await stagedBlockedGoal(evidenceKey("artifact-access"));
        try {
          const artifact = await system.artifact.create({
            data: {
              spaceId,
              userId,
              runId: staged.collectRunId,
              name: "journal.txt",
              mimeType: "text/plain",
              size: 42,
              hash: `hash-${randomUUID()}`,
              storageKey: `key-${randomUUID()}`,
            },
          });
          await expect(
            readGoalArtifactIdentity(
              prisma,
              actor,
              staged.goalId,
              staged.collectRunId,
              artifact.id,
            ),
          ).resolves.toMatchObject({ id: artifact.id, previewable: true });
          await expect(
            readGoalArtifactIdentity(
              prisma,
              other,
              staged.goalId,
              staged.collectRunId,
              artifact.id,
            ),
          ).rejects.toThrow();
          await expect(
            readGoalArtifactIdentity(prisma, actor, staged.goalId, staged.brokenRunId, artifact.id),
          ).rejects.toThrow();
          await expect(
            readGoalArtifactIdentity(
              prisma,
              { spaceId: "p5-another-space", userId },
              staged.goalId,
              staged.collectRunId,
              artifact.id,
            ),
          ).rejects.toThrow();

          await retryFailedGoalNode(prisma, actor, staged.goalId, "broken");
          const historical = await system.artifact.create({
            data: {
              spaceId,
              userId,
              runId: staged.brokenRunId,
              name: "previous-generation.txt",
              mimeType: "text/plain",
              size: 10,
              hash: `hash-${randomUUID()}`,
              storageKey: `key-${randomUUID()}`,
            },
          });
          await expect(
            readGoalArtifactIdentity(
              prisma,
              actor,
              staged.goalId,
              staged.brokenRunId,
              historical.id,
            ),
          ).resolves.toMatchObject({ id: historical.id, previewable: true });
        } finally {
          await cancelCharlieGoal(prisma, actor, staged.goalId);
        }
      });

      it("reports explicit truncation and continuation for oversized pages", async () => {
        const staged = await stagedBlockedGoal(evidenceKey("paging"));
        try {
          const run = await system.run.findUniqueOrThrow({ where: { id: staged.collectRunId } });
          await addMessages(run.id, run.threadId, run.botId, 105);
          for (let index = 0; index < 105; index += 1) {
            await system.externalEffect.create({
              data: {
                spaceId,
                runId: run.id,
                kind: `fixture_bulk_${index}`,
                idempotencyKey: `p5-bulk-effect-${randomUUID()}`,
                status: "completed",
                request: {},
                result: { outcome: "success" },
              },
            });
          }
          for (let index = 0; index < 55; index += 1) {
            await system.artifact.create({
              data: {
                spaceId,
                userId,
                runId: run.id,
                name: `bulk-${index}.txt`,
                mimeType: "text/plain",
                size: 1,
                hash: `hash-${randomUUID()}`,
                storageKey: `key-${randomUUID()}`,
              },
            });
          }
          const first = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
          );
          expect(first.complete).toBe(false);
          expect(first.messages).toHaveLength(100);
          expect(first.effects).toHaveLength(100);
          expect(first.artifacts).toHaveLength(50);
          expect(first.counts).toMatchObject({ artifacts: 55 });
          expect(first.cursors.messages).not.toBeNull();
          expect(first.cursors.effects).not.toBeNull();
          expect(first.cursors.artifacts).not.toBeNull();
          // Chronological order inside the page: the newest synthetic message is present.
          expect(
            first.messages.some((message) => message.text.includes("Synthetic message 105")),
          ).toBe(true);
          const older = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
            {
              messages: first.cursors.messages!,
              effects: first.cursors.effects!,
              artifacts: first.cursors.artifacts!,
            },
          );
          expect(
            older.messages.some((message) => message.text.includes("Synthetic message 1")),
          ).toBe(true);
        } finally {
          await cancelCharlieGoal(prisma, actor, staged.goalId);
        }
      });

      it("refuses owner verification while evidence is truncated", async () => {
        const staged = await stagedBlockedGoal(evidenceKey("incomplete-review"));
        try {
          const run = await system.run.findUniqueOrThrow({ where: { id: staged.collectRunId } });
          await addMessages(run.id, run.threadId, run.botId, 105);
          await expect(
            attestGoalNode(prisma, actor, staged.goalId, "collect", reviewOf(staged.collectRunId)),
          ).rejects.toThrow(/incomplete/i);
        } finally {
          await cancelCharlieGoal(prisma, actor, staged.goalId);
        }
      });

      it("marks evidence incomplete when an effect fact is truncated", async () => {
        const staged = await stagedBlockedGoal(evidenceKey("fact-truncation"));
        try {
          const run = await system.run.findUniqueOrThrow({ where: { id: staged.collectRunId } });
          await system.externalEffect.create({
            data: {
              spaceId,
              runId: run.id,
              kind: "fact_truncation_fixture",
              idempotencyKey: `p5-fact-trunc-${randomUUID()}`,
              status: "completed",
              request: {},
              result: { name: `${"a".repeat(200)}`, outcome: "success" },
            },
          });
          const evidence = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
          );
          expect(evidence.effects.some((effect) => effect.factsTruncated)).toBe(true);
          expect(evidence.complete).toBe(false);
          await expect(
            attestGoalNode(prisma, actor, staged.goalId, "collect", reviewOf(staged.collectRunId)),
          ).rejects.toThrow(/incomplete/i);
        } finally {
          await cancelCharlieGoal(prisma, actor, staged.goalId);
        }
      });

      it("enforces truncated-artifact inspection server-side with evidence-version binding", async () => {
        const staged = await stagedBlockedGoal(evidenceKey("artifact-inspection"));
        try {
          const artifact = await system.artifact.create({
            data: {
              spaceId,
              userId,
              runId: staged.collectRunId,
              name: "journal-truncated.txt",
              mimeType: "text/plain",
              size: GOAL_ARTIFACT_PREVIEW_BYTES + 100,
              hash: `hash-${randomUUID()}`,
              storageKey: `key-${randomUUID()}`,
            },
          });
          // A direct RPC review call cannot bypass the artifact inspection gate.
          await expect(
            attestGoalNode(prisma, actor, staged.goalId, "collect", reviewOf(staged.collectRunId)),
          ).rejects.toThrow(/inspection/i);

          const evidence = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
          );
          const digest = goalEvidencePagesDigest(evidence);
          // An inspection record recorded against a stale evidence version does
          // not unlock review; the owner must open the view again.
          await recordGoalArtifactInspection(system, actor, {
            goalId: staged.goalId,
            runId: staged.collectRunId,
            artifactId: artifact.id,
            evidencePagesDigest: digest,
          });
          await expect(
            attestGoalNode(prisma, actor, staged.goalId, "collect", reviewOf(staged.collectRunId)),
          ).resolves.toEqual({ status: "verified" });
          const verified = await system.charlieGoalNode.findFirstOrThrow({
            where: { goalId: staged.goalId, key: "collect" },
          });
          expect(verified.status).toBe("verified");
          expect(verified.evidence).toMatchObject({
            evidencePagesDigest: digest,
          });
        } finally {
          await cancelCharlieGoal(prisma, actor, staged.goalId);
        }
      });

      it("rejects artifacts above the full-view limit at review time", async () => {
        const staged = await stagedBlockedGoal(evidenceKey("oversized-artifact"));
        try {
          await system.artifact.create({
            data: {
              spaceId,
              userId,
              runId: staged.collectRunId,
              name: "oversized.bin",
              mimeType: "text/plain",
              size: GOAL_ARTIFACT_FULL_VIEW_BYTES + 1024,
              hash: `hash-${randomUUID()}`,
              storageKey: `key-${randomUUID()}`,
            },
          });
          // Nothing can inspect this artifact within the supported limits.
          await expect(
            attestGoalNode(prisma, actor, staged.goalId, "collect", reviewOf(staged.collectRunId)),
          ).rejects.toThrow(/inspection/i);
        } finally {
          await cancelCharlieGoal(prisma, actor, staged.goalId);
        }
      });

      it("recovers inspection after evidence changes and requires the new version", async () => {
        const staged = await stagedBlockedGoal(evidenceKey("artifact-recovery"));
        try {
          const run = await system.run.findUniqueOrThrow({ where: { id: staged.collectRunId } });
          const artifact = await system.artifact.create({
            data: {
              spaceId,
              userId,
              runId: staged.collectRunId,
              name: "recovery.txt",
              mimeType: "text/plain",
              size: GOAL_ARTIFACT_PREVIEW_BYTES + 100,
              hash: `hash-${randomUUID()}`,
              storageKey: `key-${randomUUID()}`,
            },
          });
          const first = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
          );
          const firstDigest = goalEvidencePagesDigest(first);
          await expect(
            assertGoalArtifactInspections(system, actor, staged.goalId, staged.collectRunId),
          ).rejects.toThrow(/requires full inspection/);

          await recordGoalArtifactInspection(system, actor, {
            goalId: staged.goalId,
            runId: staged.collectRunId,
            artifactId: artifact.id,
            evidencePagesDigest: firstDigest,
          });
          await expect(
            assertGoalArtifactInspections(system, actor, staged.goalId, staged.collectRunId),
          ).resolves.toMatchObject({ evidencePagesDigest: firstDigest });

          // Evidence changed: review is denied again and the record is stale.
          await addMessages(run.id, run.threadId, run.botId, 1);
          const second = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
          );
          const secondDigest = goalEvidencePagesDigest(second);
          expect(secondDigest).not.toBe(firstDigest);
          await expect(
            assertGoalArtifactInspections(system, actor, staged.goalId, staged.collectRunId),
          ).rejects.toThrow(/requires full inspection/);

          // Re-inspect against the new evidence version; history stays intact.
          await recordGoalArtifactInspection(system, actor, {
            goalId: staged.goalId,
            runId: staged.collectRunId,
            artifactId: artifact.id,
            evidencePagesDigest: secondDigest,
          });
          const records = await system.charlieGoalArtifactInspection.findMany({
            where: {
              spaceId,
              userId,
              goalId: staged.goalId,
              runId: staged.collectRunId,
              artifactId: artifact.id,
            },
            orderBy: { inspectedAt: "asc" },
          });
          expect(records.map((record) => record.evidencePagesDigest)).toEqual([
            firstDigest,
            secondDigest,
          ]);
          await expect(
            assertGoalArtifactInspections(system, actor, staged.goalId, staged.collectRunId),
          ).resolves.toMatchObject({ evidencePagesDigest: secondDigest });

          // Back to evidence version A: the original record still matches, so
          // re-inspection is idempotent and review unblocks immediately.
          await system.message.deleteMany({ where: { runId: staged.collectRunId } });
          const reverted = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
          );
          expect(goalEvidencePagesDigest(reverted)).toBe(firstDigest);
          await recordGoalArtifactInspection(system, actor, {
            goalId: staged.goalId,
            runId: staged.collectRunId,
            artifactId: artifact.id,
            evidencePagesDigest: firstDigest,
          });
          const recordsAfterRevert = await system.charlieGoalArtifactInspection.findMany({
            where: {
              spaceId,
              userId,
              goalId: staged.goalId,
              runId: staged.collectRunId,
              artifactId: artifact.id,
            },
          });
          expect(recordsAfterRevert.map((record) => record.evidencePagesDigest)).toEqual([
            firstDigest,
            secondDigest,
          ]);
          await expect(
            assertGoalArtifactInspections(system, actor, staged.goalId, staged.collectRunId),
          ).resolves.toMatchObject({ evidencePagesDigest: firstDigest });
        } finally {
          await cancelCharlieGoal(prisma, actor, staged.goalId);
        }
      });

      it("returns run evidence that parses against the strict RPC contract", async () => {
        const staged = await stagedBlockedGoal(evidenceKey("rpc-contract"));
        try {
          const evidence = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
          );
          expect(GoalRunEvidenceSchema.parse(evidence)).toMatchObject({
            goalId: staged.goalId,
            runId: staged.collectRunId,
            complete: true,
          });
          expect(GoalRunEvidenceSchema.safeParse(evidence).success).toBe(true);
        } finally {
          await cancelCharlieGoal(prisma, actor, staged.goalId);
        }
      });

      it("invalidates an inspection record when artifact content changes", async () => {
        const staged = await stagedBlockedGoal(evidenceKey("artifact-content-change"));
        try {
          const artifact = await system.artifact.create({
            data: {
              spaceId,
              userId,
              runId: staged.collectRunId,
              name: "changing.txt",
              mimeType: "text/plain",
              size: GOAL_ARTIFACT_PREVIEW_BYTES + 100,
              hash: "hash-original",
              storageKey: `key-${randomUUID()}`,
            },
          });
          const evidence = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
          );
          const digest = goalEvidencePagesDigest(evidence);
          await recordGoalArtifactInspection(system, actor, {
            goalId: staged.goalId,
            runId: staged.collectRunId,
            artifactId: artifact.id,
            evidencePagesDigest: digest,
          });
          await expect(
            assertGoalArtifactInspections(system, actor, staged.goalId, staged.collectRunId),
          ).resolves.toMatchObject({ evidencePagesDigest: digest });

          // Content changed (new hash): the recorded inspection is stale again.
          await system.artifact.update({
            where: { id: artifact.id },
            data: { hash: `hash-${randomUUID()}` },
          });
          const changed = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
          );
          const changedDigest = goalEvidencePagesDigest(changed);
          expect(changedDigest).not.toBe(digest);
          await expect(
            assertGoalArtifactInspections(system, actor, staged.goalId, staged.collectRunId),
          ).rejects.toThrow(/requires full inspection/);
        } finally {
          await cancelCharlieGoal(prisma, actor, staged.goalId);
        }
      });

      it("marks omitted card lines as incomplete and blocks verification", async () => {
        const staged = await stagedBlockedGoal(evidenceKey("card-lines"));
        try {
          const run = await system.run.findUniqueOrThrow({ where: { id: staged.collectRunId } });
          await system.message.create({
            data: {
              threadId: run.threadId,
              seq: 910_001,
              role: "bot",
              botId: run.botId,
              runId: run.id,
              blocks: [
                {
                  kind: "card",
                  lines: Array.from({ length: 45 }, (_, index) => ({
                    k: `line-${index}`,
                    v: `value-${index}`,
                  })),
                },
              ],
            },
          });
          const evidence = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
          );
          expect(evidence.complete).toBe(false);
          expect(evidence.messages.some((item) => item.cardLinesTruncated)).toBe(true);
          await expect(
            attestGoalNode(prisma, actor, staged.goalId, "collect", reviewOf(staged.collectRunId)),
          ).rejects.toThrow(/incomplete/i);
        } finally {
          await cancelCharlieGoal(prisma, actor, staged.goalId);
        }
      });

      it("exhausts pagination streams independently without repeating records", async () => {
        const staged = await stagedBlockedGoal(evidenceKey("independent-pages"));
        try {
          const run = await system.run.findUniqueOrThrow({ where: { id: staged.collectRunId } });
          await addMessages(run.id, run.threadId, run.botId, 105);
          const first = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
          );
          expect(first.cursors.messages).not.toBeNull();
          expect(first.cursors.effects).toBeNull();
          expect(first.cursors.artifacts).toBeNull();
          const second = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
            { messages: first.cursors.messages! },
          );
          expect(second.messages.some((item) => item.text.includes("Synthetic message 1"))).toBe(
            true,
          );
          // Exhausted streams are skipped on continuation instead of being
          // queried again from their start and repeating the same records.
          expect(second.effects).toEqual([]);
          expect(second.artifacts).toEqual([]);
          expect(second.counts).toMatchObject(first.counts);
          expect(second.cursors).toEqual({ messages: null, effects: null, artifacts: null });
          await expect(
            readGoalRunEvidence(prisma, actor, staged.goalId, staged.collectRunId, {
              messages: "stale-cursor-not-in-run",
            }),
          ).rejects.toThrow();
        } finally {
          await cancelCharlieGoal(prisma, actor, staged.goalId);
        }
      });

      it("denies verification when effects alone exceed the supported first page", async () => {
        const staged = await stagedBlockedGoal(evidenceKey("oversized-effects"));
        try {
          for (let index = 0; index < 101; index += 1) {
            await system.externalEffect.create({
              data: {
                spaceId,
                runId: staged.collectRunId,
                kind: `fixture_oversized_${index}`,
                idempotencyKey: `p5-oversized-${randomUUID()}`,
                status: "completed",
                request: {},
                result: { outcome: "success" },
              },
            });
          }
          const evidence = await readGoalRunEvidence(
            prisma,
            actor,
            staged.goalId,
            staged.collectRunId,
          );
          expect(evidence.complete).toBe(false);
          expect(evidence.cursors.effects).not.toBeNull();
          await expect(
            attestGoalNode(prisma, actor, staged.goalId, "collect", reviewOf(staged.collectRunId)),
          ).rejects.toThrow(/incomplete/i);
        } finally {
          await cancelCharlieGoal(prisma, actor, staged.goalId);
        }
      });
    });
  });
});

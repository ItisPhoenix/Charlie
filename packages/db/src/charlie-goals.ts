import { createHash, randomUUID } from "node:crypto";
import type { Actor } from "@rakazo/contracts";
import { analyzeGoalGraph, GOAL_GRAPH_LIMITS } from "@rakazo/core";
import { isOwnerRole } from "./billing.js";
import { appendGoalEvent } from "./charlie-goal-notifications.js";
import type { PrismaClient } from "./client.js";
import { runAsTenant } from "./row-security.js";
import { IsolationError } from "./scope.js";

/**
 * Phase 5 staging-only draft repository.
 *
 * The actor MUST come from an authenticated request or run, never a model/tool
 * argument. Draft creation never schedules or authorizes external actions.
 */
export interface GoalPlanNodeInput {
  key: string;
  prompt: string;
  dependsOn: readonly string[];
  assigneeBotId?: string;
  verification: {
    mode: "independent" | "owner";
    criteria: string;
    verifierBotId?: string;
  };
}

export interface GoalDraftInput {
  objective: string;
  requestKey: string;
  maxConcurrent?: number;
  originRunId?: string;
  nodes: readonly GoalPlanNodeInput[];
}

export class InvalidGoalPlanError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "InvalidGoalPlanError";
  }
}

export class GoalRequestConflictError extends Error {
  constructor() {
    super("A different goal already uses this request key.");
    this.name = "GoalRequestConflictError";
  }
}

interface NormalizedGoalPlan {
  objective: string;
  requestKey: string;
  maxConcurrent: number;
  originRunId?: string;
  planDigest: string;
  nodes: GoalPlanNodeInput[];
  ready: string[];
}

const SIMPLE_KEY = /^[A-Za-z0-9][A-Za-z0-9:_-]{0,127}$/;

/** Pure validation; returns normalized, deterministic data for an idempotent insert. */
export function normalizeGoalDraft(input: GoalDraftInput): NormalizedGoalPlan {
  if (typeof input !== "object" || input === null) {
    throw new InvalidGoalPlanError("A structured goal plan is required.");
  }
  const objective = typeof input.objective === "string" ? input.objective.trim() : "";
  if (!objective || objective.length > 5000) {
    throw new InvalidGoalPlanError("Objective must contain 1–5000 characters.");
  }
  if (
    typeof input.requestKey !== "string" ||
    !SIMPLE_KEY.test(input.requestKey) ||
    input.requestKey.length > 100
  ) {
    throw new InvalidGoalPlanError("A bounded caller-owned request key is required.");
  }
  const maxConcurrent = input.maxConcurrent ?? 2;
  if (!Number.isSafeInteger(maxConcurrent) || maxConcurrent < 1 || maxConcurrent > 8) {
    throw new InvalidGoalPlanError("Invalid goal concurrency budget.");
  }
  if (
    input.originRunId !== undefined &&
    (typeof input.originRunId !== "string" || !SIMPLE_KEY.test(input.originRunId))
  ) {
    throw new InvalidGoalPlanError("Invalid origin run.");
  }
  if (!Array.isArray(input.nodes) || input.nodes.length > GOAL_GRAPH_LIMITS.maxNodes) {
    throw new InvalidGoalPlanError("Goal must contain a bounded node list.");
  }

  const nodes: GoalPlanNodeInput[] = input.nodes.map((node) => {
    if (!node || typeof node !== "object") {
      throw new InvalidGoalPlanError("Invalid node.");
    }
    if (typeof node.key !== "string" || !SIMPLE_KEY.test(node.key)) {
      throw new InvalidGoalPlanError("Invalid node key.");
    }
    if (typeof node.prompt !== "string" || !node.prompt.trim() || node.prompt.length > 4000) {
      throw new InvalidGoalPlanError("Node prompt must contain 1–4000 characters.");
    }
    if (
      !Array.isArray(node.dependsOn) ||
      node.dependsOn.length > GOAL_GRAPH_LIMITS.maxEdges ||
      node.dependsOn.some((d: unknown) => typeof d !== "string")
    ) {
      throw new InvalidGoalPlanError("Invalid dependency list.");
    }
    if (
      node.assigneeBotId !== undefined &&
      (typeof node.assigneeBotId !== "string" || !SIMPLE_KEY.test(node.assigneeBotId))
    ) {
      throw new InvalidGoalPlanError("Invalid specialist identifier.");
    }
    const verification = node.verification;
    if (
      !verification ||
      !["independent", "owner"].includes(verification.mode) ||
      typeof verification.criteria !== "string" ||
      !verification.criteria.trim() ||
      verification.criteria.length > 1000
    ) {
      throw new InvalidGoalPlanError("Every node needs a bounded verification criterion.");
    }
    if (verification.mode === "independent") {
      if (
        typeof verification.verifierBotId !== "string" ||
        !SIMPLE_KEY.test(verification.verifierBotId) ||
        verification.verifierBotId === node.assigneeBotId
      ) {
        throw new InvalidGoalPlanError(
          "Independent verification requires a different, valid verifier agent.",
        );
      }
    } else if (verification.verifierBotId !== undefined) {
      throw new InvalidGoalPlanError("Owner verification cannot assign an independent verifier.");
    }
    return {
      key: node.key,
      prompt: node.prompt.trim(),
      dependsOn: [...node.dependsOn].sort(),
      ...(node.assigneeBotId ? { assigneeBotId: node.assigneeBotId } : {}),
      verification: {
        mode: verification.mode,
        criteria: verification.criteria.trim(),
        ...(verification.verifierBotId ? { verifierBotId: verification.verifierBotId } : {}),
      },
    };
  });
  nodes.sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));

  const graph = analyzeGoalGraph(
    nodes.map((node) => ({ id: node.key, dependsOn: node.dependsOn, status: "pending" as const })),
  );
  if (!graph.ok) {
    throw new InvalidGoalPlanError(
      `Invalid dependencies: ${graph.issues.map((issue) => issue.code).join(", ")}`,
    );
  }

  const canon = { objective, maxConcurrent, originRunId: input.originRunId ?? null, nodes };
  const planDigest = createHash("sha256").update(JSON.stringify(canon)).digest("hex");
  return {
    objective,
    requestKey: input.requestKey,
    maxConcurrent,
    ...(input.originRunId ? { originRunId: input.originRunId } : {}),
    nodes,
    planDigest,
    ready: graph.ready,
  };
}

export interface GoalDraftResult {
  id: string;
  status: string;
  revision: number;
  planDigest: string;
  created: boolean;
  nodeCount: number;
}

/** Return a single idempotency result for the authenticated actor. */
export async function createGoalDraft(
  prisma: PrismaClient,
  actor: Pick<Actor, "spaceId" | "userId">,
  raw: GoalDraftInput,
): Promise<GoalDraftResult> {
  const input = normalizeGoalDraft(raw);
  const scope = { spaceId: actor.spaceId, userId: actor.userId };
  const resolve = (
    goal: {
      id: string;
      status: string;
      revision: number;
      planDigest: string;
    },
    created: boolean,
  ): GoalDraftResult => {
    if (goal.planDigest !== input.planDigest) throw new GoalRequestConflictError();
    return {
      id: goal.id,
      status: goal.status,
      revision: goal.revision,
      planDigest: goal.planDigest,
      created,
      nodeCount: input.nodes.length,
    };
  };

  return runAsTenant(scope, async () => {
    // Never expose even an idempotent replay to a revoked former member.
    const currentMember = await prisma.spaceMember.findFirst({
      where: { ...scope, space: { deletingAt: null } },
      select: { id: true, role: true },
    });
    if (!currentMember || !isOwnerRole(currentMember.role)) throw new IsolationError();

    const findExisting = () =>
      prisma.charlieGoal.findFirst({
        where: { ...scope, clientNonce: input.requestKey },
        select: { id: true, status: true, revision: true, planDigest: true },
      });
    const existing = await findExisting();
    if (existing) return resolve(existing, false);

    try {
      return await prisma.$transaction(async (tx) => {
        // Actor context is necessary, but an absent/revoked membership is never authority.
        const member = await tx.spaceMember.findFirst({
          where: { ...scope, space: { deletingAt: null } },
          select: { id: true, role: true },
        });
        if (!member || !isOwnerRole(member.role)) throw new IsolationError();

        if (input.originRunId) {
          const source = await tx.run.findFirst({
            where: { id: input.originRunId, ...scope },
            select: { id: true },
          });
          if (!source) throw new IsolationError("Origin run is outside the owner's Space.");
        }

        const assignees = [
          ...new Set(
            input.nodes.flatMap((node) => [
              ...(node.assigneeBotId ? [node.assigneeBotId] : []),
              ...(node.verification.verifierBotId ? [node.verification.verifierBotId] : []),
            ]),
          ),
        ];
        if (assignees.length) {
          const available = await tx.bot.findMany({
            where: {
              id: { in: assignees },
              spaceId: actor.spaceId,
              userId: actor.userId,
              archivedAt: null,
            },
            select: { id: true },
          });
          if (available.length !== assignees.length) {
            throw new InvalidGoalPlanError("An assigned specialist is unavailable in this Space.");
          }
        }

        const goal = await tx.charlieGoal.create({
          data: {
            ...scope,
            objective: input.objective,
            status: "draft",
            maxConcurrent: input.maxConcurrent,
            originRunId: input.originRunId,
            clientNonce: input.requestKey,
            planDigest: input.planDigest,
          },
        });

        const nodeIds = new Map(input.nodes.map((node) => [node.key, randomUUID()]));
        await tx.charlieGoalNode.createMany({
          data: input.nodes.map((node) => ({
            id: nodeIds.get(node.key)!,
            goalId: goal.id,
            ...scope,
            key: node.key,
            prompt: node.prompt,
            assigneeBotId: node.assigneeBotId,
            verification: node.verification,
          })),
        });

        const edges = input.nodes.flatMap((node) =>
          node.dependsOn.map((dependency) => ({
            goalId: goal.id,
            sourceId: nodeIds.get(dependency)!,
            targetId: nodeIds.get(node.key)!,
          })),
        );
        if (edges.length) await tx.charlieGoalEdge.createMany({ data: edges });

        await appendGoalEvent(tx, {
          goalId: goal.id,
          ...scope,
          seq: 1,
          type: "goal.drafted",
          payload: {
            planDigest: input.planDigest,
            nodeCount: input.nodes.length,
            readyKeys: input.ready,
            requestDigest: createHash("sha256").update(input.requestKey).digest("hex"),
          },
        });
        return resolve(goal, true);
      });
    } catch (error) {
      // Concurrent replay can race the first unique insert. Return the winner
      // only when its committed plan matches exactly; never re-run side effects.
      if (
        typeof error === "object" &&
        error !== null &&
        "code" in error &&
        error.code === "P2002"
      ) {
        const winner = await findExisting();
        if (winner) return resolve(winner, false);
      }
      throw error;
    }
  });
}

/** Read one goal and its immutable graph without depending on any scheduler. */
export function readGoalDraft(
  prisma: PrismaClient,
  actor: Pick<Actor, "spaceId" | "userId">,
  goalId: string,
) {
  if (!SIMPLE_KEY.test(goalId)) throw new IsolationError();
  return runAsTenant({ spaceId: actor.spaceId, userId: actor.userId }, async () => {
    const member = await prisma.spaceMember.findFirst({
      where: { spaceId: actor.spaceId, userId: actor.userId, space: { deletingAt: null } },
      select: { id: true, role: true },
    });
    if (!member || !isOwnerRole(member.role)) throw new IsolationError();
    const goal = await prisma.charlieGoal.findFirst({
      where: { id: goalId, spaceId: actor.spaceId, userId: actor.userId },
      include: {
        nodes: { orderBy: { key: "asc" } },
        edges: { orderBy: [{ sourceId: "asc" }, { targetId: "asc" }] },
        // Most recent first so callers can read the current pause reason even
        // when a goal has a long append-only history.
        events: { orderBy: { seq: "desc" }, take: 100 },
      },
    });
    if (!goal) throw new IsolationError();
    return goal;
  });
}

/** Page-bounded owner-private goal index; drafts never auto-dispatch. */
export async function listGoalDrafts(
  prisma: PrismaClient,
  actor: Pick<Actor, "spaceId" | "userId">,
) {
  const scope = { spaceId: actor.spaceId, userId: actor.userId };
  return runAsTenant(scope, async () => {
    const member = await prisma.spaceMember.findFirst({
      where: { ...scope, space: { deletingAt: null } },
      select: { id: true, role: true },
    });
    if (!member || !isOwnerRole(member.role)) throw new IsolationError();
    return prisma.charlieGoal.findMany({
      where: scope,
      select: {
        id: true,
        objective: true,
        status: true,
        revision: true,
        updatedAt: true,
        nodes: { select: { status: true } },
      },
      take: 50,
      orderBy: [{ updatedAt: "desc" }, { id: "desc" }],
    });
  });
}

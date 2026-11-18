import { ORPCError } from "@orpc/server";
import type { GoalNodeStatus } from "@rakazo/core";
import { analyzeGoalGraph } from "@rakazo/core";
import {
  activateGoalDraft,
  attestGoalNode,
  cancelCharlieGoal,
  createGoalDraft,
  GoalRequestConflictError,
  GoalTransitionError,
  InvalidGoalPlanError,
  listGoalDrafts,
  pauseCharlieGoal,
  readGoalDraft,
  resumeCharlieGoal,
} from "@rakazo/db";
import type { RouterContext } from "./context.js";

/**
 * Phase 5 staging API. Draft access and execution transitions have independent,
 * disabled-by-default deployment gates. Activation is owner-authorized, but
 * never grants new tool permissions; review requires the owner to check evidence.
 */
export function charlieGoalRoutes(ctx: RouterContext) {
  const { deps, authed } = ctx;
  const ensureEnabled = () => {
    if (process.env.CHARLIE_GOALS_DRAFT_ENABLED !== "true") {
      throw new ORPCError("NOT_FOUND");
    }
  };
  const ensureDispatchEnabled = () => {
    if (process.env.CHARLIE_GOALS_DISPATCH_ENABLED !== "true") {
      throw new ORPCError("NOT_FOUND");
    }
  };
  return {
    charlieGoals: {
      // Cancellation must remain available when execution is disabled by flag.
      // Authenticated owner+tenant scope is verified by the database operation.
      cancel: authed.charlieGoals.cancel.handler(async ({ context, input }) => {
        try {
          return await cancelCharlieGoal(deps.prisma, context.actor, input.goalId);
        } catch (error) {
          if (error instanceof GoalTransitionError) {
            throw new ORPCError("CONFLICT", { message: error.message });
          }
          throw error;
        }
      }),
      pause: authed.charlieGoals.pause.handler(async ({ context, input }) => {
        try {
          return await pauseCharlieGoal(deps.prisma, context.actor, input.goalId);
        } catch (error) {
          if (error instanceof GoalTransitionError) {
            throw new ORPCError("CONFLICT", { message: error.message });
          }
          throw error;
        }
      }),
      resume: authed.charlieGoals.resume.handler(async ({ context, input }) => {
        ensureDispatchEnabled();
        try {
          return await resumeCharlieGoal(deps.prisma, context.actor, input.goalId);
        } catch (error) {
          if (error instanceof GoalTransitionError) {
            throw new ORPCError("CONFLICT", { message: error.message });
          }
          throw error;
        }
      }),
      activate: authed.charlieGoals.activate.handler(async ({ context, input }) => {
        ensureDispatchEnabled();
        try {
          return await activateGoalDraft(deps.prisma, context.actor, input.goalId);
        } catch (error) {
          if (error instanceof GoalTransitionError) {
            throw new ORPCError("CONFLICT", { message: error.message });
          }
          throw error;
        }
      }),
      ownerReview: authed.charlieGoals.ownerReview.handler(async ({ context, input }) => {
        ensureDispatchEnabled();
        try {
          return await attestGoalNode(deps.prisma, context.actor, input.goalId, input.nodeKey, {
            runId: input.runId,
            evidenceSummary: input.evidenceSummary,
          });
        } catch (error) {
          if (error instanceof GoalTransitionError) {
            throw new ORPCError("CONFLICT", { message: error.message });
          }
          throw error;
        }
      }),
      createDraft: authed.charlieGoals.createDraft.handler(async ({ context, input }) => {
        ensureEnabled();
        try {
          return await createGoalDraft(deps.prisma, context.actor, input);
        } catch (error) {
          if (error instanceof GoalRequestConflictError) {
            throw new ORPCError("CONFLICT", { message: error.message });
          }
          if (error instanceof InvalidGoalPlanError) {
            throw new ORPCError("BAD_REQUEST", { message: error.message });
          }
          throw error;
        }
      }),
      get: authed.charlieGoals.get.handler(async ({ context, input }) => {
        ensureEnabled();
        const goal = await readGoalDraft(deps.prisma, context.actor, input.goalId);
        const keys = new Map(goal.nodes.map((node) => [node.id, node.key]));
        const incoming = new Map<string, string[]>();
        for (const edge of goal.edges) {
          const prerequisite = keys.get(edge.sourceId);
          if (!prerequisite) throw new Error("Goal dependency references a missing node.");
          incoming.set(edge.targetId, [...(incoming.get(edge.targetId) ?? []), prerequisite]);
        }
        const graph = analyzeGoalGraph(
          goal.nodes.map((node) => ({
            id: node.key,
            dependsOn: incoming.get(node.id) ?? [],
            status: node.status as GoalNodeStatus,
          })),
        );
        const count = (status: string) =>
          goal.nodes.filter((node) => node.status === status).length;

        return {
          id: goal.id,
          objective: goal.objective,
          status: goal.status,
          revision: goal.revision,
          generation: goal.generation,
          planDigest: goal.planDigest,
          maxConcurrent: goal.maxConcurrent,
          createdAt: goal.createdAt.toISOString(),
          updatedAt: goal.updatedAt.toISOString(),
          progress: {
            total: goal.nodes.length,
            verified: count("verified"),
            awaitingVerification: count("awaiting_verification"),
            running: count("running"),
            pending: count("pending"),
            failed: count("failed"),
            uncertain: count("uncertain"),
            cancelled: count("cancelled"),
            ready: graph.ok ? graph.ready.length : 0,
            blocked: graph.ok ? graph.blocked.length : goal.nodes.length,
            validGraph: graph.ok,
          },
          nodes: goal.nodes.map((node) => ({
            id: node.id,
            key: node.key,
            prompt: node.prompt,
            status: node.status,
            generation: node.generation,
            assigneeBotId: node.assigneeBotId,
            dependsOn: (incoming.get(node.id) ?? []).sort(),
            verification: node.verification,
            evidence: node.evidence,
            runId: node.runId,
          })),
        };
      }),
      list: authed.charlieGoals.list.handler(async ({ context }) => {
        ensureEnabled();
        const goals = await listGoalDrafts(deps.prisma, context.actor);
        return {
          goals: goals.map((goal) => ({
            id: goal.id,
            objective: goal.objective,
            status: goal.status,
            revision: goal.revision,
            updatedAt: goal.updatedAt.toISOString(),
          })),
        };
      }),
    },
  };
}

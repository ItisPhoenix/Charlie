import { createHash } from "node:crypto";
import { GoalCreateToolInputSchema } from "@rakazo/contracts";
import {
  activateGoalDraft,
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
import { isGoalFabricExecutiveRun } from "./charlie-executive-identity.js";
import type { RunContext } from "./run-context.js";
import type { ToolHandlers } from "./run-tool-gate.js";

type GoalActor = { spaceId: string; userId: string };

const GOAL_ACCESS_DENIED =
  "Goal management requires the configured Chief bot (CHARLIE_OWNER_CHIEF_BOT_ID) started directly by its owner in a direct, owner-started chat. No goal was managed.";

/**
 * Handler-side authorization. This deliberately re-checks the same identity
 * predicate used for tool selection: bypassing model tool selection (for
 * example by calling the handler directly) cannot bypass authorization.
 * There is no bot-name fallback and an unset/blank env var fails closed.
 */
function ownerExecutiveError(ctx: RunContext): string | undefined {
  return isGoalFabricExecutiveRun({
    botId: ctx.bot.id,
    runUserId: ctx.run.userId,
    botOwnerUserId: ctx.bot.userId,
    ownerStartedRun: ctx.source.ownerStartedRun,
    groupId: ctx.thread.groupId,
    messagingChannelRun: ctx.source.messagingChannelRun,
  })
    ? undefined
    : GOAL_ACCESS_DENIED;
}

function actorFor(ctx: RunContext): GoalActor {
  return { spaceId: ctx.run.spaceId, userId: ctx.run.userId };
}

function goalErrorMessage(error: unknown): string {
  if (
    error instanceof GoalTransitionError ||
    error instanceof GoalRequestConflictError ||
    error instanceof InvalidGoalPlanError
  ) {
    return error.message;
  }
  return [
    "Goal operation failed.",
    "No successful transition was confirmed; inspect the current goal state before retrying.",
  ].join(" ");
}

function goalIdArg(args: Record<string, unknown>): string {
  return typeof args.goalId === "string" ? args.goalId : "";
}

/** Owner-scoped model tools for the existing durable Goal Fabric. */
export const goalTools: ToolHandlers = {
  async goal_create(ctx, call) {
    const accessError = ownerExecutiveError(ctx);
    if (accessError) return call.finish({ error: accessError });
    if (process.env.CHARLIE_GOALS_DISPATCH_ENABLED !== "true") {
      return call.finish({
        error: "Goal dispatch is disabled in this Worker. No goal was created or activated.",
      });
    }

    const parsed = GoalCreateToolInputSchema.safeParse(call.args);
    if (!parsed.success) {
      return call.finish({
        error: `Invalid goal plan: ${parsed.error.issues
          .slice(0, 4)
          .map((issue) => issue.message)
          .join("; ")}.`,
      });
    }

    const { data } = parsed;
    const actor = actorFor(ctx);
    const assignedNodes = data.nodes.map((node) => ({
      ...node,
      assigneeBotId: node.assigneeBotId ?? ctx.bot.id,
    }));
    try {
      // Validate every assignee before persisting the idempotent draft. An invalid
      // model-selected bot must not leave an uneditable draft under this Run's key.
      const availableBots = await ctx.deps.prisma.bot.findMany({
        where: {
          id: { in: [...new Set(assignedNodes.map((node) => node.assigneeBotId))] },
          spaceId: actor.spaceId,
          userId: actor.userId,
          archivedAt: null,
          thread: { isNot: null },
        },
        select: { id: true, thread: { select: { userId: true } } },
      });
      const availableIds = new Set(
        availableBots
          .filter((bot) => bot.thread?.userId === actor.userId)
          .map((bot) => bot.id),
      );
      const unavailable = assignedNodes.find((node) => !availableIds.has(node.assigneeBotId));
      if (unavailable) {
        return call.finish({
          error: [
            `The assigned specialist for node "${unavailable.key}" is not an active owner-scoped bot with a chat.`,
            "No goal draft was created.",
          ].join(" "),
        });
      }

      const requestKey = `goal-${createHash("sha256").update(ctx.runId).digest("hex").slice(0, 48)}`;
      const draft = await createGoalDraft(ctx.deps.prisma, actor, {
        objective: data.objective,
        requestKey,
        originRunId: ctx.runId,
        ...(data.maxConcurrent !== undefined ? { maxConcurrent: data.maxConcurrent } : {}),
        nodes: assignedNodes.map((node) => ({
          key: node.key,
          prompt: node.prompt,
          dependsOn: node.dependsOn,
          assigneeBotId: node.assigneeBotId,
          verification: {
            mode: "owner" as const,
            criteria: node.verificationCriteria,
          },
        })),
      });

      try {
        const active = await activateGoalDraft(ctx.deps.prisma, actor, draft.id);
        return call.finish({
          ok: true,
          goalId: active.id,
          status: active.status,
          revision: active.revision,
          nodeCount: draft.nodeCount,
          created: draft.created,
          maxConcurrent: data.maxConcurrent ?? 2,
          verificationMode: "owner",
          note: [
            "The elected Worker will dispatch ready nodes.",
            "A completed Run remains unverified until owner evidence review;",
            "dependent nodes do not release before verification.",
          ].join(" "),
        });
      } catch (error) {
        return call.finish({
          ok: false,
          goalId: draft.id,
          status: draft.status,
          draftCreated: draft.created,
          error: goalErrorMessage(error),
          note: "The draft is persisted but not active. No task dispatch was confirmed.",
        });
      }
    } catch (error) {
      return call.finish({ error: goalErrorMessage(error) });
    }
  },

  async goal_activate(ctx, call) {
    const accessError = ownerExecutiveError(ctx);
    if (accessError) return call.finish({ error: accessError });
    if (process.env.CHARLIE_GOALS_DISPATCH_ENABLED !== "true") {
      return call.finish({ error: "Goal dispatch is disabled in this Worker. The draft was not activated." });
    }
    try {
      return call.finish(await activateGoalDraft(ctx.deps.prisma, actorFor(ctx), goalIdArg(call.args)));
    } catch (error) {
      return call.finish({ error: goalErrorMessage(error) });
    }
  },

  async goal_list(ctx, call) {
    const accessError = ownerExecutiveError(ctx);
    if (accessError) return call.finish({ error: accessError });
    try {
      const goals = await listGoalDrafts(ctx.deps.prisma, actorFor(ctx));
      return call.finish({
        goals: goals.map((goal) => ({
          id: goal.id,
          objective: goal.objective,
          status: goal.status,
          revision: goal.revision,
          updatedAt: goal.updatedAt.toISOString(),
        })),
      });
    } catch (error) {
      return call.finish({ error: goalErrorMessage(error) });
    }
  },

  async goal_get(ctx, call) {
    const accessError = ownerExecutiveError(ctx);
    if (accessError) return call.finish({ error: accessError });
    try {
      const goal = await readGoalDraft(ctx.deps.prisma, actorFor(ctx), goalIdArg(call.args));
      const keyById = new Map(goal.nodes.map((node) => [node.id, node.key]));
      const dependencies = new Map<string, string[]>();
      for (const edge of goal.edges) {
        const prerequisite = keyById.get(edge.sourceId);
        if (prerequisite) {
          dependencies.set(edge.targetId, [...(dependencies.get(edge.targetId) ?? []), prerequisite]);
        }
      }
      const count = (status: string) => goal.nodes.filter((node) => node.status === status).length;
      return call.finish({
        id: goal.id,
        objective: goal.objective,
        status: goal.status,
        revision: goal.revision,
        generation: goal.generation,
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
        },
        nodes: goal.nodes.map((node) => ({
          id: node.id,
          key: node.key,
          prompt: node.prompt,
          status: node.status,
          generation: node.generation,
          assigneeBotId: node.assigneeBotId,
          dependsOn: (dependencies.get(node.id) ?? []).sort(),
          verification: node.verification,
          evidence: node.evidence,
          runId: node.runId,
        })),
      });
    } catch (error) {
      return call.finish({ error: goalErrorMessage(error) });
    }
  },

  async goal_pause(ctx, call) {
    const accessError = ownerExecutiveError(ctx);
    if (accessError) return call.finish({ error: accessError });
    try {
      return call.finish(await pauseCharlieGoal(ctx.deps.prisma, actorFor(ctx), goalIdArg(call.args)));
    } catch (error) {
      return call.finish({ error: goalErrorMessage(error) });
    }
  },

  async goal_resume(ctx, call) {
    const accessError = ownerExecutiveError(ctx);
    if (accessError) return call.finish({ error: accessError });
    if (process.env.CHARLIE_GOALS_DISPATCH_ENABLED !== "true") {
      return call.finish({ error: "Goal dispatch is disabled in this Worker. The goal was not resumed." });
    }
    try {
      return call.finish(await resumeCharlieGoal(ctx.deps.prisma, actorFor(ctx), goalIdArg(call.args)));
    } catch (error) {
      return call.finish({ error: goalErrorMessage(error) });
    }
  },

  async goal_cancel(ctx, call) {
    const accessError = ownerExecutiveError(ctx);
    if (accessError) return call.finish({ error: accessError });
    try {
      return call.finish(await cancelCharlieGoal(ctx.deps.prisma, actorFor(ctx), goalIdArg(call.args)));
    } catch (error) {
      return call.finish({ error: goalErrorMessage(error) });
    }
  },
};

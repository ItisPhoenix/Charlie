import { createHash } from "node:crypto";
import { ORPCError } from "@orpc/server";
import { configuredChiefBotId } from "@rakazo/adapters";
import type { GoalNodeStatus } from "@rakazo/core";
import { analyzeGoalGraph } from "@rakazo/core";
import {
  activateGoalDraft,
  attestGoalNode,
  buildArtifactPreview,
  cancelCharlieGoal,
  canInspectFullArtifact,
  createGoalDraft,
  decodeGoalArtifactText,
  GOAL_ARTIFACT_FULL_VIEW_BYTES,
  GOAL_ARTIFACT_PREVIEW_BYTES,
  GoalRequestConflictError,
  GoalTransitionError,
  goalEvidencePagesDigest,
  InvalidGoalPlanError,
  listGoalDrafts,
  pauseCharlieGoal,
  readGoalArtifactIdentity,
  readGoalDraft,
  readGoalRunEvidence,
  reconcileGoalEffectNonExecution,
  recordGoalArtifactInspection,
  resumeCharlieGoal,
  retryFailedGoalNode,
} from "@rakazo/db";
import { getSpaceArtifactById } from "../artifacts.js";
import type { RouterContext } from "./context.js";

type GoalStatusCounts = {
  total: number;
  verified: number;
  awaitingVerification: number;
  running: number;
  pending: number;
  failed: number;
  uncertain: number;
  cancelled: number;
};

/** Counts shared by the goal index and detail, so both report the same progress. */
function countGoalStatuses(nodes: ReadonlyArray<{ status: string }>): GoalStatusCounts {
  const count = (status: string) => nodes.filter((node) => node.status === status).length;
  return {
    total: nodes.length,
    verified: count("verified"),
    awaitingVerification: count("awaiting_verification"),
    running: count("running"),
    pending: count("pending"),
    failed: count("failed"),
    uncertain: count("uncertain"),
    cancelled: count("cancelled"),
  };
}

/** Owner attention is derived from durable node state, never from model text. */
function needsOwnerAttention(status: string, counts: GoalStatusCounts): boolean {
  return (
    counts.awaitingVerification > 0 ||
    counts.failed > 0 ||
    counts.uncertain > 0 ||
    status === "failed" ||
    status === "uncertain"
  );
}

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
      /**
       * Server-authoritative capability for owner-facing Goals UI. The configured
       * Chief id is resolved from deployment configuration and must belong to the
       * authenticated owner's bot in this Space. Display names are never used.
       */
      capability: authed.charlieGoals.capability.handler(async ({ context }) => {
        const configured = configuredChiefBotId();
        if (!configured || process.env.CHARLIE_GOALS_DRAFT_ENABLED !== "true") {
          return { chiefBotId: null };
        }
        const bot = await deps.prisma.bot.findFirst({
          where: {
            id: configured,
            userId: context.actor.userId,
            spaceId: context.actor.spaceId,
            archivedAt: null,
          },
          select: { id: true },
        });
        return { chiefBotId: bot?.id ?? null };
      }),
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
      runEvidence: authed.charlieGoals.runEvidence.handler(async ({ context, input }) => {
        ensureEnabled();
        return await readGoalRunEvidence(deps.prisma, context.actor, input.goalId, input.runId, {
          messages: input.messageCursor,
          effects: input.effectCursor,
          artifacts: input.artifactCursor,
        });
      }),
      /** Explicit owner decision for a legacy refusal, bound to the evidence shown. */
      reconcileRefusal: authed.charlieGoals.reconcileRefusal.handler(async ({ context, input }) => {
        ensureDispatchEnabled();
        try {
          return await reconcileGoalEffectNonExecution(
            deps.prisma,
            context.actor,
            input.goalId,
            input.effectId,
            {
              runId: input.runId,
              evidenceDigest: input.evidenceDigest,
              note: input.note,
            },
          );
        } catch (error) {
          if (error instanceof GoalTransitionError) {
            throw new ORPCError("CONFLICT", { message: error.message });
          }
          throw error;
        }
      }),
      artifactEvidence: authed.charlieGoals.artifactEvidence.handler(async ({ context, input }) => {
        ensureEnabled();
        const identity = await readGoalArtifactIdentity(
          deps.prisma,
          context.actor,
          input.goalId,
          input.runId,
          input.artifactId,
        );
        const base = {
          artifactId: identity.id,
          name: identity.name,
          mimeType: identity.mimeType,
          size: identity.size,
        };
        if (!identity.previewable) {
          return {
            ...base,
            previewable: false,
            truncated: false,
            text: "Preview is not available for this file type.",
          };
        }
        // Explicitly reject artifacts that cannot be inspected within the
        // supported size limits before reading any storage bytes.
        if (identity.size > GOAL_ARTIFACT_FULL_VIEW_BYTES) {
          return {
            ...base,
            previewable: false,
            truncated: true,
            text: "Artifact exceeds the view limit; full inspection is unavailable.",
          };
        }
        // Reuse the existing Space-authorized artifact reader; storage keys and
        // blob paths never leave the server.
        const owned = await getSpaceArtifactById(deps, context.actor, {
          artifactId: identity.id,
        });
        const bytes = Buffer.from(owned.contentBase64, "base64");
        const preview = buildArtifactPreview(bytes, GOAL_ARTIFACT_PREVIEW_BYTES);
        return {
          ...base,
          previewable: preview.ok,
          truncated: preview.truncated,
          text: preview.text,
        };
      }),
      fullArtifactEvidence: authed.charlieGoals.fullArtifactEvidence.handler(
        async ({ context, input }) => {
          ensureEnabled();
          const identity = await readGoalArtifactIdentity(
            deps.prisma,
            context.actor,
            input.goalId,
            input.runId,
            input.artifactId,
          );
          const base = {
            artifactId: identity.id,
            maxBytes: GOAL_ARTIFACT_FULL_VIEW_BYTES,
            bytes: identity.size,
          };
          // Check the stored size before fetching or decoding any full bytes.
          if (!canInspectFullArtifact(identity.size)) {
            return {
              ...base,
              ok: false,
              reason: "too_large" as const,
              text: "Full artifact exceeds the view limit. Owner verification is unavailable.",
            };
          }
          // Evidence snapshot drives the recorded digest: the same snapshot is
          // re-read after retrieval so evidence changes during the read reject.
          const inspection = await readGoalRunEvidence(
            deps.prisma,
            context.actor,
            input.goalId,
            input.runId,
          );
          const evidencePagesDigest = goalEvidencePagesDigest(inspection);
          const snapshotArtifact = inspection.artifacts.find((item) => item.id === identity.id);
          const snapshotHash = snapshotArtifact?.hash ?? identity.hash;
          const owned = await getSpaceArtifactById(deps, context.actor, {
            artifactId: identity.id,
          });
          const bytes = Buffer.from(owned.contentBase64, "base64");
          if (bytes.byteLength > GOAL_ARTIFACT_FULL_VIEW_BYTES) {
            return {
              ...base,
              bytes: bytes.byteLength,
              ok: false,
              reason: "too_large" as const,
              text: "Full artifact exceeds the view limit. Owner verification is unavailable.",
            };
          }
          if (snapshotHash && createHash("sha256").update(bytes).digest("hex") !== snapshotHash) {
            return {
              ...base,
              ok: false,
              reason: "hash_mismatch" as const,
              text: "Full artifact no longer matches the recorded content hash. Owner verification is unavailable.",
            };
          }
          const decoded = decodeGoalArtifactText(bytes);
          if (!decoded.ok) {
            return {
              ...base,
              ok: false,
              reason: "unsupported_encoding" as const,
              text: "Full artifact is not valid UTF-8. Owner verification is unavailable.",
            };
          }
          // Reject evidence changes during retrieval: verification binds to the
          // digest captured before the read, so it must still match afterwards.
          const after = await readGoalRunEvidence(
            deps.prisma,
            context.actor,
            input.goalId,
            input.runId,
          );
          if (goalEvidencePagesDigest(after) !== evidencePagesDigest) {
            return {
              ...base,
              ok: false,
              reason: "hash_mismatch" as const,
              text: "Evidence changed during artifact retrieval. Owner verification is unavailable.",
            };
          }
          // Record the owner-authorized full view so the review gate can
          // bind verification to this evidence version. The human attests;
          // opening the view alone never claims the owner read every byte.
          await recordGoalArtifactInspection(deps.prisma, context.actor, {
            goalId: input.goalId,
            runId: input.runId,
            artifactId: identity.id,
            evidencePagesDigest,
          });
          return { ...base, ok: true, reason: null, text: decoded.text };
        },
      ),
      retryNode: authed.charlieGoals.retryNode.handler(async ({ context, input }) => {
        ensureDispatchEnabled();
        try {
          return await retryFailedGoalNode(deps.prisma, context.actor, input.goalId, input.nodeKey);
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
        const counts = countGoalStatuses(goal.nodes);
        const assigneeIds = [
          ...new Set(
            goal.nodes.flatMap((node) => (node.assigneeBotId ? [node.assigneeBotId] : [])),
          ),
        ];
        const runIds = [...new Set(goal.nodes.flatMap((node) => (node.runId ? [node.runId] : [])))];
        const [bots, runs] = await Promise.all([
          assigneeIds.length
            ? deps.prisma.bot.findMany({
                where: { id: { in: assigneeIds }, spaceId: context.actor.spaceId },
                select: { id: true, name: true },
              })
            : Promise.resolve([]),
          runIds.length
            ? deps.prisma.run.findMany({
                where: { id: { in: runIds }, spaceId: context.actor.spaceId },
                select: { id: true, status: true },
              })
            : Promise.resolve([]),
        ]);
        const botNames = new Map(bots.map((bot) => [bot.id, bot.name]));
        const runStatuses = new Map(runs.map((run) => [run.id, run.status]));
        const lastPause = goal.events.find((event) => event.type === "goal.paused");
        const pauseReason =
          lastPause && typeof lastPause.payload === "object" && !Array.isArray(lastPause.payload)
            ? String((lastPause.payload as Record<string, unknown>).reason ?? "safety_pause")
            : null;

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
          pauseReason,
          events: goal.events.map((event) => ({
            seq: event.seq,
            type: event.type,
            payload: event.payload,
            createdAt: event.createdAt.toISOString(),
          })),
          progress: {
            ...counts,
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
            assigneeName: node.assigneeBotId ? (botNames.get(node.assigneeBotId) ?? null) : null,
            dependsOn: (incoming.get(node.id) ?? []).sort(),
            verification: node.verification,
            verificationMode:
              node.verification &&
              typeof node.verification === "object" &&
              !Array.isArray(node.verification)
                ? String((node.verification as Record<string, unknown>).mode ?? "unknown")
                : "unknown",
            criteria:
              node.verification &&
              typeof node.verification === "object" &&
              !Array.isArray(node.verification)
                ? String((node.verification as Record<string, unknown>).criteria ?? "")
                : "",
            evidence: node.evidence,
            runId: node.runId,
            runStatus: node.runId ? (runStatuses.get(node.runId) ?? null) : null,
            attemptCount: node.attemptCount,
          })),
        };
      }),
      list: authed.charlieGoals.list.handler(async ({ context }) => {
        ensureEnabled();
        const goals = await listGoalDrafts(deps.prisma, context.actor);
        return {
          goals: goals.map((goal) => {
            const nodes = "nodes" in goal ? goal.nodes : [];
            const counts = countGoalStatuses(nodes);
            return {
              id: goal.id,
              objective: goal.objective,
              status: goal.status,
              revision: goal.revision,
              updatedAt: goal.updatedAt.toISOString(),
              progress: counts,
              needsAttention: needsOwnerAttention(goal.status, counts),
            };
          }),
        };
      }),
    },
  };
}

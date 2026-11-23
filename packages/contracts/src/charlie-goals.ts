import * as z from "zod";
import { Id } from "./ids.js";

/**
 * Phase 5 draft-only contract. Creating a draft does not dispatch an agent or
 * authorize any tool. Runtime execution is a separate, verified transition.
 */
const GoalKey = z
  .string()
  .min(1)
  .max(128)
  .regex(/^[A-Za-z0-9][A-Za-z0-9:_-]*$/);

export const GoalPlanNodeInputSchema = z
  .strictObject({
    key: GoalKey,
    prompt: z.string().trim().min(1).max(4000),
    dependsOn: z.array(GoalKey).max(256),
    assigneeBotId: GoalKey.optional(),
    verification: z
      .strictObject({
        mode: z.enum(["independent", "owner"]),
        criteria: z.string().trim().min(1).max(1000),
        verifierBotId: GoalKey.optional(),
      })
      .refine(
        (rule) =>
          rule.mode === "independent"
            ? Boolean(rule.verifierBotId)
            : rule.verifierBotId === undefined,
        { message: "Independent verification requires a verifier agent." },
      ),
  })
  .refine(
    (node) =>
      node.verification.mode !== "independent" ||
      !node.assigneeBotId ||
      node.assigneeBotId !== node.verification.verifierBotId,
    {
      message: "A specialist cannot independently verify its own work.",
      path: ["verification", "verifierBotId"],
    },
  );

export const GoalDraftInputSchema = z.strictObject({
  objective: z.string().trim().min(1).max(5000),
  requestKey: GoalKey.max(100),
  maxConcurrent: z.number().int().min(1).max(8).optional(),
  originRunId: GoalKey.optional(),
  nodes: z.array(GoalPlanNodeInputSchema).min(1).max(64),
});
export type GoalDraftContractInput = z.infer<typeof GoalDraftInputSchema>;

export const GoalDraftSummarySchema = z.strictObject({
  id: Id,
  status: z.string(),
  revision: z.number().int(),
  planDigest: z.string().length(64),
  created: z.boolean(),
  nodeCount: z.number().int(),
});

export const GoalDraftNodeSchema = z.strictObject({
  id: Id,
  key: GoalKey,
  prompt: z.string(),
  status: z.string(),
  generation: z.number().int(),
  assigneeBotId: Id.nullable(),
  assigneeName: z.string().nullable(),
  dependsOn: z.array(GoalKey),
  verification: z.unknown(),
  verificationMode: z.string(),
  criteria: z.string(),
  evidence: z.unknown(),
  runId: Id.nullable(),
  runStatus: z.string().nullable(),
  attemptCount: z.number().int().nonnegative(),
});

export const GoalEventSchema = z.strictObject({
  seq: z.number().int().positive(),
  type: z.string(),
  payload: z.unknown(),
  createdAt: z.string(),
});

export const GoalDraftDetailSchema = z.strictObject({
  id: Id,
  objective: z.string(),
  status: z.string(),
  revision: z.number().int(),
  generation: z.number().int(),
  planDigest: z.string().length(64),
  maxConcurrent: z.number().int(),
  createdAt: z.string(),
  updatedAt: z.string(),
  pauseReason: z.string().nullable(),
  events: z.array(GoalEventSchema),
  progress: z
    .strictObject({
      total: z.number().int().nonnegative(),
      verified: z.number().int().nonnegative(),
      awaitingVerification: z.number().int().nonnegative(),
      running: z.number().int().nonnegative(),
      pending: z.number().int().nonnegative(),
      failed: z.number().int().nonnegative(),
      uncertain: z.number().int().nonnegative(),
      cancelled: z.number().int().nonnegative(),
      ready: z.number().int().nonnegative(),
      blocked: z.number().int().nonnegative(),
      validGraph: z.boolean(),
    })
    .optional(),
  nodes: z.array(GoalDraftNodeSchema),
});

export const GoalDraftListSchema = z.strictObject({
  goals: z.array(
    z.strictObject({
      id: Id,
      objective: z.string(),
      status: z.string(),
      revision: z.number().int(),
      updatedAt: z.string(),
    }),
  ),
});

/**
 * Model-facing input for Charlie's durable Goal Fabric. Identity, idempotency,
 * activation and verification mode are server-derived, never model-controlled.
 */
export const GoalCreateToolInputSchema = z.strictObject({
  objective: z.string().trim().min(1).max(5000),
  maxConcurrent: z.number().int().min(1).max(8).optional(),
  nodes: z
    .array(
      z.strictObject({
        key: GoalKey,
        prompt: z.string().trim().min(1).max(4000),
        dependsOn: z.array(GoalKey).max(256),
        assigneeBotId: GoalKey.optional(),
        verificationCriteria: z.string().trim().min(1).max(1000),
      }),
    )
    .min(1)
    .max(64),
});
export type GoalCreateToolInput = z.infer<typeof GoalCreateToolInputSchema>;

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

export const GoalStatusCountsSchema = z.strictObject({
  total: z.number().int().nonnegative(),
  verified: z.number().int().nonnegative(),
  awaitingVerification: z.number().int().nonnegative(),
  running: z.number().int().nonnegative(),
  pending: z.number().int().nonnegative(),
  failed: z.number().int().nonnegative(),
  uncertain: z.number().int().nonnegative(),
  cancelled: z.number().int().nonnegative(),
});

export const GoalProgressSchema = GoalStatusCountsSchema.extend({
  ready: z.number().int().nonnegative(),
  blocked: z.number().int().nonnegative(),
  validGraph: z.boolean(),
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
  progress: GoalProgressSchema.optional(),
  nodes: z.array(GoalDraftNodeSchema),
});

const EvidenceCursor = z.string().min(1).max(200).optional();

/** Bounded continuation for unusually large Runs; verification needs a complete set. */
export const GoalRunEvidenceInputSchema = z.strictObject({
  goalId: Id,
  runId: Id,
  messageCursor: EvidenceCursor,
  effectCursor: EvidenceCursor,
  artifactCursor: EvidenceCursor,
});

/**
 * Read-only, owner-scoped evidence for one goal Run. Only assistant-visible
 * output, allowlisted execution-result summaries, artifact references and
 * effect states are returned: never raw events, tool arguments, hidden
 * reasoning or internal storage keys.
 */
export const GoalRunEvidenceSchema = z.strictObject({
  goalId: Id,
  runId: Id,
  nodeKey: z.string().nullable(),
  generation: z.number().int().positive().nullable(),
  runKind: z.enum(["specialist", "verifier"]),
  status: z.string(),
  botId: Id,
  botName: z.string(),
  startedAt: z.string().nullable(),
  completedAt: z.string().nullable(),
  complete: z.boolean(),
  counts: z.strictObject({
    messages: z.number().int().nonnegative(),
    effects: z.number().int().nonnegative(),
    artifacts: z.number().int().nonnegative(),
  }),
  limits: z.strictObject({
    messages: z.number().int().positive(),
    effects: z.number().int().positive(),
    artifacts: z.number().int().positive(),
    previewBytes: z.number().int().positive(),
    fullViewBytes: z.number().int().positive(),
  }),
  cursors: z.strictObject({
    messages: z.string().nullable(),
    effects: z.string().nullable(),
    artifacts: z.string().nullable(),
  }),
  messages: z.array(
    z.strictObject({
      id: Id,
      role: z.string(),
      seq: z.number().int(),
      createdAt: z.string(),
      text: z.string(),
      textTruncated: z.boolean(),
      toolSteps: z.array(
        z.strictObject({
          label: z.string(),
          count: z.number().int().nonnegative(),
          succeeded: z.number().int().nonnegative().nullable(),
          failed: z.number().int().nonnegative().nullable(),
          stopped: z.number().int().nonnegative().nullable(),
        }),
      ),
      stepsTruncated: z.boolean(),
      blocksTruncated: z.boolean(),
      cardLinesTruncated: z.boolean(),
      contentTruncated: z.boolean(),
      artifactRefs: z.array(
        z.strictObject({
          id: Id,
          name: z.string().nullable(),
          mimeType: z.string().nullable(),
          source: z.string(),
        }),
      ),
    }),
  ),
  effects: z.array(
    z.strictObject({
      id: Id,
      kind: z.string(),
      status: z.string(),
      outcome: z.enum([
        "success",
        "failure",
        "uncertain",
        "executing",
        "denied",
        "nonExecution",
        "pending",
      ]),
      summary: z.string(),
      summaryTruncated: z.boolean(),
      factsTruncated: z.boolean(),
      /** The guard's reason when this row is a legacy desktop-protection refusal. */
      refusalReason: z.string().nullable(),
      /** Bounded, redacted view of the operation; never raw tool arguments. */
      operationSummary: z.string(),
      reconciliation: z.enum(["none", "audited"]),
      /** Binds owner confirmation to the exact inspected evidence. */
      evidenceDigest: z.string().length(64),
    }),
  ),
  artifacts: z.array(
    z.strictObject({
      id: Id,
      name: z.string(),
      mimeType: z.string(),
      size: z.number().int().nonnegative(),
      hash: z.string(),
      createdAt: z.string(),
      previewable: z.boolean(),
      nameTruncated: z.boolean(),
    }),
  ),
});

/**
 * Explicit owner decision for a legacy guard refusal. The digest is the one
 * shown with the inspected evidence; the server recomputes it and refuses if
 * the row changed before confirmation.
 */
export const GoalRefusalReconcileInputSchema = z.strictObject({
  goalId: Id,
  runId: Id,
  effectId: Id,
  evidenceDigest: z.string().length(64),
  note: z.string().trim().min(20).max(2000),
  confirmed: z.literal(true),
});

export const GoalRefusalReconcileSchema = z.strictObject({
  effectId: Id,
  runId: Id,
  reason: z.string(),
  reconciled: z.literal(true),
});

export const GoalArtifactEvidenceInputSchema = z.strictObject({
  goalId: Id,
  runId: Id,
  artifactId: Id,
});

/** Bounded, redacted text preview; no storage key, blob path or credential. */
export const GoalArtifactEvidenceSchema = z.strictObject({
  artifactId: Id,
  name: z.string(),
  mimeType: z.string(),
  size: z.number().int().nonnegative(),
  previewable: z.boolean(),
  truncated: z.boolean(),
  text: z.string(),
});

export const GoalArtifactFullEvidenceInputSchema = z.strictObject({
  goalId: Id,
  runId: Id,
  artifactId: Id,
});

/** Full view is bounded; failure keeps owner verification blocked. */
export const GoalArtifactFullEvidenceSchema = z.strictObject({
  artifactId: Id,
  ok: z.boolean(),
  reason: z.enum(["too_large", "unsupported_encoding", "hash_mismatch"]).nullable(),
  bytes: z.number().int().nonnegative(),
  maxBytes: z.number().int().positive(),
  text: z.string(),
});

export const GoalDraftListSchema = z.strictObject({
  goals: z.array(
    z.strictObject({
      id: Id,
      objective: z.string(),
      status: z.string(),
      revision: z.number().int(),
      updatedAt: z.string(),
      progress: GoalStatusCountsSchema.optional(),
      /** True when a task needs owner attention or a goal halted on uncertain work. */
      needsAttention: z.boolean().optional(),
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

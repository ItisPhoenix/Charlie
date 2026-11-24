import { createHash } from "node:crypto";
import type { EffectExecution } from "@rakazo/core";
import { desktopProtectionRefusalReason, effectExecution, guardedOperation } from "@rakazo/core";
import { isOwnerRole } from "./billing.js";
import {
  effectEvidenceDigest,
  NON_EXECUTION_RECONCILED_EVENT,
  parseReconciliation,
  reconciliationMatches,
  storedOperationDigest,
} from "./charlie-goal-refusal.js";
import type { Prisma, PrismaClient } from "./client.js";
import { runAsTenant } from "./row-security.js";
import { IsolationError } from "./scope.js";

const MAX_TEXT = 8_000;
const MAX_SUMMARY = 1_200;
const MAX_STEPS = 100;
const MAX_BLOCKS = 100;
const MAX_CARD_LINES = 40;

export const GOAL_EVIDENCE_PAGE_SIZE = 100;
export const GOAL_EVIDENCE_ARTIFACT_PAGE_SIZE = 50;
export const GOAL_ARTIFACT_PREVIEW_BYTES = 64 * 1024;
/** Explicit full-view resource policy; larger artifacts are never silently downloaded. */
export const GOAL_ARTIFACT_FULL_VIEW_BYTES = 256 * 1024;

/** A client may read older evidence, but an incomplete set can never be attested. */
export const GOAL_EVIDENCE_INCOMPLETE_ERROR =
  "Run evidence is incomplete or truncated. The first page supports at most 100 messages, 100 effects and 50 artifacts; inspect the complete set before verification.";

export class GoalEvidenceIncompleteError extends Error {
  constructor(message: string = GOAL_EVIDENCE_INCOMPLETE_ERROR) {
    super(message);
    this.name = "GoalEvidenceIncompleteError";
  }
}

const EFFECT_DETAIL_KEYS = [
  "summary",
  "message",
  "text",
  "error",
  "reason",
  "detail",
  "description",
  "note",
] as const;

const EFFECT_FACT_KEYS = [
  "name",
  "artifactId",
  "count",
  "size",
  "ok",
  "written",
  "submitted",
  "connected",
  "dismissed",
] as const;

type DbClient = PrismaClient | Prisma.TransactionClient;
type Scope = { spaceId: string; userId: string };

/**
 * Evidence strings are assistant-visible output, never a raw transcript dump.
 * Pattern scrubbing is defence in depth: allowlisted field readers below avoid
 * secret-bearing fields such as ask answers, tool arguments and raw blocks.
 */
export function scrubEvidenceText(value: unknown): string {
  if (typeof value !== "string") return "";
  return value
    .replace(
      /-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----/g,
      "[redacted]",
    )
    .replace(/\b(?:sk|sk-proj)-[A-Za-z0-9_-]{8,}/g, "[redacted]")
    .replace(/\bgh[pousr]_[A-Za-z0-9]{16,}/g, "[redacted]")
    .replace(/\bxox[baprs]-[A-Za-z0-9-]{10,}/g, "[redacted]")
    .replace(/\bAKIA[0-9A-Z]{16}/g, "[redacted]")
    .replace(/\bBearer\s+[A-Za-z0-9._~+/=-]{8,}/gi, "Bearer [redacted]")
    .replace(
      /([?&](?:token|api[_-]?key|key|secret|password|passwd|signature|sig)=)[^&#\s]+/gi,
      "$1[redacted]",
    )
    .replace(
      /\b(api[_-]?key|access[_-]?token|refresh[_-]?token|token|secret|password|passwd|signature)\s*[=:]\s*[^\s,;"']+/gi,
      "$1=[redacted]",
    )
    .replace(/\/\/[^/\s:@]+:[^/\s@]+@/g, "//[redacted]@");
}

function boundedText(value: unknown, limit: number) {
  const text = scrubEvidenceText(value).slice(0, limit);
  return { text, truncated: scrubEvidenceText(value).length > limit };
}

function record(value: unknown): value is Record<string, unknown> {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

function boundedNumber(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) && value >= 0
    ? Math.floor(value)
    : null;
}

type EvidenceBlock = {
  text: string;
  textTruncated: boolean;
  toolSteps: Array<{
    label: string;
    count: number;
    succeeded: number | null;
    failed: number | null;
    stopped: number | null;
  }>;
  stepsTruncated: boolean;
  blocksTruncated: boolean;
  cardLinesTruncated: boolean;
  contentTruncated: boolean;
  artifactRefs: Array<{ id: string; name: string | null; mimeType: string | null; source: string }>;
};

const emptyBlock = (): EvidenceBlock => ({
  text: "",
  textTruncated: false,
  toolSteps: [],
  stepsTruncated: false,
  blocksTruncated: false,
  cardLinesTruncated: false,
  contentTruncated: false,
  artifactRefs: [],
});

/** Read only assistant-visible block fields; never echo raw blocks, answers or tool arguments. */
export function goalEvidenceBlocks(blocks: unknown): EvidenceBlock {
  const output = emptyBlock();
  if (!Array.isArray(blocks)) return output;
  const blocksTruncated = blocks.length > MAX_BLOCKS;
  for (const block of blocks.slice(0, MAX_BLOCKS)) {
    if (!record(block)) continue;
    switch (block.kind) {
      case "text":
      case "meta":
      case "progress": {
        output.text = `${output.text}${output.text ? "\n" : ""}${scrubEvidenceText(block.text)}`;
        break;
      }
      case "card": {
        if (Array.isArray(block.lines)) {
          if (block.lines.length > MAX_CARD_LINES) output.cardLinesTruncated = true;
          for (const line of block.lines.slice(0, MAX_CARD_LINES)) {
            if (!record(line)) continue;
            output.text = `${output.text}${output.text ? "\n" : ""}${scrubEvidenceText(
              `${String(line.k ?? "")}: ${String(line.v ?? "")}`,
            )}`;
          }
        }
        break;
      }
      case "subagent": {
        for (const field of ["name", "task", "result"]) {
          if (typeof block[field] === "string") {
            output.text = `${output.text}${output.text ? "\n" : ""}${scrubEvidenceText(
              block[field],
            )}`;
          }
        }
        break;
      }
      case "steps": {
        if (!Array.isArray(block.steps)) break;
        if (block.steps.length > MAX_STEPS) output.stepsTruncated = true;
        for (const step of block.steps.slice(0, MAX_STEPS)) {
          if (!record(step) || typeof step.label !== "string") continue;
          const outcomes = record(step.outcomes) ? step.outcomes : {};
          const label = boundedText(step.label, 500);
          if (label.truncated) output.contentTruncated = true;
          output.toolSteps.push({
            label: label.text,
            count: boundedNumber(step.count) ?? 0,
            succeeded: boundedNumber(outcomes.succeeded),
            failed: boundedNumber(outcomes.failed),
            stopped: boundedNumber(outcomes.stopped),
          });
        }
        break;
      }
      case "file":
      case "image": {
        if (typeof block.artifactId === "string") {
          const name = boundedText(block.name, 300);
          const mimeType = boundedText(block.mimeType, 100);
          if (name.truncated || mimeType.truncated) output.contentTruncated = true;
          output.artifactRefs.push({
            id: block.artifactId,
            name: typeof block.name === "string" ? name.text : null,
            mimeType: typeof block.mimeType === "string" ? mimeType.text : null,
            source: "message",
          });
        }
        break;
      }
      case "page": {
        if (typeof block.pageId === "string") {
          const title = boundedText(block.title, 300);
          if (title.truncated) output.contentTruncated = true;
          output.artifactRefs.push({
            id: block.pageId,
            name: typeof block.title === "string" ? title.text : null,
            mimeType: "page",
            source: "message",
          });
        }
        break;
      }
      default:
        break;
    }
  }
  const text = scrubEvidenceText(output.text);
  output.text = text.slice(0, MAX_TEXT);
  output.textTruncated = text.length > MAX_TEXT;
  output.blocksTruncated = blocksTruncated;
  output.contentTruncated =
    output.textTruncated ||
    output.stepsTruncated ||
    output.blocksTruncated ||
    output.cardLinesTruncated ||
    output.contentTruncated;
  return output;
}

export type EffectPresentation = {
  outcome: EffectExecution | "executing" | "denied";
  summary: string;
  summaryTruncated: boolean;
  /** A truncation was applied to an individual fact; verification digests record it. */
  factsTruncated: boolean;
  /** The guard's own reason when this row records a legacy refusal. */
  refusalReason: string | null;
  /** Allowlisted structural view of the operation, never its raw arguments. */
  operationSummary: string;
};

/** Only these command names are ever named in an owner-facing summary. */
const SHELL_STRUCTURES = new Set([
  "kill",
  "pkill",
  "killall",
  "xkill",
  "systemctl",
  "service",
  "rm",
  "source",
  ".",
  "eval",
  "bash",
  "sh",
  "python",
  "python3",
  "tee",
  "cat",
  "mv",
  "cp",
]);

/**
 * A fixed set of descriptions derived from the stored operation's shape. Raw
 * shell arguments, paths and credential values are never returned: the owner
 * gets the guard's own reason plus this structural category to inspect.
 */
export function describeOperation(kind: string, request: unknown): string {
  const operation = guardedOperation(kind, request);
  if (operation === undefined) return "No stored operation is available for inspection.";
  if (kind === "shell") {
    const verb = (operation.trim().split(/[\s;&|]+/)[0] ?? "").split("/").pop() ?? "";
    return SHELL_STRUCTURES.has(verb)
      ? `shell · ${verb} command`
      : "shell · command structure withheld";
  }
  if (kind === "write_file") {
    const target = operation.toLowerCase();
    if (target.includes("activate")) return "file write · activation script";
    if (target.includes("browser-profiles")) return "file write · browser profile path";
    if (/\.x\d+-lock/.test(target)) return "file write · display lock path";
    return "file write · path withheld";
  }
  return "operation structure withheld";
}

/**
 * Only allowlisted result scalars are shown. Presentation uses the same strict
 * classifier as recovery: missing or malformed outcomes never read as success.
 */
export function summarizeEffectResult(
  result: unknown,
  status: string,
  operation?: { kind: string; request: unknown },
): EffectPresentation {
  let outcome: EffectPresentation["outcome"];
  if (status === "denied") outcome = "denied";
  else if (status === "executing" || status === "approved" || status === "intended")
    outcome = "executing";
  else if (status === "uncertain") outcome = "uncertain";
  else if (status === "failed" || status === "error") outcome = "failure";
  else outcome = effectExecution({ status, result });

  let detail = "";
  const facts: string[] = [];
  let factsTruncated = false;
  if (typeof result === "string") {
    detail = scrubEvidenceText(result);
  } else if (record(result)) {
    for (const key of EFFECT_DETAIL_KEYS) {
      if (detail) break;
      if (typeof result[key] === "string") detail = scrubEvidenceText(result[key]);
    }
    for (const key of EFFECT_FACT_KEYS) {
      const value = result[key];
      if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") {
        const raw = String(value);
        if (raw.length > 120) factsTruncated = true;
        facts.push(scrubEvidenceText(raw).slice(0, 120));
      }
    }
  }
  const raw = facts.length
    ? `${detail}${detail ? " " : ""}(${facts.join(" · ")})`
    : detail || "No execution detail recorded";
  const refusalReason = record(result) ? desktopProtectionRefusalReason(result.error) : undefined;
  return {
    outcome,
    summary: raw.slice(0, MAX_SUMMARY),
    summaryTruncated: raw.length > MAX_SUMMARY,
    factsTruncated,
    refusalReason: refusalReason ? scrubEvidenceText(refusalReason).slice(0, 120) : null,
    operationSummary: operation
      ? describeOperation(operation.kind, operation.request)
      : "Operation details unavailable.",
  };
}

async function loadGoalEvidenceContext(
  client: DbClient,
  actor: Scope,
  goalId: string,
  runId: string,
) {
  if (
    !/^[A-Za-z0-9][A-Za-z0-9:_-]{0,127}$/.test(goalId) ||
    !/^[A-Za-z0-9][A-Za-z0-9:_-]{0,127}$/.test(runId)
  ) {
    throw new IsolationError();
  }
  const member = await client.spaceMember.findFirst({
    where: { spaceId: actor.spaceId, userId: actor.userId, space: { deletingAt: null } },
    select: { role: true },
  });
  if (!member || !isOwnerRole(member.role)) throw new IsolationError();
  const goal = await client.charlieGoal.findFirst({
    where: { id: goalId, spaceId: actor.spaceId, userId: actor.userId },
    select: { id: true, nodes: { select: { runId: true, evidence: true } } },
  });
  if (!goal) throw new IsolationError();
  const run = await client.run.findFirst({
    where: { id: runId, spaceId: actor.spaceId, userId: actor.userId },
    select: {
      id: true,
      botId: true,
      bot: { select: { name: true } },
      threadId: true,
      status: true,
      clientNonce: true,
      startedAt: true,
      completedAt: true,
    },
  });
  if (!run) throw new IsolationError();

  const nonce = run.clientNonce ?? "";
  const nonceMatch = /^charlie-(goal|verify):([^:]+):(.+):g(\d+)$/.exec(nonce);
  const referencedByNode = goal.nodes.some((node) => {
    if (node.runId === run.id) return true;
    if (!record(node.evidence)) return false;
    return node.evidence.runId === run.id || node.evidence.previousRunId === run.id;
  });
  if (!referencedByNode && (!nonceMatch || nonceMatch[2] !== goalId)) throw new IsolationError();

  return { goal, run, nonceMatch };
}

async function loadEvidencePages(
  client: DbClient,
  actor: Scope,
  goalId: string,
  run: { id: string; threadId: string },
  cursors: { messages?: string; effects?: string; artifacts?: string },
) {
  // A cursor must name a row in this Run; never reuse a stale cursor from an
  // exhausted stream or another Run.
  const validateCursor = (cursor: string | undefined) => {
    if (cursor && !/^[A-Za-z0-9][A-Za-z0-9:_-]{0,127}$/.test(cursor)) throw new IsolationError();
  };
  validateCursor(cursors.messages);
  validateCursor(cursors.effects);
  validateCursor(cursors.artifacts);
  const [validMessages, validEffects, validArtifacts] = await Promise.all([
    cursors.messages
      ? client.message.count({
          where: { id: cursors.messages, runId: run.id, threadId: run.threadId },
        })
      : Promise.resolve(0),
    cursors.effects
      ? client.externalEffect.count({
          where: { id: cursors.effects, runId: run.id, spaceId: actor.spaceId },
        })
      : Promise.resolve(0),
    cursors.artifacts
      ? client.artifact.count({
          where: {
            id: cursors.artifacts,
            runId: run.id,
            spaceId: actor.spaceId,
            userId: actor.userId,
          },
        })
      : Promise.resolve(0),
  ]);
  if (
    (cursors.messages && validMessages !== 1) ||
    (cursors.effects && validEffects !== 1) ||
    (cursors.artifacts && validArtifacts !== 1)
  ) {
    throw new IsolationError();
  }

  // An initial request reads every stream from its start. A continuation only
  // reads streams whose cursor was supplied; streams without one are exhausted
  // and must not be queried again, or their newest rows would repeat.
  const continuation = Boolean(cursors.messages || cursors.effects || cursors.artifacts);
  const skipMessages = continuation && !cursors.messages;
  const skipEffects = continuation && !cursors.effects;
  const skipArtifacts = continuation && !cursors.artifacts;
  const [rawMessages, rawEffects, rawArtifacts, messageTotal, effectTotal, artifactTotal] =
    await Promise.all([
      skipMessages
        ? Promise.resolve([] as never[])
        : client.message.findMany({
            where: { runId: run.id, threadId: run.threadId },
            orderBy: [{ seq: "desc" }],
            take: GOAL_EVIDENCE_PAGE_SIZE + 1,
            ...(cursors.messages ? { cursor: { id: cursors.messages }, skip: 1 } : {}),
            select: { id: true, role: true, seq: true, createdAt: true, blocks: true },
          }),
      skipEffects
        ? Promise.resolve([] as never[])
        : client.externalEffect.findMany({
            where: { runId: run.id, spaceId: actor.spaceId },
            orderBy: [{ createdAt: "desc" }, { id: "desc" }],
            take: GOAL_EVIDENCE_PAGE_SIZE + 1,
            ...(cursors.effects ? { cursor: { id: cursors.effects }, skip: 1 } : {}),
            select: {
              id: true,
              runId: true,
              kind: true,
              status: true,
              request: true,
              result: true,
            },
          }),
      skipArtifacts
        ? Promise.resolve([] as never[])
        : client.artifact.findMany({
            where: { runId: run.id, spaceId: actor.spaceId, userId: actor.userId },
            orderBy: [{ createdAt: "desc" }, { id: "desc" }],
            take: GOAL_EVIDENCE_ARTIFACT_PAGE_SIZE + 1,
            ...(cursors.artifacts ? { cursor: { id: cursors.artifacts }, skip: 1 } : {}),
            select: {
              id: true,
              name: true,
              mimeType: true,
              size: true,
              hash: true,
              createdAt: true,
            },
          }),
      // Totals always describe the whole Run, never the current page.
      client.message.count({ where: { runId: run.id, threadId: run.threadId } }),
      client.externalEffect.count({ where: { runId: run.id, spaceId: actor.spaceId } }),
      client.artifact.count({
        where: { runId: run.id, spaceId: actor.spaceId, userId: actor.userId },
      }),
    ]);
  const reconciliationEvents = await client.charlieGoalEvent.findMany({
    where: { goalId, type: NON_EXECUTION_RECONCILED_EVENT },
    select: { payload: true },
  });
  const reconciliationRecords = reconciliationEvents
    .map((event) => parseReconciliation(event.payload))
    .filter((item): item is NonNullable<typeof item> => Boolean(item));

  const messages = rawMessages.slice(0, GOAL_EVIDENCE_PAGE_SIZE).reverse();
  const effects = rawEffects.slice(0, GOAL_EVIDENCE_PAGE_SIZE).reverse();
  const artifacts = rawArtifacts.slice(0, GOAL_EVIDENCE_ARTIFACT_PAGE_SIZE).reverse();

  const messageItems = messages.map((message) => {
    const evidence = goalEvidenceBlocks(message.blocks);
    return {
      id: message.id,
      role: message.role,
      seq: message.seq,
      createdAt: message.createdAt.toISOString(),
      text: evidence.text,
      textTruncated: evidence.textTruncated,
      toolSteps: evidence.toolSteps,
      stepsTruncated: evidence.stepsTruncated,
      blocksTruncated: evidence.blocksTruncated,
      cardLinesTruncated: evidence.cardLinesTruncated,
      contentTruncated: evidence.contentTruncated,
      artifactRefs: evidence.artifactRefs,
    };
  });
  const effectItems = effects.map((effect) => {
    // Status comes from records that still match the current operation and
    // result; a stale record never reads as reconciled.
    const reconciliation = reconciliationRecords.some((item) => reconciliationMatches(item, effect))
      ? ("audited" as const)
      : ("none" as const);
    const operationDigest = storedOperationDigest(effect.kind, effect.request);
    return {
      id: effect.id,
      kind: effect.kind,
      status: effect.status,
      ...summarizeEffectResult(effect.result, effect.status, {
        kind: effect.kind,
        request: effect.request,
      }),
      reconciliation,
      evidenceDigest: effectEvidenceDigest({
        goalId,
        runId: run.id,
        effectId: effect.id,
        kind: effect.kind,
        status: effect.status,
        operationDigest,
        result: effect.result,
        reconciliation,
      }),
    };
  });
  const artifactItems = artifacts.map((artifact) => {
    const name = boundedText(artifact.name, 300);
    const mimeType = boundedText(artifact.mimeType, 100);
    return {
      id: artifact.id,
      name: name.text,
      nameTruncated: name.truncated || mimeType.truncated,
      mimeType: mimeType.text,
      size: artifact.size,
      hash: artifact.hash,
      createdAt: artifact.createdAt.toISOString(),
      previewable: previewableArtifact(artifact.mimeType),
    };
  });

  const truncated =
    messageItems.some((item) => item.contentTruncated) ||
    effectItems.some((item) => item.summaryTruncated || item.factsTruncated) ||
    artifactItems.some((item) => item.nameTruncated);
  const hasMoreMessages = rawMessages.length > GOAL_EVIDENCE_PAGE_SIZE;
  const hasMoreEffects = rawEffects.length > GOAL_EVIDENCE_PAGE_SIZE;
  const hasMoreArtifacts = rawArtifacts.length > GOAL_EVIDENCE_ARTIFACT_PAGE_SIZE;
  const hasMore = hasMoreMessages || hasMoreEffects || hasMoreArtifacts;

  return {
    messages: messageItems,
    effects: effectItems,
    artifacts: artifactItems,
    counts: { messages: messageTotal, effects: effectTotal, artifacts: artifactTotal },
    cursors: {
      messages: hasMoreMessages ? (messages[0]?.id ?? null) : null,
      effects: hasMoreEffects ? (effects[0]?.id ?? null) : null,
      artifacts: hasMoreArtifacts ? (artifacts[0]?.id ?? null) : null,
    },
    limits: {
      messages: GOAL_EVIDENCE_PAGE_SIZE,
      effects: GOAL_EVIDENCE_PAGE_SIZE,
      artifacts: GOAL_EVIDENCE_ARTIFACT_PAGE_SIZE,
      previewBytes: GOAL_ARTIFACT_PREVIEW_BYTES,
      fullViewBytes: GOAL_ARTIFACT_FULL_VIEW_BYTES,
    },
    complete: !hasMore && !truncated,
  };
}

/** Bounded, redacted UTF-8 preview. `truncated` is always explicit, never silent. */
export function buildArtifactPreview(
  bytes: Uint8Array,
  limit = GOAL_ARTIFACT_PREVIEW_BYTES,
): { text: string; truncated: boolean; ok: boolean } {
  const truncated = bytes.byteLength > limit;
  const prefix = bytes.subarray(0, limit);
  const unavailable = (): { text: string; truncated: boolean; ok: boolean } => ({
    text: "Preview is not available for this file's encoding.",
    truncated,
    ok: false,
  });

  // Validate a bounded window that includes up to four bytes after the prefix.
  // A streaming decode accepts an incomplete trailing sequence but still throws
  // on genuinely invalid bytes, so a valid multi-byte character split by the
  // preview boundary cannot be confused with corrupt input. The bytes after the
  // window are never read for the preview.
  try {
    new TextDecoder("utf-8", { fatal: true }).decode(
      bytes.subarray(0, Math.min(bytes.byteLength, limit + 4)),
      { stream: true },
    );
  } catch {
    return unavailable();
  }

  if (!truncated) {
    // Nothing was cut, so there is no boundary to repair. An incomplete or
    // invalid sequence here means the file itself is not valid UTF-8.
    try {
      return {
        text: scrubEvidenceText(new TextDecoder("utf-8", { fatal: true }).decode(prefix)),
        truncated: false,
        ok: true,
      };
    } catch {
      return unavailable();
    }
  }

  // The prefix was cut at the byte limit. Drop at most three trailing bytes so
  // a legal split code point is decoded, while `truncated` stays explicit.
  for (let drop = 0; drop <= 3 && drop < prefix.byteLength; drop += 1) {
    try {
      const text = new TextDecoder("utf-8", { fatal: true }).decode(
        prefix.subarray(0, prefix.byteLength - drop),
      );
      return { text: scrubEvidenceText(text), truncated: true, ok: true };
    } catch {}
  }
  return unavailable();
}

/** Enforced before any full artifact bytes are fetched or decoded. */
export function canInspectFullArtifact(size: number): boolean {
  return Number.isFinite(size) && size >= 0 && size <= GOAL_ARTIFACT_FULL_VIEW_BYTES;
}

function previewableArtifact(mimeType: string): boolean {
  const normalized = mimeType.toLowerCase().split(";")[0]?.trim() ?? "";
  return (
    normalized === "text/plain" ||
    normalized === "text/markdown" ||
    normalized === "text/csv" ||
    normalized === "application/json" ||
    normalized === "application/xml" ||
    normalized === "text/xml" ||
    normalized.startsWith("text/")
  );
}

export type GoalRunEvidence =
  ReturnType<typeof readGoalRunEvidence> extends Promise<infer T> ? T : never;

/**
 * Owner-only, read-only view of the persisted evidence behind one goal Run.
 * Only the authenticated owner of the goal and Run can read it; nothing here
 * grants execution permission or exposes raw events, secrets or hidden reasoning.
 */
export async function readGoalRunEvidence(
  prisma: PrismaClient,
  actor: Scope,
  goalId: string,
  runId: string,
  cursors: { messages?: string; effects?: string; artifacts?: string } = {},
) {
  return runAsTenant(actor, async () => {
    const { goal, run, nonceMatch } = await loadGoalEvidenceContext(prisma, actor, goalId, runId);
    const pages = await loadEvidencePages(prisma, actor, goalId, run, cursors);
    const generation = nonceMatch ? Number(nonceMatch[4]) : null;
    return {
      goalId: goal.id,
      runId: run.id,
      nodeKey: nonceMatch ? (nonceMatch[3] ?? null) : null,
      generation: generation !== null && Number.isSafeInteger(generation) ? generation : null,
      runKind: (nonceMatch?.[1] === "verify" ? "verifier" : "specialist") as
        | "verifier"
        | "specialist",
      status: run.status,
      botId: run.botId,
      botName: run.bot.name,
      startedAt: run.startedAt?.toISOString() ?? null,
      completedAt: run.completedAt?.toISOString() ?? null,
      ...pages,
    };
  });
}

/** Deterministic digest over the evidence pages, so review binds to their version. */
export function goalEvidencePagesDigest(pages: {
  messages: Array<{
    id: string;
    role: string;
    text: string;
    textTruncated: boolean;
    toolSteps: Array<{
      label: string;
      count: number;
      succeeded: number | null;
      failed: number | null;
      stopped: number | null;
    }>;
    stepsTruncated: boolean;
    blocksTruncated: boolean;
    cardLinesTruncated: boolean;
    contentTruncated: boolean;
    artifactRefs: Array<{
      id: string;
      name: string | null;
      mimeType: string | null;
      source: string;
    }>;
    createdAt: string;
  }>;
  effects: Array<{
    id: string;
    kind: string;
    status: string;
    outcome: string;
    summary: string;
    summaryTruncated: boolean;
    factsTruncated: boolean;
  }>;
  artifacts: Array<{
    id: string;
    name: string;
    nameTruncated: boolean;
    mimeType: string;
    size: number;
    hash: string;
    createdAt: string;
    previewable: boolean;
  }>;
}): string {
  return createHash("sha256")
    .update(
      JSON.stringify({
        messages: pages.messages.map((message) => ({
          id: message.id,
          role: message.role,
          text: message.text,
          textTruncated: message.textTruncated,
          toolSteps: message.toolSteps,
          stepsTruncated: message.stepsTruncated,
          blocksTruncated: message.blocksTruncated,
          cardLinesTruncated: message.cardLinesTruncated,
          contentTruncated: message.contentTruncated,
          artifactRefs: message.artifactRefs,
          createdAt: message.createdAt,
        })),
        effects: pages.effects.map((effect) => ({
          id: effect.id,
          kind: effect.kind,
          status: effect.status,
          outcome: effect.outcome,
          summary: effect.summary,
          summaryTruncated: effect.summaryTruncated,
          factsTruncated: effect.factsTruncated,
        })),
        artifacts: pages.artifacts.map((artifact) => ({
          id: artifact.id,
          name: artifact.name,
          nameTruncated: artifact.nameTruncated,
          mimeType: artifact.mimeType,
          size: artifact.size,
          hash: artifact.hash,
          createdAt: artifact.createdAt,
          previewable: artifact.previewable,
        })),
      }),
    )
    .digest("hex");
}

/** Owner-only record that the full view of an artifact was opened. Idempotent. */
export function recordGoalArtifactInspection(
  client: DbClient,
  actor: Scope,
  input: { goalId: string; runId: string; artifactId: string; evidencePagesDigest: string },
): Promise<void> {
  return runAsTenant(actor, async () => {
    // Same owner/goal/run/artifact binding as the preview path, so an
    // inspection row can never be minted for evidence that is not owned
    // by this Space+Run+artifact from this authenticated owner.
    await readGoalArtifactIdentity(client, actor, input.goalId, input.runId, input.artifactId);
    const scopeKey = {
      spaceId: actor.spaceId,
      userId: actor.userId,
      goalId: input.goalId,
      runId: input.runId,
      artifactId: input.artifactId,
    };
    const latest = await client.charlieGoalArtifactInspection.findFirst({
      where: scopeKey,
      orderBy: [{ inspectedAt: "desc" }, { id: "desc" }],
      select: { evidencePagesDigest: true },
    });
    // Idempotent when the evidence pages are unchanged; a fresh record is
    // appended when the evidence changed so history stays intact.
    if (latest?.evidencePagesDigest === input.evidencePagesDigest) return;
    try {
      // The table is append-only for the app role: insert, never update.
      await client.charlieGoalArtifactInspection.create({
        data: { ...scopeKey, evidencePagesDigest: input.evidencePagesDigest },
      });
    } catch (cause) {
      // A concurrent replay recorded the same inspection or a newer one first.
      if (
        typeof cause !== "object" ||
        cause === null ||
        !("code" in cause) ||
        (cause as { code: string }).code !== "P2002"
      ) {
        throw cause;
      }
    }
  });
}

/**
 * Server-side enforcement behind ownerReview: verification is impossible while
 * the reviewed Run's evidence is incomplete, while an artifact cannot be
 * inspected within the supported size limits, or while an artifact whose
 * preview was truncated was not opened by its owner via the full view.
 */
export async function assertGoalArtifactInspections(
  client: DbClient,
  actor: Scope,
  goalId: string,
  runId: string,
): Promise<{ evidencePagesDigest: string }> {
  const { run } = await loadGoalEvidenceContext(client, actor, goalId, runId);
  const pages = await loadEvidencePages(client, actor, goalId, run, {});
  const evidencePagesDigest = goalEvidencePagesDigest(pages);
  if (!pages.complete) throw new GoalEvidenceIncompleteError();
  for (const artifact of pages.artifacts) {
    // Explicitly reject artifacts that cannot be inspected within the
    // supported limits at review time; the full view refuses the same files.
    if (artifact.size > GOAL_ARTIFACT_FULL_VIEW_BYTES) {
      throw new GoalEvidenceIncompleteError(
        `Artifact "${artifact.name}" cannot be inspected within the supported size limits; full inspection is unavailable.`,
      );
    }
  }
  const needsInspection = pages.artifacts.filter(
    (artifact) => artifact.previewable && artifact.size > GOAL_ARTIFACT_PREVIEW_BYTES,
  );
  for (const artifact of needsInspection) {
    // Match the record directly against the current evidence digest: an older
    // record (from a previous evidence version) does not unlock verification.
    const record = await client.charlieGoalArtifactInspection.findFirst({
      where: {
        spaceId: actor.spaceId,
        userId: actor.userId,
        goalId,
        runId,
        artifactId: artifact.id,
        evidencePagesDigest,
      },
      select: { evidencePagesDigest: true },
    });
    // The record proves the owner opened the full view for this exact evidence version.
    if (!record) {
      throw new GoalEvidenceIncompleteError(
        `Artifact "${artifact.name}" still requires full inspection before verification.`,
      );
    }
  }
  return { evidencePagesDigest };
}

/** Fatal UTF-8 decode of full artifacts through the same redaction policy as previews. */
export function decodeGoalArtifactText(bytes: Uint8Array): { text: string; ok: boolean } {
  try {
    return {
      text: scrubEvidenceText(new TextDecoder("utf-8", { fatal: true }).decode(bytes)),
      ok: true,
    };
  } catch {
    return { text: "", ok: false };
  }
}

/** Verification requires the whole evidence set to be inspectable in one pass. */
export async function assertGoalEvidenceComplete(
  client: DbClient,
  actor: Scope,
  goalId: string,
  runId: string,
): Promise<void> {
  const { run } = await loadGoalEvidenceContext(client, actor, goalId, runId);
  const pages = await loadEvidencePages(client, actor, goalId, run, {});
  if (!pages.complete) throw new GoalEvidenceIncompleteError();
}

/** Verify owner, Space, goal Run and artifact association before any preview is served. */
export async function readGoalArtifactIdentity(
  prisma: DbClient,
  actor: Scope,
  goalId: string,
  runId: string,
  artifactId: string,
) {
  if (!/^[A-Za-z0-9][A-Za-z0-9:_-]{0,127}$/.test(artifactId)) throw new IsolationError();
  return runAsTenant(actor, async () => {
    const { run } = await loadGoalEvidenceContext(prisma, actor, goalId, runId);
    const artifact = await prisma.artifact.findFirst({
      where: {
        id: artifactId,
        runId: run.id,
        spaceId: actor.spaceId,
        userId: actor.userId,
      },
      select: { id: true, name: true, mimeType: true, size: true, hash: true, createdAt: true },
    });
    if (!artifact) throw new IsolationError();
    return {
      id: artifact.id,
      name: boundedText(artifact.name, 300).text,
      mimeType: artifact.mimeType.slice(0, 100),
      size: artifact.size,
      hash: artifact.hash,
      createdAt: artifact.createdAt.toISOString(),
      previewable: previewableArtifact(artifact.mimeType),
    };
  });
}

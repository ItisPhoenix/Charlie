import { createHash } from "node:crypto";
import {
  desktopProtectionGuardMessage,
  desktopProtectionRefusalReason,
  guardedOperation,
  hasUncertainEffectResult,
} from "@rakazo/core";

/** Append-only goal event that records an audited legacy-refusal decision. */
export const NON_EXECUTION_RECONCILED_EVENT = "goal.effect.non_execution_reconciled";

export type ReconciliationRecord = {
  effectId: string;
  runId: string;
  reason: string;
  message: string;
  operationDigest: string;
  resultDigest: string;
  note: string;
  reconciledBy: string;
  reconciledAt: string;
};

function record(value: unknown): Record<string, unknown> | undefined {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : undefined;
}

/** Only a fully formed, canonical reconciliation event counts as proof. */
export function parseReconciliation(payload: unknown): ReconciliationRecord | undefined {
  const p = record(payload);
  if (!p) return undefined;
  const fields = [
    p.effectId,
    p.runId,
    p.reason,
    p.message,
    p.operationDigest,
    p.resultDigest,
    p.note,
    p.reconciledBy,
    p.reconciledAt,
  ];
  if (fields.some((field) => typeof field !== "string" || field.length === 0)) return undefined;
  if (!/^[0-9a-f]{64}$/.test(p.operationDigest as string)) return undefined;
  if (!/^[0-9a-f]{64}$/.test(p.resultDigest as string)) return undefined;
  if (desktopProtectionGuardMessage(p.reason as string) !== p.message) return undefined;
  if (Number.isNaN(Date.parse(p.reconciledAt as string))) return undefined;
  return p as unknown as ReconciliationRecord;
}

/** The digest of the stored operation the guard refused, when there is one. */
export function storedOperationDigest(kind: string, request: unknown): string | undefined {
  const operation = guardedOperation(kind, request);
  return operation ? createHash("sha256").update(operation).digest("hex") : undefined;
}

/**
 * An audited decision only applies to the exact effect it inspected. A changed
 * operation, result, status or run makes the record stale and fail-closed.
 */
export function reconciliationMatches(
  reconciliation: ReconciliationRecord | undefined,
  effect: {
    id: string;
    runId: string;
    status: string;
    kind: string;
    request: unknown;
    result: unknown;
  },
): boolean {
  if (!reconciliation || effect.status !== "completed") return false;
  if (reconciliation.effectId !== effect.id || reconciliation.runId !== effect.runId) return false;
  if (hasUncertainEffectResult(effect.result)) return false;
  const result = record(effect.result);
  return (
    typeof result?.error === "string" &&
    result.error === reconciliation.message &&
    desktopProtectionRefusalReason(result.error) === reconciliation.reason &&
    storedOperationDigest(effect.kind, effect.request) === reconciliation.operationDigest &&
    resultDigest(effect.result) === reconciliation.resultDigest
  );
}

/** Deterministic JSON for the evidence digest, without trusting result shape. */
function canonical(value: unknown): string | undefined {
  if (value === null || typeof value !== "object") {
    if (typeof value === "undefined" || typeof value === "function" || typeof value === "bigint") {
      return undefined;
    }
    return JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    const items = value.map(canonical);
    return items.some((item) => item === undefined) ? undefined : `[${items.join(",")}]`;
  }
  const entries = Object.entries(value as Record<string, unknown>);
  const parts: string[] = [];
  for (const [key, item] of entries.sort(([a], [b]) => a.localeCompare(b))) {
    const encoded = canonical(item);
    if (encoded === undefined) return undefined;
    parts.push(`${JSON.stringify(key)}:${encoded}`);
  }
  return `{${parts.join(",")}}`;
}

/** Canonical hash of the stored result, recorded with an audited decision. */
export function resultDigest(result: unknown): string {
  return createHash("sha256")
    .update(canonical(result) ?? '"<unrepresentable>"')
    .digest("hex");
}

/**
 * The digest an owner inspects and confirms. It binds the confirmation to the
 * exact goal, run, effect, ledger status, stored operation, result and
 * reconciliation state.
 */
export function effectEvidenceDigest(input: {
  goalId: string;
  runId: string;
  effectId: string;
  kind: string;
  status: string;
  operationDigest: string | undefined;
  result: unknown;
  reconciliation: "none" | "audited";
}): string {
  const result = canonical(input.result) ?? '"<unrepresentable>"';
  const payload = canonical({
    goalId: input.goalId,
    runId: input.runId,
    effectId: input.effectId,
    kind: input.kind,
    status: input.status,
    operationDigest: input.operationDigest ?? "<none>",
    result,
    reconciliation: input.reconciliation,
  });
  return createHash("sha256")
    .update(payload ?? '"<unrepresentable>"')
    .digest("hex");
}

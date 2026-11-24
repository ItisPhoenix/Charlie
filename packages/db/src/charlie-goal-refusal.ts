import { createHash } from "node:crypto";
import { desktopProtectionGuardMessage } from "@rakazo/core";

/** Append-only goal event that records an audited legacy-refusal decision. */
export const NON_EXECUTION_RECONCILED_EVENT = "goal.effect.non_execution_reconciled";

export type ReconciliationRecord = {
  effectId: string;
  runId: string;
  reason: string;
  message: string;
  operationDigest: string;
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
    p.note,
    p.reconciledBy,
    p.reconciledAt,
  ];
  if (fields.some((field) => typeof field !== "string" || field.length === 0)) return undefined;
  if (!/^[0-9a-f]{64}$/.test(p.operationDigest as string)) return undefined;
  if (desktopProtectionGuardMessage(p.reason as string) !== p.message) return undefined;
  if (Number.isNaN(Date.parse(p.reconciledAt as string))) return undefined;
  return p as unknown as ReconciliationRecord;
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

/**
 * The digest an owner inspects and confirms. It binds the confirmation to the
 * exact goal, run, effect, ledger status, stored result and reconciliation state.
 */
export function effectEvidenceDigest(input: {
  goalId: string;
  runId: string;
  effectId: string;
  kind: string;
  status: string;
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
    result,
    reconciliation: input.reconciliation,
  });
  return createHash("sha256")
    .update(payload ?? '"<unrepresentable>"')
    .digest("hex");
}

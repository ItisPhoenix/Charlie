/**
 * One dependency-safe source of truth for an external effect's outcome.
 *
 * `ExternalEffect.status = "completed"` only says the ledger row was finalized.
 * The stored result also carries the actual outcome; an interrupted execution can
 * leave a completed row whose result is uncertain. Classification is fail-closed:
 * uncertainty and known failures never fall back to success, and an uncertainty
 * marker wins over a stale success marker.
 */
export type EffectOutcome = "success" | "failure" | "uncertain";

const OUTCOME_KEY = "outcome";

function declaredOutcome(value: unknown): EffectOutcome | undefined {
  return value === "success" || value === "failure" || value === "uncertain" ? value : undefined;
}

function plainObject(value: unknown): value is Record<string, unknown> {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

/** Tools report a non-throwing failure as an `error` field on the result. */
export function isFailedEffectResult(value: unknown): boolean {
  if (!plainObject(value) || !("error" in value)) return false;
  const error = value.error;
  return error !== undefined && error !== null;
}

export function effectOutcome(result: unknown): EffectOutcome {
  if (plainObject(result)) {
    if (result.uncertain === true) return "uncertain";
    if (result.isError === true) return "failure";
  }
  if (isFailedEffectResult(result)) return "failure";
  if (plainObject(result)) {
    const declared = declaredOutcome(result[OUTCOME_KEY]);
    if (declared) return declared;
  }
  return "success";
}

/** Records the outcome on object results without changing non-object results. */
export function storeEffectOutcome(result: unknown): unknown {
  if (!plainObject(result)) return result;
  if (declaredOutcome(result[OUTCOME_KEY])) return result;
  return { ...result, [OUTCOME_KEY]: effectOutcome(result) };
}

/** Removes the stored marker so a replayed result keeps its original shape. */
export function replayEffectResult(result: unknown): unknown {
  if (!plainObject(result)) return result;
  if (!declaredOutcome(result[OUTCOME_KEY])) return result;
  const { [OUTCOME_KEY]: _outcome, ...rest } = result;
  return rest;
}

import { isFailedToolResult } from "./tool-result-error.js";

export type EffectOutcome = "success" | "failure" | "uncertain";

const OUTCOME_KEY = "outcome";

function declaredOutcome(value: unknown): EffectOutcome | undefined {
  return value === "success" || value === "failure" || value === "uncertain" ? value : undefined;
}

function plainObject(value: unknown): value is Record<string, unknown> {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

/**
 * One source of truth for an effect's outcome. Status says the ledger row is
 * finalized; this says whether the action succeeded. Legacy rows without a
 * stored marker are classified from their result so old errors stay failures.
 */
export function effectOutcome(result: unknown): EffectOutcome {
  if (plainObject(result)) {
    if (result.uncertain === true) return "uncertain";
    if (result.isError === true) return "failure";
  }
  if (isFailedToolResult(result)) return "failure";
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


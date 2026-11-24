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

/**
 * How execution actually proceeded, kept distinct from the ledger row's
 * settlement so recovery can tell a never-executed effect from a failed one:
 *
 * - "success": the effect executed and its outcome is success.
 * - "failure": the effect executed and its outcome is a failure.
 * - "nonExecution": proven the effect never ran (durable marker or the
 *   desktop-protection guard refusal message; see `isNonExecutionResult`).
 * - "uncertain": the execution outcome is unknown.
 * - "pending": the effect has not executed yet.
 */
export type EffectExecution = "success" | "failure" | "nonExecution" | "uncertain" | "pending";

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

const NON_EXECUTION_KEY = "nonExecution";

/**
 * Marks a completed result as proven never to have executed: the tool refused
 * before running the effect and recorded that provenance durably.
 */
export function isNonExecutionResult(value: unknown): boolean {
  return plainObject(value) && value[NON_EXECUTION_KEY] === true;
}

/**
 * The message the desktop-protection guard writes when it refuses to run a
 * command. Completed effects carrying it predate the durable non-execution
 * marker; the guard's own message is still trusted evidence that the command
 * was not run.
 */
export const DESKTOP_PROTECTION_REFUSAL_PREFIX =
  "This command was not run: desktop-protection guard: ";

/** Legacy compatibility: a guard refusal recorded without the durable marker. */
export function isLegacyDesktopProtectionRefusal(value: unknown): boolean {
  return (
    plainObject(value) &&
    typeof value.error === "string" &&
    value.error.startsWith(DESKTOP_PROTECTION_REFUSAL_PREFIX)
  );
}

/**
 * How execution actually proceeded for an effect, the shared classification
 * used by retry, resume, reconciliation and owner verification. Completed rows
 * use `effectOutcome`, so historical effects without a stored marker keep their
 * original classification; uncertainty and proven non-execution take priority.
 */
export function effectExecution(status: string, result: unknown): EffectExecution {
  if (isNonExecutionResult(result) || isLegacyDesktopProtectionRefusal(result)) {
    return "nonExecution";
  }
  switch (status) {
    case "intended":
    case "approved":
    case "denied":
      return "pending";
    case "executing":
    case "uncertain":
      return "uncertain";
    case "completed": {
      const outcome = effectOutcome(result);
      // effectOutcome only ever returns one of these three values; anything else
      // must not be read as proven non-execution or success by this classifier.
      return outcome === "success" ? "success" : outcome === "uncertain" ? "uncertain" : "failure";
    }
    default:
      return "uncertain";
  }
}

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
 * - "nonExecution": proven never executed (corroborated guard attestation or
 *   an audited reconciliation), and only on a completed row.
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

/** The exact prefix of the desktop-protection guard's refusal message. */
export const DESKTOP_PROTECTION_REFUSAL_PREFIX =
  "This command was not run: desktop-protection guard: ";

/** The canonical refusal message, the one source of truth for guard behavior. */
export function desktopProtectionGuardMessage(reason: string): string {
  const recovery =
    reason === "heredoc"
      ? " For ordinary file edits, use the file tools or python3 -c with a quoted script instead of an interpreter heredoc. This refusal does not indicate a filesystem permission error."
      : reason === "command substitution" || reason === "backtick"
        ? " For HTTP authentication, use the client's auth support or python3 -c reading the saved command credential from os.environ. Never print credentials. No request ran, so this refusal does not indicate invalid credentials."
        : "";
  return `${DESKTOP_PROTECTION_REFUSAL_PREFIX}${reason}. Shell access is still available.${recovery} Do not stop or restart browser or desktop processes.`;
}

/** Extract the guard reason from a canonical refusal message, if it has one. */
export function desktopProtectionRefusalReason(message: unknown): string | undefined {
  if (typeof message !== "string" || !message.startsWith(DESKTOP_PROTECTION_REFUSAL_PREFIX)) {
    return undefined;
  }
  const tail = message.slice(DESKTOP_PROTECTION_REFUSAL_PREFIX.length);
  const boundary = tail.indexOf(". Shell access is still available");
  if (boundary <= 0) return undefined;
  const reason = tail.slice(0, boundary);
  return desktopProtectionGuardMessage(reason) === message ? reason : undefined;
}

/** The only operations the desktop-protection guard refuses before running. */
export function guardedOperation(kind: string, request: unknown): string | undefined {
  if (!plainObject(request)) return undefined;
  if (kind === "shell") {
    const command = typeof request.command === "string" ? request.command : request.cmd;
    return typeof command === "string" && command.length > 0 ? command : undefined;
  }
  if (kind === "write_file" && typeof request.path === "string" && request.path.length > 0) {
    return request.path;
  }
  return undefined;
}

/**
 * A durable guard refusal attestation: the guard records the tool, reason and a
 * digest of the refused operation so a reader can corroborate it against the
 * stored effect request. A legacy message alone is never an attestation.
 */
export const DESKTOP_PROTECTION_GUARD = "desktop-protection-guard-v1";

export type GuardNonExecutionAttestation = {
  guard: typeof DESKTOP_PROTECTION_GUARD;
  tool: string;
  reason: string;
  operationDigest: string;
};

export function isGuardNonExecutionAttestation(
  value: unknown,
): value is GuardNonExecutionAttestation {
  return (
    plainObject(value) &&
    value.guard === DESKTOP_PROTECTION_GUARD &&
    typeof value.tool === "string" &&
    typeof value.reason === "string" &&
    typeof value.operationDigest === "string" &&
    /^[0-9a-f]{64}$/.test(value.operationDigest)
  );
}

/** Explicit uncertainty wins over any success, failure or non-execution marker. */
export function hasUncertainEffectResult(result: unknown): boolean {
  if (!plainObject(result)) return false;
  return result.uncertain === true || declaredOutcome(result[OUTCOME_KEY]) === "uncertain";
}

export type EffectExecutionInput = {
  status: string;
  result?: unknown;
  /**
   * Trusted proof of non-execution, set only after the caller corroborates the
   * stored operation and the guard (or an audited reconciliation).
   */
  nonExecutionProof?: "guard" | "reconciled";
};

/**
 * The shared classification used by retry, resume, reconciliation and owner
 * verification. Order matters: lifecycle first, uncertainty second, proof third.
 *
 * - Only a completed row can be accepted as non-execution or success.
 * - Pending and in-flight rows stay pending/uncertain even with a marker.
 * - Explicit uncertainty always blocks, including beside a non-execution marker.
 * - Success needs an explicit stored outcome marker; null, missing or malformed
 *   results fail closed rather than silently reading as success.
 */
export function effectExecution({
  status,
  result,
  nonExecutionProof,
}: EffectExecutionInput): EffectExecution {
  if (status === "intended" || status === "approved" || status === "denied") return "pending";
  if (status !== "completed") return "uncertain";
  if (hasUncertainEffectResult(result)) return "uncertain";
  if (nonExecutionProof) return "nonExecution";
  if (
    plainObject(result) &&
    result[OUTCOME_KEY] === "success" &&
    !isFailedEffectResult(result) &&
    result.isError !== true
  ) {
    return "success";
  }
  return "failure";
}

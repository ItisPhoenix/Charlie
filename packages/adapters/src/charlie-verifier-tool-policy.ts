/**
 * Phase 5 independent verifier boundary.
 *
 * Verifier Runs never inherit the specialist's tools. This strict initial
 * policy allows only local reading. Independent host evidence requires
 * a separately authorized, read-only evidence interface.
 *
 * The prefix is a restrictive marker, NOT an authorization credential.
 */
const VERIFIER_PREFIX = "charlie-verify:";

const ALLOWED_VERIFIER_TOOLS: ReadonlySet<string> = new Set(["list_files", "read_file"]);

export function isCharlieVerifierRun(run: { clientNonce?: string | null }): boolean {
  return typeof run.clientNonce === "string" && run.clientNonce.startsWith(VERIFIER_PREFIX);
}

export function verifierToolAllowed(name: string): boolean {
  return ALLOWED_VERIFIER_TOOLS.has(name);
}

export const VERIFIER_TOOL_DENIED =
  "Independent verifier Runs cannot use this tool. " +
  "Only explicitly permitted read-only evidence tools are available.";

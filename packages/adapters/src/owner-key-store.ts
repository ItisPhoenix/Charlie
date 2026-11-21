/** Trusted store for enrolled owner-authorization public keys (no TOFU). */
import { readFileSync } from "node:fs";

export const OWNER_KEYS_PATH_ENV = "CHARLIE_OWNER_KEYS_PATH";
const DEFAULT_OWNER_KEYS_PATH = "/etc/charlie/owner-authority-keys.json";

/**
 * Returns the flat `{kid: publicKey}` map the verifier expects. Missing or
 * malformed stores fail closed (empty map). Issuer metadata is stored beside
 * the keys but is not a verification input.
 */
export function loadEnrolledOwnerKeys(env: NodeJS.ProcessEnv = process.env): Record<string, string> {
  try {
    const path = env[OWNER_KEYS_PATH_ENV] || DEFAULT_OWNER_KEYS_PATH;
    const data = JSON.parse(readFileSync(path, "utf8")) as { keys?: Record<string, unknown> };
    const keys = data?.keys;
    if (!keys || typeof keys !== "object" || Array.isArray(keys)) return {};
    return Object.fromEntries(
      Object.entries(keys).filter((entry): entry is [string, string] =>
        typeof entry[0] === "string" && typeof entry[1] === "string" && Boolean(entry[1])),
    );
  } catch {
    return {};
  }
}

/** Caller-supplied key maps are development-only; production uses the enrolled store. */
export function allowCallerSuppliedKeys(env: NodeJS.ProcessEnv = process.env): boolean {
  return env.NODE_ENV === "development" || env.CHARLIE_DEV_UNVERIFIED_ALLOWED === "1";
}

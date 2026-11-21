/** Enrolled Windows device attestation keys. No TOFU and no hardcoded key. */
import { readFileSync } from "node:fs";
import type { WindowsTrustRecord, WindowsTrustStore } from "./windows-owner-authority.js";

export const WINDOWS_DEVICE_KEYS_PATH_ENV = "CHARLIE_WINDOWS_DEVICE_KEYS_PATH";
const DEFAULT_PATH = "/etc/charlie/windows-device-keys.json";

/**
 * Load enrolled device keys as a verifier trust store. Missing, malformed or
 * revoked records fail closed. The repository only defines the interface; real
 * enrollment is a separate owner-authorized pairing operation.
 */
export function loadEnrolledWindowsDeviceKeys(
  env: NodeJS.ProcessEnv = process.env,
  now: number = Math.floor(Date.now() / 1000),
): WindowsTrustStore {
  let records: Record<string, WindowsTrustRecord> = {};
  try {
    const path = env[WINDOWS_DEVICE_KEYS_PATH_ENV] || DEFAULT_PATH;
    const data = JSON.parse(readFileSync(path, "utf8")) as { keys?: Record<string, unknown> };
    const keys = data?.keys;
    if (keys && typeof keys === "object" && !Array.isArray(keys)) {
      records = Object.fromEntries(
        Object.entries(keys).filter((entry): entry is [string, WindowsTrustRecord] => {
          const value = entry[1] as Partial<WindowsTrustRecord>;
          return Boolean(
            entry[0] && typeof value?.publicKey === "string" && value.publicKey &&
            typeof value?.deviceId === "string" && typeof value?.pairingFingerprint === "string" &&
            !value.revoked && (!value.expiresAt || value.expiresAt > now),
          );
        }),
      );
    }
  } catch {
    records = {};
  }
  return { get: (keyId) => records[keyId] ?? null };
}

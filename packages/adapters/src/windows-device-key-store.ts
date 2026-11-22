/** Enrolled key ids for verifying device-originated revocation reports. Fail closed. */
export function listEnrolledWindowsDeviceKeyIds(
  env: NodeJS.ProcessEnv = process.env,
  now: number = Math.floor(Date.now() / 1000),
): string[] {
  const path = env[WINDOWS_DEVICE_KEYS_PATH_ENV] || DEFAULT_PATH;
  try {
    const data = JSON.parse(readFileSync(path, "utf8")) as { keys?: Record<string, unknown> };
    const keys = data?.keys;
    if (!keys || typeof keys !== "object" || Array.isArray(keys)) return [];
    return Object.entries(keys)
      .filter(([keyId, value]) => {
        const record = value as Partial<WindowsTrustRecord>;
        return Boolean(keyId && typeof record?.publicKey === "string"
          && !record.revoked && (!record.expiresAt || record.expiresAt > now));
      })
      .map(([keyId]) => keyId);
  } catch {
    return [];
  }
}


import { readFileSync } from "node:fs";
import type { WindowsTrustRecord, WindowsTrustStore } from "./windows-owner-authority.js";

export const WINDOWS_DEVICE_KEYS_PATH_ENV = "CHARLIE_WINDOWS_DEVICE_KEYS_PATH";
const DEFAULT_PATH = "/etc/charlie/windows-device-keys.json";

/**
 * Load enrolled device keys as a verifier trust store. Each lookup re-reads the
 * enrollment file so revocation and expiry cannot be frozen at provider setup.
 * Missing, malformed or revoked records fail closed.
 */
export function loadEnrolledWindowsDeviceKeys(
  env: NodeJS.ProcessEnv = process.env,
  now: number | (() => number) = () => Math.floor(Date.now() / 1000),
): WindowsTrustStore {
  const path = env[WINDOWS_DEVICE_KEYS_PATH_ENV] || DEFAULT_PATH;
  const currentTime = () => (typeof now === "function" ? now() : now);
  const readRecords = (): Record<string, WindowsTrustRecord> => {
    try {
      const data = JSON.parse(readFileSync(path, "utf8")) as { keys?: Record<string, unknown> };
      const keys = data?.keys;
      if (!keys || typeof keys !== "object" || Array.isArray(keys)) return {};
      return Object.fromEntries(
        Object.entries(keys).filter((entry): entry is [string, WindowsTrustRecord] => {
          const value = entry[1] as Partial<WindowsTrustRecord>;
          return Boolean(
            entry[0] && typeof value?.publicKey === "string" && value.publicKey &&
            typeof value?.deviceId === "string" && typeof value?.pairingFingerprint === "string",
          );
        }),
      );
    } catch {
      return {};
    }
  };
  return {
    get: (keyId) => {
      const records = readRecords();
      if (!Object.prototype.hasOwnProperty.call(records, keyId)) return null;
      const record = records[keyId];
      if (!record || record.revoked || (record.expiresAt && record.expiresAt <= currentTime())) return null;
      return record;
    },
  };
}

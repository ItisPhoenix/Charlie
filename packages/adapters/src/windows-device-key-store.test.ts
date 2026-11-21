import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import {
  loadEnrolledWindowsDeviceKeys,
  WINDOWS_DEVICE_KEYS_PATH_ENV,
} from "./windows-device-key-store.js";

const now = 1_000_000;

describe("enrolled Windows device key store", () => {
  it("fails closed on a missing or malformed store", async () => {
    expect(await loadEnrolledWindowsDeviceKeys({ [WINDOWS_DEVICE_KEYS_PATH_ENV]: "/nonexistent" }, now).get("kid"))
      .toBeNull();
    const dir = mkdtempSync(join(tmpdir(), "phase54-device-"));
    const path = join(dir, "keys.json");
    writeFileSync(path, "{bad", "utf8");
    expect(await loadEnrolledWindowsDeviceKeys({ [WINDOWS_DEVICE_KEYS_PATH_ENV]: path }, now).get("kid"))
      .toBeNull();
  });

  it("serves only enrolled, current, non-revoked records", async () => {
    const dir = mkdtempSync(join(tmpdir(), "phase54-device-"));
    const path = join(dir, "keys.json");
    writeFileSync(path, JSON.stringify({ keys: {
      good: { publicKey: "pub", deviceId: "device-1", pairingFingerprint: "fingerprint-1" },
      revoked: { publicKey: "pub", deviceId: "device-1", pairingFingerprint: "fingerprint-1", revoked: true },
      expired: { publicKey: "pub", deviceId: "device-1", pairingFingerprint: "fingerprint-1", expiresAt: now - 1 },
      malformed: { publicKey: 42, deviceId: "device-1", pairingFingerprint: "fingerprint-1" },
    } }), "utf8");
    const store = loadEnrolledWindowsDeviceKeys({ [WINDOWS_DEVICE_KEYS_PATH_ENV]: path }, now);
    expect(await store.get("good")).toMatchObject({ deviceId: "device-1" });
    expect(await store.get("revoked")).toBeNull();
    expect(await store.get("expired")).toBeNull();
    expect(await store.get("malformed")).toBeNull();
  });
});

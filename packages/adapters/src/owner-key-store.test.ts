import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import {
  allowCallerSuppliedKeys,
  loadEnrolledOwnerKeys,
  OWNER_KEYS_PATH_ENV,
} from "./owner-key-store.js";

describe("trusted owner key store", () => {
  it("fails closed on a missing or malformed store", () => {
    expect(loadEnrolledOwnerKeys({ [OWNER_KEYS_PATH_ENV]: "/nonexistent/keys.json" })).toEqual({});
    const dir = mkdtempSync(join(tmpdir(), "phase54-keys-"));
    const path = join(dir, "keys.json");
    writeFileSync(path, "{not json", "utf8");
    expect(loadEnrolledOwnerKeys({ [OWNER_KEYS_PATH_ENV]: path })).toEqual({});
    writeFileSync(path, JSON.stringify({ keys: { kid1: 42, kid2: "public-key" } }), "utf8");
    expect(loadEnrolledOwnerKeys({ [OWNER_KEYS_PATH_ENV]: path })).toEqual({ kid2: "public-key" });
  });

  it("allows caller-supplied keys only in explicit development", () => {
    expect(allowCallerSuppliedKeys({ NODE_ENV: "development" })).toBe(true);
    expect(allowCallerSuppliedKeys({ CHARLIE_DEV_UNVERIFIED_ALLOWED: "1" })).toBe(true);
    expect(allowCallerSuppliedKeys({})).toBe(false);
    expect(allowCallerSuppliedKeys({ NODE_ENV: "production" })).toBe(false);
  });
});

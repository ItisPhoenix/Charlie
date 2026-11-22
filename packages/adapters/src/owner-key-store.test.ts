import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  allowCallerSuppliedKeys,
  DEFAULT_OWNER_KEYS_PATH,
  DEFAULT_OWNER_SESSION_KEYS_PATH,
  loadEnrolledOwnerKeys,
  loadEnrolledOwnerKeysFromPath,
  loadEnrolledOwnerSessionKeys,
  type TrustStoreFs,
  type TrustStoreStat,
} from "./owner-key-store.js";

const SAFE: TrustStoreStat = {
  isSymbolicLink: false,
  isFile: true,
  isDirectory: true,
  groupOrWorldWritable: false,
};

function memoryFs(files: Record<string, string>, flags: Record<string, Partial<TrustStoreStat>> = {}): TrustStoreFs {
  return {
    stat: (path) => ({ ...SAFE, ...flags[path] }),
    readFileUtf8: (path) => {
      const value = files[path];
      if (value === undefined) throw new Error(`ENOENT ${path}`);
      return value;
    },
  };
}

const ATTACKER_KEYS_PATH = "/attacker/owner-keys.json";
const ATTACKER_SESSION_PATH = "/attacker/owner-session-keys.json";
const LEGIT = JSON.stringify({ keys: { legit: "legit-public-key" } });
const ATTACKER = JSON.stringify({ keys: { attacker: "attacker-public-key" } });

describe("trusted owner key store", () => {
  afterEach(() => vi.unstubAllEnvs());

  it("fails closed on a missing store", () => {
    const fs = memoryFs({});
    expect(loadEnrolledOwnerKeys({ fs })).toEqual({});
    expect(loadEnrolledOwnerSessionKeys({ fs })).toEqual({});
  });

  it("fails closed on a malformed store", () => {
    const broken = memoryFs({
      [DEFAULT_OWNER_KEYS_PATH]: "{not json",
      [DEFAULT_OWNER_SESSION_KEYS_PATH]: JSON.stringify({ keys: [] }),
    });
    expect(loadEnrolledOwnerKeys({ fs: broken })).toEqual({});
    expect(loadEnrolledOwnerSessionKeys({ fs: broken })).toEqual({});
  });

  it("loads a legitimate enrolled owner key from the fixed path", () => {
    const fs = memoryFs({ [DEFAULT_OWNER_KEYS_PATH]: LEGIT });
    expect(loadEnrolledOwnerKeys({ fs })).toEqual({ legit: "legit-public-key" });
    const mixed = memoryFs({
      [DEFAULT_OWNER_KEYS_PATH]: JSON.stringify({ keys: { kid1: 42, kid2: "public-key" } }),
    });
    expect(loadEnrolledOwnerKeys({ fs: mixed })).toEqual({ kid2: "public-key" });
  });

  it("loads a legitimate key through the real host fs probe", () => {
    const dir = mkdtempSync(join(tmpdir(), "phase54-keys-"));
    const path = join(dir, "keys.json");
    writeFileSync(path, LEGIT, "utf8");
    expect(loadEnrolledOwnerKeysFromPath(path)).toEqual({ legit: "legit-public-key" });
  });

  it("ignores attacker-controlled path overrides with NODE_ENV unset, production or development", () => {
    const fs = memoryFs({
      [DEFAULT_OWNER_KEYS_PATH]: LEGIT,
      [DEFAULT_OWNER_SESSION_KEYS_PATH]: LEGIT,
      [ATTACKER_KEYS_PATH]: ATTACKER,
      [ATTACKER_SESSION_PATH]: ATTACKER,
    });
    for (const nodeEnv of [undefined, "production", "development"]) {
      vi.unstubAllEnvs();
      delete process.env.NODE_ENV;
      vi.stubEnv("CHARLIE_OWNER_KEYS_PATH", ATTACKER_KEYS_PATH);
      vi.stubEnv("CHARLIE_OWNER_SESSION_KEYS_PATH", ATTACKER_SESSION_PATH);
      if (nodeEnv !== undefined) vi.stubEnv("NODE_ENV", nodeEnv);
      expect(loadEnrolledOwnerKeys({ fs })).toEqual({ legit: "legit-public-key" });
      expect(loadEnrolledOwnerSessionKeys({ fs })).toEqual({ legit: "legit-public-key" });
    }
  });

  it("rejects a symlink to an attacker-controlled file", () => {
    const fs = memoryFs(
      { [ATTACKER_KEYS_PATH]: ATTACKER, [ATTACKER_SESSION_PATH]: ATTACKER },
      {
        [DEFAULT_OWNER_KEYS_PATH]: { isSymbolicLink: true },
        [DEFAULT_OWNER_SESSION_KEYS_PATH]: { isSymbolicLink: true },
      },
    );
    expect(loadEnrolledOwnerKeys({ fs })).toEqual({});
    expect(loadEnrolledOwnerSessionKeys({ fs })).toEqual({});
  });

  it("rejects a world/group-writable trust directory", () => {
    const fs = memoryFs(
      { [DEFAULT_OWNER_KEYS_PATH]: LEGIT, [DEFAULT_OWNER_SESSION_KEYS_PATH]: LEGIT },
      {
        ["/etc/charlie"]: { groupOrWorldWritable: true },
      },
    );
    expect(loadEnrolledOwnerKeys({ fs })).toEqual({});
    expect(loadEnrolledOwnerSessionKeys({ fs })).toEqual({});
  });

  it("allows caller-supplied keys only in explicit development", () => {
    expect(allowCallerSuppliedKeys({ NODE_ENV: "development" })).toBe(true);
    expect(allowCallerSuppliedKeys({ CHARLIE_DEV_UNVERIFIED_ALLOWED: "1" })).toBe(false);
    expect(allowCallerSuppliedKeys({})).toBe(false);
    expect(allowCallerSuppliedKeys({ NODE_ENV: "production" })).toBe(false);
  });
});

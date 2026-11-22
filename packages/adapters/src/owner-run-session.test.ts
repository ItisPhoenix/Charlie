import { generateKeyPairSync } from "node:crypto";
import { describe, expect, it } from "vitest";
import {
  assertOwnerOnlyRevoke,
  createOwnerRunSessionProof,
  OWNER_SESSION_KEYS_ENV,
  OWNER_SESSION_PROOF_ENV,
  verifiedOwnerRunContext,
} from "./owner-run-session.js";
import {
  DEFAULT_OWNER_SESSION_KEYS_PATH,
  type TrustStoreFs,
  type TrustStoreStat,
} from "./owner-key-store.js";
import { assertProductionBypassDisabled, authorizeOwnerRunOrigin, ownerRunOrigin } from "./owner-cli-safety.js";

const OWNER = "user-owner-1";
const SPACE = "space-1";
const NONCE = "session-nonce-abcdef123456";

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

function signedSession(now = Math.floor(Date.now() / 1000)) {
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  const keyId = publicKey.export({ type: "spki", format: "der" }).toString("base64url").slice(0, 16);
  const publicKeyB64 = publicKey.export({ type: "spki", format: "der" }).toString("base64url");
  const proof = createOwnerRunSessionProof({
    owner: OWNER,
    spaceId: SPACE,
    nonce: NONCE,
    privatePem: privateKey.export({ type: "pkcs8", format: "pem" }).toString(),
    keyId,
    now,
  });
  return { proof, keyId, publicKeyB64 };
}

/** Legitimate production path: signature verified against the enrolled session key store. */
function enrolledEnv(now = Math.floor(Date.now() / 1000)) {
  const { proof, keyId, publicKeyB64 } = signedSession(now);
  const deps = {
    fs: memoryFs({
      [DEFAULT_OWNER_SESSION_KEYS_PATH]: JSON.stringify({ keys: { [keyId]: publicKeyB64 } }),
    }),
  };
  return { env: { [OWNER_SESSION_PROOF_ENV]: proof }, deps };
}

/** Backend-agent supplied map: must never establish owner identity in production. */
function callerSuppliedEnv(now = Math.floor(Date.now() / 1000)) {
  const { proof, keyId, publicKeyB64 } = signedSession(now);
  return {
    [OWNER_SESSION_PROOF_ENV]: proof,
    [OWNER_SESSION_KEYS_ENV]: JSON.stringify({
      [keyId]: { publicKey: publicKeyB64, issuer: "ubuntu-owner-session" },
    }),
  };
}

function consumeOnce() {
  const used = new Set<string>();
  return async (nonce: string) => {
    if (used.has(nonce)) return false;
    used.add(nonce);
    return true;
  };
}

describe("owner identity from signed session", () => {
  it("never derives owner origin from env values alone", () => {
    expect(ownerRunOrigin(OWNER, SPACE, {
      CHARLIE_AUTHENTICATED_OWNER_PRINCIPAL: OWNER,
      CHARLIE_AUTHENTICATED_SPACE_ID: SPACE,
    })).toBe("agent");
  });

  it("accepts a legitimate enrolled owner-session proof matching the requested scope", () => {
    const { env, deps } = enrolledEnv();
    expect(verifiedOwnerRunContext(env, undefined, deps)?.nonce).toBe(NONCE);
    expect(ownerRunOrigin(OWNER, SPACE, env, undefined, undefined, deps)).toBe("owner");
  });

  it("rejects scope mismatch, tampering and expiry", () => {
    const { env, deps } = enrolledEnv();
    expect(ownerRunOrigin("attacker", SPACE, env, undefined, undefined, deps)).toBe("agent");
    expect(ownerRunOrigin(OWNER, "other-space", env, undefined, undefined, deps)).toBe("agent");
    const tampered = env[OWNER_SESSION_PROOF_ENV]!.slice(0, -4) + "AAAA";
    expect(ownerRunOrigin(OWNER, SPACE, { ...env, [OWNER_SESSION_PROOF_ENV]: tampered }, undefined, undefined, deps)).toBe("agent");
    const now = Math.floor(Date.now() / 1000);
    const expired = enrolledEnv(now - 400);
    expect(ownerRunOrigin(OWNER, SPACE, expired.env, now, undefined, expired.deps)).toBe("agent");
  });

  it("ignores attacker-controlled path overrides with NODE_ENV unset, production or development", () => {
    const attackerPath = "/attacker/owner-session-keys.json";
    const { proof, keyId, publicKeyB64 } = signedSession();
    const deps = {
      fs: memoryFs({ [attackerPath]: JSON.stringify({ keys: { [keyId]: publicKeyB64 } }) }),
    };
    for (const nodeEnv of [undefined, "production", "development"]) {
      const env = {
        [OWNER_SESSION_PROOF_ENV]: proof,
        CHARLIE_OWNER_SESSION_KEYS_PATH: attackerPath,
        ...(nodeEnv ? { NODE_ENV: nodeEnv } : {}),
      };
      expect(verifiedOwnerRunContext(env, undefined, deps)).toBeNull();
      expect(ownerRunOrigin(OWNER, SPACE, env, undefined, undefined, deps)).toBe("agent");
    }
  });

  it("fails closed when the enrolled session store is a symlink or in a writable directory", () => {
    const { proof, keyId, publicKeyB64 } = signedSession();
    const attackerPath = "/attacker/owner-session-keys.json";
    const attackerFile = JSON.stringify({ keys: { [keyId]: publicKeyB64 } });
    const symlinkDeps = {
      fs: memoryFs(
        { [attackerPath]: attackerFile },
        { [DEFAULT_OWNER_SESSION_KEYS_PATH]: { isSymbolicLink: true } },
      ),
    };
    const writableDeps = {
      fs: memoryFs(
        { [DEFAULT_OWNER_SESSION_KEYS_PATH]: attackerFile },
        { "/etc/charlie": { groupOrWorldWritable: true } },
      ),
    };
    const env = { [OWNER_SESSION_PROOF_ENV]: proof };
    expect(verifiedOwnerRunContext(env, undefined, symlinkDeps)).toBeNull();
    expect(verifiedOwnerRunContext(env, undefined, writableDeps)).toBeNull();
  });

  it("rejects caller-supplied keys when NODE_ENV is unset or production", () => {
    const env = callerSuppliedEnv();
    expect(verifiedOwnerRunContext(env)).toBeNull();
    expect(verifiedOwnerRunContext({ ...env, NODE_ENV: "production" })).toBeNull();
    expect(verifiedOwnerRunContext({ ...env, NODE_ENV: "staging" })).toBeNull();
    expect(ownerRunOrigin(OWNER, SPACE, env)).toBe("agent");
  });

  it("accepts caller-supplied keys only behind an explicit development gate", () => {
    const env = callerSuppliedEnv();
    expect(verifiedOwnerRunContext({ ...env, NODE_ENV: "development" })?.nonce).toBe(NONCE);
    expect(verifiedOwnerRunContext({ ...env, CHARLIE_DEV_UNVERIFIED_ALLOWED: "1" })).toBeNull();
  });

  it("never falls back to caller keys when an enrolled store exists", () => {
    const { deps } = enrolledEnv();
    const attacker = callerSuppliedEnv();
    expect(verifiedOwnerRunContext({
      [OWNER_SESSION_PROOF_ENV]: attacker[OWNER_SESSION_PROOF_ENV],
      [OWNER_SESSION_KEYS_ENV]: attacker[OWNER_SESSION_KEYS_ENV],
      NODE_ENV: "development",
    }, undefined, deps)).toBeNull();
  });

  it("fails closed when no enrolled store and no transported keys exist", () => {
    const { proof } = signedSession();
    expect(verifiedOwnerRunContext({ [OWNER_SESSION_PROOF_ENV]: proof })).toBeNull();
    expect(verifiedOwnerRunContext({ [OWNER_SESSION_KEYS_ENV]: "{}" })).toBeNull();
  });

  it("rejects a background agent's forged key map without enrolled trust", async () => {
    const forged = callerSuppliedEnv();
    const result = await authorizeOwnerRunOrigin(OWNER, SPACE, async () => true, forged);
    expect(result.origin).toBe("agent");
    expect(result.reason).toMatch(/missing or invalid/);
  });

  it("forbids a background agent from invoking the legacy verification bypass", () => {
    expect(() => assertProductionBypassDisabled(
      ["node", "owner-authority.ts", "revoke", "--allow-unverified-owner"],
      { NODE_ENV: "development" },
      "background",
    )).toThrow(/non-owner-originated/);
  });

  it("forbids an agent-originated administrative bypass", () => {
    expect(() => assertProductionBypassDisabled(
      ["node", "owner-authority.ts", "grant", "--allow-unverified-owner"],
      { NODE_ENV: "development" },
      "agent",
    )).toThrow(/non-owner-originated/);
    expect(() => assertProductionBypassDisabled(
      ["node", "owner-authority.ts", "grant", "--allow-unverified-owner"],
      { NODE_ENV: "development" },
      "owner",
    )).not.toThrow();
  });
});

describe("owner-only revoke authorization", () => {
  it("allows a legitimate owner revoke bound to the enrolled session scope", async () => {
    const { env, deps } = enrolledEnv();
    const authz = await authorizeOwnerRunOrigin(OWNER, SPACE, consumeOnce(), env, undefined, deps);
    expect(authz.origin).toBe("owner");
    expect(() => assertOwnerOnlyRevoke({
      origin: authz.origin, userId: OWNER, spaceId: SPACE, authorityId: "oa-1",
      target: { userId: OWNER, spaceId: SPACE, authorityId: "oa-1" },
    })).not.toThrow();
  });

  it("rejects agent, background and forged origins", () => {
    for (const origin of ["agent", "background", "channel", "forged"]) {
      expect(() => assertOwnerOnlyRevoke({ origin, userId: OWNER, spaceId: SPACE }))
        .toThrow(/verified owner-run session/);
    }
  });

  it("rejects an agent-originated revoke even with a bypass declaration", async () => {
    const authz = await authorizeOwnerRunOrigin(OWNER, SPACE, async () => true, {}, undefined, enrolledEnv().deps);
    expect(authz.origin).toBe("agent");
    expect(() => assertOwnerOnlyRevoke({ origin: authz.origin, userId: OWNER, spaceId: SPACE }))
      .toThrow(/verified owner-run session/);
    expect(() => assertProductionBypassDisabled(
      ["node", "owner-authority.ts", "revoke", "--allow-unverified-owner"],
      { NODE_ENV: "development" },
      authz.origin,
    )).toThrow(/non-owner-originated/);
  });

  it("rejects revoke with a missing or invalid owner proof", async () => {
    const { deps } = enrolledEnv();
    const missing = await authorizeOwnerRunOrigin(OWNER, SPACE, async () => true, {}, undefined, deps);
    expect(missing.origin).toBe("agent");
    expect(() => assertOwnerOnlyRevoke({ origin: missing.origin, userId: OWNER, spaceId: SPACE }))
      .toThrow(/verified owner-run session/);
    const { env } = enrolledEnv();
    const tampered = env[OWNER_SESSION_PROOF_ENV]!.slice(0, -4) + "AAAA";
    const invalid = await authorizeOwnerRunOrigin(
      OWNER, SPACE, async () => true, { ...env, [OWNER_SESSION_PROOF_ENV]: tampered }, undefined, deps,
    );
    expect(invalid.origin).toBe("agent");
    expect(() => assertOwnerOnlyRevoke({ origin: invalid.origin, userId: OWNER, spaceId: SPACE }))
      .toThrow(/verified owner-run session/);
  });

  it("rejects a replayed owner-session nonce", async () => {
    const { env, deps } = enrolledEnv();
    const consume = consumeOnce();
    const first = await authorizeOwnerRunOrigin(OWNER, SPACE, consume, env, undefined, deps);
    expect(first.origin).toBe("owner");
    expect(() => assertOwnerOnlyRevoke({ origin: first.origin, userId: OWNER, spaceId: SPACE })).not.toThrow();
    const replay = await authorizeOwnerRunOrigin(OWNER, SPACE, consume, env, undefined, deps);
    expect(replay.origin).toBe("agent");
    expect(() => assertOwnerOnlyRevoke({ origin: replay.origin, userId: OWNER, spaceId: SPACE }))
      .toThrow(/verified owner-run session/);
  });

  it("rejects identity and authority mismatches", async () => {
    const { env, deps } = enrolledEnv();
    const wrongUser = await authorizeOwnerRunOrigin("other-user", SPACE, async () => true, env, undefined, deps);
    expect(wrongUser.origin).toBe("agent");
    expect(() => assertOwnerOnlyRevoke({ origin: wrongUser.origin, userId: "other-user", spaceId: SPACE }))
      .toThrow(/verified owner-run session/);
    const wrongSpace = await authorizeOwnerRunOrigin(OWNER, "other-space", async () => true, env, undefined, deps);
    expect(wrongSpace.origin).toBe("agent");
    expect(() => assertOwnerOnlyRevoke({ origin: wrongSpace.origin, userId: OWNER, spaceId: "other-space" }))
      .toThrow(/verified owner-run session/);
    expect(() => assertOwnerOnlyRevoke({
      origin: "owner", userId: OWNER, spaceId: SPACE, authorityId: "oa-1",
      target: { userId: OWNER, spaceId: SPACE, authorityId: "oa-2" },
    })).toThrow(/outside the authenticated owner scope/);
    expect(() => assertOwnerOnlyRevoke({
      origin: "owner", userId: OWNER, spaceId: "", authorityId: "oa-1",
    })).toThrow(/authenticated owner and space/);
  });
});

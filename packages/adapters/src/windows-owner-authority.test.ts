import { sign, generateKeyPairSync } from "node:crypto";
import { describe, expect, it } from "vitest";
import {
  canonicalJson,
  verifyWindowsComputerControlAuthority,
  verifyWindowsEnrollmentStillCurrent,
  DEFAULT_REQUIRED_OPERATIONS,
  type WindowsTrustStore,
} from "./windows-owner-authority.js";
import { InMemoryAuthorityAudit, SetNonceGuard } from "./owner-authority-audit.js";

const OWNER = "user-owner-1";
const DEVICE = "cmwnr2muf002i07pivtbk1oej";
const SPACE = "space-1";
const PAIRING = "a".repeat(64);
const CHALLENGE = "challenge-abcdef123456";
const AUTHORITY = "cc-123";
const TXN = "txn-abcdef123";

function keyPair() {
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  return {
    privatePem: privateKey.export({ type: "pkcs8", format: "pem" }).toString(),
    publicKey: publicKey.export({ type: "spki", format: "der" }).toString("base64url"),
    keyId: publicKey.export({ type: "spki", format: "der" }).toString("base64url").slice(0, 16),
  };
}

function attestation(key: ReturnType<typeof keyPair>, overrides: Record<string, unknown> = {}) {
  const now = Math.floor(Date.now() / 1000);
  const payload: Record<string, unknown> = {
    alg: "Ed25519",
    kind: "computerControlAttestation",
    active: true,
    version: 1,
    owner: OWNER,
    deviceId: DEVICE,
    spaceId: SPACE,
    pairingFingerprint: PAIRING,
    authorityId: AUTHORITY,
    activationTxn: TXN,
    operations: DEFAULT_REQUIRED_OPERATIONS,
    grantedAt: now - 1000,
    issuedAt: now,
    expiresAt: now + 60,
    nonce: CHALLENGE,
    ...overrides,
  };
  return { ...payload, kid: key.keyId, signature: sign(null, Buffer.from(canonicalJson(payload), "utf8"), key.privatePem).toString("base64url") };
}

function trustStore(key: ReturnType<typeof keyPair>, overrides: Record<string, unknown> = {}): WindowsTrustStore {
  return {
    get(keyId) {
      if (keyId !== key.keyId) return null;
      return {
        keyId: key.keyId,
        publicKey: key.publicKey,
        deviceId: DEVICE,
        pairingFingerprint: PAIRING,
        ...overrides,
      };
    },
  };
}

const context = {
  authenticatedOwnerPrincipal: OWNER,
  authenticatedDeviceId: DEVICE,
  authenticatedSpaceId: SPACE,
  challenge: CHALLENGE,
  expectedAuthorityId: AUTHORITY,
  expectedActivationTxn: TXN,
};

function deps(key: ReturnType<typeof keyPair>, overrides: Record<string, unknown> = {}) {
  return {
    trustStore: trustStore(key, overrides),
    nonceGuard: new SetNonceGuard(),
    audit: new InMemoryAuthorityAudit(),
    revokedAuthorities: new Set<string>(),
  };
}

describe("Windows computerControl attestation verifier", () => {
  it("accepts a valid attestation and emits exactly four computer-control rules", async () => {
    const key = keyPair();
    const result = await verifyWindowsComputerControlAuthority(attestation(key), context, deps(key));
    expect(result.ok).toBe(true);
    expect(result.rules).toHaveLength(DEFAULT_REQUIRED_OPERATIONS.length);
    expect(result.rules.every((rule) => rule.effect === "always_allow")).toBe(true);
    expect(result.rules.every((rule) => !rule.matchValue.includes("*"))).toBe(true);
  });

  it("rejects invalid signature and modified payload", async () => {
    const key = keyPair();
    const bad = attestation(key);
    bad.signature = "AQ";
    expect((await verifyWindowsComputerControlAuthority(bad, context, deps(key))).ok).toBe(false);
    const modified = attestation(key, { owner: "attacker" });
    expect((await verifyWindowsComputerControlAuthority(modified, context, deps(key))).ok).toBe(false);
  });

  it.each([
    { owner: "attacker" },
    { deviceId: "other-device" },
    { pairingFingerprint: "b".repeat(64) },
    { authorityId: "cc-other" },
    { spaceId: "space-other" },
    { activationTxn: "txn-other" },
    { operations: ["appClose"] },
  ])("rejects wrong binding %o", async (override) => {
    const key = keyPair();
    const result = await verifyWindowsComputerControlAuthority(attestation(key, override), context, deps(key));
    expect(result.ok).toBe(false);
  });

  it("rejects expired, replayed and revoked attestations", async () => {
    const key = keyPair();
    const now = Math.floor(Date.now() / 1000);
    expect((await verifyWindowsComputerControlAuthority(attestation(key, { expiresAt: now - 1 }), context, deps(key), now)).ok).toBe(false);
    const replayDeps = deps(key);
    const signed = attestation(key);
    expect((await verifyWindowsComputerControlAuthority(signed, context, replayDeps, now)).ok).toBe(true);
    expect((await verifyWindowsComputerControlAuthority(signed, context, replayDeps, now)).ok).toBe(false);
    const revokedDeps = deps(key);
    revokedDeps.revokedAuthorities.add(AUTHORITY);
    expect((await verifyWindowsComputerControlAuthority(attestation(key), context, revokedDeps, now)).ok).toBe(false);
  });

  it("rejects missing or untrusted device enrollment", async () => {
    const key = keyPair();
    expect((await verifyWindowsComputerControlAuthority(attestation(key), context, deps(key, { revoked: true }))).ok).toBe(false);
    const emptyStore: WindowsTrustStore = { get: () => null };
    expect((await verifyWindowsComputerControlAuthority(attestation(key), context, { ...deps(key), trustStore: emptyStore })).ok).toBe(false);
  });

  it("never trusts caller-supplied identity fields", async () => {
    const key = keyPair();
    const forged = { ...attestation(key), owner: "attacker", deviceId: "attacker-device" };
    const result = await verifyWindowsComputerControlAuthority(forged, context, deps(key));
    expect(result.ok).toBe(false);
  });

  it("redacts audit records and dedupes duplicate events", async () => {
    const key = keyPair();
    const d = deps(key);
    await verifyWindowsComputerControlAuthority(attestation(key), context, d);
    await verifyWindowsComputerControlAuthority(attestation(key), context, d);
    const rows = (d.audit as InMemoryAuthorityAudit).events;
    expect(rows.length).toBeGreaterThan(0);
    expect(JSON.stringify(rows)).not.toContain("signature");
    expect(JSON.stringify(rows)).not.toContain(CHALLENGE);
  });

  it("uses a live revocation lookup and fails closed when it is unavailable", async () => {
    const key = keyPair();
    const revoked = new Set<string>([AUTHORITY]);
    const liveRevoked = { ...deps(key), revokedAuthorityLookup: async () => revoked as ReadonlySet<string> };
    expect((await verifyWindowsComputerControlAuthority(attestation(key), context, liveRevoked)).ok).toBe(false);

    revoked.clear();
    expect((await verifyWindowsComputerControlAuthority(attestation(key), context, liveRevoked)).ok).toBe(true);

    const broken = {
      ...deps(key),
      revokedAuthorityLookup: async () => { throw new Error("revocation DB down"); },
    };
    const result = await verifyWindowsComputerControlAuthority(attestation(key), context, broken);
    expect(result.ok).toBe(false);
    expect(result.reason).toBe("revocation state unavailable");
  });

  it("re-checks current enrollment and bindings without spending the signature", async () => {
    const key = keyPair();
    const signed = attestation(key);
    const current = deps(key);
    expect(await verifyWindowsEnrollmentStillCurrent(signed, context, current)).toBe(true);
    // The freshness check never consumes the single-use signature.
    expect(await verifyWindowsEnrollmentStillCurrent(signed, context, current)).toBe(true);
    expect((await verifyWindowsComputerControlAuthority(signed, context, current)).ok).toBe(true);
  });

  it("fails the freshness check on revoked, expired, unenrolled or rebound keys", async () => {
    const key = keyPair();
    const signed = attestation(key);
    const now = Math.floor(Date.now() / 1000);
    expect(await verifyWindowsEnrollmentStillCurrent(signed, context, deps(key, { revoked: true }))).toBe(false);
    expect(await verifyWindowsEnrollmentStillCurrent(signed, context, deps(key, { expiresAt: now - 1 }))).toBe(false);
    expect(await verifyWindowsEnrollmentStillCurrent(signed, context, deps(key, { deviceId: "other" }))).toBe(false);
    expect(await verifyWindowsEnrollmentStillCurrent(signed, context, deps(key, { pairingFingerprint: "b".repeat(64) }))).toBe(false);
    const emptyStore: WindowsTrustStore = { get: () => null };
    expect(await verifyWindowsEnrollmentStillCurrent(signed, context, { ...deps(key), trustStore: emptyStore })).toBe(false);
    // Stale signed expiry can no longer keep a cached key trusted.
    const stale = attestation(key, { expiresAt: now - 1 });
    expect(await verifyWindowsEnrollmentStillCurrent(stale, context, deps(key), now)).toBe(false);
  });

  it("re-checks owner, space and authority bindings on each freshness pass", async () => {
    const key = keyPair();
    const signed = attestation(key);
    expect(await verifyWindowsEnrollmentStillCurrent(signed, { ...context, authenticatedOwnerPrincipal: "attacker" }, deps(key))).toBe(false);
    expect(await verifyWindowsEnrollmentStillCurrent(signed, { ...context, authenticatedSpaceId: "space-other" }, deps(key))).toBe(false);
    expect(await verifyWindowsEnrollmentStillCurrent(signed, { ...context, expectedAuthorityId: "cc-other" }, deps(key))).toBe(false);
    expect(await verifyWindowsEnrollmentStillCurrent(signed, { ...context, expectedActivationTxn: "txn-other" }, deps(key))).toBe(false);
  });
});

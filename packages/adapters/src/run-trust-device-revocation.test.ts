import { sign, generateKeyPairSync } from "node:crypto";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import type { ExecutorDeps } from "./executor-deps.js";
import { canonicalJson, DEFAULT_REQUIRED_OPERATIONS, verifyWindowsComputerControlAuthority } from "./windows-owner-authority.js";
import { InMemoryAuthorityAudit, SetNonceGuard } from "./owner-authority-audit.js";
import { loadEnrolledWindowsDeviceKeys, WINDOWS_DEVICE_KEYS_PATH_ENV } from "./windows-device-key-store.js";
import { createRunTrustLoaders } from "./run-trust.js";

const OWNER = "user-owner-1";
const DEVICE = "cmwnr2muf002i07pivtbk1oej";
const SPACE = "space-1";
const PAIRING = "a".repeat(64);
const CHALLENGE = "challenge-abcdef123456";
const AUTHORITY = "cc-i5";
const TXN = "txn-i5";

function keyPair() {
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  return {
    privatePem: privateKey.export({ type: "pkcs8", format: "pem" }).toString(),
    publicKey: publicKey.export({ type: "spki", format: "der" }).toString("base64url"),
    keyId: publicKey.export({ type: "spki", format: "der" }).toString("base64url").slice(0, 16),
  };
}

function signedAttestation(key: ReturnType<typeof keyPair>, challenge = CHALLENGE) {
  const now = Math.floor(Date.now() / 1000);
  const payload: Record<string, unknown> = {
    alg: "Ed25519", kind: "computerControlAttestation", active: true, version: 1,
    owner: OWNER, deviceId: DEVICE, spaceId: SPACE, pairingFingerprint: PAIRING,
    authorityId: AUTHORITY, activationTxn: TXN, operations: DEFAULT_REQUIRED_OPERATIONS,
    grantedAt: now - 1000, issuedAt: now, expiresAt: now + 60, nonce: challenge,
  };
  return { ...payload, kid: key.keyId, signature: sign(null, Buffer.from(canonicalJson(payload), "utf8"), key.privatePem).toString("base64url") };
}

function contextFor(challenge = CHALLENGE) {
  return {
    authenticatedOwnerPrincipal: OWNER, authenticatedDeviceId: DEVICE,
    authenticatedSpaceId: SPACE, challenge,
    expectedAuthorityId: AUTHORITY, expectedActivationTxn: TXN,
  };
}

function executorDeps() {
  return {
    prisma: {
      spaceSettingOverride: { findUnique: async () => null },
      userActionApprovalRule: { findMany: async () => [{ matchValue: "tool:gmail_send" }] },
      actionApprovalRule: { findMany: async () => [] },
      externalEffect: { findMany: async () => [] },
      routine: { findMany: async () => [] },
    },
    secretStore: {},
  } as unknown as ExecutorDeps;
}

/** Isolated, file-backed enrollment store whose revocation can change mid-run. */
function enrollment(key: ReturnType<typeof keyPair>) {
  const dir = mkdtempSync(join(tmpdir(), "i5-device-revocation-"));
  const path = join(dir, "keys.json");
  const write = (revoked: boolean) => writeFileSync(path, JSON.stringify({ keys: {
    [key.keyId]: {
      publicKey: key.publicKey,
      deviceId: DEVICE,
      pairingFingerprint: PAIRING,
      ...(revoked ? { revoked: true } : {}),
    },
  } }), "utf8");
  write(false);
  return {
    write,
    store: loadEnrolledWindowsDeviceKeys({ [WINDOWS_DEVICE_KEYS_PATH_ENV]: path }),
  };
}

function verifierFor(store: ReturnType<typeof enrollment>["store"], nonceGuard = new SetNonceGuard()) {
  return {
    trustStore: store,
    nonceGuard,
    audit: new InMemoryAuthorityAudit(),
    revokedAuthorities: new Set<string>(),
  };
}

function loaders(attestation: unknown, verifier: ReturnType<typeof verifierFor>, challenge = CHALLENGE) {
  return createRunTrustLoaders(executorDeps(), {
    run: { userId: OWNER, spaceId: SPACE, trigger: "user" },
    runId: "run-i5", botId: "bot-1", taskPrompt: "close Calculator",
    ownerStartedRun: true, messagingChannelRun: false,
    sourceMessage: { role: "user", blocks: [] }, connectedPlugins: [],
    windowsAuthority: {
      attestation,
      context: contextFor(challenge),
      verifier: verifier as never,
    },
  });
}

const tools = (rules: Array<{ matchValue?: string }>) => rules.map((rule) => rule.matchValue);

describe("I5 device key revocation freshness", () => {
  it("denies the next protected action after a mid-run device key revoke without restarting the run", async () => {
    const key = keyPair();
    const enroll = enrollment(key);
    const verifier = verifierFor(enroll.store);
    const trust = loaders(signedAttestation(key), verifier);

    expect(tools(await trust.loadOwnerAuthorityRules())).toContain("user_computer_close_app");
    expect(tools(await trust.loadOwnerAuthorityRules())).toContain("user_computer_close_app");

    // Revoke the enrolled device key in the isolated store; no new run or verification.
    enroll.write(true);
    const afterRevoke = tools(await trust.loadOwnerAuthorityRules());
    expect(afterRevoke).not.toContain("user_computer_close_app");
    expect(afterRevoke).toContain("gmail_send");

    // Re-enrollment restores enrollment state, but the cached stale proof still cannot be reused.
    enroll.write(false);
    expect(tools(await trust.loadOwnerAuthorityRules())).toContain("user_computer_close_app");
  });

  it("requires a fresh owner-authorized attestation to re-enroll; stale proof is refused", async () => {
    const key = keyPair();
    const enroll = enrollment(key);
    const nonceGuard = new SetNonceGuard();
    const verifier = verifierFor(enroll.store, nonceGuard);
    const attestation = signedAttestation(key);
    const trust = loaders(attestation, verifier);
    expect(tools(await trust.loadOwnerAuthorityRules())).toContain("user_computer_close_app");

    enroll.write(true);
    expect(tools(await trust.loadOwnerAuthorityRules())).not.toContain("user_computer_close_app");

    // The consumed single-use proof cannot re-establish trust, even after un-revoking the key.
    enroll.write(false);
    expect((await verifyWindowsComputerControlAuthority(attestation, contextFor(), verifier)).ok).toBe(false);
    expect(tools(await trust.loadOwnerAuthorityRules())).toContain("user_computer_close_app");

    // Proper owner-authorized process: a fresh verifier-issued challenge and a fresh attestation.
    const freshChallenge = "challenge-fresh-owner-7";
    const fresh = signedAttestation(key, freshChallenge);
    expect((await verifyWindowsComputerControlAuthority(fresh, contextFor(freshChallenge), verifierFor(enroll.store))).ok).toBe(true);
    expect(tools(await loaders(fresh, verifierFor(enroll.store), freshChallenge).loadOwnerAuthorityRules())).toContain("user_computer_close_app");
  });
});

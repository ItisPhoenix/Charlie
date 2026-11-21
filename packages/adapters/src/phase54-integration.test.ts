import { sign, generateKeyPairSync } from "node:crypto";
import { describe, expect, it } from "vitest";
import type { ExecutorDeps } from "./executor-deps.js";
import { canonicalJson, DEFAULT_REQUIRED_OPERATIONS } from "./windows-owner-authority.js";
import { InMemoryAuthorityAudit, SetNonceGuard } from "./owner-authority-audit.js";
import { createRunTrustLoaders } from "./run-trust.js";

const OWNER = "user-owner-1";
const DEVICE = "cmwnr2muf002i07pivtbk1oej";
const SPACE = "space-1";
const PAIRING = "a".repeat(64);
const CHALLENGE = "challenge-abcdef123456";
const CORRELATION = "audit-correlation-1";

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
    authorityId: "cc-integration", activationTxn: "txn-integration",
    operations: DEFAULT_REQUIRED_OPERATIONS, grantedAt: now - 1000, issuedAt: now,
    expiresAt: now + 60, nonce: challenge,
  };
  return { ...payload, kid: key.keyId, signature: sign(null, Buffer.from(canonicalJson(payload), "utf8"), key.privatePem).toString("base64url") };
}

function deps() {
  const grants = [{ matchValue: "tool:gmail_send" }];
  return {
    prisma: {
      spaceSettingOverride: { findUnique: async () => null },
      userActionApprovalRule: { findMany: async () => grants },
      actionApprovalRule: { findMany: async () => [] },
      externalEffect: { findMany: async () => [] },
      routine: { findMany: async () => [] },
    },
    secretStore: {},
  } as unknown as ExecutorDeps;
}

function loaders(attestation: unknown, verifier: Record<string, unknown>, challenge = CHALLENGE) {
  return createRunTrustLoaders(deps(), {
    run: { userId: OWNER, spaceId: SPACE, trigger: "user" },
    runId: "run-1", botId: "bot-1", taskPrompt: "close Calculator",
    ownerStartedRun: true, messagingChannelRun: false,
    sourceMessage: { role: "user", blocks: [] }, connectedPlugins: [],
    windowsAuthority: {
      attestation,
      context: {
        authenticatedOwnerPrincipal: OWNER, authenticatedDeviceId: DEVICE,
        authenticatedSpaceId: SPACE, challenge: CHALLENGE,
        expectedAuthorityId: "cc-integration",
        expectedActivationTxn: "txn-integration",
      },
      verifier: verifier as never,
    },
  });
}

describe("Phase 5.4 integrated owner authority flow", () => {
  it("verified authority adds only computer-control rules; revocation denies next call", async () => {
    const key = keyPair();
    const audit = new InMemoryAuthorityAudit();
    const revoked = new Set<string>();
    const verifier = {
      trustStore: { get: () => ({ keyId: key.keyId, publicKey: key.publicKey, deviceId: DEVICE, pairingFingerprint: PAIRING }) },
      nonceGuard: new SetNonceGuard(),
      audit,
      revokedAuthorities: revoked,
    };
    const attestation = signedAttestation(key);
    const trust = loaders(attestation, verifier);
    const first = await trust.loadOwnerAuthorityRules();
    expect(first.map((rule) => rule.matchValue)).toContain("gmail_send");
    expect(first.map((rule) => rule.matchValue)).toContain("user_computer_close_app");
    expect(first.map((rule) => rule.matchValue)).not.toContain("user_computer_shell");
    expect(first.map((rule) => rule.matchValue)).not.toContain("browseract");

    // Repeated tool calls reuse the single verified attestation: a legitimate
    // authority must not self-revoke after the first call.
    const second = await trust.loadOwnerAuthorityRules();
    expect(second.map((rule) => rule.matchValue)).toContain("user_computer_close_app");

    revoked.add("cc-integration");
    // Revocation is fresh even though verification is cached.
    const afterLiveRevocation = await trust.loadOwnerAuthorityRules();
    expect(afterLiveRevocation.map((rule) => rule.matchValue)).not.toContain("user_computer_close_app");
    const freshChallenge = "challenge-revocation-1234";
    const freshVerifier = { ...verifier, nonceGuard: new SetNonceGuard() };
    const freshAttestation = signedAttestation(key, freshChallenge);
    const afterRevocation = await loaders(freshAttestation, freshVerifier, freshChallenge).loadOwnerAuthorityRules();
    expect(afterRevocation.map((rule) => rule.matchValue)).not.toContain("user_computer_close_app");
    expect(afterRevocation.map((rule) => rule.matchValue)).toContain("gmail_send");
    expect(JSON.stringify(audit.events)).not.toContain("signature");
    expect(JSON.stringify(audit.events)).not.toContain(CORRELATION);
  });
});

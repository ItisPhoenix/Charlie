import { describe, expect, it } from "vitest";
import {
  createOwnerActivationAuthorization,
  generateOwnerAuthorizationKeyPair,
  verifyOwnerActivationAuthorization,
  type AuthenticatedOwnerContext,
  type OwnerAuthorizationKeyStore,
} from "./owner-activation-authorization.js";
import { InMemoryAuthorityAudit, SetNonceGuard } from "./owner-authority-audit.js";

const OWNER = "user-owner-1";
const DEVICE = "cmwnr2muf002i07pivtbk1oej";
const SPACE = "space-1";
const CHALLENGE = "activation-challenge-1234";
const CORRELATION = "corr-abcdef123456";
const SCOPES = ["computer_control"];

function setup() {
  const key = generateOwnerAuthorizationKeyPair();
  const keyStore: OwnerAuthorizationKeyStore = {
    get(keyId) {
      return keyId === key.keyId
        ? { keyId: key.keyId, publicKey: key.publicKey, issuer: "ubuntu-owner" }
        : null;
    },
  };
  const deps = { keyStore, replayGuard: new SetNonceGuard(), audit: new InMemoryAuthorityAudit() };
  const proof = (overrides: Record<string, unknown> = {}) =>
    createOwnerActivationAuthorization({
      owner: OWNER, spaceId: SPACE, deviceId: DEVICE, scopes: SCOPES,
      challenge: CHALLENGE, correlationId: CORRELATION,
      privatePem: key.privatePem, keyId: key.keyId,
      ...overrides,
    });
  const context = (overrides: Partial<AuthenticatedOwnerContext> = {}): AuthenticatedOwnerContext => ({
    authenticatedOwnerPrincipal: OWNER, authenticatedSpaceId: SPACE,
    authenticatedDeviceId: DEVICE, runOrigin: "owner", challenge: CHALLENGE,
    expectedScopes: SCOPES, ...overrides,
  });
  return { key, deps, proof, context };
}

describe("cryptographic owner activation authorization", () => {
  it("accepts valid owner proof", async () => {
    const s = setup();
    const result = await verifyOwnerActivationAuthorization(s.proof(), s.context(), s.deps);
    expect(result.ok).toBe(true);
  });

  it.each([
    ["agent", { runOrigin: "agent" as const }],
    ["background", { runOrigin: "background" as const }],
    ["channel", { runOrigin: "channel" as const }],
  ])("rejects non-owner origin %s", async (_name, override) => {
    const s = setup();
    expect((await verifyOwnerActivationAuthorization(s.proof(), s.context(override), s.deps)).ok).toBe(false);
  });

  it.each([
    { owner: "attacker" },
    { spaceId: "space-other" },
    { deviceId: "other-device" },
    { scopes: ["computer_control", "agent_delegation"] },
    { challenge: "other-challenge-1234" },
    { ttlSeconds: -1 },
  ])("rejects wrong binding or expiry %o", async (override) => {
    const s = setup();
    expect((await verifyOwnerActivationAuthorization(s.proof(override), s.context(), s.deps)).ok).toBe(false);
  });

  it("rejects corrupted signature and replayed authorization", async () => {
    const s = setup();
    const bad = s.proof();
    bad.signature = "AQ";
    expect((await verifyOwnerActivationAuthorization(bad, s.context(), s.deps)).ok).toBe(false);
    const valid = s.proof();
    expect((await verifyOwnerActivationAuthorization(valid, s.context(), s.deps)).ok).toBe(true);
    expect((await verifyOwnerActivationAuthorization(valid, s.context(), s.deps)).ok).toBe(false);
  });

  it("rejects a bare explicit-confirmation flag with no proof", async () => {
    const s = setup();
    expect((await verifyOwnerActivationAuthorization(null, s.context(), s.deps)).ok).toBe(false);
    expect((await verifyOwnerActivationAuthorization({ confirmExplicitOwnerGrant: true }, s.context(), s.deps)).ok).toBe(false);
  });

  it("redacts failed-verification audit events", async () => {
    const s = setup();
    const proof = s.proof();
    proof.signature = "MUST-NOT-APPEAR";
    await verifyOwnerActivationAuthorization(proof, s.context(), s.deps);
    const text = JSON.stringify((s.deps.audit as InMemoryAuthorityAudit).events);
    expect(text).toContain("owner_verification_failed");
    expect(text).not.toContain("MUST-NOT-APPEAR");
    expect(text).not.toContain(CHALLENGE);
  });
});

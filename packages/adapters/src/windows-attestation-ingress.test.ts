import { generateKeyPairSync, sign } from "node:crypto";
import { describe, expect, it } from "vitest";
import type { RunContext } from "./run-context.js";
import { canonicalJson, DEFAULT_REQUIRED_OPERATIONS } from "./windows-owner-authority.js";
import { InMemoryAuthorityAudit, SetNonceGuard } from "./owner-authority-audit.js";
import {
  DatabaseNonceGuard,
  MemoryAuthorityPersistence,
} from "./authority-state-store.js";
import { revokedAuthorityLookup } from "./owner-authority-status.js";
import { acquireWindowsAuthority } from "./windows-attestation-ingress.js";
import { createRunTrustLoaders } from "./run-trust.js";
import { USER_COMPUTER_CLOSE_TOOL } from "./user-computer-tools.js";
import { userComputerGate } from "./run-tools-user-computer.js";

const OWNER = "user-owner-1";
const DEVICE = "cmwnr2muf002i07pivtbk1oej";
const SPACE = "space-1";
const PAIRING = "a".repeat(64);
const AUTHORITY = "cc-ingress-1";
const TXN = "txn-ingress-1";

function keyPair() {
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  const der = publicKey.export({ type: "spki", format: "der" });
  return {
    privatePem: privateKey.export({ type: "pkcs8", format: "pem" }).toString(),
    publicKey: der.toString("base64url"),
    kid: der.toString("base64url").slice(0, 16),
  };
}

function attestation(key: ReturnType<typeof keyPair>, challenge: string, overrides: Record<string, unknown> = {}) {
  const now = Math.floor(Date.now() / 1000);
  const payload: Record<string, unknown> = {
    alg: "Ed25519", kind: "computerControlAttestation", active: true, version: 1,
    owner: OWNER, deviceId: DEVICE, spaceId: SPACE, pairingFingerprint: PAIRING,
    authorityId: AUTHORITY, activationTxn: TXN,
    operations: DEFAULT_REQUIRED_OPERATIONS, grantedAt: now - 10,
    issuedAt: now, expiresAt: now + 60, nonce: challenge,
    ...overrides,
  };
  const signature = sign(null, Buffer.from(canonicalJson(payload), "utf8"), key.privatePem).toString("base64url");
  return { ...payload, kid: key.kid, signature };
}

function harness(key: ReturnType<typeof keyPair>, opts: { enrolled?: boolean; revoke?: () => boolean } = {}) {
  const enrolled = opts.enrolled !== false;
  const persistence = new MemoryAuthorityPersistence();
  const builder = (challenge: string) => attestation(key, challenge);
  const challenges: string[] = [];
  const gateway: any = {
    connected: async () => ({ deviceId: DEVICE, name: "windows", platform: "win32" }),
    pairedSince: async () => new Date(Date.now() - 60_000),
    request: async function* <T>(_userId: string, request: { challenge: string }) {
      challenges.push(request.challenge);
      yield { value: builder(request.challenge) as T };
    },
  };
  const audit = new InMemoryAuthorityAudit();
  const provider = {
    trustStore: {
      get: (kid: string) => enrolled && kid === key.kid
        ? { keyId: key.kid, publicKey: key.publicKey, deviceId: DEVICE, pairingFingerprint: PAIRING }
        : null,
    },
    nonceGuard: new DatabaseNonceGuard(persistence, "attestation"),
    audit,
    revokedAuthorityLookup: revokedAuthorityLookup(persistence),
  };
  const ctx = {
    deps: {
      userDevices: gateway,
      prisma: { externalEffect: { findFirst: async () => null, findMany: async () => [] } },
    },
    run: { userId: OWNER, spaceId: SPACE },
    source: { userComputerOwner: OWNER },
    context: { signal: new AbortController().signal },
    bot: { id: "bot-1" },
  } as unknown as RunContext;
  return { gateway, provider, ctx, persistence, audit, challenges };
}

function loadersFor(
  authority: Awaited<ReturnType<typeof acquireWindowsAuthority>>,
  ownerStarted = true,
  now?: () => number,
) {
  const prisma = {
    spaceSettingOverride: { findUnique: async () => null },
    userActionApprovalRule: { findMany: async () => [] },
    actionApprovalRule: { findMany: async () => [] },
    externalEffect: { findMany: async () => [] },
  };
  return createRunTrustLoaders({ prisma } as never, {
    run: { userId: OWNER, spaceId: SPACE, trigger: "user" },
    runId: "run-ingress-1", botId: "bot-1", taskPrompt: "close Calculator",
    ownerStartedRun: ownerStarted, messagingChannelRun: false,
    sourceMessage: { role: "user", blocks: [] }, connectedPlugins: [],
    windowsAuthority: authority ?? undefined,
    ...(now ? { now } : {}),
  });
}

describe("real gateway attestation ingress", () => {
  it("verifies a signed attestation and authorizes the exact tool in the real gate", async () => {
    const key = keyPair();
    const h = harness(key);
    const authority = await acquireWindowsAuthority(h.gateway, h.provider, {
      userId: OWNER, spaceId: SPACE, deviceId: DEVICE, botId: "bot-1", runId: "run-ingress-1",
      signal: new AbortController().signal,
    });
    expect(authority?.verification.ok).toBe(true);
    expect(h.challenges[0]).toMatch(/^[A-Za-z0-9_-]{16,128}$/);

    const loaders = loadersFor(authority);
    (h.ctx as { trust?: unknown }).trust = loaders;
    expect((await loaders.loadVerifiedWindowsAuthority())?.operations).toContain("appClose");
    expect(await userComputerGate(h.ctx, false, USER_COMPUTER_CLOSE_TOOL, { app: "Calculator" })).toBe("allow");
    // The rules include only signed computer-control tools.
    const rules = await loaders.loadOwnerAuthorityRules();
    expect(rules.map((rule) => rule.matchValue)).toContain(USER_COMPUTER_CLOSE_TOOL);
    expect(rules.map((rule) => rule.matchValue)).not.toContain("user_computer_shell");
  });

  it("fails closed for invalid signature, wrong bindings and no enrolled key", async () => {
    const key = keyPair();
    const valid = await acquireWindowsAuthority(
      harness(key).gateway, harness(key).provider,
      { userId: OWNER, spaceId: SPACE, deviceId: DEVICE, botId: "bot-1", runId: "r", signal: new AbortController().signal },
    );
    expect(valid?.verification.ok).toBe(true);

    const bad = harness(key);
    bad.gateway.request = async function* <T>() { yield { value: attestation(key, "challenge-abcdef123456", { owner: "attacker" }) as T }; };
    expect(await acquireWindowsAuthority(bad.gateway, bad.provider, {
      userId: OWNER, spaceId: SPACE, deviceId: DEVICE, botId: "bot-1", runId: "r", signal: new AbortController().signal,
    })).toBeNull();

    const noKeys = harness(key, { enrolled: false });
    expect(await acquireWindowsAuthority(noKeys.gateway, noKeys.provider, {
      userId: OWNER, spaceId: SPACE, deviceId: DEVICE, botId: "bot-1", runId: "r", signal: new AbortController().signal,
    })).toBeNull();
  });

  it("denies a background/agent-origin run and revokes on the next action", async () => {
    const key = keyPair();
    const h = harness(key);
    const authority = await acquireWindowsAuthority(h.gateway, h.provider, {
      userId: OWNER, spaceId: SPACE, deviceId: DEVICE, botId: "bot-1", runId: "run-ingress-1",
      signal: new AbortController().signal,
    });
    expect(authority).not.toBeNull();
    const background = loadersFor(authority, false);
    expect(await background.loadVerifiedWindowsAuthority()).toBeNull();

    const loaders = loadersFor(authority);
    expect(await loaders.loadVerifiedWindowsAuthority()).not.toBeNull();
    await h.persistence.saveState({
      authorityId: AUTHORITY, userId: OWNER, spaceId: SPACE, activationTxn: TXN,
      scopes: DEFAULT_REQUIRED_OPERATIONS.map((op) => `tool:${op}`),
      issuedAt: null, expiresAt: null, revokedAt: new Date().toISOString(),
    });
    expect(await loaders.loadVerifiedWindowsAuthority()).toBeNull();
  });

  it("stops trusting a cached attestation once its signed expiry passes", async () => {
    const key = keyPair();
    const h = harness(key);
    const authority = await acquireWindowsAuthority(h.gateway, h.provider, {
      userId: OWNER, spaceId: SPACE, deviceId: DEVICE, botId: "bot-1", runId: "run-expiry",
      signal: new AbortController().signal,
    });
    expect(authority).not.toBeNull();
    const expiresAt = authority!.attestation.expiresAt;
    let clock = expiresAt - 1;
    const loaders = loadersFor(authority, true, () => clock);
    expect(await loaders.loadVerifiedWindowsAuthority()).not.toBeNull();
    clock = expiresAt;
    expect(await loaders.loadVerifiedWindowsAuthority()).toBeNull();
    expect(await loaders.loadOwnerAuthorityRules()).toEqual([]);
  });

  it("rejects a replayed attestation and handles concurrent requests independently", async () => {
    const key = keyPair();
    const h = harness(key);
    const req = {
      userId: OWNER, spaceId: SPACE, deviceId: DEVICE, botId: "bot-1", runId: "r",
      signal: new AbortController().signal,
    };
    const results = await Promise.all([
      acquireWindowsAuthority(h.gateway, h.provider, req),
      acquireWindowsAuthority(h.gateway, h.provider, req),
    ]);
    expect(results.every((result) => result?.verification.ok)).toBe(true);
    expect(new Set(h.challenges).size).toBe(2);

    // Replaying the exact same signed attestation against the same challenge is refused.
    const challenge = h.challenges[0]!;
    const replayDeps = {
      trustStore: h.provider.trustStore,
      nonceGuard: new SetNonceGuard(),
      audit: new InMemoryAuthorityAudit(),
      revokedAuthorityLookup: h.provider.revokedAuthorityLookup,
    };
    const verify = await import("./windows-owner-authority.js");
    const signed = attestation(key, challenge);
    const context = {
      authenticatedOwnerPrincipal: OWNER, authenticatedDeviceId: DEVICE,
      authenticatedSpaceId: SPACE, challenge,
    };
    const first = await verify.verifyWindowsComputerControlAuthority(signed, context, replayDeps);
    const second = await verify.verifyWindowsComputerControlAuthority(signed, context, replayDeps);
    expect(first.ok).toBe(true);
    expect(second.ok).toBe(false);
  });
});

import { generateKeyPairSync, sign } from "node:crypto";
import { describe, expect, it, vi } from "vitest";
import type { HostComputerRequest } from "./host-computer-protocol.js";
import { userComputerGate } from "./run-tools-user-computer.js";
import type { RunContext } from "./run-context.js";
import {
  USER_COMPUTER_ACT_TOOL,
  USER_COMPUTER_CLOSE_TOOL,
  USER_COMPUTER_LAUNCH_TOOL,
  USER_COMPUTER_SHELL_TOOL,
  USER_COMPUTER_WINDOW_LIST_TOOL,
  USER_COMPUTER_WINDOW_MANAGE_TOOL,
} from "./user-computer-tools.js";
import type { UserDeviceGateway } from "./user-device-protocol.js";
import { canonicalJson, DEFAULT_REQUIRED_OPERATIONS } from "./windows-owner-authority.js";
import { InMemoryAuthorityAudit } from "./owner-authority-audit.js";
import { DatabaseNonceGuard, MemoryAuthorityPersistence } from "./authority-state-store.js";
import { revokedAuthorityLookup } from "./owner-authority-status.js";
import { acquireWindowsAuthority } from "./windows-attestation-ingress.js";
import { createRunTrustLoaders } from "./run-trust.js";

const DEVICE = "cmwnr2muf002i07pivtbk1oej";
const OTHER_DEVICE = "cmwn-device-other";
const OWNER = "user-1";
const SPACE = "space-1";
const PAIRING = "a".repeat(64);
const PAIRED = new Date("2026-01-01T00:00:00Z");
const AUTHORITY = "cc-1";
const TXN = "txn-1";

function keyPair() {
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  const der = publicKey.export({ type: "spki", format: "der" });
  return {
    privatePem: privateKey.export({ type: "pkcs8", format: "pem" }).toString(),
    publicKey: der.toString("base64url"),
    kid: der.toString("base64url").slice(0, 16),
  };
}

function signedAttestation(key: ReturnType<typeof keyPair>, challenge: string, overrides: Record<string, unknown> = {}) {
  const now = Math.floor(Date.now() / 1000);
  const payload: Record<string, unknown> = {
    alg: "Ed25519", kind: "computerControlAttestation", active: true, version: 1,
    owner: OWNER, deviceId: DEVICE, spaceId: SPACE, pairingFingerprint: PAIRING,
    authorityId: AUTHORITY, activationTxn: TXN,
    operations: DEFAULT_REQUIRED_OPERATIONS, grantedAt: Math.floor(PAIRED.getTime() / 1000) + 1,
    issuedAt: now, expiresAt: now + 60, nonce: challenge, ...overrides,
  };
  const signature = sign(null, Buffer.from(canonicalJson(payload), "utf8"), key.privatePem).toString("base64url");
  return { ...payload, kid: key.kid, signature };
}

async function setup(options: {
  frame?: unknown;
  overrides?: Record<string, unknown>;
  connected?: boolean;
  pairedSince?: Date | null;
  throwOnRequest?: boolean;
  owner?: string | null;
  fingerprint?: string;
  enrolled?: boolean;
  useOtherDevice?: boolean;
  requiredOperations?: readonly string[];
} = {}) {
  const key = keyPair();
  const requests: HostComputerRequest[] = [];
  const persistence = new MemoryAuthorityPersistence();
  const provider = {
    trustStore: {
      get: (kid: string) => options.enrolled === false || kid !== key.kid ? null : {
        keyId: key.kid, publicKey: key.publicKey, deviceId: DEVICE,
        pairingFingerprint: options.fingerprint ?? PAIRING,
      },
    },
    nonceGuard: new DatabaseNonceGuard(persistence, "attestation"),
    audit: new InMemoryAuthorityAudit(),
    revokedAuthorityLookup: revokedAuthorityLookup(persistence),
  };
  const gateways: UserDeviceGateway = {
    connected: async () =>
      options.connected === false ? null : { deviceId: DEVICE, name: "Laptop", platform: "win32" },
    pairedSince: async () => ("pairedSince" in options ? options.pairedSince ?? null : PAIRED),
    async *request<T>(_userId: string, request: HostComputerRequest, _signal: AbortSignal) {
      requests.push(request);
      if (options.throwOnRequest) throw new Error("device disconnected");
      const value = options.frame !== undefined
        ? options.frame
        : signedAttestation(key, (request as { challenge: string }).challenge, options.overrides ?? {});
      yield { value } as T;
    },
  };
  const ctx = {
    deps: {
      userDevices: gateways,
      prisma: {
        externalEffect: {
          findFirst: vi.fn(async () => null),
          findMany: vi.fn(async () => []),
        },
      },
    },
    bot: { id: "bot-1" },
    runId: "run-1",
    run: { spaceId: SPACE, userId: OWNER },
    source: { userComputerOwner: "owner" in options ? options.owner ?? undefined : OWNER },
    context: { signal: new AbortController().signal },
  } as unknown as RunContext;

  if ("pairedSince" in options && !options.pairedSince) {
    // Gate refuses before any device request; no trust loader needed.
    return { ctx, requests };
  }
  const connected = await gateways.connected(OWNER);
  const authority = connected ? await acquireWindowsAuthority(gateways, provider, {
    userId: OWNER, spaceId: SPACE,
    deviceId: options.useOtherDevice ? OTHER_DEVICE : connected.deviceId,
    botId: "bot-1", runId: "run-1", signal: new AbortController().signal,
    requiredOperations: options.requiredOperations,
  }) : null;
  const loaders = createRunTrustLoaders({ prisma: {} } as never, {
    run: { userId: OWNER, spaceId: SPACE, trigger: "user" },
    runId: "run-1", botId: "bot-1", taskPrompt: "close Calculator",
    ownerStartedRun: true, messagingChannelRun: false,
    sourceMessage: { role: "user", blocks: [] }, connectedPlugins: [],
    windowsAuthority: authority ?? undefined,
  });
  (ctx as { trust?: unknown }).trust = loaders;
  return { ctx, requests };
}

const gate = (ctx: RunContext) =>
  userComputerGate(ctx, false, USER_COMPUTER_CLOSE_TOOL, { app: "Calculator" });

describe("owner-mode close gate (real signed ingress)", () => {
  it("allows the close without a prior effect when authority is verified", async () => {
    const { ctx, requests } = await setup();
    await expect(gate(ctx)).resolves.toBe("allow");
    expect(requests).toHaveLength(1);
    expect(requests[0]?.method).toBe("computerControlAuthority");
    expect(requests[0]).toHaveProperty("challenge");
    expect(JSON.stringify(requests[0])).not.toContain(OWNER);
    expect(JSON.stringify(requests[0])).not.toContain(DEVICE);
  });

  it("asks when the device reports no active authority", async () => {
    const { ctx } = await setup({ frame: { active: false } });
    await expect(gate(ctx)).resolves.toBe("ask");
  });

  it("asks when the authority owner does not match the run owner", async () => {
    const { ctx } = await setup({ overrides: { owner: "someone-else" } });
    await expect(gate(ctx)).resolves.toBe("ask");
  });

  it("asks when the authority device does not match the connected device", async () => {
    const { ctx } = await setup({ overrides: { deviceId: OTHER_DEVICE } });
    await expect(gate(ctx)).resolves.toBe("ask");
  });

  it("asks when appClose is not in the granted operations", async () => {
    const { ctx } = await setup({ overrides: { operations: ["appLaunch"] } });
    await expect(gate(ctx)).resolves.toBe("ask");
  });

  it("asks when the pairing fingerprint does not match current enrollment", async () => {
    const { ctx } = await setup({ fingerprint: "b".repeat(64) });
    await expect(gate(ctx)).resolves.toBe("ask");
  });

  it("accepts a valid authority with a fresh verifier challenge", async () => {
    const { ctx } = await setup({ pairedSince: new Date(Date.now() - 60_000) });
    await expect(gate(ctx)).resolves.toBe("allow");
  });

  it("asks when the device is offline or the owner cannot be resolved", async () => {
    await expect(gate((await setup({ connected: false })).ctx)).resolves.toBe("ask");
    await expect(gate((await setup({ owner: null })).ctx)).resolves.toBe("ask");
  });

  it("fails closed on a disconnected or malformed response", async () => {
    await expect(gate((await setup({ throwOnRequest: true })).ctx)).resolves.toBe("ask");
    await expect(gate((await setup({ frame: { active: "yes" } })).ctx)).resolves.toBe("ask");
    await expect(gate((await setup({ overrides: { version: 2 } })).ctx)).resolves.toBe("ask");
    await expect(gate((await setup({ enrolled: false })).ctx)).resolves.toBe("ask");
  });

  it("always denies when the run is blocked", async () => {
    const { ctx } = await setup();
    await expect(userComputerGate(ctx, true, USER_COMPUTER_CLOSE_TOOL, {})).resolves.toBe("deny");
  });

  it("does not let an unpaired owner reach the device", async () => {
    const { ctx, requests } = await setup({ pairedSince: null });
    await expect(gate(ctx)).resolves.toBe("ask");
    expect(requests).toHaveLength(0);
  });
});

describe("routine app/window tools under standing authority", () => {
  const cases = [
    [USER_COMPUTER_WINDOW_LIST_TOOL, "windowList"],
    [USER_COMPUTER_WINDOW_MANAGE_TOOL, "windowManage"],
    [USER_COMPUTER_LAUNCH_TOOL, "appLaunch"],
    [USER_COMPUTER_CLOSE_TOOL, "appClose"],
  ] as const;

  it.each(cases)("allows %s when its operation is granted", async (tool, op) => {
    const { ctx } = await setup({ overrides: { operations: [op] }, requiredOperations: [op] });
    await expect(userComputerGate(ctx, false, tool, { app: "Calculator" })).resolves.toBe("allow");
  });

  it("asks when the specific operation is not granted", async () => {
    const { ctx } = await setup({ overrides: { operations: ["appClose"] } });
    await expect(userComputerGate(ctx, false, USER_COMPUTER_WINDOW_LIST_TOOL, {})).resolves.toBe("ask");
  });

  it("keeps screen and shell on their separate approval paths", async () => {
    for (const tool of [USER_COMPUTER_ACT_TOOL, USER_COMPUTER_SHELL_TOOL]) {
      const { ctx } = await setup();
      await expect(userComputerGate(ctx, false, tool, { app: "Calculator" })).resolves.toBe("ask");
    }
  });

  it("still denies when a central deny rule is present", async () => {
    const { ctx } = await setup();
    await expect(userComputerGate(ctx, true, USER_COMPUTER_WINDOW_LIST_TOOL, {})).resolves.toBe("deny");
  });
});

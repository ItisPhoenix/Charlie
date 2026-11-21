import { describe, expect, it } from "vitest";
import { DatabaseNonceGuard, MemoryAuthorityPersistence } from "./authority-state-store.js";

const NONCE_A = "nonce-abcdefghijklmnop";
const NONCE_B = "nonce-qrstuvwxyz012345";

type Backing = {
  states: ReturnType<typeof state>[];
  nonces: Map<string, { kind: string; expiresAt: number }>;
};

function backing(): Backing {
  return { states: [], nonces: new Map() };
}

function state(overrides: Record<string, unknown> = {}) {
  return {
    authorityId: "cc-test-1",
    userId: "user-owner-1",
    spaceId: "space-1",
    activationTxn: "txn-1",
    scopes: ["tool:gmail_send"],
    issuedAt: "2026-11-21T10:00:00.000Z",
    expiresAt: "2026-11-21T10:05:00.000Z",
    revokedAt: null,
    ...overrides,
  };
}

describe("persistent replay guard", () => {
  it("rejects duplicates and concurrent attempts across instances", async () => {
    const store = backing();
    const t0 = Date.now();
    const g1 = new DatabaseNonceGuard(new MemoryAuthorityPersistence(store), "attestation");
    const g2 = new DatabaseNonceGuard(new MemoryAuthorityPersistence(store), "attestation");
    const results = await Promise.all([
      g1.consume(NONCE_A, t0),
      g2.consume(NONCE_A, t0),
      g1.consume(NONCE_B, t0),
    ]);
    expect(results).toEqual([true, false, true]);
    expect(await g2.consume(NONCE_A, t0)).toBe(false);
  });

  it("survives a process restart and honours the TTL", async () => {
    const store = backing();
    const t0 = Date.now();
    const beforeRestart = new DatabaseNonceGuard(new MemoryAuthorityPersistence(store));
    expect(await beforeRestart.consume(NONCE_A, t0)).toBe(true);
    const afterRestart = new DatabaseNonceGuard(new MemoryAuthorityPersistence(store));
    expect(await afterRestart.consume(NONCE_A, t0 + 100)).toBe(false);
    // After the TTL elapsed the nonce can be spent again.
    expect(await afterRestart.consume(NONCE_A, t0 + 700_000)).toBe(true);
  });

  it("rejects malformed nonces", async () => {
    const guard = new DatabaseNonceGuard(new MemoryAuthorityPersistence());
    expect(await guard.consume("short")).toBe(false);
    expect(await guard.consume("bad nonce with spaces")).toBe(false);
  });
});

describe("persistent authority state", () => {
  it("records grant, revocation and survives restarts", async () => {
    const backing = { states: [] as ReturnType<typeof state>[] };
    const db1 = new MemoryAuthorityPersistence(backing);
    await db1.saveState(state());
    expect((await db1.getState({ userId: "user-owner-1", spaceId: "space-1" }))?.authorityId).toBe("cc-test-1");

    const db2 = new MemoryAuthorityPersistence(backing);
    expect(await db2.markRevoked({ userId: "user-owner-1", spaceId: "space-1" }, undefined, new Date())).toBe(1);
    expect((await db2.getState({ userId: "user-owner-1", spaceId: "space-1" }))?.revokedAt).not.toBeNull();
    expect(await db2.revokedIds()).toContain("cc-test-1");
    expect(await db2.revokedIds()).toContain("txn-1");
  });

  it("re-grant clears a prior revocation", async () => {
    const db = new MemoryAuthorityPersistence();
    await db.saveState(state());
    await db.markRevoked({ userId: "user-owner-1", spaceId: "space-1" }, undefined, new Date());
    await db.saveState(state({ revokedAt: null }));
    expect((await db.getState({ userId: "user-owner-1", spaceId: "space-1" }))?.revokedAt).toBeNull();
  });
});

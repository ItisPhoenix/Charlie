import { describe, expect, it, vi } from "vitest";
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
    expect((await db1.getState({ userId: "user-owner-1", spaceId: "space-1" }))?.authorityId).toBe(
      "cc-test-1",
    );

    const db2 = new MemoryAuthorityPersistence(backing);
    expect(
      await db2.markRevoked({ userId: "user-owner-1", spaceId: "space-1" }, undefined, new Date()),
    ).toBe(1);
    expect(
      (await db2.getState({ userId: "user-owner-1", spaceId: "space-1" }))?.revokedAt,
    ).not.toBeNull();
    expect(await db2.revokedIds()).toContain("cc-test-1");
    expect(await db2.revokedIds()).toContain("txn-1");
  });

  it("rejects reactivation of a revoked authority and requires a new authority id", async () => {
    const db = new MemoryAuthorityPersistence();
    await db.saveState(state());
    await db.markRevoked({ userId: "user-owner-1", spaceId: "space-1" }, undefined, new Date());
    await expect(db.saveState(state({ revokedAt: null }))).rejects.toThrow(/reactivated/);
    await db.saveState(state({ authorityId: "cc-test-2", activationTxn: "txn-2", revokedAt: null }));
    const current = await db.getState({ userId: "user-owner-1", spaceId: "space-1" });
    expect(current?.authorityId).toBe("cc-test-2");
    expect(current?.revokedAt).toBeNull();
  });

  it("canonicalizes scopes so a targeted revocation matches what was saved", async () => {
    const db = new MemoryAuthorityPersistence();
    await db.saveState(state({ scopes: ["Tool:Gmail_Send", " TOOL:Calendar.Read "] }));
    const scope = { userId: "user-owner-1", spaceId: "space-1" };
    expect((await db.getState(scope))?.scopes).toEqual(["tool:calendar.read", "tool:gmail_send"]);
    expect(await db.markRevoked(scope, ["tool:gmail_send"], new Date())).toBe(1);
    expect((await db.getState(scope))?.revokedAt).not.toBeNull();
    expect(await db.revokedIds()).toContain("cc-test-1");
    expect(await db.revokedIds()).toContain("txn-1");
  });

  it("revokes previously stored mixed-case scopes from a shared backing", async () => {
    const store = backing();
    store.states.push(
      state({
        authorityId: "cc-legacy",
        activationTxn: "txn-legacy",
        scopes: ["Tool:Legacy_Scope"],
      }),
    );
    const db = new MemoryAuthorityPersistence(store);
    expect(
      await db.markRevoked(
        { userId: "user-owner-1", spaceId: "space-1" },
        ["tool:legacy_scope"],
        new Date(),
      ),
    ).toBe(1);
    expect(await db.revokedIds()).toContain("cc-legacy");
    expect(await db.revokedIds()).toContain("txn-legacy");
  });

  it("revocation leaves unrelated scopes and authorities alone", async () => {
    const store = backing();
    const db = new MemoryAuthorityPersistence(store);
    await db.saveState(
      state({
        authorityId: "cc-a",
        activationTxn: "txn-a",
        spaceId: "space-a",
        scopes: ["Tool:A"],
      }),
    );
    await db.saveState(
      state({
        authorityId: "cc-b",
        activationTxn: "txn-b",
        spaceId: "space-b",
        scopes: ["tool:b"],
      }),
    );
    expect(
      await db.markRevoked({ userId: "user-owner-1", spaceId: "space-a" }, ["tool:a"], new Date()),
    ).toBe(1);
    expect(
      (await db.getState({ userId: "user-owner-1", spaceId: "space-a" }))?.revokedAt,
    ).not.toBeNull();
    expect(
      (await db.getState({ userId: "user-owner-1", spaceId: "space-b" }))?.revokedAt,
    ).toBeNull();

    await db.saveState(
      state({
        authorityId: "cc-c",
        activationTxn: "txn-c",
        spaceId: "space-c",
        scopes: ["tool:c"],
      }),
    );
    await db.saveState(
      state({
        authorityId: "cc-d",
        activationTxn: "txn-d",
        spaceId: "space-c",
        scopes: ["tool:d"],
      }),
    );
    expect(
      await db.markRevoked(
        { userId: "user-owner-1", spaceId: "space-c" },
        undefined,
        new Date(),
        "cc-c",
      ),
    ).toBe(1);
    const sameScope = store.states.filter((row) => row.spaceId === "space-c");
    expect(sameScope.find((row) => row.authorityId === "cc-c")?.revokedAt).not.toBeNull();
    expect(sameScope.find((row) => row.authorityId === "cc-d")?.revokedAt).toBeNull();
  });

  it("getState returns the newest row with a deterministic equal-time tie-break", async () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-11-21T10:00:00.000Z"));
      const db = new MemoryAuthorityPersistence();
      const scope = { userId: "user-owner-1", spaceId: "space-1" };
      await db.saveState(state({ authorityId: "cc-a", activationTxn: "txn-a" }));
      await db.saveState(state({ authorityId: "cc-z", activationTxn: "txn-z" }));
      expect((await db.getState(scope))?.authorityId).toBe("cc-z");

      vi.setSystemTime(new Date("2026-11-21T10:01:00.000Z"));
      expect(await db.markRevoked(scope, ["tool:gmail_send"], new Date(), "cc-a")).toBe(1);
      expect((await db.getState(scope))?.authorityId).toBe("cc-a");
      expect((await db.getState(scope))?.revokedAt).not.toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });
});


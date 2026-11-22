import { describe, expect, it } from "vitest";
import { MemoryAuthorityPersistence } from "./authority-state-store.js";
import { queryOwnerAuthorityStatus, revokedAuthorityLookup } from "./owner-authority-status.js";

const SCOPE = { userId: "user-owner-1", spaceId: "space-1" };
const NOW = Date.parse("2026-11-21T12:00:00.000Z");

function prisma(scopes: string[]) {
  return {
    spaceSettingOverride: { findUnique: async () => null },
    userActionApprovalRule: { findMany: async () => scopes.map((matchValue) => ({ matchValue })) },
    actionApprovalRule: { findMany: async () => [] },
  } as never;
}

function state(overrides: Record<string, unknown> = {}) {
  return {
    authorityId: "cc-status-1",
    userId: SCOPE.userId,
    spaceId: SCOPE.spaceId,
    activationTxn: "txn-status-1",
    scopes: ["tool:gmail_send"],
    issuedAt: "2026-11-21T11:55:00.000Z",
    expiresAt: "2026-11-21T12:05:00.000Z",
    revokedAt: null,
    ...overrides,
  };
}

async function withState(row: ReturnType<typeof state> | null, scopes: string[], now = NOW) {
  const persistence = new MemoryAuthorityPersistence();
  if (row) await persistence.saveState(row);
  return queryOwnerAuthorityStatus(persistence, prisma(scopes), SCOPE, now);
}

describe("verified authority status", () => {
  it("reports missing when nothing is persisted", async () => {
    const status = await withState(null, []);
    expect(status.state).toBe("missing");
    expect(status.active).toBe(false);
  });

  it("reports active with real persisted fields", async () => {
    const status = await withState(state(), ["tool:gmail_send"]);
    expect(status.state).toBe("active");
    expect(status.active).toBe(true);
    expect(status.authorityId).toBe("cc-status-1");
    expect(status.activationTxn).toBe("txn-status-1");
    expect(status.expiresAt).toBe("2026-11-21T12:05:00.000Z");
    expect(status.authorizationBasis).toBe("persisted-state");
    expect(status.reason).toContain("not cryptographically verified");
  });

  it("reports expired from the persisted expiry", async () => {
    const status = await withState(
      state(),
      ["tool:gmail_send"],
      Date.parse("2026-11-21T12:10:00.000Z"),
    );
    expect(status.state).toBe("expired");
    expect(status.expired).toBe(true);
  });

  it("reports revoked from the persisted revocation", async () => {
    const status = await withState(state({ revokedAt: "2026-11-21T12:01:00.000Z" }), []);
    expect(status.state).toBe("revoked");
    expect(status.revoked).toBe(true);
  });

  it("reports invalid for desynced state and orphan grants", async () => {
    expect((await withState(state(), ["tool:other"])).state).toBe("invalid");
    expect((await withState(null, ["tool:gmail_send"])).state).toBe("invalid");
    expect(
      (await withState(state({ revokedAt: "2026-11-21T12:01:00.000Z" }), ["tool:gmail_send"]))
        .state,
    ).toBe("invalid");
  });

  it("fails closed when the persisted grants cannot be read", async () => {
    const persistence = new MemoryAuthorityPersistence();
    await persistence.saveState(state());
    const broken = {
      spaceSettingOverride: { findUnique: async () => null },
      userActionApprovalRule: {
        findMany: async () => {
          throw new Error("db down");
        },
      },
    } as never;
    await expect(queryOwnerAuthorityStatus(persistence, broken, SCOPE, NOW)).rejects.toThrow(
      "db down",
    );
  });

  it("exposes live revoked ids for the attestation verifier", async () => {
    const persistence = new MemoryAuthorityPersistence();
    await persistence.saveState(state({ revokedAt: "2026-11-21T12:01:00.000Z" }));
    const lookup = revokedAuthorityLookup(persistence);
    const revoked = await lookup(["cc-status-1", "txn-status-1", "cc-other"]);
    expect(revoked.has("cc-status-1")).toBe(true);
    expect(revoked.has("txn-status-1")).toBe(true);
    expect(revoked.has("cc-other")).toBe(false);
  });
});

import { describe, expect, it } from "vitest";
import { MemoryAuthorityPersistence } from "./authority-state-store.js";

const state = (authorityId: string, scopes: string[] = ["computer:control"]) => ({
  authorityId, userId: "owner-1", spaceId: "space-1", activationTxn: `txn-${authorityId}`,
  scopes, issuedAt: new Date().toISOString(), expiresAt: new Date(Date.now() + 60_000).toISOString(), revokedAt: null,
});

describe("revoked authority cannot be reactivated", () => {
  it("rejects re-saving a revoked authority in memory persistence", async () => {
    const p = new MemoryAuthorityPersistence();
    await p.saveState(state("auth-1"));
    await p.markRevoked({ userId: "owner-1", spaceId: "space-1" }, undefined, new Date(), "auth-1");
    await expect(p.saveState(state("auth-1", ["computer:control", "owner:proof"]))).rejects.toThrow(/reactivated/);
    const current = await p.getState({ userId: "owner-1", spaceId: "space-1" });
    expect(current?.revokedAt).not.toBeNull();
    expect(current?.scopes).toEqual(["computer:control"]);
  });

  it("allows a legitimate new authority id after revocation", async () => {
    const p = new MemoryAuthorityPersistence();
    await p.saveState(state("auth-1"));
    await p.markRevoked({ userId: "owner-1", spaceId: "space-1" }, undefined, new Date(), "auth-1");
    await p.saveState(state("auth-2"));
    const current = await p.getState({ userId: "owner-1", spaceId: "space-1" });
    expect(current?.authorityId).toBe("auth-2");
    expect(current?.revokedAt).toBeNull();
  });
});

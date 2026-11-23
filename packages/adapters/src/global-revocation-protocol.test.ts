import { generateKeyPairSync } from "node:crypto";
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import type {
  OutboxStore, RevocationEventInput,
} from "./global-revocation-protocol.js";
import {
  assertEd25519PrivateKeyPem, backoffDelay, createPrismaOutboxStore, deriveRevocationStatus,
  DIRECTIVE_MAX_LIFETIME_SECONDS, enqueueRevocation, freshDirectiveForDelivery,
  loadRevocationSigningKeyPem, signDirective, verifyDirective,
} from "./global-revocation-protocol.js";

const { privateKey, publicKey } = generateKeyPairSync("ed25519");
const pem = privateKey.export({ type: "pkcs8", format: "pem" }).toString();
const pub = publicKey.export({ type: "spki", format: "der" }).toString("base64url");
const now = Math.floor(Date.now() / 1000);
const input: RevocationEventInput = {
  id: "rev-1", authorityId: "auth-1", activationTxn: "txn-1", userId: "owner-1",
  spaceId: "space-1", deviceId: "device-1", pairingId: "pair-1",
  scopes: ["computer:control"], origin: "ubuntu", nonce: "nonce-0123456789abcdef",
  issuedAt: now, expiresAt: now + 300,
};

function memoryOutbox(): OutboxStore & { rows: Map<string, RevocationEventInput> } {
  const rows = new Map<string, RevocationEventInput>();
  return {
    rows,
    async create(value) { if (rows.has(value.id)) return false; rows.set(value.id, value); return true; },
    async pending() { return [...rows.values()]; },
    async markAttempt() {},
    async acknowledge() { return true; },
  };
}

describe("global revocation protocol", () => {
  it("signs and verifies with exact binding", () => {
    const env = signDirective(input, pem);
    expect(verifyDirective(env, pub, now + 1)).toMatchObject({ id: "rev-1", authorityId: "auth-1" });
    expect(verifyDirective(env, pub, now + 301)).toBeNull();
    expect(verifyDirective(env, pub, now + 1, { userId: "other" })).toBeNull();
    expect(verifyDirective(env, pub, now + 1, { scopes: ["other"] })).toBeNull();
  });

  it("rejects forged and tampered directives", () => {
    const env = signDirective(input, pem);
    const other = generateKeyPairSync("ed25519");
    expect(verifyDirective(env, other.publicKey.export({ type: "spki", format: "der" }).toString("base64url"), now)).toBeNull();
    const value = JSON.parse(Buffer.from(env, "base64url").toString("utf8"));
    value.deviceId = "device-2";
    expect(verifyDirective(Buffer.from(JSON.stringify(value)).toString("base64url"), pub, now)).toBeNull();
  });

  it("derives honest status states", () => {
    expect(deriveRevocationStatus({ localRevoked: false, serverRevoked: false, localAcked: false, serverAcked: false })).toBe("ACTIVE");
    expect(deriveRevocationStatus({ localRevoked: true, serverRevoked: false, localAcked: false, serverAcked: false })).toBe("LOCAL_REVOKED");
    expect(deriveRevocationStatus({ localRevoked: false, serverRevoked: true, localAcked: false, serverAcked: false })).toBe("SERVER_REVOKED");
    expect(deriveRevocationStatus({ localRevoked: true, serverRevoked: true, localAcked: false, serverAcked: false })).toBe("REVOCATION_PENDING");
    expect(deriveRevocationStatus({ localRevoked: true, serverRevoked: true, localAcked: true, serverAcked: true })).toBe("GLOBAL_REVOKED");
    expect(deriveRevocationStatus({ localRevoked: true, serverRevoked: true, localAcked: true, serverAcked: true, failed: true })).toBe("REVOCATION_FAILED");
  });

  it("enqueues idempotently and backs off exponentially", async () => {
    const outbox = memoryOutbox();
    expect(await enqueueRevocation(outbox, input)).toBe(true);
    expect(await enqueueRevocation(outbox, input)).toBe(false);
    expect(outbox.rows.size).toBe(1);
    expect(backoffDelay(0)).toBe(1000);
    expect(backoffDelay(3)).toBe(8000);
  });

  it("signs the same event id that is sent as the outer eventId", () => {
    const env = signDirective({ ...input, eventId: input.id }, pem);
    const verified = verifyDirective(env, pub, now + 1);
    expect(verified?.id).toBe("rev-1");
    expect(verified?.eventId).toBe("rev-1");
    expect(() => signDirective({ ...input, eventId: "another-id" }, pem)).toThrow(/event id/);
  });

  it("refreshes only the freshness window for each delivery attempt", () => {
    const stale = { ...input, issuedAt: now - 1000, expiresAt: now - 700 };
    const attempt = freshDirectiveForDelivery(stale, now + 400);
    expect(attempt.id).toBe(stale.id);
    expect(attempt.eventId).toBe(stale.id);
    expect(attempt.authorityId).toBe(stale.authorityId);
    expect(attempt.pairingId).toBe(stale.pairingId);
    expect(attempt.nonce).toBe(stale.nonce);
    expect(attempt.issuedAt).toBe(now + 400);
    expect(attempt.expiresAt - attempt.issuedAt).toBe(DIRECTIVE_MAX_LIFETIME_SECONDS);
    const envelope = signDirective(attempt, pem);
    expect(verifyDirective(envelope, pub, now + 401)).toMatchObject({ id: stale.id });
    expect(verifyDirective(envelope, pub, now + 701)).toBeNull();
    expect(() => signDirective({ ...input, expiresAt: input.issuedAt + 301 }, pem))
      .toThrow(/300 seconds/);
  });

  it("loads a signing key only from a protected regular file", () => {
    const dir = mkdtempSync(join(tmpdir(), "rev-key-"));
    try {
      const keyPath = join(dir, "signing.key");
      writeFileSync(keyPath, pem);
      chmodSync(keyPath, 0o600);
      expect(loadRevocationSigningKeyPem(keyPath)).toBe(pem);
      expect(assertEd25519PrivateKeyPem(pem)).toBe(pem);
      chmodSync(keyPath, 0o644);
      expect(() => loadRevocationSigningKeyPem(keyPath)).toThrow(/protected/);
      expect(() => loadRevocationSigningKeyPem(undefined)).toThrow(/configured/);
      expect(() => assertEd25519PrivateKeyPem("not-a-pem")).toThrow();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("scopes pending queries to the exact owner and device when targeted", async () => {
    const seen: Array<Record<string, unknown>> = [];
    const foreign = {
      id: "foreign", authorityId: "auth-2", activationTxn: "txn-2", userId: "owner-2",
      spaceId: "space-2", deviceId: "device-2", pairingId: "pair-2", scopes: ["computer:control"],
      origin: "ubuntu", nonce: "nonce-foreign-abcdef12", issuedAt: now, expiresAt: now + 300,
      status: "PENDING", attempts: 0, nextAttemptAt: new Date(now * 1000),
    };
    const fake = {
      ownerRevocationEvent: {
        create: async () => ({}),
        findUnique: async () => null,
        findMany: async (args: Record<string, unknown>) => {
          seen.push(args);
          return [foreign]; // a misconfigured store that ignores its where clause
        },
        updateMany: async () => ({ count: 1 }),
      },
      $transaction: async <T>(fn: (tx: unknown) => Promise<T>) => fn(fake),
    };
    const pending = await createPrismaOutboxStore(fake).pending(now, 10, {
      userId: "owner-1", deviceId: "device-1",
    });
    expect(seen[0]?.where).toMatchObject({ userId: "owner-1", deviceId: "device-1" });
    expect(pending).toEqual([]); // foreign event never escapes the store
  });

  it("exposes a Prisma outbox factory", () => {
    const fake = {
      ownerRevocationEvent: {
        create: async () => ({}), findUnique: async () => null,
        findMany: async () => [], updateMany: async () => ({ count: 1 }),
      },
      $transaction: async <T>(fn: (tx: unknown) => Promise<T>) => fn(fake),
    };
    expect(typeof (createPrismaOutboxStore(fake) as unknown as Record<string, unknown>).enqueue).toBe("undefined");
    expect(typeof createPrismaOutboxStore(fake).create).toBe("function");
  });
});

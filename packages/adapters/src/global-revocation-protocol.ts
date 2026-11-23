/**
 * Durable, authenticated Owner Mode revocation protocol (Ubuntu authoritative).
 * PostgreSQL is the global authority store; Windows consent is an independent
 * local DENY mechanism. No GLOBAL_REVOKED state is derived from a single side.
 */
import { createPrivateKey, createPublicKey, sign, verify } from "node:crypto";
import { lstatSync, readFileSync } from "node:fs";

export type RevocationStatus =
  | "ACTIVE" | "LOCAL_REVOKED" | "SERVER_REVOKED"
  | "REVOCATION_PENDING" | "GLOBAL_REVOKED" | "REVOCATION_FAILED";

export interface RevocationEventInput {
  id: string;
  eventId?: string;
  authorityId: string;
  activationTxn: string;
  userId: string;
  spaceId: string;
  deviceId: string;
  pairingId: string;
  scopes: readonly string[];
  origin: "ubuntu" | "windows";
  nonce: string;
  issuedAt: number;
  expiresAt: number;
}

export interface RevocationDirective extends RevocationEventInput {
  alg: "Ed25519";
  kind: "authorityRevocation";
  issuer: "charlie-global-revocation-v1";
  signature: string;
}

/** Delivery envelopes are short lived; the durable event identity is unchanged. */
export const DIRECTIVE_MAX_LIFETIME_SECONDS = 300;
export const DIRECTIVE_CLOCK_SKEW_SECONDS = 60;

const ID = /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/;
const NONCE = /^[A-Za-z0-9_-]{16,128}$/;
const SIGNED_FIELDS = [
  "alg", "kind", "issuer", "id", "eventId", "authorityId", "activationTxn", "userId", "spaceId",
  "deviceId", "pairingId", "scopes", "origin", "nonce", "issuedAt", "expiresAt",
] as const;

function canonical(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
  if (value && typeof value === "object") {
    const obj = value as Record<string, unknown>;
    return `{${Object.keys(obj).sort().map((k) => `${JSON.stringify(k)}:${canonical(obj[k])}`).join(",")}}`;
  }
  return JSON.stringify(value);
}

function valid(input: RevocationEventInput): boolean {
  return [input.id, input.authorityId, input.activationTxn, input.userId, input.spaceId,
    input.deviceId, input.pairingId].every((v) => typeof v === "string" && ID.test(v))
    && typeof input.nonce === "string" && NONCE.test(input.nonce)
    && input.scopes.length > 0 && input.scopes.every((s) => typeof s === "string" && /^[A-Za-z0-9_.:@-]{1,256}$/.test(s))
    && Number.isFinite(input.issuedAt) && Number.isFinite(input.expiresAt)
    && input.expiresAt > input.issuedAt;
}

const MAX_KEY_FILE_BYTES = 16 * 1024;

/** Fail closed unless the supplied PEM is a usable Ed25519 private key. */
export function assertEd25519PrivateKeyPem(privateKeyPem: string | undefined): string {
  if (typeof privateKeyPem !== "string" || !privateKeyPem.trim()) {
    throw new Error("revocation signing key is not configured");
  }
  let key: ReturnType<typeof createPrivateKey>;
  try {
    key = createPrivateKey(privateKeyPem);
  } catch {
    throw new Error("revocation signing key is invalid");
  }
  if (key.asymmetricKeyType !== "ed25519") {
    throw new Error("revocation signing key must be Ed25519");
  }
  return privateKeyPem;
}

/**
 * Load the signing key from a protected local file. The file must be a regular,
 * non-symlink file that is not group/world readable or writable. Key material
 * never comes from the environment, database, logs or an image layer.
 */
export function loadRevocationSigningKeyPem(path: string | undefined): string {
  if (typeof path !== "string" || !path.trim()) {
    throw new Error("revocation signing key file is not configured");
  }
  const stats = lstatSync(path);
  if (!stats.isFile() || (stats.mode & 0o077) !== 0 || stats.size > MAX_KEY_FILE_BYTES) {
    throw new Error("revocation signing key file is not a protected regular file");
  }
  return assertEd25519PrivateKeyPem(readFileSync(path, "utf8"));
}

/**
 * Build the event for one delivery attempt. Identity, authority and nonce come
 * from the durable outbox event; only the freshness window is renewed, so a
 * retry after the original envelope expired is still verifiable.
 */
export function freshDirectiveForDelivery(
  event: RevocationEventInput, now: number,
): RevocationEventInput {
  const issuedAt = Math.floor(now);
  return {
    ...event,
    eventId: event.id,
    origin: "ubuntu",
    issuedAt,
    expiresAt: issuedAt + DIRECTIVE_MAX_LIFETIME_SECONDS,
  };
}

/** Sign a revocation directive with an enrolled Ed25519 key. */
export function signDirective(input: RevocationEventInput, privateKeyPem: string): string {
  if (!valid(input)) throw new Error("invalid revocation event");
  if (input.expiresAt - input.issuedAt > DIRECTIVE_MAX_LIFETIME_SECONDS) {
    throw new Error("revocation directive lifetime exceeds 300 seconds");
  }
  if (input.eventId !== undefined && input.eventId !== input.id) {
    throw new Error("revocation event id and eventId must match");
  }
  const value: RevocationDirective = {
    ...input, eventId: input.eventId ?? input.id, scopes: [...input.scopes].sort(),
    alg: "Ed25519", kind: "authorityRevocation", issuer: "charlie-global-revocation-v1", signature: "",
  };
  const payload: Record<string, unknown> = {};
  for (const field of SIGNED_FIELDS) if ((value as unknown as Record<string, unknown>)[field] !== undefined) payload[field] = (value as unknown as Record<string, unknown>)[field];
  value.signature = sign(null, Buffer.from(canonical(payload), "utf8"), createPrivateKey(privateKeyPem)).toString("base64url");
  return Buffer.from(JSON.stringify(value), "utf8").toString("base64url");
}

/** Verify origin, expiry and exact identity binding. Fail closed. */
export function verifyDirective(
  envelope: string, publicKeyBase64Url: string, now: number,
  expected?: Partial<RevocationEventInput>,
): RevocationDirective | null {
  try {
    const value = JSON.parse(Buffer.from(envelope, "base64url").toString("utf8")) as RevocationDirective;
    if (!value || typeof value !== "object" || Array.isArray(value)) return null;
    if (value.alg !== "Ed25519" || value.kind !== "authorityRevocation" || value.issuer !== "charlie-global-revocation-v1") return null;
    if (!valid(value) || value.expiresAt <= now ||
        value.issuedAt > now + DIRECTIVE_CLOCK_SKEW_SECONDS) return null;
    if (expected) {
      for (const key of Object.keys(expected) as Array<keyof RevocationEventInput>) {
        const want = expected[key];
        const got = value[key];
        if (Array.isArray(want)) {
          if (!Array.isArray(got) || [...want].sort().join(",") !== [...got].sort().join(",")) return null;
        } else if (want !== undefined && got !== want) return null;
      }
    }
    const payload: Record<string, unknown> = {};
    for (const field of SIGNED_FIELDS) if ((value as unknown as Record<string, unknown>)[field] !== undefined) payload[field] = (value as unknown as Record<string, unknown>)[field];
    const key = createPublicKey({
      key: Buffer.from(publicKeyBase64Url, "base64url"), format: "der", type: "spki",
    });
    const sig = Buffer.from(value.signature, "base64url");
    if (!/^[A-Za-z0-9_-]+$/.test(value.signature) || !verify(null, Buffer.from(canonical(payload), "utf8"), key, sig)) return null;
    return value;
  } catch {
    return null;
  }
}

/** Status is monotonic: no reconciliation may clear an existing revocation. */
export function deriveRevocationStatus(input: {
  localRevoked: boolean;
  serverRevoked: boolean;
  localAcked: boolean;
  serverAcked: boolean;
  failed?: boolean;
}): RevocationStatus {
  if (input.failed) return "REVOCATION_FAILED";
  if (input.localRevoked && input.serverRevoked && input.localAcked && input.serverAcked) return "GLOBAL_REVOKED";
  if (input.localRevoked && input.serverRevoked) return "REVOCATION_PENDING";
  if (input.localRevoked) return "LOCAL_REVOKED";
  if (input.serverRevoked) return "SERVER_REVOKED";
  return "ACTIVE";
}

export interface OutboxTarget {
  userId: string;
  deviceId: string;
}

export interface OutboxStore {
  create(input: RevocationEventInput): Promise<boolean>;
  /** When a target is supplied, only that exact owner/device's events are eligible. */
  pending(now: number, limit: number, target?: OutboxTarget): Promise<RevocationEventInput[]>;
  markAttempt(id: string, delivered: boolean, nextAttemptAt: number): Promise<void>;
  acknowledge(id: string, at: number): Promise<boolean>;
}

/** Idempotent creation of a durable event; duplicate id/nonce is a no-op. */
export async function enqueueRevocation(store: OutboxStore, input: RevocationEventInput): Promise<boolean> {
  if (!valid(input)) throw new Error("invalid revocation event");
  return store.create(input);
}

export function backoffDelay(attempts: number): number {
  return Math.min(3_600_000, 1000 * 2 ** Math.max(0, attempts));
}

/** Prisma-backed transactional outbox. Every event row is durable before delivery. */
export function createPrismaOutboxStore(prisma: {
  ownerRevocationEvent: {
    create(args: unknown): Promise<unknown>;
    findUnique(args: unknown): Promise<unknown>;
    findMany(args: unknown): Promise<Array<Record<string, unknown>>>;
    updateMany(args: unknown): Promise<{ count: number }>;
  };
  $transaction<T>(fn: (tx: unknown) => Promise<T>): Promise<T>;
}): OutboxStore {
  return {
    async create(input) {
      const existing = await prisma.ownerRevocationEvent.findUnique({ where: { id: input.id } });
      if (existing) return false;
      await prisma.ownerRevocationEvent.create({
        data: {
          id: input.id, authorityId: input.authorityId, activationTxn: input.activationTxn,
          userId: input.userId, spaceId: input.spaceId, deviceId: input.deviceId,
          pairingId: input.pairingId, scopes: [...input.scopes].sort(), origin: input.origin,
          nonce: input.nonce, issuedAt: new Date(input.issuedAt * 1000),
          expiresAt: new Date(input.expiresAt * 1000), status: "PENDING", attempts: 0,
          nextAttemptAt: new Date(input.issuedAt * 1000),
        },
      });
      return true;
    },
    async pending(now, limit, target) {
      const rows = await prisma.ownerRevocationEvent.findMany({
        where: {
          status: { in: ["PENDING", "FAILED", "SENT"] },
          nextAttemptAt: { lte: new Date(now * 1000) },
          ...(target ? { userId: target.userId, deviceId: target.deviceId } : {}),
        },
        orderBy: { nextAttemptAt: "asc" }, take: limit,
      });
      // Defense in depth: a store must never hand back a foreign event even if
      // its query layer is misconfigured.
      const eligible = target
        ? rows.filter((row) => row.userId === target.userId && row.deviceId === target.deviceId)
        : rows;
      return eligible.map((row) => ({
        id: String(row.id), authorityId: String(row.authorityId), activationTxn: String(row.activationTxn),
        userId: String(row.userId), spaceId: String(row.spaceId), deviceId: String(row.deviceId),
        pairingId: String(row.pairingId), scopes: (row.scopes as string[]) ?? [],
        origin: String(row.origin) as "ubuntu" | "windows", nonce: String(row.nonce),
        issuedAt: Math.floor(new Date(row.issuedAt as Date).getTime() / 1000),
        expiresAt: Math.floor(new Date(row.expiresAt as Date).getTime() / 1000),
      }));
    },
    async markAttempt(id, delivered, nextAttemptAt) {
      await prisma.ownerRevocationEvent.updateMany({
        where: { id, status: { in: ["PENDING", "FAILED"] } },
        data: delivered
          ? { status: "SENT", attempts: { increment: 1 } }
          : { status: "FAILED", attempts: { increment: 1 }, nextAttemptAt: new Date(nextAttemptAt * 1000) },
      });
    },
    async acknowledge(id, at) {
      const result = await prisma.ownerRevocationEvent.updateMany({
        where: { id, status: { in: ["PENDING", "FAILED", "SENT"] } },
        data: { status: "ACKED", ackedAt: new Date(at * 1000) },
      });
      return result.count === 1;
    },
  };
}

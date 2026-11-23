/**
 * Ubuntu-authoritative Owner Mode revocation delivery over the existing
 * authenticated paired WSS transport. No new endpoint, port or key is used.
 *
 * The paired TLS socket (certificate + hostname validation, pairing token,
 * device/connection/user binding) carries the directive, but trust comes from
 * the Ed25519 signature over the complete identity-bound event. The Windows
 * receiver verifies that signature with a locally pinned Ubuntu public key and
 * re-checks every identifier. No unsigned directive is ever sent or acked;
 * a missing or invalid signing key fails closed. A disconnected socket also
 * prevents a bound acknowledgement, so no event is marked ACKED and
 * GLOBAL_REVOKED is never claimed.
 */
import type { AuthorityPersistence } from "./authority-state-store.js";
import { SqlAuthorityPersistence, } from "./authority-state-store.js";
import type { AuthorityAuditSink } from "./owner-authority-audit.js";
import { DatabaseAuthorityAudit } from "./owner-authority-audit-db.js";
import type { HostComputerRequest } from "./host-computer-protocol.js";
import type {
  RevocationDirective,
  RevocationEventInput,
  RevocationStatus,
} from "./global-revocation-protocol.js";
import {
  backoffDelay,
  createPrismaOutboxStore,
  deriveRevocationStatus,
  assertEd25519PrivateKeyPem,
  enqueueRevocation,
  freshDirectiveForDelivery,
  signDirective,
  verifyDirective,
} from "./global-revocation-protocol.js";
import type { UserDeviceGateway } from "./user-device-protocol.js";

/** Structural Prisma surface; the generated client satisfies it without a new model import. */
export interface RevocationPrisma {
  ownerRevocationEvent: {
    create(args: unknown): Promise<unknown>;
    findUnique(args: unknown): Promise<unknown>;
    findMany(args: unknown): Promise<Array<Record<string, unknown>>>;
    updateMany(args: unknown): Promise<{ count: number }>;
  };
  auditEvent?: {
    create(args: { data: Record<string, unknown> }): Promise<unknown>;
    findUnique(args: { where: { id: string } }): Promise<unknown>;
  };
  $executeRawUnsafe(query: string, ...values: unknown[]): Promise<number>;
  $queryRawUnsafe<T = unknown>(query: string, ...values: unknown[]): Promise<T>;
  $transaction<T>(fn: (tx: unknown) => Promise<T>): Promise<T>;
}

function auditFor(
  prisma: RevocationPrisma, organizationId: string, provided?: AuthorityAuditSink,
): AuthorityAuditSink {
  if (provided) return provided;
  if (prisma.auditEvent) return new DatabaseAuthorityAudit({ auditEvent: prisma.auditEvent }, organizationId);
  return { append() {} };
}

/** Create the outbox event and revoke the exact authority inside the caller's transaction. */
export async function createUbuntuRevocation(
  tx: RevocationPrisma,
  input: RevocationEventInput,
  options: { audit?: AuthorityAuditSink; organizationId?: string; persistence?: AuthorityPersistence } = {},
): Promise<boolean> {
  const persistence = options.persistence ?? new SqlAuthorityPersistence(tx);
  await persistence.markRevoked(
    { userId: input.userId, spaceId: input.spaceId },
    input.scopes,
    new Date(input.issuedAt * 1000),
    input.authorityId,
  );
  const created = await enqueueRevocation(createPrismaOutboxStore(tx), input);
  await auditFor(tx, options.organizationId ?? input.userId, options.audit).append({
    event: "revocation",
    eventId: `rev-outbox-${input.id}`,
    timestamp: new Date(input.issuedAt * 1000).toISOString(),
    actor: input.userId,
    spaceId: input.spaceId,
    authorityId: input.authorityId,
    activationTxn: input.activationTxn,
    scopes: input.scopes,
    outcome: "allowed",
    reason: `ubuntu revocation ${created ? "queued" : "duplicate"} ${input.id}`,
  });
  return created;
}

interface RevocationAck {
  eventId: string;
  authorityId: string;
  deviceId: string;
}

function asAck(value: unknown): RevocationAck | null {
  const unwrapped = value && typeof value === "object" && !Array.isArray(value) && "value" in value
    ? (value as { value: unknown }).value
    : value;
  if (!unwrapped || typeof unwrapped !== "object" || Array.isArray(unwrapped)) return null;
  const record = unwrapped as Record<string, unknown>;
  if (typeof record.eventId !== "string" || typeof record.authorityId !== "string" ||
      typeof record.deviceId !== "string") return null;
  return { eventId: record.eventId, authorityId: record.authorityId, deviceId: record.deviceId };
}

async function firstAck(source: AsyncIterable<unknown>): Promise<RevocationAck | null> {
  for await (const value of source) return asAck(value);
  return null;
}

async function attemptsOf(prisma: RevocationPrisma, id: string): Promise<number> {
  try {
    const row = await prisma.ownerRevocationEvent.findUnique({ where: { id } }) as
      | { attempts?: number } | null;
    return Number.isFinite(row?.attempts) ? Number(row?.attempts) : 0;
  } catch {
    return 0;
  }
}

export interface DeliveryResult {
  sent: number;
  acked: number;
  failed: number;
}

/** Drains every pending event grouped by its exact owner/device pair. */
export async function drainAllPendingRevocations(args: {
  userDevices: Pick<UserDeviceGateway, "request">;
  prisma: RevocationPrisma;
  privateKeyPem: string;
  now?: number;
  limit?: number;
}): Promise<DeliveryResult> {
  assertEd25519PrivateKeyPem(args.privateKeyPem);
  const store = createPrismaOutboxStore(args.prisma);
  const events = await store.pending(args.now ?? Math.floor(Date.now() / 1000), args.limit ?? 100);
  const total: DeliveryResult = { sent: 0, acked: 0, failed: 0 };
  const groups = new Map<string, { userId: string; deviceId: string }>();
  for (const event of events) groups.set(`${event.userId}:${event.deviceId}`, { userId: event.userId, deviceId: event.deviceId });
  for (const group of groups.values()) {
    const result = await deliverPendingRevocations({ ...args, ...group });
    total.sent += result.sent;
    total.acked += result.acked;
    total.failed += result.failed;
  }
  return total;
}

/**
 * Delivers signed directives over the authenticated paired socket and records
 * only device acks bound to the same event. The signature covers the complete
 * identity-bound event, including the event id that is also sent as eventId.
 */
export async function deliverPendingRevocations(args: {
  userDevices: Pick<UserDeviceGateway, "request">;
  prisma: RevocationPrisma;
  privateKeyPem: string;
  userId: string;
  deviceId: string;
  now?: number;
  limit?: number;
}): Promise<DeliveryResult> {
  const privateKeyPem = assertEd25519PrivateKeyPem(args.privateKeyPem);
  if (!args.userId?.trim() || !args.deviceId?.trim()) {
    throw new Error("revocation delivery requires an exact owner and device target");
  }
  const now = args.now ?? Math.floor(Date.now() / 1000);
  const store = createPrismaOutboxStore(args.prisma);
  const events = await store.pending(now, args.limit ?? 20, {
    userId: args.userId, deviceId: args.deviceId,
  });
  const result: DeliveryResult = { sent: 0, acked: 0, failed: 0 };
  const attempted = new Set<string>();
  for (const event of events) {
    // Never sign, send or change retry state for a foreign event, and never
    // process the same event twice in one batch even if the store returns it
    // more than once.
    if (event.userId !== args.userId || event.deviceId !== args.deviceId || attempted.has(event.id)) {
      continue;
    }
    attempted.add(event.id);
    // Sign the complete event before it reaches the transport. Any signing
    // failure is handled below as a failed attempt: no request is sent and no
    // acknowledgement is recorded.
    const delivered = freshDirectiveForDelivery(event, now);
    const envelope = signDirective(delivered, privateKeyPem);
    const request: HostComputerRequest = {
      botId: "ubuntu-revocation",
      method: "authorityRevocation",
      envelope,
      eventId: event.id,
      authorityId: event.authorityId,
      activationTxn: event.activationTxn,
      userId: event.userId,
      spaceId: event.spaceId,
      deviceId: event.deviceId,
      pairingId: event.pairingId,
      scopes: [...event.scopes],
      origin: "ubuntu",
      nonce: event.nonce,
      issuedAt: delivered.issuedAt,
      expiresAt: delivered.expiresAt,
    };
    try {
      const ack = await firstAck(args.userDevices.request(
        args.userId, request, AbortSignal.timeout(30_000), args.deviceId,
      ));
      if (!ack || ack.eventId !== event.id || ack.authorityId !== event.authorityId ||
          ack.deviceId !== event.deviceId || ack.deviceId !== args.deviceId) {
        throw new Error("revocation ack binding mismatch");
      }
      await store.markAttempt(event.id, true, now);
      await store.acknowledge(event.id, now);
      result.sent += 1;
      result.acked += 1;
    } catch {
      const attempts = (await attemptsOf(args.prisma, event.id)) + 1;
      await store.markAttempt(event.id, false, now + backoffDelay(attempts - 1));
      result.failed += 1;
    }
  }
  return result;
}

export interface RevocationReportResult {
  applied: boolean;
  status: RevocationStatus;
  reason?: "invalid" | "replay";
  directive?: RevocationDirective;
}

/** Verifies a device-originated revocation, consumes its nonce, and applies it transactionally. */
export async function applyDeviceRevocationReport(args: {
  envelope: string;
  prisma: RevocationPrisma;
  publicKeyBase64Url: string;
  now?: number;
  persistence?: AuthorityPersistence;
  audit?: AuthorityAuditSink;
  expected?: Partial<RevocationEventInput>;
}): Promise<RevocationReportResult> {
  const now = args.now ?? Math.floor(Date.now() / 1000);
  const directive = verifyDirective(args.envelope, args.publicKeyBase64Url, now, args.expected);
  if (!directive) return { applied: false, status: "ACTIVE", reason: "invalid" };
  // A device report can only ever establish LOCAL revocation, never server origin.
  const effective = { ...directive, origin: "windows" as const };
  const persistence = args.persistence ?? new SqlAuthorityPersistence(args.prisma);
  let replay = false;
  await args.prisma.$transaction(async (tx) => {
    const txPrisma = tx as RevocationPrisma;
    const txPersistence = args.persistence ?? new SqlAuthorityPersistence(txPrisma);
    const consumed = await txPersistence.consumeNonce(
      effective.nonce, "revocation", new Date(effective.expiresAt * 1000), now * 1000,
    );
    if (!consumed) { replay = true; return; }
    await txPersistence.markRevoked(
      { userId: effective.userId, spaceId: effective.spaceId }, effective.scopes,
      new Date(effective.issuedAt * 1000), effective.authorityId,
    );
    const store = createPrismaOutboxStore(txPrisma);
    await store.create(effective);
    await store.acknowledge(effective.id, now);
    await auditFor(txPrisma, effective.userId, args.audit).append({
      event: "revocation",
      eventId: `rev-report-${effective.id}`,
      timestamp: new Date(effective.issuedAt * 1000).toISOString(),
      actor: effective.userId,
      deviceId: effective.deviceId,
      spaceId: effective.spaceId,
      authorityId: effective.authorityId,
      activationTxn: effective.activationTxn,
      scopes: effective.scopes,
      outcome: "allowed",
      reason: "device revocation report verified",
    });
  });
  if (replay) return { applied: false, status: "ACTIVE", reason: "replay" };
  const status = await revocationState({
    prisma: args.prisma,
    persistence,
    authorityId: effective.authorityId,
    userId: effective.userId,
    spaceId: effective.spaceId,
    deviceId: effective.deviceId,
    now,
  });
  return { applied: true, status, directive: effective };
}

/**
 * Honest status: GLOBAL_REVOKED needs the Ubuntu state revoked, a device-origin
 * ACK and an Ubuntu outbound ACK; a single side never suffices.
 */
export async function revocationState(args: {
  prisma: RevocationPrisma;
  persistence?: AuthorityPersistence;
  authorityId: string;
  userId: string;
  spaceId: string;
  deviceId: string;
  now?: number;
}): Promise<RevocationStatus> {
  const rows = await args.prisma.ownerRevocationEvent.findMany({
    where: { authorityId: args.authorityId },
  }) as Array<Record<string, unknown>>;
  // Event history is monotonic: a later re-grant cannot make a revoked authority active again.
  const serverRevoked = rows.some((row) => row.origin === "ubuntu" && row.authorityId === args.authorityId);
  const acked = rows.some((row) => row.status === "ACKED");
  const failed = rows.some((row) => row.status === "FAILED") && !acked;
  const localRevoked = rows.some((row) =>
    row.origin === "windows" && row.deviceId === args.deviceId && row.status === "ACKED");
  const serverAcked = rows.some((row) =>
    row.origin === "ubuntu" && row.status === "ACKED" && Boolean(row.ackedAt));
  return deriveRevocationStatus({
    localRevoked, serverRevoked, localAcked: localRevoked, serverAcked, failed,
  });
}

import { generateKeyPairSync } from "node:crypto";
import { describe, expect, it } from "vitest";
import { MemoryAuthorityPersistence } from "./authority-state-store.js";
import type { RevocationEventInput } from "./global-revocation-protocol.js";
import { backoffDelay, signDirective, verifyDirective } from "./global-revocation-protocol.js";
import type { HostComputerRequest } from "./host-computer-protocol.js";
import type { RevocationPrisma } from "./owner-revocation-delivery.js";
import {
  applyDeviceRevocationReport,
  createUbuntuRevocation,
  deliverPendingRevocations,
  revocationState,
} from "./owner-revocation-delivery.js";
import { UserDeviceHub } from "./user-device-gateway.js";
import type { UserDeviceGateway } from "./user-device-protocol.js";

interface EventRow {
  id: string;
  authorityId: string;
  activationTxn: string;
  userId: string;
  spaceId: string;
  deviceId: string;
  pairingId: string;
  scopes: string[];
  origin: string;
  nonce: string;
  issuedAt: Date;
  expiresAt: Date;
  status: string;
  attempts: number;
  nextAttemptAt: Date;
  ackedAt: Date | null;
}

function makeRow(id: string, overrides: Partial<EventRow> = {}): EventRow {
  return {
    id,
    authorityId: "auth-1",
    activationTxn: "txn-1",
    userId: "owner-1",
    spaceId: "space-1",
    deviceId: "device-1",
    pairingId: "pair-1",
    scopes: ["computer:control"],
    origin: "ubuntu",
    nonce: `nonce-${id.padEnd(16, "0")}`,
    issuedAt: new Date(1000_000),
    expiresAt: new Date(1300_000),
    status: "PENDING",
    attempts: 0,
    nextAttemptAt: new Date(1000_000),
    ackedAt: null,
    ...overrides,
  };
}

function applyData(row: EventRow, data: Record<string, unknown>) {
  for (const [key, value] of Object.entries(data)) {
    const target = row as unknown as Record<string, unknown>;
    if (value && typeof value === "object" && "increment" in value)
      target[key] = Number(target[key]) + Number((value as { increment: number }).increment);
    else target[key] = value;
  }
}

function fakePrisma() {
  const rows = new Map<string, EventRow>();
  const audits: Array<Record<string, unknown>> = [];
  const prisma: RevocationPrisma = {
    ownerRevocationEvent: {
      async create(args: unknown) {
        const data = (args as { data: Record<string, unknown> }).data;
        const id = String(data.id);
        if (rows.has(id)) throw new Error("duplicate id");
        if ([...rows.values()].some((row) => row.nonce === data.nonce))
          throw new Error("duplicate nonce");
        rows.set(id, makeRow(id, data as Partial<EventRow>));
        return {};
      },
      async findUnique(args: unknown) {
        const id = (args as { where: { id: string } }).where.id;
        return rows.get(id) ?? null;
      },
      async findMany(args: unknown) {
        const options = (args ?? {}) as {
          where?: Record<string, unknown>;
          orderBy?: Record<string, string>;
          take?: number;
        };
        let values = [...rows.values()];
        const where = options.where ?? {};
        for (const [key, condition] of Object.entries(where)) {
          if (key === "status" && condition && typeof condition === "object" && "in" in condition) {
            values = values.filter((row) =>
              (condition as { in: string[] }).in.includes(row.status),
            );
          } else if (
            key === "nextAttemptAt" &&
            condition &&
            typeof condition === "object" &&
            "lte" in condition
          ) {
            const lte = (condition as { lte: Date }).lte;
            values = values.filter((row) => row.nextAttemptAt <= lte);
          } else {
            values = values.filter(
              (row) => (row as unknown as Record<string, unknown>)[key] === condition,
            );
          }
        }
        if (options.orderBy?.nextAttemptAt === "asc")
          values.sort((a, b) => a.nextAttemptAt.getTime() - b.nextAttemptAt.getTime());
        if (options.take !== undefined) values = values.slice(0, options.take);
        return values as unknown as Array<Record<string, unknown>>;
      },
      async updateMany(args: unknown) {
        const { where, data } = args as {
          where: Record<string, unknown>;
          data: Record<string, unknown>;
        };
        let count = 0;
        for (const row of rows.values()) {
          if (
            !Object.entries(where).every(([key, condition]) => {
              if (
                key === "status" &&
                condition &&
                typeof condition === "object" &&
                "in" in condition
              )
                return (condition as { in: string[] }).in.includes(row.status);
              return (row as unknown as Record<string, unknown>)[key] === condition;
            })
          )
            continue;
          applyData(row, data);
          count += 1;
        }
        return { count };
      },
    },
    auditEvent: {
      async create(args: { data: Record<string, unknown> }) {
        const id = String(args.data.id);
        if (audits.some((row) => row.id === id)) throw new Error("duplicate audit id");
        audits.push(args.data);
        return {};
      },
      async findUnique(args: { where: { id: string } }) {
        return audits.find((row) => row.id === args.where.id) ?? null;
      },
    },
    async $executeRawUnsafe() {
      return 1;
    },
    async $queryRawUnsafe<T>() {
      return [] as T;
    },
    async $transaction<T>(fn: (tx: unknown) => Promise<T>) {
      return fn(prisma);
    },
  };
  return { prisma, rows, audits };
}

const { privateKey, publicKey } = generateKeyPairSync("ed25519");
const pem = privateKey.export({ type: "pkcs8", format: "pem" }).toString();
const pub = publicKey.export({ type: "spki", format: "der" }).toString("base64url");
const now = 1000;
const ubuntuEvent: RevocationEventInput = {
  id: "rev-1",
  authorityId: "auth-1",
  activationTxn: "txn-1",
  userId: "owner-1",
  spaceId: "space-1",
  deviceId: "device-1",
  pairingId: "pair-1",
  scopes: ["computer:control"],
  origin: "ubuntu",
  nonce: "nonce-0123456789abcdef",
  issuedAt: now,
  expiresAt: now + 300,
};
const deviceEvent: RevocationEventInput = {
  ...ubuntuEvent,
  id: "rev-device-1",
  origin: "windows",
  nonce: "nonce-fedcba9876543210",
};

function persistenceWithAuthority() {
  const persistence = new MemoryAuthorityPersistence();
  return persistence;
}

async function seedAuthority(persistence: MemoryAuthorityPersistence, authorityId: string) {
  await persistence.saveState({
    authorityId,
    userId: "owner-1",
    spaceId: "space-1",
    activationTxn: "txn-1",
    scopes: ["computer:control"],
    issuedAt: null,
    expiresAt: null,
    revokedAt: null,
  });
}

describe("owner revocation delivery", () => {
  it("creates an outbox event idempotently and revokes only the exact authority", async () => {
    const { prisma, rows, audits } = fakePrisma();
    const persistence = persistenceWithAuthority();
    await seedAuthority(persistence, "auth-1");
    await seedAuthority(persistence, "auth-2");
    expect(await createUbuntuRevocation(prisma, ubuntuEvent, { persistence })).toBe(true);
    expect(await createUbuntuRevocation(prisma, ubuntuEvent, { persistence })).toBe(false);
    expect(rows.size).toBe(1);
    expect(rows.get("rev-1")).toMatchObject({
      status: "PENDING",
      authorityId: "auth-1",
      attempts: 0,
    });
    expect(persistence.states.find((s) => s.authorityId === "auth-1")?.revokedAt).toBeTruthy();
    expect(persistence.states.find((s) => s.authorityId === "auth-2")?.revokedAt).toBeNull();
    expect(audits).toHaveLength(1);
  });

  it("delivers and acknowledges an ack bound to the same event, authority and device", async () => {
    const { prisma, rows } = fakePrisma();
    const persistence = persistenceWithAuthority();
    await seedAuthority(persistence, "auth-1");
    await createUbuntuRevocation(prisma, ubuntuEvent, { persistence });
    const requests: HostComputerRequest[] = [];
    const userDevices = {
      async *request<T>(_userId: string, request: HostComputerRequest, _signal: AbortSignal) {
        requests.push(request);
        const payload = request as unknown as Record<string, unknown>;
        yield {
          value: {
            eventId: payload.eventId,
            authorityId: payload.authorityId,
            deviceId: payload.deviceId,
          },
        } as T;
      },
    } as unknown as Pick<UserDeviceGateway, "request">;
    const result = await deliverPendingRevocations({
      userDevices,
      prisma,
      privateKeyPem: pem,
      userId: "owner-1",
      deviceId: "device-1",
      now,
    });
    expect(result).toEqual({ sent: 1, acked: 1, failed: 0 });
    expect(requests[0]).toMatchObject({ method: "authorityRevocation", eventId: "rev-1" });
    expect(rows.get("rev-1")).toMatchObject({ status: "ACKED" });
    expect(rows.get("rev-1")?.ackedAt).toBeInstanceOf(Date);
  });

  it("delivers only the exact owner/device events and leaves foreign retry state untouched", async () => {
    const { prisma, rows } = fakePrisma();
    const persistence = persistenceWithAuthority();
    await seedAuthority(persistence, "auth-1");
    const events = [
      { ...ubuntuEvent, id: "rev-1", nonce: "nonce-route-owner1dev1", userId: "owner-1", deviceId: "device-1" },
      { ...ubuntuEvent, id: "rev-2", nonce: "nonce-route-owner1dev2", userId: "owner-1", deviceId: "device-2" },
      { ...ubuntuEvent, id: "rev-3", nonce: "nonce-route-owner2dev1", userId: "owner-2", deviceId: "device-1" },
    ];
    for (const event of events) await createUbuntuRevocation(prisma, event, { persistence });
    const calls: Array<{ userId: string; deviceId: string; eventId: string }> = [];
    const userDevices = {
      async *request<T>(userId: string, request: HostComputerRequest, _signal: AbortSignal, deviceId: string) {
        const payload = request as unknown as Record<string, unknown>;
        calls.push({ userId, deviceId, eventId: String(payload.eventId) });
        yield { value: {
          eventId: payload.eventId, authorityId: payload.authorityId, deviceId: payload.deviceId,
        } } as T;
      },
    } as unknown as Pick<UserDeviceGateway, "request">;

    const result = await deliverPendingRevocations({
      userDevices, prisma, privateKeyPem: pem, userId: "owner-1", deviceId: "device-1", now,
    });
    expect(result).toEqual({ sent: 1, acked: 1, failed: 0 });
    expect(calls).toEqual([{ userId: "owner-1", deviceId: "device-1", eventId: "rev-1" }]);
    expect(rows.get("rev-1")).toMatchObject({ status: "ACKED", attempts: 1 });
    expect(rows.get("rev-2")).toMatchObject({ status: "PENDING", attempts: 0 });
    expect(rows.get("rev-3")).toMatchObject({ status: "PENDING", attempts: 0 });
  });

  it("rejects wrong-device acknowledgements and only retries the targeted device", async () => {
    const { prisma, rows } = fakePrisma();
    const persistence = persistenceWithAuthority();
    await seedAuthority(persistence, "auth-1");
    await createUbuntuRevocation(prisma, {
      ...ubuntuEvent, id: "rev-a", nonce: "nonce-routed-a-abcdef",
      userId: "owner-1", deviceId: "device-1",
    }, { persistence });
    await createUbuntuRevocation(prisma, {
      ...ubuntuEvent, id: "rev-b", nonce: "nonce-routed-b-abcdef",
      userId: "owner-1", deviceId: "device-2",
    }, { persistence });
    const attempted: string[] = [];
    const userDevices = {
      async *request<T>(_userId: string, request: HostComputerRequest, _signal: AbortSignal, deviceId: string) {
        attempted.push(deviceId);
        const payload = request as unknown as Record<string, unknown>;
        if (deviceId === "device-2") throw new Error("target device disconnected");
        // Forged acknowledgement from a different device.
        yield { value: {
          eventId: payload.eventId, authorityId: payload.authorityId, deviceId: "device-forged",
        } } as T;
      },
    } as unknown as Pick<UserDeviceGateway, "request">;

    expect(await deliverPendingRevocations({
      userDevices, prisma, privateKeyPem: pem, userId: "owner-1", deviceId: "device-1", now,
    })).toEqual({ sent: 0, acked: 0, failed: 1 });
    expect(attempted).toEqual(["device-1"]);
    expect(rows.get("rev-a")?.status).toBe("FAILED");
    expect(rows.get("rev-b")).toMatchObject({ status: "PENDING", attempts: 0 });

    // A bound acknowledgement on the retry succeeds; the other device is still untouched.
    const bound = {
      request: async function* <T>(_userId: string, request: HostComputerRequest) {
        const payload = request as unknown as Record<string, unknown>;
        yield { value: {
          eventId: payload.eventId, authorityId: payload.authorityId, deviceId: payload.deviceId,
        } } as T;
      },
    } as unknown as Pick<UserDeviceGateway, "request">;
    expect(await deliverPendingRevocations({
      userDevices: bound, prisma, privateKeyPem: pem,
      userId: "owner-1", deviceId: "device-1", now: now + 2000,
    })).toEqual({ sent: 1, acked: 1, failed: 0 });
    expect(rows.get("rev-b")).toMatchObject({ status: "PENDING", attempts: 0 });
  });

  it("sends a signed envelope with full identity binding and no unsigned fallback", async () => {
    const { prisma } = fakePrisma();
    const persistence = persistenceWithAuthority();
    await seedAuthority(persistence, "auth-1");
    await createUbuntuRevocation(prisma, ubuntuEvent, { persistence });
    const requests: HostComputerRequest[] = [];
    const userDevices = {
      async *request<T>(_userId: string, request: HostComputerRequest, _signal: AbortSignal) {
        requests.push(request);
        const payload = request as unknown as Record<string, unknown>;
        yield {
          value: {
            eventId: payload.eventId,
            authorityId: payload.authorityId,
            deviceId: payload.deviceId,
          },
        } as T;
      },
    } as unknown as Pick<UserDeviceGateway, "request">;
    await deliverPendingRevocations({
      userDevices,
      prisma,
      privateKeyPem: pem,
      userId: "owner-1",
      deviceId: "device-1",
      now,
    });
    expect(requests).toHaveLength(1);
    const wire = requests[0] as unknown as Record<string, unknown>;
    expect(typeof wire.envelope).toBe("string");
    expect(/^[A-Za-z0-9_-]+$/.test(String(wire.envelope))).toBe(true);
    // The Windows receiver reads eventId as the canonical event id.
    expect("id" in wire).toBe(false);
    expect(wire.eventId).toBe("rev-1");
    const verified = verifyDirective(String(wire.envelope), pub, now, {
      id: "rev-1",
      eventId: "rev-1",
      authorityId: "auth-1",
      activationTxn: "txn-1",
      userId: "owner-1",
      spaceId: "space-1",
      deviceId: "device-1",
      pairingId: "pair-1",
      origin: "ubuntu",
      scopes: ["computer:control"],
      nonce: ubuntuEvent.nonce,
    });
    expect(verified).not.toBeNull();
    expect(verified?.id).toBe(wire.eventId);
    expect(verified?.eventId).toBe(wire.eventId);
    expect(requests[0]).toMatchObject({
      method: "authorityRevocation",
      origin: "ubuntu",
      eventId: "rev-1",
      authorityId: "auth-1",
      activationTxn: "txn-1",
      userId: "owner-1",
      spaceId: "space-1",
      deviceId: "device-1",
      pairingId: "pair-1",
      scopes: ["computer:control"],
      nonce: ubuntuEvent.nonce,
    });
  });

  it("freshly signs a retry after the original envelope expired", async () => {
    const { prisma } = fakePrisma();
    const persistence = persistenceWithAuthority();
    await seedAuthority(persistence, "auth-1");
    await createUbuntuRevocation(prisma, {
      ...ubuntuEvent, issuedAt: now - 1000, expiresAt: now - 700,
    }, { persistence });
    const requests: HostComputerRequest[] = [];
    const userDevices = {
      async *request<T>(_userId: string, request: HostComputerRequest, _signal: AbortSignal) {
        requests.push(request);
        const payload = request as unknown as Record<string, unknown>;
        yield { value: {
          eventId: payload.eventId, authorityId: payload.authorityId, deviceId: payload.deviceId,
        } } as T;
      },
    } as unknown as Pick<UserDeviceGateway, "request">;
    const result = await deliverPendingRevocations({
      userDevices, prisma, privateKeyPem: pem, userId: "owner-1", deviceId: "device-1",
      now: now + 400,
    });
    expect(result).toEqual({ sent: 1, acked: 1, failed: 0 });
    const envelope = String((requests[0] as unknown as Record<string, unknown>).envelope);
    const verified = verifyDirective(envelope, pub, now + 400, {
      id: "rev-1", eventId: "rev-1", authorityId: "auth-1", nonce: ubuntuEvent.nonce,
    });
    expect(verified).toMatchObject({ issuedAt: now + 400, expiresAt: now + 700 });
    // The stale envelope remains invalid; only the fresh attempt is accepted.
    expect(verifyDirective(envelope, pub, now + 701)).toBeNull();
  });

  it("redelivers an already applied event safely after an acknowledgement was lost", async () => {
    const { prisma, rows } = fakePrisma();
    const persistence = persistenceWithAuthority();
    await seedAuthority(persistence, "auth-1");
    await createUbuntuRevocation(prisma, ubuntuEvent, { persistence });
    const requests: HostComputerRequest[] = [];
    const userDevices = {
      async *request<T>(_userId: string, request: HostComputerRequest, _signal: AbortSignal) {
        requests.push(request);
        const payload = request as unknown as Record<string, unknown>;
        yield { value: {
          eventId: payload.eventId, authorityId: payload.authorityId, deviceId: payload.deviceId,
        } } as T;
      },
    } as unknown as Pick<UserDeviceGateway, "request">;
    expect(await deliverPendingRevocations({
      userDevices, prisma, privateKeyPem: pem, userId: "owner-1", deviceId: "device-1", now,
    })).toEqual({ sent: 1, acked: 1, failed: 0 });
    // Simulate a lost acknowledgement: the durable event is still SENT.
    rows.get("rev-1")!.status = "SENT";
    rows.get("rev-1")!.ackedAt = null;
    expect(await deliverPendingRevocations({
      userDevices, prisma, privateKeyPem: pem, userId: "owner-1", deviceId: "device-1",
      now: now + 400,
    })).toEqual({ sent: 1, acked: 1, failed: 0 });
    expect(requests).toHaveLength(2);
    const first = String((requests[0] as unknown as Record<string, unknown>).envelope);
    const second = String((requests[1] as unknown as Record<string, unknown>).envelope);
    expect(second).not.toBe(first);
    expect(verifyDirective(second, pub, now + 400)).toMatchObject({ id: "rev-1" });
    expect(rows.get("rev-1")?.status).toBe("ACKED");
  });

  it("never sends an unsigned directive or acknowledges an event without a signing key", async () => {
    for (const privateKeyPem of ["", "   ", "not-a-pem"]) {
      const { prisma, rows } = fakePrisma();
      const persistence = persistenceWithAuthority();
      await seedAuthority(persistence, "auth-1");
      await createUbuntuRevocation(prisma, ubuntuEvent, { persistence });
      const requests: HostComputerRequest[] = [];
      const userDevices = {
        async *request<T>(_userId: string, request: HostComputerRequest, _signal: AbortSignal) {
          requests.push(request);
          yield { value: {} } as T;
        },
      } as unknown as Pick<UserDeviceGateway, "request">;
      await expect(
        deliverPendingRevocations({
          userDevices,
          prisma,
          privateKeyPem,
          userId: "owner-1",
          deviceId: "device-1",
          now,
        }),
      ).rejects.toThrow();
      expect(requests).toHaveLength(0);
      expect(rows.get("rev-1")?.status).toBe("PENDING");
    }
  });

  it("rejects a tampered envelope even when the outer identifiers are unchanged", async () => {
    const { prisma } = fakePrisma();
    const persistence = persistenceWithAuthority();
    await seedAuthority(persistence, "auth-1");
    await createUbuntuRevocation(prisma, ubuntuEvent, { persistence });
    const requests: HostComputerRequest[] = [];
    const userDevices = {
      async *request<T>(_userId: string, request: HostComputerRequest, _signal: AbortSignal) {
        requests.push(request);
        const payload = request as unknown as Record<string, unknown>;
        yield {
          value: {
            eventId: payload.eventId,
            authorityId: payload.authorityId,
            deviceId: payload.deviceId,
          },
        } as T;
      },
    } as unknown as Pick<UserDeviceGateway, "request">;
    await deliverPendingRevocations({
      userDevices,
      prisma,
      privateKeyPem: pem,
      userId: "owner-1",
      deviceId: "device-1",
      now,
    });
    const wireEnvelope = String((requests[0] as unknown as Record<string, unknown>)?.envelope);
    const signed = JSON.parse(Buffer.from(wireEnvelope, "base64url").toString("utf8"));
    signed.deviceId = "tampered-device";
    const tampered = Buffer.from(JSON.stringify(signed), "utf8").toString("base64url");
    expect(verifyDirective(tampered, pub, now)).toBeNull();
    expect(verifyDirective(wireEnvelope, pub, now)).not.toBeNull();
  });

  // Unauthenticated/revoked sockets are rejected by user-device-gateway.test.ts
  // (401, malformed bearer, revoked token). This pins the directive to that path.
  it("delivers directives only through the authenticated paired-device request path", async () => {
    const { prisma } = fakePrisma();
    const persistence = persistenceWithAuthority();
    await seedAuthority(persistence, "auth-1");
    await createUbuntuRevocation(prisma, ubuntuEvent, { persistence });
    const calls: Array<{ userId: string; deviceId?: string }> = [];
    const userDevices = {
      async *request<T>(
        userId: string,
        request: HostComputerRequest,
        _signal: AbortSignal,
        deviceId?: string,
      ) {
        calls.push({ userId, deviceId });
        const payload = request as unknown as Record<string, unknown>;
        yield {
          value: {
            eventId: payload.eventId,
            authorityId: payload.authorityId,
            deviceId: payload.deviceId,
          },
        } as T;
      },
    } as unknown as Pick<UserDeviceGateway, "request">;
    await deliverPendingRevocations({
      userDevices,
      prisma,
      privateKeyPem: pem,
      userId: "owner-1",
      deviceId: "device-1",
      now,
    });
    expect(calls).toEqual([{ userId: "owner-1", deviceId: "device-1" }]);
  });

  it("keeps a directive pending when the authenticated socket is disconnected", async () => {
    const { prisma, rows } = fakePrisma();
    const persistence = persistenceWithAuthority();
    await seedAuthority(persistence, "auth-1");
    await createUbuntuRevocation(prisma, ubuntuEvent, { persistence });
    const userDevices = {
      async *request<T>(): AsyncGenerator<T> {
        const connected = false;
        if (connected) yield undefined as T;
        throw new Error("device socket disconnected");
      },
    } as unknown as Pick<UserDeviceGateway, "request">;
    const result = await deliverPendingRevocations({
      userDevices,
      prisma,
      privateKeyPem: pem,
      userId: "owner-1",
      deviceId: "device-1",
      now,
    });
    expect(result).toEqual({ sent: 0, acked: 0, failed: 1 });
    expect(rows.get("rev-1")?.status).not.toBe("ACKED");
    const status = await revocationState({
      prisma,
      persistence,
      authorityId: "auth-1",
      userId: "owner-1",
      spaceId: "space-1",
      deviceId: "device-1",
      now,
    });
    expect(status).not.toBe("GLOBAL_REVOKED");
  });

  it("rejects an ack whose device binding is wrong and applies exponential backoff", async () => {
    const { prisma, rows } = fakePrisma();
    const persistence = persistenceWithAuthority();
    await seedAuthority(persistence, "auth-1");
    await createUbuntuRevocation(prisma, ubuntuEvent, { persistence });
    const userDevices = {
      async *request<T>(_userId: string, request: HostComputerRequest, _signal: AbortSignal) {
        const payload = request as unknown as Record<string, unknown>;
        yield {
          eventId: payload.eventId,
          authorityId: payload.authorityId,
          deviceId: "other-device",
        } as T;
      },
    } as unknown as Pick<UserDeviceGateway, "request">;
    const first = await deliverPendingRevocations({
      userDevices,
      prisma,
      privateKeyPem: pem,
      userId: "owner-1",
      deviceId: "device-1",
      now,
    });
    expect(first).toEqual({ sent: 0, acked: 0, failed: 1 });
    expect(rows.get("rev-1")).toMatchObject({ status: "FAILED", attempts: 1 });
    expect(rows.get("rev-1")?.nextAttemptAt.getTime()).toBe((now + backoffDelay(0)) * 1000);
    // Not eligible before the backoff elapses.
    const tooSoon = await deliverPendingRevocations({
      userDevices,
      prisma,
      privateKeyPem: pem,
      userId: "owner-1",
      deviceId: "device-1",
      now,
    });
    expect(tooSoon.failed).toBe(0);
    const retryAt = now + backoffDelay(0);
    const second = await deliverPendingRevocations({
      userDevices,
      prisma,
      privateKeyPem: pem,
      userId: "owner-1",
      deviceId: "device-1",
      now: retryAt,
    });
    expect(second.failed).toBe(1);
    expect(rows.get("rev-1")?.nextAttemptAt.getTime()).toBe((retryAt + backoffDelay(1)) * 1000);
  });

  it("rejects forged, mismatched and replayed device reports", async () => {
    const envelope = signDirective(deviceEvent, pem);
    const { prisma, rows } = fakePrisma();
    const persistence = persistenceWithAuthority();
    await seedAuthority(persistence, "auth-1");

    const forged = generateKeyPairSync("ed25519")
      .publicKey.export({ type: "spki", format: "der" })
      .toString("base64url");
    expect(
      await applyDeviceRevocationReport({
        envelope,
        prisma,
        publicKeyBase64Url: forged,
        now,
        persistence,
      }),
    ).toMatchObject({ applied: false, reason: "invalid" });
    expect(
      await applyDeviceRevocationReport({
        envelope,
        prisma,
        publicKeyBase64Url: pub,
        now,
        persistence,
        expected: { deviceId: "other-device" },
      }),
    ).toMatchObject({ applied: false, reason: "invalid" });
    expect(rows.size).toBe(0);

    const applied = await applyDeviceRevocationReport({
      envelope,
      prisma,
      publicKeyBase64Url: pub,
      now,
      persistence,
      expected: { deviceId: "device-1" },
    });
    expect(applied.applied).toBe(true);
    expect(applied.status).not.toBe("GLOBAL_REVOKED");
    expect(rows.get("rev-device-1")).toMatchObject({ status: "ACKED", origin: "windows" });
    expect(persistence.states.find((s) => s.authorityId === "auth-1")?.revokedAt).toBeTruthy();

    const replay = await applyDeviceRevocationReport({
      envelope,
      prisma,
      publicKeyBase64Url: pub,
      now,
      persistence,
      expected: { deviceId: "device-1" },
    });
    expect(replay).toMatchObject({ applied: false, reason: "replay" });
    expect(rows.size).toBe(1);
  });

  it("never reports GLOBAL_REVOKED from a single side and keeps status monotonic", async () => {
    const { prisma, rows } = fakePrisma();
    const persistence = persistenceWithAuthority();
    await seedAuthority(persistence, "auth-1");
    const state = () =>
      revocationState({
        prisma,
        persistence,
        authorityId: "auth-1",
        userId: "owner-1",
        spaceId: "space-1",
        deviceId: "device-1",
        now,
      });
    // Unknown authority binding and no outbox row: inactive.
    expect(
      await revocationState({
        prisma,
        persistence,
        authorityId: "auth-2",
        userId: "owner-1",
        spaceId: "space-1",
        deviceId: "device-1",
        now,
      }),
    ).toBe("ACTIVE");

    rows.set("rev-1", makeRow("rev-1", { status: "PENDING" }));
    // Event history is authoritative and monotonic: a pending server event already denies.
    expect(await state()).toBe("SERVER_REVOKED");
    await persistence.markRevoked(
      { userId: "owner-1", spaceId: "space-1" },
      ["computer:control"],
      new Date(now * 1000),
      "auth-1",
    );
    expect(await state()).toBe("SERVER_REVOKED");
    // Ubuntu ack alone cannot prove the device revoked.
    rows.set("rev-1", makeRow("rev-1", { status: "ACKED", ackedAt: new Date(now * 1000) }));
    expect(await state()).toBe("SERVER_REVOKED");
    rows.set(
      "rev-device-1",
      makeRow("rev-device-1", {
        status: "ACKED",
        origin: "windows",
        nonce: "nonce-fedcba9876543210",
        ackedAt: new Date(now * 1000),
      }),
    );
    expect(await state()).toBe("GLOBAL_REVOKED");
    // A later failed retry cannot clear an already confirmed global revocation.
    rows.set(
      "rev-failed",
      makeRow("rev-failed", { status: "FAILED", nonce: "nonce-aaaabbbbccccdddd" }),
    );
    expect(await state()).toBe("GLOBAL_REVOKED");
  });

  it("routes authenticated device reports to the injected hook and ignores by default", async () => {
    const received: Array<{ envelope: string; deviceId: string; userId: string }> = [];
    const hub = new UserDeviceHub({
      prisma: {} as never,
      address: "http://127.0.0.1:1",
      onAuthorityRevocationReport: (report) => {
        received.push(report);
      },
    });
    const entry = { device: { id: "device-1", userId: "owner-1" }, pending: new Map() };
    const envelope = signDirective(deviceEvent, pem);
    (hub as unknown as { receive(entry: unknown, data: unknown): void }).receive(
      entry,
      JSON.stringify({ type: "authority_revocation_report", envelope }),
    );
    (hub as unknown as { receive(entry: unknown, data: unknown): void }).receive(
      entry,
      JSON.stringify({ type: "frame", id: "x", frame: { value: 1 } }),
    );
    expect(received).toEqual([{ envelope, deviceId: "device-1", userId: "owner-1" }]);
    await hub.close();

    const silent = new UserDeviceHub({ prisma: {} as never, address: "http://127.0.0.1:1" });
    expect(() =>
      (silent as unknown as { receive(entry: unknown, data: unknown): void }).receive(
        entry,
        JSON.stringify({ type: "authority_revocation_report", envelope }),
      ),
    ).not.toThrow();
    await silent.close();
  });
});

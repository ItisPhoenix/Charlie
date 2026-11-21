/**
 * Phase 5.4B: cryptographic, owner-bound activation authorization.
 *
 * The explicit CLI confirmation flag is not identity proof. Authorization is a
 * single-use, short-lived Ed25519-signed statement created by the authenticated
 * owner run and verified by both platforms before an authority is created.
 */
import { createPublicKey, randomBytes, sign, verify, generateKeyPairSync } from "node:crypto";
import { canonicalJson } from "./windows-owner-authority.js";
import type { AuthorityAuditSink } from "./owner-authority-audit.js";

const ALG = "Ed25519";
const KIND = "ownerActivationAuthorization";
const CLOCK_SKEW_SECONDS = 30;
const MAX_LIFETIME_SECONDS = 300;

const SIGNED_FIELDS = [
  "alg", "kind", "owner", "spaceId", "deviceId", "scopes", "challenge",
  "correlationId", "issuedAt", "expiresAt", "issuer",
] as const;

export interface OwnerActivationAuthorization {
  alg: string;
  kind: string;
  owner: string;
  spaceId: string;
  deviceId: string;
  scopes: string[];
  challenge: string;
  correlationId: string;
  issuedAt: number;
  expiresAt: number;
  issuer: string;
  kid: string;
  signature: string;
}

export interface OwnerAuthorizationKeyRecord {
  keyId: string;
  publicKey: string;
  issuer: string;
  revoked?: boolean;
}

export interface OwnerAuthorizationKeyStore {
  get(keyId: string): Promise<OwnerAuthorizationKeyRecord | null> | OwnerAuthorizationKeyRecord | null;
}

export interface OwnerAuthorizationReplayGuard {
  consume(nonce: string): Promise<boolean> | boolean;
}

export interface OwnerAuthorizationVerificationDeps {
  keyStore: OwnerAuthorizationKeyStore;
  replayGuard: OwnerAuthorizationReplayGuard;
  audit?: AuthorityAuditSink;
}

export interface AuthenticatedOwnerContext {
  authenticatedOwnerPrincipal: string;
  authenticatedSpaceId: string;
  authenticatedDeviceId: string;
  runOrigin: "owner" | "agent" | "background" | "channel";
  challenge: string;
  expectedScopes: readonly string[];
}

export interface OwnerAuthorizationResult {
  ok: boolean;
  reason: string;
  authorization?: OwnerActivationAuthorization;
}

function toBase64Url(buffer: Buffer): string {
  return buffer.toString("base64url");
}

function fromBase64Url(value: string): Buffer {
  if (!/^[A-Za-z0-9_-]+={0,2}$/.test(value)) throw new Error("invalid base64url");
  return Buffer.from(value, "base64url");
}

/** Generate a test/development owner authorization key pair. Never use in production enrollment. */
export function generateOwnerAuthorizationKeyPair(): {
  keyId: string;
  publicKey: string;
  privatePem: string;
} {
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  const publicKeyDer = publicKey.export({ type: "spki", format: "der" });
  const publicB64 = toBase64Url(publicKeyDer);
  return {
    keyId: publicB64.slice(0, 16),
    publicKey: publicB64,
    privatePem: privateKey.export({ type: "pkcs8", format: "pem" }).toString(),
  };
}

function payloadOf(authorization: OwnerActivationAuthorization): Record<string, unknown> {
  const result: Record<string, unknown> = {};
  for (const field of SIGNED_FIELDS) result[field] = authorization[field];
  return result;
}

export function createOwnerActivationAuthorization(input: {
  owner: string;
  spaceId: string;
  deviceId: string;
  scopes: readonly string[];
  challenge: string;
  correlationId: string;
  privatePem: string;
  keyId: string;
  ttlSeconds?: number;
  now?: number;
}): OwnerActivationAuthorization {
  const issuedAt = input.now ?? Math.floor(Date.now() / 1000);
  const ttl = input.ttlSeconds ?? 300;
  if (!/^[A-Za-z0-9_-]{16,128}$/.test(input.challenge)) throw new Error("invalid authorization challenge");
  if (!/^[A-Za-z0-9_-]{1,128}$/.test(input.correlationId)) throw new Error("invalid correlation id");
  const scopes = [...new Set(input.scopes.map((scope) => scope.toLowerCase()))].sort();
  if (!scopes.length) throw new Error("at least one scope is required");
  const payload: Record<string, unknown> = {
    alg: ALG,
    kind: KIND,
    owner: input.owner,
    spaceId: input.spaceId,
    deviceId: input.deviceId,
    scopes,
    challenge: input.challenge,
    correlationId: input.correlationId,
    issuedAt,
    expiresAt: issuedAt + ttl,
    issuer: "ubuntu-owner",
  };
  const signature = sign(null, Buffer.from(canonicalJson(payload), "utf8"), input.privatePem).toString("base64url");
  return { ...(payload as unknown as Omit<OwnerActivationAuthorization, "kid" | "signature">), kid: input.keyId, signature };
}

export async function verifyOwnerActivationAuthorization(
  authorization: unknown,
  context: AuthenticatedOwnerContext,
  deps: OwnerAuthorizationVerificationDeps,
  now: number = Math.floor(Date.now() / 1000),
): Promise<OwnerAuthorizationResult> {
  const safePrincipal = () => {
    const raw = String(context.authenticatedOwnerPrincipal ?? "");
    return (raw.match(/[A-Za-z0-9_-]/g) ?? []).join("").slice(0, 64) || "unknown";
  };
  const fail = async (reason: string): Promise<OwnerAuthorizationResult> => {
    if (deps.audit) {
      await deps.audit.append({
        event: "owner_verification_failed",
        eventId: `ovf-${safePrincipal()}-${now}-${randomBytes(4).toString("hex")}`,
        timestamp: new Date(now * 1000).toISOString(),
        actor: context.authenticatedOwnerPrincipal,
        deviceId: context.authenticatedDeviceId,
        spaceId: context.authenticatedSpaceId,
        scopes: context.expectedScopes,
        outcome: "denied",
        reason,
        correlationId: context.challenge,
      });
    }
    return { ok: false, reason };
  };

  if (context.runOrigin !== "owner") return fail("request is not owner-originated");
  if (!context.authenticatedOwnerPrincipal || !context.authenticatedSpaceId) return fail("missing authenticated owner context");
  if (!authorization || typeof authorization !== "object" || Array.isArray(authorization)) return fail("invalid authorization");
  const proof = authorization as OwnerActivationAuthorization;
  if (proof.alg !== ALG || proof.kind !== KIND) return fail("wrong authorization type");
  const record = await deps.keyStore.get(proof.kid);
  if (!record || record.revoked || record.issuer !== "ubuntu-owner") return fail("untrusted authorization key");
  try {
    const key = createPublicKey({ key: fromBase64Url(record.publicKey), format: "der", type: "spki" });
    if (!verify(null, Buffer.from(canonicalJson(payloadOf(proof)), "utf8"), key, fromBase64Url(proof.signature))) {
      return fail("invalid signature");
    }
  } catch {
    return fail("invalid signature");
  }
  if (proof.owner !== context.authenticatedOwnerPrincipal) return fail("wrong owner");
  if (proof.spaceId !== context.authenticatedSpaceId) return fail("wrong workspace");
  if (proof.deviceId !== context.authenticatedDeviceId) return fail("wrong device");
  const expected = [...new Set(context.expectedScopes.map((scope) => scope.toLowerCase()))].sort();
  const actual = [...new Set((proof.scopes ?? []).map((scope) => String(scope).toLowerCase()))].sort();
  if (JSON.stringify(actual) !== JSON.stringify(expected)) return fail("scope mismatch");
  if (proof.challenge !== context.challenge) return fail("challenge mismatch");
  if (proof.expiresAt <= now || proof.issuedAt > now + CLOCK_SKEW_SECONDS || proof.expiresAt - proof.issuedAt > MAX_LIFETIME_SECONDS) {
    return fail("expired or invalid authorization lifetime");
  }
  if (!(await deps.replayGuard.consume(proof.correlationId))) return fail("authorization replay");
  return { ok: true, reason: "verified", authorization: proof };
}

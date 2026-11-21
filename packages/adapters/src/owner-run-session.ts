/**
 * Owner identity from a trusted session. Environment variables only TRANSPORT
 * the session statement; the Ed25519 signature over that statement proves it.
 * Plain env values or CLI arguments alone can never assert owner origin.
 */
import { createPublicKey, sign, verify } from "node:crypto";
import { canonicalJson } from "./windows-owner-authority.js";

const ALG = "Ed25519";
const KIND = "ownerRunContext";
const ISSUER = "ubuntu-owner-session";
const CLOCK_SKEW_SECONDS = 30;
const MAX_LIFETIME_SECONDS = 300;

export const OWNER_SESSION_PROOF_ENV = "CHARLIE_OWNER_SESSION_PROOF";
export const OWNER_SESSION_KEYS_ENV = "CHARLIE_OWNER_SESSION_PUBLIC_KEYS";

const SIGNED_FIELDS = ["alg", "kind", "owner", "spaceId", "issuedAt", "expiresAt", "nonce", "issuer"] as const;

export interface OwnerRunSessionProof {
  alg: string;
  kind: string;
  owner: string;
  spaceId: string;
  issuedAt: number;
  expiresAt: number;
  nonce: string;
  issuer: string;
  kid: string;
  signature: string;
}

export interface VerifiedOwnerRunContext {
  owner: string;
  spaceId: string;
  nonce: string;
  issuer: string;
}

function toBase64Url(value: Buffer): string {
  return value.toString("base64url");
}

function fromBase64Url(value: string): Buffer {
  if (!/^[A-Za-z0-9_-]+={0,2}$/.test(value)) throw new Error("invalid base64url");
  return Buffer.from(value, "base64url");
}

/** Dev/test issuer for signed owner-run session statements. */
export function createOwnerRunSessionProof(input: {
  owner: string;
  spaceId: string;
  nonce: string;
  privatePem: string;
  keyId: string;
  ttlSeconds?: number;
  now?: number;
}): string {
  const issuedAt = input.now ?? Math.floor(Date.now() / 1000);
  const payload: Record<string, unknown> = {
    alg: ALG,
    kind: KIND,
    owner: input.owner,
    spaceId: input.spaceId,
    issuedAt,
    expiresAt: issuedAt + (input.ttlSeconds ?? MAX_LIFETIME_SECONDS),
    nonce: input.nonce,
    issuer: ISSUER,
  };
  if (!/^[A-Za-z0-9_-]{16,128}$/.test(input.nonce)) throw new Error("invalid session nonce");
  if (!payload.owner || !payload.spaceId) throw new Error("session requires owner and space");
  const signature = sign(null, Buffer.from(canonicalJson(payload), "utf8"), input.privatePem).toString("base64url");
  return toBase64Url(Buffer.from(JSON.stringify({ ...payload, kid: input.keyId, signature }), "utf8"));
}

/** Verify the signed session statement. Returns null on any failure. */
export function verifiedOwnerRunContext(
  env: NodeJS.ProcessEnv = process.env,
  now: number = Math.floor(Date.now() / 1000),
): VerifiedOwnerRunContext | null {
  const raw = env[OWNER_SESSION_PROOF_ENV];
  const keysRaw = env[OWNER_SESSION_KEYS_ENV];
  if (!raw || !keysRaw) return null;
  let proof: OwnerRunSessionProof;
  let keys: Record<string, { publicKey: string; issuer?: string }>;
  try {
    proof = JSON.parse(fromBase64Url(raw).toString("utf8")) as OwnerRunSessionProof;
    keys = JSON.parse(keysRaw) as Record<string, { publicKey: string; issuer?: string }>;
  } catch {
    return null;
  }
  if (!proof || typeof proof !== "object" || Array.isArray(proof)) return null;
  if (proof.alg !== ALG || proof.kind !== KIND || proof.issuer !== ISSUER) return null;
  if (!/^[A-Za-z0-9_-]{16,128}$/.test(proof.nonce)) return null;
  if (!ID(proof.owner) || !ID(proof.spaceId)) return null;
  const record = keys[proof.kid];
  if (!record || record.issuer !== ISSUER) return null;
  if (
    !Number.isFinite(proof.issuedAt) || !Number.isFinite(proof.expiresAt) ||
    proof.expiresAt <= now || proof.issuedAt > now + CLOCK_SKEW_SECONDS ||
    proof.expiresAt - proof.issuedAt > MAX_LIFETIME_SECONDS
  ) return null;
  try {
    const payload: Record<string, unknown> = {};
    for (const field of SIGNED_FIELDS) payload[field] = proof[field];
    const key = createPublicKey({ key: fromBase64Url(record.publicKey), format: "der", type: "spki" });
    if (!verify(null, Buffer.from(canonicalJson(payload), "utf8"), key, fromBase64Url(proof.signature))) return null;
  } catch {
    return null;
  }
  return { owner: proof.owner, spaceId: proof.spaceId, nonce: proof.nonce, issuer: proof.issuer };
}

function ID(value: unknown): value is string {
  return typeof value === "string" && /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/.test(value);
}

/**
 * Origin check for a signed session that matches the requested scope. Supply
 * `consumeNonce` for any authorization decision so a captured proof cannot be
 * replayed; omitting it is only safe for non-authoritative diagnostics.
 */
export function ownerRunOrigin(
  userId: string,
  spaceId: string,
  env: NodeJS.ProcessEnv = process.env,
  now?: number,
  consumeNonce?: (nonce: string) => boolean,
): "owner" | "agent" {
  const context = verifiedOwnerRunContext(env, now);
  if (!context || context.owner !== userId || context.spaceId !== spaceId) return "agent";
  if (consumeNonce && !consumeNonce(context.nonce)) return "agent";
  return "owner";
}

/**
 * CLI-grade authorization: a valid signed session, matching scope, and a
 * single-use nonce. Env values alone never produce `owner` origin.
 */
export async function authorizeOwnerRunOrigin(
  userId: string,
  spaceId: string,
  consumeNonce: (nonce: string) => Promise<boolean>,
  env: NodeJS.ProcessEnv = process.env,
  now?: number,
): Promise<{ origin: "owner" | "agent"; reason: string }> {
  const context = verifiedOwnerRunContext(env, now);
  if (!context) return { origin: "agent", reason: "missing or invalid signed owner session" };
  if (context.owner !== userId || context.spaceId !== spaceId) {
    return { origin: "agent", reason: "owner session scope mismatch" };
  }
  if (!(await consumeNonce(context.nonce))) return { origin: "agent", reason: "owner session replay" };
  return { origin: "owner", reason: "verified signed owner session" };
}

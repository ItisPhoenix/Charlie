/**
 * Phase 5.4A: verify Windows computerControl authority attestations.
 *
 * This module never accepts caller-supplied identity as proof. It requires:
 * - an attestation signed by a device key enrolled in a trusted store;
 * - a fresh challenge issued by the authenticated verifier;
 * - exact owner/device/space/pairing/authority/txn/operation bindings;
 * - an independent revocation lookup.
 *
 * Production enrollment of the Windows public key is a separate prerequisite.
 * No trust-on-first-use or hardcoded key is implemented.
 */
import { createHash, createPublicKey, randomBytes, verify } from "node:crypto";
import type { ActionApprovalRule } from "@rakazo/core";
import {
  USER_COMPUTER_CLOSE_TOOL,
  USER_COMPUTER_LAUNCH_TOOL,
  USER_COMPUTER_WINDOW_LIST_TOOL,
  USER_COMPUTER_WINDOW_MANAGE_TOOL,
} from "./user-computer-tools.js";
import type { AuthorityAuditEvent, AuthorityAuditSink } from "./owner-authority-audit.js";

const ALG = "Ed25519";
const KIND = "computerControlAttestation";
const MAX_ATTESTATION_AGE_SECONDS = 300;
const CLOCK_SKEW_SECONDS = 30;

const WINDOWS_OPERATIONS = new Set([
  "appClose", "appLaunch", "appFocus", "windowList", "windowManage", "appDiscover", "appVerify",
]);

const OPERATION_TOOL: Record<string, string> = {
  appClose: USER_COMPUTER_CLOSE_TOOL,
  appLaunch: USER_COMPUTER_LAUNCH_TOOL,
  windowList: USER_COMPUTER_WINDOW_LIST_TOOL,
  windowManage: USER_COMPUTER_WINDOW_MANAGE_TOOL,
};

export const DEFAULT_REQUIRED_OPERATIONS = Object.keys(OPERATION_TOOL) as readonly string[];

const SIGNED_FIELDS = [
  "alg", "kind", "active", "version", "owner", "deviceId", "spaceId",
  "pairingFingerprint", "authorityId", "activationTxn", "operations",
  "grantedAt", "issuedAt", "expiresAt", "nonce",
] as const;

export interface WindowsTrustRecord {
  keyId: string;
  publicKey: string;
  deviceId: string;
  pairingFingerprint: string;
  revoked?: boolean;
  expiresAt?: number;
}

export interface WindowsTrustStore {
  get(keyId: string): Promise<WindowsTrustRecord | null> | WindowsTrustRecord | null;
}

export interface NonceGuard {
  consume(nonce: string): Promise<boolean> | boolean;
}

export interface WindowsAuthorityVerifierDeps {
  trustStore: WindowsTrustStore;
  nonceGuard: NonceGuard;
  audit?: AuthorityAuditSink;
  revokedAuthorities?: ReadonlySet<string>;
  /** Live, persistent revocation lookup. A failed lookup fails closed. */
  revokedAuthorityLookup?: (ids: readonly string[]) => Promise<ReadonlySet<string>>;
}

export interface VerifiedAuthorityContext {
  authenticatedOwnerPrincipal: string;
  authenticatedDeviceId: string;
  authenticatedSpaceId: string;
  challenge: string;
  expectedAuthorityId?: string;
  expectedActivationTxn?: string;
  requiredOperations?: readonly string[];
}

export interface WindowsAuthorityVerification {
  ok: boolean;
  reason: string;
  authorityId?: string;
  activationTxn?: string;
  rules: ActionApprovalRule[];
}

/** Deterministic JSON: same field order as Windows canonical_json(). */
export function canonicalJson(value: unknown): string {
  if (value === null || typeof value !== "object") return JSON.stringify(value);
  if (Array.isArray(value)) return `[${value.map(canonicalJson).join(",")}]`;
  const object = value as Record<string, unknown>;
  return `{${Object.keys(object).sort().map((key) => `${JSON.stringify(key)}:${canonicalJson(object[key])}`).join(",")}}`;
}

function base64UrlToBuffer(value: string): Buffer {
  if (!/^[A-Za-z0-9_-]+={0,2}$/.test(value)) throw new Error("invalid base64url");
  return Buffer.from(value.replace(/-/g, "+").replace(/_/g, "/"), "base64");
}

function verifyEd25519(payload: Record<string, unknown>, signature: string, publicKey: string): boolean {
  try {
    const key = createPublicKey({ key: base64UrlToBuffer(publicKey), format: "der", type: "spki" });
    return verify(null, Buffer.from(canonicalJson(payload), "utf8"), key, base64UrlToBuffer(signature));
  } catch {
    return false;
  }
}

function signedPayload(attestation: Record<string, unknown>): Record<string, unknown> | null {
  const payload: Record<string, unknown> = {};
  for (const field of SIGNED_FIELDS) {
    if (!(field in attestation)) return null;
    payload[field] = attestation[field];
  }
  return payload;
}

function asString(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function asNumber(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) ? value : 0;
}

function asOperations(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((op): op is string => typeof op === "string") : [];
}

async function audit(deps: WindowsAuthorityVerifierDeps, event: AuthorityAuditEvent): Promise<void> {
  if (deps.audit) await deps.audit.append(event);
}

/**
 * Verify one signed Windows attestation. Returns only exact allow rules for
 * operations that are both signed and mapped to user-computer tools.
 */
export async function verifyWindowsComputerControlAuthority(
  attestation: unknown,
  context: VerifiedAuthorityContext,
  deps: WindowsAuthorityVerifierDeps,
  now: number = Math.floor(Date.now() / 1000),
): Promise<WindowsAuthorityVerification> {
  const safeAuthorityId = () => {
    const raw = asString((attestation as Record<string, unknown> | null)?.authorityId);
    return (raw.match(/[A-Za-z0-9_-]/g) ?? []).join("").slice(0, 64) || "unknown";
  };
  const fail = async (reason: string, authorityId = "", activationTxn = "") => {
    await audit(deps, {
      event: "attestation_rejection",
      eventId: `atr-${safeAuthorityId()}-${now}-${randomBytes(4).toString("hex")}`,
      timestamp: new Date(now * 1000).toISOString(),
      actor: context.authenticatedOwnerPrincipal,
      deviceId: context.authenticatedDeviceId,
      spaceId: context.authenticatedSpaceId,
      authorityId,
      activationTxn,
      outcome: "denied",
      reason,
      correlationId: context.challenge,
    });
    return { ok: false, reason, rules: [] };
  };

  if (!attestation || typeof attestation !== "object" || Array.isArray(attestation)) return fail("invalid attestation");
  const signed = attestation as Record<string, unknown>;
  const authorityId = asString(signed.authorityId);
  const activationTxn = asString(signed.activationTxn);
  if (asString(signed.alg) !== ALG || asString(signed.kind) !== KIND) return fail("wrong attestation type", authorityId, activationTxn);
  if (signed.active !== true) return fail("authority not active", authorityId, activationTxn);

  const payload = signedPayload(signed);
  if (!payload) return fail("missing signed fields", authorityId, activationTxn);
  const record = await deps.trustStore.get(asString(signed.kid));
  if (!record || record.revoked) return fail("device key not trusted", authorityId, activationTxn);
  if (record.expiresAt && record.expiresAt <= now) return fail("device enrollment expired", authorityId, activationTxn);
  if (record.deviceId !== context.authenticatedDeviceId) return fail("wrong device", authorityId, activationTxn);
  if (asString(signed.deviceId) !== context.authenticatedDeviceId) return fail("attestation device mismatch", authorityId, activationTxn);
  if (asString(signed.pairingFingerprint) !== record.pairingFingerprint) return fail("pairing fingerprint mismatch", authorityId, activationTxn);
  if (!context.authenticatedOwnerPrincipal || asString(signed.owner) !== context.authenticatedOwnerPrincipal) {
    return fail("owner mismatch", authorityId, activationTxn);
  }
  if (!context.authenticatedSpaceId || asString(signed.spaceId) !== context.authenticatedSpaceId) {
    return fail("workspace mismatch", authorityId, activationTxn);
  }
  if (!authorityId || !activationTxn) return fail("missing authority identity", authorityId, activationTxn);
  if (context.expectedAuthorityId && authorityId !== context.expectedAuthorityId) return fail("wrong authority id", authorityId, activationTxn);
  if (context.expectedActivationTxn && activationTxn !== context.expectedActivationTxn) return fail("wrong activation transaction", authorityId, activationTxn);
  if (deps.revokedAuthorities?.has(authorityId) || deps.revokedAuthorities?.has(activationTxn)) {
    return fail("authority revoked", authorityId, activationTxn);
  }
  if (deps.revokedAuthorityLookup) {
    let revoked: ReadonlySet<string>;
    try {
      revoked = await deps.revokedAuthorityLookup([authorityId, activationTxn]);
    } catch {
      return fail("revocation state unavailable", authorityId, activationTxn);
    }
    if (revoked.has(authorityId) || revoked.has(activationTxn)) {
      return fail("authority revoked", authorityId, activationTxn);
    }
  }
  if (asNumber(signed.version) !== 1) return fail("unsupported authority version", authorityId, activationTxn);
  const issuedAt = asNumber(signed.issuedAt);
  const expiresAt = asNumber(signed.expiresAt);
  if (!issuedAt || !expiresAt || expiresAt <= now) return fail("expired attestation", authorityId, activationTxn);
  if (issuedAt > now + CLOCK_SKEW_SECONDS || expiresAt - issuedAt > MAX_ATTESTATION_AGE_SECONDS) {
    return fail("invalid attestation lifetime", authorityId, activationTxn);
  }
  if (context.challenge.length < 16 || !/^[A-Za-z0-9_-]+$/.test(context.challenge)) return fail("invalid challenge", authorityId, activationTxn);
  if (asString(signed.nonce) !== context.challenge) return fail("challenge mismatch", authorityId, activationTxn);

  const operations = asOperations(signed.operations);
  if (!operations.length || !operations.every((op) => WINDOWS_OPERATIONS.has(op))) {
    return fail("invalid operations", authorityId, activationTxn);
  }
  const required = context.requiredOperations ?? DEFAULT_REQUIRED_OPERATIONS;
  if (!required.every((op) => operations.includes(op))) return fail("missing required operation", authorityId, activationTxn);

  const signature = asString(signed.signature);
  if (!signature || !verifyEd25519(payload, signature, record.publicKey)) {
    return fail("invalid signature", authorityId, activationTxn);
  }
  const replayKey = createHash("sha256").update(signature).digest("hex");
  if (!(await deps.nonceGuard.consume(replayKey))) return fail("replayed attestation", authorityId, activationTxn);

  const rules: ActionApprovalRule[] = required
    .map((op) => OPERATION_TOOL[op])
    .filter((tool): tool is string => Boolean(tool))
    .map((tool) => ({ effect: "always_allow", matchKind: "tool", matchValue: tool }));

  await audit(deps, {
    event: "attestation_verification",
    eventId: `atv-${safeAuthorityId()}-${now}-${randomBytes(4).toString("hex")}`,
    timestamp: new Date(now * 1000).toISOString(),
    actor: context.authenticatedOwnerPrincipal,
    deviceId: context.authenticatedDeviceId,
    spaceId: context.authenticatedSpaceId,
    authorityId,
    activationTxn,
    outcome: "allowed",
    reason: "cryptographic binding verified",
    correlationId: context.challenge,
  });
  return { ok: true, reason: "verified", authorityId, activationTxn, rules };
}

/**
 * Re-read current device enrollment and re-check every binding before a protected
 * action. The signature stays memoized (single-use), but enrollment can be revoked
 * mid-run, so a cached verification alone is never sufficient.
 */
export async function verifyWindowsEnrollmentStillCurrent(
  attestation: unknown,
  context: VerifiedAuthorityContext,
  deps: WindowsAuthorityVerifierDeps,
  now: number = Math.floor(Date.now() / 1000),
): Promise<boolean> {
  if (!attestation || typeof attestation !== "object" || Array.isArray(attestation)) return false;
  const signed = attestation as Record<string, unknown>;
  const authorityId = asString(signed.authorityId);
  const activationTxn = asString(signed.activationTxn);
  if (asString(signed.alg) !== ALG || asString(signed.kind) !== KIND) return false;
  if (signed.active !== true || asNumber(signed.version) !== 1) return false;
  if (!authorityId || !activationTxn) return false;
  if (context.expectedAuthorityId && authorityId !== context.expectedAuthorityId) return false;
  if (context.expectedActivationTxn && activationTxn !== context.expectedActivationTxn) return false;
  // Fresh lookup: the store re-reads enrollment, so a mid-run revoke is visible here.
  const record = await deps.trustStore.get(asString(signed.kid));
  if (!record || record.revoked) return false;
  if (record.expiresAt && record.expiresAt <= now) return false;
  if (record.deviceId !== context.authenticatedDeviceId) return false;
  if (asString(signed.deviceId) !== context.authenticatedDeviceId) return false;
  if (asString(signed.pairingFingerprint) !== record.pairingFingerprint) return false;
  if (!context.authenticatedOwnerPrincipal || asString(signed.owner) !== context.authenticatedOwnerPrincipal) return false;
  if (!context.authenticatedSpaceId || asString(signed.spaceId) !== context.authenticatedSpaceId) return false;
  const expiresAt = asNumber(signed.expiresAt);
  if (!expiresAt || expiresAt <= now) return false;
  return true;
}

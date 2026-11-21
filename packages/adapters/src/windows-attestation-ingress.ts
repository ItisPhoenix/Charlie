/**
 * Phase 5.4 final ingress: obtain a signed Windows computerControl attestation
 * over the *authenticated* user-device channel, using a verifier-issued fresh
 * challenge, and verify it with the real enrolled-key verifier. Nothing here
 * trusts message text, client metadata, or mere device presence.
 */
import { randomBytes } from "node:crypto";
import { z } from "zod";
import type { UserDeviceGateway } from "./user-device-protocol.js";
import type { AuthorityAuditSink } from "./owner-authority-audit.js";
import {
  verifyWindowsComputerControlAuthority,
  type NonceGuard,
  type VerifiedAuthorityContext,
  type WindowsAuthorityVerification,
  type WindowsAuthorityVerifierDeps,
  type WindowsTrustStore,
} from "./windows-owner-authority.js";

/** The complete signed attestation Windows returns for `computerControlAuthority`. */
export const signedComputerControlAttestation = z.object({
  alg: z.literal("Ed25519"),
  kind: z.literal("computerControlAttestation"),
  active: z.literal(true),
  version: z.literal(1),
  owner: z.string().min(1).max(256),
  deviceId: z.string().min(1).max(128),
  spaceId: z.string().min(1).max(128),
  pairingFingerprint: z.string().min(16).max(128),
  authorityId: z.string().min(1).max(128),
  activationTxn: z.string().min(1).max(128),
  operations: z.array(z.string().min(1).max(64)).min(1).max(32),
  grantedAt: z.number().int().nonnegative(),
  issuedAt: z.number().int(),
  expiresAt: z.number().int(),
  nonce: z.string().min(16).max(128),
  kid: z.string().min(1).max(128),
  signature: z.string().min(1).max(256),
});

export interface WindowsAuthorityProvider {
  /** Enrolled Windows device public keys. No TOFU, no hardcoded keys. */
  trustStore: WindowsTrustStore;
  /** Durable, atomic single-use guard for challenges and attestation signatures. */
  nonceGuard: NonceGuard;
  /** Persistent, redacted authority audit sink. */
  audit: AuthorityAuditSink;
  /** Live, tenant-scoped revocation lookup. */
  revokedAuthorityLookup: (ids: readonly string[]) => Promise<ReadonlySet<string>>;
}

export interface WindowsAuthorityRequest {
  userId: string;
  spaceId: string;
  deviceId: string;
  botId: string;
  runId: string;
  signal: AbortSignal;
  expectedAuthorityId?: string;
  expectedActivationTxn?: string;
  /** Operations required for this authorization; defaults to all four computer-control tools. */
  requiredOperations?: readonly string[];
}

export interface VerifiedWindowsAuthority {
  attestation: z.infer<typeof signedComputerControlAttestation>;
  context: VerifiedAuthorityContext;
  verifier: WindowsAuthorityVerifierDeps;
  verification: WindowsAuthorityVerification;
  /** Exact signed operations; the authoritative set for tool authorization. */
  operations: readonly string[];
}

/** Read the single value frame of a gateway request, ignoring heartbeats. */
async function lastValue<T>(values: AsyncIterable<T>): Promise<unknown> {
  let result: unknown;
  for await (const frame of values) {
    const candidate = frame as { value?: unknown };
    if (Object.prototype.hasOwnProperty.call(candidate ?? {}, "value")) result = candidate.value;
  }
  return result;
}

/**
 * Acquire and verify one attestation for an authenticated owner run.
 * Returns null on every failure: no attestation, no enrolled key, bad binding,
 * replay, revocation, or transport error.
 */
export async function acquireWindowsAuthority(
  userDevices: UserDeviceGateway,
  provider: WindowsAuthorityProvider,
  request: WindowsAuthorityRequest,
): Promise<VerifiedWindowsAuthority | null> {
  // A verifier-issued challenge: the device only signs it, it never supplies it.
  const challenge = randomBytes(24).toString("base64url");
  // Spend the challenge up front so a captured response cannot be replayed to
  // obtain a second authorization from a second challenge.
  if (!(await provider.nonceGuard.consume(challenge))) return null;

  let raw: unknown;
  try {
    raw = await lastValue(
      userDevices.request<unknown>(
        request.userId,
        { method: "computerControlAuthority", botId: request.botId, runId: request.runId, challenge },
        request.signal,
        request.deviceId,
      ),
    );
  } catch {
    return null;
  }
  const parsed = signedComputerControlAttestation.safeParse(raw);
  if (!parsed.success) return null;

  const context: VerifiedAuthorityContext = {
    authenticatedOwnerPrincipal: request.userId,
    authenticatedDeviceId: request.deviceId,
    authenticatedSpaceId: request.spaceId,
    challenge,
    expectedAuthorityId: request.expectedAuthorityId,
    expectedActivationTxn: request.expectedActivationTxn,
    requiredOperations: request.requiredOperations,
  };
  const verifier: WindowsAuthorityVerifierDeps = {
    trustStore: provider.trustStore,
    nonceGuard: provider.nonceGuard,
    audit: provider.audit,
    revokedAuthorityLookup: provider.revokedAuthorityLookup,
  };
  const verification = await verifyWindowsComputerControlAuthority(parsed.data, context, verifier);
  if (!verification.ok) return null;
  return { attestation: parsed.data, context, verifier, verification, operations: parsed.data.operations };
}

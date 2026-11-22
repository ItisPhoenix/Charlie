/**
 * Owner-only activation/revocation of persistent workspace authority.
 * Run from the deployed isolated source worktree with DATABASE_URL set:
 *   pnpm exec tsx deployment/owner-authority.ts --check --capabilities computer_control --tools gmail_send
 *   pnpm exec tsx deployment/owner-authority.ts status --user <owner-user-id>
 *   pnpm exec tsx deployment/owner-authority.ts grant --user <id> --space <space-id> \
 *     --capabilities computer_control --apps gmail --tools gmail_send --connectors slack \
 *     --confirm-explicit-owner-grant --owner-proof '<json>'
 *   pnpm exec tsx deployment/owner-authority.ts revoke --user <id> --space <space-id> [--grants tool:gmail_send]
 *
 * Owner identity is proven by a signed, single-use owner-run session statement
 * transported in environment variables. The CLI flag is never identity proof.
 */
import { randomBytes } from "node:crypto";
import {
  createDb,
  grantOwnerAuthorityScopes,
  revokeOwnerAuthorityScopes,
} from "../packages/db/src/index.ts";
import { createUbuntuRevocation } from "../packages/adapters/src/owner-revocation-delivery.ts";
import {
  listEnrolledWindowsDeviceKeyIds,
  loadEnrolledWindowsDeviceKeys,
} from "../packages/adapters/src/windows-device-key-store.ts";
import {
  verifyOwnerActivationAuthorization,
  type OwnerAuthorizationKeyStore,
} from "../packages/adapters/src/owner-activation-authorization.ts";
import { DatabaseAuthorityAudit } from "../packages/adapters/src/owner-authority-audit-db.ts";
import {
  DatabaseNonceGuard,
  SqlAuthorityPersistence,
} from "../packages/adapters/src/authority-state-store.ts";
import { queryOwnerAuthorityStatus } from "../packages/adapters/src/owner-authority-status.ts";
import {
  assertProductionBypassDisabled,
  authorizeOwnerRunOrigin,
} from "../packages/adapters/src/owner-cli-safety.ts";
import {
  allowCallerSuppliedKeys,
  loadEnrolledOwnerKeys,
} from "../packages/adapters/src/owner-key-store.ts";
import { assertOwnerOnlyRevoke } from "../packages/adapters/src/owner-run-session.ts";

const EXACT = /^[a-z0-9][a-z0-9_-]{0,127}$/i;

function arg(name: string): string | undefined {
  const i = process.argv.indexOf(name);
  return i >= 0 ? process.argv[i + 1] : undefined;
}

function values(name: string): string[] {
  return (arg(name) ?? "")
    .split(",")
    .map((value) => value.trim())
    .filter(Boolean);
}

function encode(prefix: string, names: string[]): string[] {
  return names.map((name) => {
    if (!EXACT.test(name) || /[*?[\]{}^$+()|\\]/.test(name))
      throw new Error(`invalid ${prefix} grant: ${name}`);
    return `${prefix}:${name.toLowerCase()}`;
  });
}

function collectGrants(): string[] {
  return [
    ...values("--capabilities"),
    ...encode("app", values("--apps")),
    ...encode("tool", values("--tools")),
    ...encode("connector", values("--connectors")),
  ];
}

function ownerKeyStore(): OwnerAuthorizationKeyStore {
  const raw = arg("--owner-public-keys");
  if (raw && !allowCallerSuppliedKeys()) {
    throw new Error("caller-supplied owner keys are only allowed in explicit development");
  }
  const map: Record<string, string> = raw
    ? (JSON.parse(raw) as Record<string, string>)
    : loadEnrolledOwnerKeys();
  return {
    get(keyId) {
      const publicKey = map[keyId];
      if (!publicKey || typeof publicKey !== "string") return null;
      return { keyId, publicKey, issuer: "ubuntu-owner" };
    },
  };
}

function organizationId(userId: string): string {
  return process.env.CHARLIE_AUTHENTICATED_ORGANIZATION_ID ?? userId;
}

async function main() {
  assertProductionBypassDisabled();
  const action = process.argv[2];
  // Offline validation: proves the installed CLI resolves and validates grants
  // from the deployed source tree without touching a database or consent.
  if (action === "--check") {
    const grants = collectGrants();
    if (!grants.length) throw new Error("--check requires at least one grant");
    console.log(JSON.stringify({ check: "ok", grants }));
    return;
  }

  const connectionString = process.env.DATABASE_URL;
  if (!connectionString) throw new Error("DATABASE_URL is required");
  const { prisma, pool } = createDb(connectionString, { applicationName: "owner-authority" });
  try {
    const userId = arg("--user");
    const spaceId = arg("--space");
    if (!userId) throw new Error("--user is required");
    if (action !== "status" && !spaceId) throw new Error("--space is required");
    const scope = { userId, spaceId: spaceId ?? "" };
    const persistence = new SqlAuthorityPersistence(prisma);
    const replayGuard = new DatabaseNonceGuard(persistence, "authority");
    const sessionGuard = new DatabaseNonceGuard(persistence, "owner_session");
    const authz = await authorizeOwnerRunOrigin(
      userId,
      spaceId ?? "",
      (nonce) => sessionGuard.consume(nonce),
    );
    // Re-check with the verified origin: an agent/background run may never
    // invoke an administrative bypass, even under an explicit dev declaration.
    assertProductionBypassDisabled(process.argv, process.env, authz.origin);

    if (action === "status") {
      const status = await queryOwnerAuthorityStatus(persistence, prisma, scope);
      console.log(JSON.stringify({
        ...status,
        owner: userId,
        spaceId,
        deviceId: arg("--device") ?? "",
      }));
      return;
    }
    if (action === "grant") {
      if (!process.argv.includes("--confirm-explicit-owner-grant"))
        throw new Error("refusing to grant without --confirm-explicit-owner-grant");
      const grants = collectGrants();
      if (!grants.length) throw new Error("at least one grant is required");
      const audit: DatabaseAuthorityAudit = new DatabaseAuthorityAudit(prisma, organizationId(userId));
      const proofRaw = arg("--owner-proof");
      const requireProof = !process.argv.includes("--allow-unverified-owner") && process.env.CHARLIE_ALLOW_UNVERIFIED_OWNER !== "1";
      let proof: { correlationId?: string; expiresAt?: number; issuedAt?: number } = {};
      if (requireProof) {
        const parsed = proofRaw ? JSON.parse(proofRaw) : null;
        const verified = await verifyOwnerActivationAuthorization(
          parsed,
          {
            authenticatedOwnerPrincipal: userId,
            authenticatedSpaceId: spaceId ?? "",
            authenticatedDeviceId: arg("--device") ?? "",
            runOrigin: authz.origin,
            challenge: arg("--challenge") ?? "",
            expectedScopes: grants,
          },
          { keyStore: ownerKeyStore(), replayGuard, audit },
        );
        if (!verified.ok) throw new Error(`owner proof rejected: ${verified.reason}`);
        proof = verified.authorization ?? {};
      }
      const authorityId = arg("--authority-id") ?? `oa-${String(proof.correlationId ?? "dev").replace(/[^A-Za-z0-9_-]/g, "").slice(0, 32)}`;
      // State, grants and audit row commit together: a crash cannot leave a
      // verified status with missing grants or vice versa.
      await prisma.$transaction(async (tx) => {
        const txPersistence = new SqlAuthorityPersistence(tx);
        const txAudit = new DatabaseAuthorityAudit(tx, organizationId(userId));
        await txPersistence.saveState({
          authorityId,
          userId,
          spaceId: spaceId ?? "",
          activationTxn: arg("--activation-txn") ?? proof.correlationId ?? null,
          scopes: grants,
          issuedAt: proof.issuedAt ? new Date(proof.issuedAt * 1000).toISOString() : null,
          expiresAt: arg("--expires-at")
            ? new Date(String(arg("--expires-at"))).toISOString()
            : proof.expiresAt ? new Date(proof.expiresAt * 1000).toISOString() : null,
          revokedAt: null,
        });
        await grantOwnerAuthorityScopes(tx, scope, grants);
        await txAudit.append({
          event: "grant_created",
          eventId: `grant-${authorityId}-${Date.now()}-${Math.random().toString(16).slice(2)}`,
          timestamp: new Date().toISOString(),
          actor: userId,
          spaceId,
          authorityId,
          scopes: grants,
          outcome: "allowed",
          reason: "owner authorization verified",
        });
      });
      console.log(JSON.stringify({ authorityId, scopes: grants }));
      return;
    }
    if (action === "revoke") {
      const authorityId = arg("--authority-id") ?? null;
      assertOwnerOnlyRevoke({ origin: authz.origin, userId, spaceId: spaceId ?? "", authorityId });
      const grants = [
        ...values("--grants"),
        ...collectGrants(),
      ];
      let revokeScopes = grants;
      if (authorityId) {
        // Target exactly the named authority: revoking all scope grants while
        // marking only one authority revoked would desync state and grants.
        const target = await persistence.getState(scope);
        if (!target || target.authorityId !== authorityId) {
          throw new Error("authority not found in scope");
        }
        assertOwnerOnlyRevoke({
          origin: authz.origin,
          userId,
          spaceId: spaceId ?? "",
          authorityId,
          target: { userId: target.userId, spaceId: target.spaceId, authorityId: target.authorityId },
        });
        revokeScopes = target.scopes;
      }
      let revoked = 0;
      await prisma.$transaction(async (tx) => {
        const txPersistence = new SqlAuthorityPersistence(tx);
        const txAudit = new DatabaseAuthorityAudit(tx, organizationId(userId));
        revoked = await revokeOwnerAuthorityScopes(tx, scope, revokeScopes);
        await txPersistence.markRevoked(
          scope, revokeScopes.length ? revokeScopes : undefined, new Date(), authorityId,
        );
        await txAudit.append({
          event: "revocation",
          eventId: `revoke-${authorityId ?? userId}-${Date.now()}-${Math.random().toString(16).slice(2)}`,
          timestamp: new Date().toISOString(),
          actor: userId,
          spaceId,
          authorityId: authorityId ?? undefined,
          scopes: revokeScopes,
          outcome: "allowed",
          reason: `revoked ${revoked} owner grants`,
        });
        const current = await txPersistence.getState(scope);
        const enrolled = arg("--device")
          ? null
          : await tx.userDevice.findFirst({
              where: { userId, revokedAt: null },
              orderBy: { createdAt: "desc" },
              select: { id: true },
            });
        const targetDeviceId = arg("--device") ?? enrolled?.id ?? "unbound-device";
        if (!spaceId) throw new Error("revoke requires --space for a bound revocation event");
        let pairingId = arg("--pairing-id");
        if (!pairingId) {
          const trust = loadEnrolledWindowsDeviceKeys(process.env);
          for (const kid of listEnrolledWindowsDeviceKeyIds(process.env)) {
            const record = await trust.get(kid);
            if (record?.deviceId === targetDeviceId) { pairingId = record.pairingFingerprint; break; }
          }
        }
        if (!pairingId) throw new Error("no enrolled pairing fingerprint for target device; pass --pairing-id");
        const issuedAt = Math.floor(Date.now() / 1000);
        await createUbuntuRevocation(tx, {
          id: `rev-${authorityId ?? userId}-${issuedAt}-${randomBytes(4).toString("hex")}`,
          authorityId: authorityId ?? current?.authorityId ?? "unbound-authority",
          activationTxn: current?.activationTxn ?? authorityId ?? userId,
          userId,
          spaceId,
          deviceId: targetDeviceId,
          pairingId,
          scopes: revokeScopes.length ? revokeScopes : ["owner:authority"],
          origin: "ubuntu",
          nonce: randomBytes(24).toString("base64url"),
          issuedAt,
          expiresAt: issuedAt + 300,
        }, { organizationId: organizationId(userId) });
      });
      console.log(JSON.stringify({ revoked }));
      return;
    }
    throw new Error("usage: owner-authority.ts --check|status|grant|revoke");
  } finally {
    await pool.end();
  }
}

main()
  .catch((error) => {
    console.error(String(error));
    process.exitCode = 1;
  });

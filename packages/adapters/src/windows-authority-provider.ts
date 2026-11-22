/**
 * Production composition for the Phase 5.4 Windows attestation provider.
 * The trust store re-reads enrollment on each verification; missing keys fail closed.
 */
import type { PrismaClient } from "@rakazo/db";
import { DatabaseAuthorityAudit } from "./owner-authority-audit-db.js";
import {
  DatabaseNonceGuard,
  SqlAuthorityPersistence,
} from "./authority-state-store.js";
import { revokedAuthorityLookup } from "./owner-authority-status.js";
import type { WindowsAuthorityProvider } from "./windows-attestation-ingress.js";
import { loadEnrolledWindowsDeviceKeys } from "./windows-device-key-store.js";

export function createWindowsAuthorityProvider(
  prisma: PrismaClient,
  organizationId: string,
  env: NodeJS.ProcessEnv = process.env,
): WindowsAuthorityProvider {
  const persistence = new SqlAuthorityPersistence(prisma);
  return {
    trustStore: loadEnrolledWindowsDeviceKeys(env),
    nonceGuard: new DatabaseNonceGuard(persistence, "attestation"),
    audit: new DatabaseAuthorityAudit(prisma, organizationId),
    revokedAuthorityLookup: revokedAuthorityLookup(persistence),
  };
}

/** Resolve the organization that owns a space for audit attribution. */
export async function organizationForSpace(
  prisma: PrismaClient,
  spaceId: string,
): Promise<string | null> {
  const space = await prisma.space
    .findUnique({ where: { id: spaceId }, select: { organizationId: true } })
    .catch(() => null);
  return space?.organizationId ?? null;
}

/**
 * Owner-authority status derived from persisted state. This is not cryptographic
 * verification: it cross-checks the state row against the persisted grants. The
 * status command never hardcodes `active`/`revoked`/`expiresAt`, and any lookup
 * failure fails closed (throws) instead of asserting that an authority exists.
 */
import { listOwnerAuthorityScopes } from "@rakazo/db";
import type { AuthorityPersistence, AuthorityScope } from "./authority-state-store.js";

export type OwnerAuthorityStateName = "active" | "expired" | "revoked" | "missing" | "invalid";

export interface OwnerAuthorityStatus {
  state: OwnerAuthorityStateName;
  active: boolean;
  revoked: boolean;
  expired: boolean;
  missing: boolean;
  invalid: boolean;
  authorityId: string | null;
  activationTxn: string | null;
  expiresAt: string | null;
  scopes: string[];
  reason: string;
  /** Persisted state only; cryptographic verification happens in the attestation verifier. */
  authorizationBasis: "persisted-state";
}

const ID = /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/;

function result(
  state: OwnerAuthorityStateName,
  reason: string,
  fields: Partial<OwnerAuthorityStatus> = {},
): OwnerAuthorityStatus {
  return {
    state,
    active: state === "active",
    revoked: state === "revoked",
    expired: state === "expired",
    missing: state === "missing",
    invalid: state === "invalid",
    authorityId: null,
    activationTxn: null,
    expiresAt: null,
    scopes: [],
    reason,
    authorizationBasis: "persisted-state",
    ...fields,
  };
}

/** Live revocation lookup for the Windows attestation verifier. */
export function revokedAuthorityLookup(
  persistence: AuthorityPersistence,
): (ids: readonly string[]) => Promise<ReadonlySet<string>> {
  return async (ids) => new Set(await persistence.revokedIds(ids));
}

/**
 * Compute status from the authority-state row and the authoritative grant rows.
 * Throws on any persistence error so the CLI exits non-zero rather than
 * reporting an unverified "active" state.
 */
export async function queryOwnerAuthorityStatus(
  persistence: AuthorityPersistence,
  prisma: Parameters<typeof listOwnerAuthorityScopes>[0],
  scope: AuthorityScope,
  nowMs: number = Date.now(),
): Promise<OwnerAuthorityStatus> {
  const [state, scopes] = await Promise.all([
    persistence.getState(scope),
    listOwnerAuthorityScopes(prisma, scope),
  ]);
  const sortedScopes = [...new Set(scopes.map((value) => value.trim().toLowerCase()))].sort();
  const common = {
    authorityId: state?.authorityId ?? null,
    activationTxn: state?.activationTxn ?? null,
    expiresAt: state?.expiresAt ?? null,
    scopes: sortedScopes,
  };

  if (!state && !sortedScopes.length)
    return result("missing", "no persisted authority or grants", common);
  if (!state) return result("invalid", "grants exist without authority state", common);
  if (!ID.test(state.authorityId)) return result("invalid", "malformed authority id", common);
  if (state.revokedAt) {
    if (sortedScopes.length)
      return result("invalid", "revoked authority still has live grants", common);
    return result("revoked", `revoked at ${state.revokedAt}`, common);
  }
  if (state.expiresAt && new Date(state.expiresAt).getTime() <= nowMs) {
    return result("expired", `expired at ${state.expiresAt}`, common);
  }
  const stateScopes = [...new Set(state.scopes.map((value) => value.toLowerCase()))].sort();
  if (JSON.stringify(stateScopes) !== JSON.stringify(sortedScopes)) {
    return result("invalid", "authority state does not match persisted grants", common);
  }
  if (!sortedScopes.length) return result("invalid", "authority has no grants", common);
  return result(
    "active",
    "persisted authority state matches grants; not cryptographically verified",
    common,
  );
}

/**
 * Persistent, transactional backing for Phase 5.4 single-use authorization and
 * authority-state queries. The SQL implementation uses Prisma's raw pipe so no
 * generated-client change is needed; the memory implementation is test evidence
 * only and simulates a shared database across process restarts.
 */
const NONCE = /^[A-Za-z0-9_-]{16,128}$/;
const ID = /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/;
const UPDATED_AT = Symbol("authorityUpdatedAt");
type StampedState = OwnerAuthorityState & { [UPDATED_AT]?: number };

/** One canonical scope form shared by both stores, so revocation matches what was saved. */
function canonicalScopes(scopes: readonly string[]): string[] {
  return [...new Set(scopes.map((value) => value.trim().toLowerCase()))].sort();
}

export interface OwnerAuthorityState {
  authorityId: string;
  userId: string;
  spaceId: string;
  activationTxn: string | null;
  scopes: string[];
  issuedAt: string | null;
  expiresAt: string | null;
  revokedAt: string | null;
}

export interface AuthorityScope {
  userId: string;
  spaceId: string;
}

/** Atomic, durable operations. Every method is safe to call from concurrent processes. */
export interface AuthorityPersistence {
  /** True only when this call inserted the nonce; false on replay/duplicate. */
  consumeNonce(nonce: string, kind: string, expiresAt: Date, nowMs?: number): Promise<boolean>;
  saveState(state: OwnerAuthorityState): Promise<void>;
  markRevoked(
    scope: AuthorityScope,
    scopes: readonly string[] | undefined,
    at: Date,
    authorityId?: string | null,
  ): Promise<number>;
  getState(scope: AuthorityScope): Promise<OwnerAuthorityState | null>;
  revokedIds(ids?: readonly string[]): Promise<string[]>;
}

/** Prisma-backed implementation (PostgreSQL 16). Tables are created by the Phase 5.4 migration. */
export class SqlAuthorityPersistence implements AuthorityPersistence {
  constructor(
    private readonly db: {
      $executeRawUnsafe(query: string, ...values: unknown[]): Promise<number>;
      $queryRawUnsafe<T = unknown>(query: string, ...values: unknown[]): Promise<T>;
    },
  ) {}

  async consumeNonce(
    nonce: string,
    kind: string,
    expiresAt: Date,
    _nowMs?: number,
  ): Promise<boolean> {
    if (!NONCE.test(nonce)) return false;
    // Expired nonces are removed first so a spent nonce can be reissued only
    // after its true TTL, and the insert is a single atomic unique-constraint
    // check shared by every API/Worker instance.
    // TIMESTAMP columns are timezone-naive: persist and compare UTC wall-clock values.
    await this.db.$executeRawUnsafe(
      `DELETE FROM "authority_replay_nonces" WHERE "expiresAt" <= (NOW() AT TIME ZONE 'UTC')`,
    );
    const inserted = await this.db.$executeRawUnsafe(
      `INSERT INTO "authority_replay_nonces" ("nonce", "kind", "expiresAt")
       VALUES ($1, $2, $3) ON CONFLICT ("nonce") DO NOTHING`,
      nonce,
      kind.slice(0, 32),
      expiresAt.toISOString(),
    );
    return inserted === 1;
  }

  async saveState(state: OwnerAuthorityState): Promise<void> {
    if (!ID.test(state.authorityId)) throw new Error("invalid authority id");
    const before = await this.db.$queryRawUnsafe<Array<{ revokedAt: Date | string | null }>>(
      `SELECT "revokedAt" FROM "owner_authority_states" WHERE "authorityId" = $1`, state.authorityId,
    );
    if (before[0]?.revokedAt) throw new Error("revoked authority cannot be reactivated");
    await this.db.$executeRawUnsafe(
      `INSERT INTO "owner_authority_states"
         ("authorityId", "userId", "spaceId", "activationTxn", "scopes", "issuedAt", "expiresAt", "revokedAt")
       VALUES ($1, $2, $3, $4, $5::jsonb, $6, $7, $8)
       ON CONFLICT ("authorityId") DO UPDATE SET
         "activationTxn" = EXCLUDED."activationTxn",
         "scopes" = EXCLUDED."scopes",
         "issuedAt" = EXCLUDED."issuedAt",
         "expiresAt" = EXCLUDED."expiresAt",
         "updatedAt" = NOW()
       WHERE "owner_authority_states"."revokedAt" IS NULL`,
      state.authorityId,
      state.userId,
      state.spaceId,
      state.activationTxn,
      JSON.stringify(canonicalScopes(state.scopes)),
      state.issuedAt ? new Date(state.issuedAt).toISOString() : null,
      state.expiresAt ? new Date(state.expiresAt).toISOString() : null,
      null,
    );
    const after = await this.db.$queryRawUnsafe<Array<{ revokedAt: Date | string | null }>>(
      `SELECT "revokedAt" FROM "owner_authority_states" WHERE "authorityId" = $1`, state.authorityId,
    );
    if (after[0]?.revokedAt) throw new Error("revoked authority cannot be reactivated");
  }

  async markRevoked(
    scope: AuthorityScope,
    scopes: readonly string[] | undefined,
    at: Date,
    authorityId?: string | null,
  ): Promise<number> {
    const values = scopes && canonicalScopes(scopes);
    // Compare stored values case-insensitively so legacy mixed-case rows are revocable too.
    return this.db.$executeRawUnsafe(
      `UPDATE "owner_authority_states" SET "revokedAt" = $1, "updatedAt" = NOW()
       WHERE "userId" = $2 AND "spaceId" = $3 AND "revokedAt" IS NULL
         AND ($4::boolean OR EXISTS (
           SELECT 1 FROM jsonb_array_elements_text("scopes") AS stored
           WHERE lower(btrim(stored)) = ANY($5::text[])
         ))
         AND ($6::text IS NULL OR "authorityId" = $6)`,
      at.toISOString(),
      scope.userId,
      scope.spaceId,
      values ? false : true,
      values ?? [],
      authorityId ?? null,
    );
  }

  async getState(scope: AuthorityScope): Promise<OwnerAuthorityState | null> {
    const rows = await this.db.$queryRawUnsafe<OwnerAuthorityState[]>(
      `SELECT "authorityId", "userId", "spaceId", "activationTxn", "scopes", "issuedAt", "expiresAt", "revokedAt"
       FROM "owner_authority_states" WHERE "userId" = $1 AND "spaceId" = $2
       ORDER BY "updatedAt" DESC, "authorityId" DESC LIMIT 1`,
      scope.userId,
      scope.spaceId,
    );
    return rows[0] ?? null;
  }

  async revokedIds(ids?: readonly string[]): Promise<string[]> {
    if (ids && !ids.length) return [];
    const rows = await this.db.$queryRawUnsafe<
      Array<{ authorityId: string; activationTxn: string | null }>
    >(
      `SELECT "authorityId", "activationTxn" FROM "owner_authority_states"
       WHERE "revokedAt" IS NOT NULL
         AND ($1::boolean OR "authorityId" = ANY($2::text[]) OR "activationTxn" = ANY($2::text[]))`,
      ids ? false : true,
      ids ? [...ids] : [],
    );
    return rows.flatMap((row) =>
      [row.authorityId, row.activationTxn].filter((v): v is string => Boolean(v)),
    );
  }
}

/** Test/mock backing store. A shared `backing` object simulates one database across restarts. */
export class MemoryAuthorityPersistence implements AuthorityPersistence {
  readonly nonces: Map<string, { kind: string; expiresAt: number }>;
  readonly states: OwnerAuthorityState[];

  constructor(backing?: {
    states: OwnerAuthorityState[];
    nonces?: Map<string, { kind: string; expiresAt: number }>;
  }) {
    this.states = backing?.states ?? [];
    this.nonces = backing?.nonces ?? new Map();
  }

  async consumeNonce(
    nonce: string,
    kind: string,
    expiresAt: Date,
    nowMs?: number,
  ): Promise<boolean> {
    if (!NONCE.test(nonce)) return false;
    const now = nowMs ?? Date.now();
    for (const [key, value] of this.nonces) if (value.expiresAt <= now) this.nonces.delete(key);
    // No await before check-and-set: concurrent callers are serialized by the
    // event loop, matching the database unique constraint.
    if (this.nonces.has(nonce)) return false;
    this.nonces.set(nonce, { kind, expiresAt: expiresAt.getTime() });
    return true;
  }

  async saveState(state: OwnerAuthorityState): Promise<void> {
    if (!ID.test(state.authorityId)) throw new Error("invalid authority id");
    const index = this.states.findIndex((row) => row.authorityId === state.authorityId);
    const existing = index >= 0 ? this.states[index] : undefined;
    if (existing?.revokedAt) throw new Error("revoked authority cannot be reactivated");
    const next: StampedState = {
      ...state,
      scopes: canonicalScopes(state.scopes),
      revokedAt: existing ? existing.revokedAt : (state.revokedAt ?? null),
    };
    next[UPDATED_AT] = Date.now();
    if (index >= 0) this.states[index] = next;
    else this.states.push(next);
  }

  async markRevoked(
    scope: AuthorityScope,
    scopes: readonly string[] | undefined,
    at: Date,
    authorityId?: string | null,
  ): Promise<number> {
    const values = scopes && canonicalScopes(scopes);
    let count = 0;
    for (const state of this.states as StampedState[]) {
      if (state.userId !== scope.userId || state.spaceId !== scope.spaceId || state.revokedAt)
        continue;
      if (authorityId && state.authorityId !== authorityId) continue;
      if (values && !canonicalScopes(state.scopes).some((value) => values.includes(value)))
        continue;
      state.revokedAt = at.toISOString();
      state[UPDATED_AT] = Date.now();
      count += 1;
    }
    return count;
  }

  async getState(scope: AuthorityScope): Promise<OwnerAuthorityState | null> {
    const rows = (this.states as StampedState[])
      .filter((row) => row.userId === scope.userId && row.spaceId === scope.spaceId)
      .sort(
        (a, b) =>
          (b[UPDATED_AT] ?? 0) - (a[UPDATED_AT] ?? 0) ||
          (b.authorityId > a.authorityId ? 1 : b.authorityId < a.authorityId ? -1 : 0),
      );
    return rows[0] ?? null;
  }

  async revokedIds(ids?: readonly string[]): Promise<string[]> {
    return this.states
      .filter((row) => row.revokedAt)
      .filter((row) => !ids || ids.some((value) => row.authorityId === value || row.activationTxn === value))
      .flatMap((row) => [row.authorityId, row.activationTxn].filter((v): v is string => Boolean(v)));
  }
}

/** Single-use replay guard shared by attestation and owner-proof verifiers. */
export class DatabaseNonceGuard {
  constructor(
    private readonly persistence: AuthorityPersistence,
    private readonly kind = "authority",
    private readonly ttlMs = 600_000,
  ) {}

  async consume(nonce: string, nowMs: number = Date.now()): Promise<boolean> {
    return this.persistence.consumeNonce(nonce, this.kind, new Date(nowMs + this.ttlMs), nowMs);
  }
}

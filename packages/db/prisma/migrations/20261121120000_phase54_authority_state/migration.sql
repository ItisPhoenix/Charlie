-- Phase 5.4: persistent single-use replay ledger and verified authority state.
-- PostgreSQL 16 compatible. Additive only; no existing table is altered.

CREATE TABLE IF NOT EXISTS "authority_replay_nonces" (
  "nonce" TEXT NOT NULL PRIMARY KEY,
  "kind" TEXT NOT NULL,
  "expiresAt" TIMESTAMP(3) NOT NULL,
  "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS "authority_replay_nonces_expires_idx"
  ON "authority_replay_nonces" ("expiresAt");

CREATE TABLE IF NOT EXISTS "owner_authority_states" (
  "authorityId" TEXT NOT NULL PRIMARY KEY,
  "userId" TEXT NOT NULL,
  "spaceId" TEXT NOT NULL,
  "activationTxn" TEXT,
  "scopes" JSONB NOT NULL,
  "issuedAt" TIMESTAMP(3),
  "expiresAt" TIMESTAMP(3),
  "revokedAt" TIMESTAMP(3),
  "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
  "updatedAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS "owner_authority_states_scope_idx"
  ON "owner_authority_states" ("userId", "spaceId");

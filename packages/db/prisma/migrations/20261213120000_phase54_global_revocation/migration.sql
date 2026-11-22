-- Durable, authenticated global Owner Mode revocation events (additive only).
CREATE TABLE IF NOT EXISTS "owner_revocation_events" (
  "id" TEXT NOT NULL PRIMARY KEY,
  "authorityId" TEXT NOT NULL,
  "activationTxn" TEXT NOT NULL,
  "userId" TEXT NOT NULL,
  "spaceId" TEXT NOT NULL,
  "deviceId" TEXT NOT NULL,
  "pairingId" TEXT NOT NULL,
  "scopes" JSONB NOT NULL,
  "origin" TEXT NOT NULL,
  "nonce" TEXT NOT NULL UNIQUE,
  "issuedAt" TIMESTAMP(3) NOT NULL,
  "expiresAt" TIMESTAMP(3) NOT NULL,
  "status" TEXT NOT NULL DEFAULT 'PENDING',
  "attempts" INTEGER NOT NULL DEFAULT 0,
  "nextAttemptAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
  "ackedAt" TIMESTAMP(3),
  "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
  "updatedAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE UNIQUE INDEX IF NOT EXISTS "owner_revocation_events_authority_origin_nonce_key"
  ON "owner_revocation_events" ("authorityId", "origin", "nonce");
CREATE INDEX IF NOT EXISTS "owner_revocation_events_status_next_idx"
  ON "owner_revocation_events" ("status", "nextAttemptAt");
CREATE INDEX IF NOT EXISTS "owner_revocation_events_scope_idx"
  ON "owner_revocation_events" ("userId", "spaceId", "deviceId");

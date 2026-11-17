-- Phase 5 additive goal-ledger storage. No scheduler is enabled by this migration.
-- PostgreSQL 16 compatible; live API and Worker must remain on prior code until validated.
CREATE TABLE "charlie_goals" (
  "id" TEXT NOT NULL,
  "spaceId" TEXT NOT NULL,
  "userId" TEXT NOT NULL,
  "objective" TEXT NOT NULL,
  "status" TEXT NOT NULL DEFAULT 'draft',
  "generation" INTEGER NOT NULL DEFAULT 1,
  "revision" INTEGER NOT NULL DEFAULT 1,
  "maxConcurrent" INTEGER NOT NULL DEFAULT 2,
  "originRunId" TEXT,
  "clientNonce" TEXT,
  "planDigest" TEXT NOT NULL,
  "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
  "updatedAt" TIMESTAMP(3) NOT NULL,
  "cancelledAt" TIMESTAMP(3),
  CONSTRAINT "charlie_goals_pkey" PRIMARY KEY ("id"),
  CONSTRAINT "charlie_goals_status_check" CHECK ("status" IN ('draft', 'active', 'paused', 'completed', 'failed', 'cancelled')),
  CONSTRAINT "charlie_goals_limits_check" CHECK ("generation" > 0 AND "revision" > 0 AND "maxConcurrent" BETWEEN 1 AND 8)
);

CREATE TABLE "charlie_goal_nodes" (
  "id" TEXT NOT NULL,
  "goalId" TEXT NOT NULL,
  "spaceId" TEXT NOT NULL,
  "userId" TEXT NOT NULL,
  "key" TEXT NOT NULL,
  "prompt" TEXT NOT NULL,
  "status" TEXT NOT NULL DEFAULT 'pending',
  "generation" INTEGER NOT NULL DEFAULT 1,
  "assigneeBotId" TEXT,
  "verification" JSONB,
  "evidence" JSONB,
  "runId" TEXT,
  "leaseOwner" TEXT,
  "leaseFence" INTEGER NOT NULL DEFAULT 0,
  "leaseExpiresAt" TIMESTAMP(3),
  "attemptCount" INTEGER NOT NULL DEFAULT 0,
  "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
  "updatedAt" TIMESTAMP(3) NOT NULL,
  CONSTRAINT "charlie_goal_nodes_pkey" PRIMARY KEY ("id"),
  CONSTRAINT "charlie_goal_nodes_status_check" CHECK ("status" IN ('pending','running','awaiting_verification','verified','failed','uncertain','cancelled')),
  CONSTRAINT "charlie_goal_nodes_counters_check" CHECK ("generation" > 0 AND "leaseFence" >= 0 AND "attemptCount" >= 0)
);

CREATE TABLE "charlie_goal_edges" (
  "goalId" TEXT NOT NULL,
  "sourceId" TEXT NOT NULL,
  "targetId" TEXT NOT NULL,
  CONSTRAINT "charlie_goal_edges_pkey" PRIMARY KEY ("goalId", "sourceId", "targetId"),
  CONSTRAINT "charlie_goal_edges_not_self" CHECK ("sourceId" <> "targetId")
);

CREATE TABLE "charlie_goal_events" (
  "id" TEXT NOT NULL,
  "goalId" TEXT NOT NULL,
  "spaceId" TEXT NOT NULL,
  "userId" TEXT NOT NULL,
  "seq" INTEGER NOT NULL,
  "type" TEXT NOT NULL,
  "payload" JSONB NOT NULL,
  "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
  CONSTRAINT "charlie_goal_events_pkey" PRIMARY KEY ("id"),
  CONSTRAINT "charlie_goal_events_positive_seq" CHECK ("seq" > 0)
);

CREATE UNIQUE INDEX "charlie_goals_id_spaceId_userId_key" ON "charlie_goals" ("id", "spaceId", "userId");
CREATE UNIQUE INDEX "charlie_goals_spaceId_userId_clientNonce_key" ON "charlie_goals" ("spaceId", "userId", "clientNonce");
CREATE INDEX "charlie_goals_spaceId_userId_status_updatedAt_idx" ON "charlie_goals" ("spaceId", "userId", "status", "updatedAt");

CREATE UNIQUE INDEX "charlie_goal_nodes_goalId_key_key" ON "charlie_goal_nodes" ("goalId", "key");
CREATE UNIQUE INDEX "charlie_goal_nodes_goalId_id_key" ON "charlie_goal_nodes" ("goalId", "id");
CREATE INDEX "charlie_goal_nodes_goalId_status_idx" ON "charlie_goal_nodes" ("goalId", "status");
CREATE INDEX "charlie_goal_nodes_spaceId_userId_status_idx" ON "charlie_goal_nodes" ("spaceId", "userId", "status");
CREATE INDEX "charlie_goal_nodes_status_leaseExpiresAt_idx" ON "charlie_goal_nodes" ("status", "leaseExpiresAt");
CREATE INDEX "charlie_goal_edges_goalId_targetId_idx" ON "charlie_goal_edges" ("goalId", "targetId");
CREATE UNIQUE INDEX "charlie_goal_events_goalId_seq_key" ON "charlie_goal_events" ("goalId", "seq");
CREATE INDEX "charlie_goal_events_spaceId_userId_goalId_createdAt_idx" ON "charlie_goal_events" ("spaceId", "userId", "goalId", "createdAt");

ALTER TABLE "charlie_goals"
  ADD CONSTRAINT "charlie_goals_spaceId_fkey" FOREIGN KEY ("spaceId") REFERENCES "spaces" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
  ADD CONSTRAINT "charlie_goals_userId_fkey" FOREIGN KEY ("userId") REFERENCES "user" ("id") ON DELETE CASCADE ON UPDATE CASCADE;

ALTER TABLE "charlie_goal_nodes"
  ADD CONSTRAINT "charlie_goal_nodes_goalId_spaceId_userId_fkey"
    FOREIGN KEY ("goalId", "spaceId", "userId")
    REFERENCES "charlie_goals" ("id", "spaceId", "userId") ON DELETE CASCADE ON UPDATE CASCADE;

ALTER TABLE "charlie_goal_edges"
  ADD CONSTRAINT "charlie_goal_edges_goalId_fkey" FOREIGN KEY ("goalId") REFERENCES "charlie_goals" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
  ADD CONSTRAINT "charlie_goal_edges_source_fkey" FOREIGN KEY ("goalId", "sourceId") REFERENCES "charlie_goal_nodes" ("goalId", "id") ON DELETE CASCADE ON UPDATE CASCADE,
  ADD CONSTRAINT "charlie_goal_edges_target_fkey" FOREIGN KEY ("goalId", "targetId") REFERENCES "charlie_goal_nodes" ("goalId", "id") ON DELETE CASCADE ON UPDATE CASCADE;

ALTER TABLE "charlie_goal_events"
  ADD CONSTRAINT "charlie_goal_events_goalId_spaceId_userId_fkey"
    FOREIGN KEY ("goalId", "spaceId", "userId")
    REFERENCES "charlie_goals" ("id", "spaceId", "userId") ON DELETE CASCADE ON UPDATE CASCADE;

-- Owner-private access: Space membership alone never grants access to a goal.
-- System bypass uses the signed app_rls_bypass() gate, not a plain session flag.
ALTER TABLE "charlie_goals" ENABLE ROW LEVEL SECURITY;
CREATE POLICY charlie_goals_tenant ON "charlie_goals"
  USING ("spaceId" = NULLIF(current_setting('app.space_id', true), '')
    AND "userId" = NULLIF(current_setting('app.user_id', true), ''))
  WITH CHECK ("spaceId" = NULLIF(current_setting('app.space_id', true), '')
    AND "userId" = NULLIF(current_setting('app.user_id', true), ''));
CREATE POLICY charlie_goals_system ON "charlie_goals"
  USING (app_rls_bypass()) WITH CHECK (app_rls_bypass());

ALTER TABLE "charlie_goal_nodes" ENABLE ROW LEVEL SECURITY;
CREATE POLICY charlie_goal_nodes_tenant ON "charlie_goal_nodes"
  USING ("spaceId" = NULLIF(current_setting('app.space_id', true), '')
    AND "userId" = NULLIF(current_setting('app.user_id', true), ''))
  WITH CHECK ("spaceId" = NULLIF(current_setting('app.space_id', true), '')
    AND "userId" = NULLIF(current_setting('app.user_id', true), ''));
CREATE POLICY charlie_goal_nodes_system ON "charlie_goal_nodes"
  USING (app_rls_bypass()) WITH CHECK (app_rls_bypass());

ALTER TABLE "charlie_goal_edges" ENABLE ROW LEVEL SECURITY;
CREATE POLICY charlie_goal_edges_tenant ON "charlie_goal_edges"
  USING (EXISTS (
    SELECT 1 FROM "charlie_goals" g WHERE g."id" = "charlie_goal_edges"."goalId"
      AND g."spaceId" = NULLIF(current_setting('app.space_id', true), '')
      AND g."userId" = NULLIF(current_setting('app.user_id', true), '')
  ))
  WITH CHECK (EXISTS (
    SELECT 1 FROM "charlie_goals" g WHERE g."id" = "charlie_goal_edges"."goalId"
      AND g."spaceId" = NULLIF(current_setting('app.space_id', true), '')
      AND g."userId" = NULLIF(current_setting('app.user_id', true), '')
  ));
CREATE POLICY charlie_goal_edges_system ON "charlie_goal_edges"
  USING (app_rls_bypass()) WITH CHECK (app_rls_bypass());

ALTER TABLE "charlie_goal_events" ENABLE ROW LEVEL SECURITY;
CREATE POLICY charlie_goal_events_tenant ON "charlie_goal_events"
  FOR ALL USING ("spaceId" = NULLIF(current_setting('app.space_id', true), '')
    AND "userId" = NULLIF(current_setting('app.user_id', true), ''))
  WITH CHECK ("spaceId" = NULLIF(current_setting('app.space_id', true), '')
    AND "userId" = NULLIF(current_setting('app.user_id', true), ''));
CREATE POLICY charlie_goal_events_system ON "charlie_goal_events"
  USING (app_rls_bypass()) WITH CHECK (app_rls_bypass());

-- Same append-only protection as security/audit event tables, including on future role reprovision.
REVOKE UPDATE, DELETE ON TABLE "charlie_goal_events" FROM rakazo_app;

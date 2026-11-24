-- Durable, owner-scoped delivery ledger for notifications derived from goal
-- events. The event log stays append-only; a unique (goal, sequence, owner) key
-- makes replay and retries idempotent. Additive only, so the previous release
-- keeps working while this migration is applied.

CREATE TABLE "charlie_goal_notifications" (
  "id" TEXT NOT NULL,
  "eventId" TEXT NOT NULL,
  "goalId" TEXT NOT NULL,
  "spaceId" TEXT NOT NULL,
  "userId" TEXT NOT NULL,
  "seq" INTEGER NOT NULL,
  "kind" TEXT NOT NULL,
  "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
  "deliveredAt" TIMESTAMP(3),
  "attempts" INTEGER NOT NULL DEFAULT 0,
  CONSTRAINT "charlie_goal_notifications_pkey" PRIMARY KEY ("id"),
  CONSTRAINT "charlie_goal_notifications_kind_check"
    CHECK ("kind" IN ('verification', 'failure', 'state', 'completion'))
);

ALTER TABLE "charlie_goal_notifications"
  ADD CONSTRAINT "charlie_goal_notifications_goalId_spaceId_userId_fkey"
    FOREIGN KEY ("goalId", "spaceId", "userId")
    REFERENCES "charlie_goals" ("id", "spaceId", "userId") ON DELETE CASCADE ON UPDATE CASCADE;

CREATE UNIQUE INDEX "charlie_goal_notifications_eventId_key"
  ON "charlie_goal_notifications" ("eventId");
CREATE UNIQUE INDEX "charlie_goal_notifications_goalId_seq_userId_key"
  ON "charlie_goal_notifications" ("goalId", "seq", "userId");
CREATE INDEX "charlie_goal_notifications_deliveredAt_createdAt_idx"
  ON "charlie_goal_notifications" ("deliveredAt", "createdAt");
CREATE INDEX "charlie_goal_notifications_spaceId_userId_idx"
  ON "charlie_goal_notifications" ("spaceId", "userId");

ALTER TABLE "charlie_goal_notifications" ENABLE ROW LEVEL SECURITY;
CREATE POLICY charlie_goal_notifications_tenant ON "charlie_goal_notifications"
  USING ("spaceId" = NULLIF(current_setting('app.space_id', true), '')
    AND "userId" = NULLIF(current_setting('app.user_id', true), ''))
  WITH CHECK ("spaceId" = NULLIF(current_setting('app.space_id', true), '')
    AND "userId" = NULLIF(current_setting('app.user_id', true), ''));
CREATE POLICY charlie_goal_notifications_system ON "charlie_goal_notifications"
  USING (app_rls_bypass()) WITH CHECK (app_rls_bypass());

GRANT SELECT, INSERT, UPDATE ON TABLE "charlie_goal_notifications" TO rakazo_app;
REVOKE DELETE ON TABLE "charlie_goal_notifications" FROM rakazo_app;

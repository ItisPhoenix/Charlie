-- Additive delivery state for the goal notification ledger. Existing rows from
-- the previous release start as pending, so a running deploy keeps working
-- while this migration applies. No column is dropped or renamed.

ALTER TABLE "charlie_goal_notifications"
  ADD COLUMN "state" TEXT NOT NULL DEFAULT 'pending',
  ADD COLUMN "lastError" TEXT;

ALTER TABLE "charlie_goal_notifications"
  ADD CONSTRAINT "charlie_goal_notifications_state_check"
    CHECK ("state" IN ('pending', 'delivered', 'suppressed', 'exhausted'));

CREATE INDEX "charlie_goal_notifications_state_createdAt_idx"
  ON "charlie_goal_notifications" ("state", "createdAt");

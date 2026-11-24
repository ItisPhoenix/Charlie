-- Append-only proof that the owner opened a truncated artifact's full view for
-- goal evidence review. Review is refused without it; the row records the
-- action, never a claim that the owner read the bytes.
CREATE TABLE "charlie_goal_artifact_inspections" (
  "id" TEXT NOT NULL,
  "goalId" TEXT NOT NULL,
  "spaceId" TEXT NOT NULL,
  "userId" TEXT NOT NULL,
  "runId" TEXT NOT NULL,
  "artifactId" TEXT NOT NULL,
  "evidencePagesDigest" TEXT,
  "inspectedAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
  CONSTRAINT "charlie_goal_artifact_inspections_pkey" PRIMARY KEY ("id")
);

ALTER TABLE "charlie_goal_artifact_inspections"
  ADD CONSTRAINT "charlie_goal_artifact_inspections_goalId_spaceId_userId_fkey"
    FOREIGN KEY ("goalId", "spaceId", "userId")
    REFERENCES "charlie_goals" ("id", "spaceId", "userId") ON DELETE CASCADE ON UPDATE CASCADE;

CREATE UNIQUE INDEX "charlie_goal_artifact_inspections_spaceId_userId_goalId_runId_artifactId_evidencePagesDigest_key"
  ON "charlie_goal_artifact_inspections" ("spaceId", "userId", "goalId", "runId", "artifactId", "evidencePagesDigest");
CREATE INDEX "charlie_goal_artifact_inspections_goalId_runId_idx"
  ON "charlie_goal_artifact_inspections" ("goalId", "runId");

ALTER TABLE "charlie_goal_artifact_inspections" ENABLE ROW LEVEL SECURITY;
CREATE POLICY charlie_goal_artifact_inspections_tenant ON "charlie_goal_artifact_inspections"
  USING ("spaceId" = NULLIF(current_setting('app.space_id', true), '')
    AND "userId" = NULLIF(current_setting('app.user_id', true), ''))
  WITH CHECK ("spaceId" = NULLIF(current_setting('app.space_id', true), '')
    AND "userId" = NULLIF(current_setting('app.user_id', true), ''));
CREATE POLICY charlie_goal_artifact_inspections_system ON "charlie_goal_artifact_inspections"
  USING (app_rls_bypass()) WITH CHECK (app_rls_bypass());

-- The goal-graph migration predates a blanket grant to future tables; grant the
-- usual app rights and mirror the append-only policy of the goal events table.
GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE "charlie_goal_artifact_inspections" TO rakazo_app;
REVOKE UPDATE, DELETE ON TABLE "charlie_goal_artifact_inspections" FROM rakazo_app;

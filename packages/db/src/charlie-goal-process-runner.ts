/**
 * Isolated Phase 5 process-boundary smoke driver. This is NOT a full Worker:
 * it only exercises the exact elected Worker goal database reconciliation.
 * The parent test starts a fresh Node process for each reconciliation pass.
 */
import { createDb } from "./client.js";
import { reconcileActiveGoalNodes } from "./charlie-goal-orchestration.js";
import { runAsSystem } from "./row-security.js";

async function main(): Promise<void> {
  const url = process.env.DATABASE_URL;
  if (!url || process.env.VERIFY_DATABASE !== "1" ||
      process.env.CHARLIE_GOAL_RESTART_TEST !== "true") {
    throw new Error("Isolated PostgreSQL process test must be explicitly armed.");
  }
  const { prisma, pool } = createDb(url);
  try {
    const runIds = await runAsSystem("Phase 5 isolated post-restart coordinator", () =>
      reconcileActiveGoalNodes(prisma),
    );
    process.stdout.write(`PHASE5_PROCESS_RESULT=${JSON.stringify({ pid: process.pid, runIds })}\n`);
  } finally {
    await prisma.$disconnect();
    await pool.end();
  }
}

main().catch((error: unknown) => {
  process.stderr.write(`Phase 5 process driver failed: ${error instanceof Error ? error.message : String(error)}\n`);
  process.exitCode = 1;
});

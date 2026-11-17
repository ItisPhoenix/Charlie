import type { JobPublisher } from "@rakazo/adapter-kit";
import { runContinueJob } from "@rakazo/adapter-kit";
import type { PrismaClient } from "@rakazo/db";
import { reconcileActiveGoalNodes, runAsSystem } from "@rakazo/db";
import { getLogger } from "@rakazo/logging";

/**
 * Runs only inside the existing leader-elected Worker reconciliation loop.
 * A failed enqueue cannot lose a task: the committed queued Run remains visible
 * to the normal Run reconciler, which will wake it again.
 *
 * The feature flag is checked by the Worker when it registers this callback.
 */
export async function reconcileCharlieGoals(deps: {
  prisma: PrismaClient;
  jobs: JobPublisher;
}): Promise<number> {
  const runIds = await runAsSystem("Charlie goal reconciliation", () =>
    reconcileActiveGoalNodes(deps.prisma),
  );
  await Promise.all(
    runIds.map((id) =>
      deps.jobs.enqueue(runContinueJob(id)).catch((error: unknown) => {
        getLogger().error("Charlie goal run enqueue; durable Run will be recovered", error);
      }),
    ),
  );
  return runIds.length;
}

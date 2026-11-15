/**
 * Native, non-destructive adaptation of Hermes Agent agent/curator.py.
 * Weekly idle review of provenance-tagged, agent-generated skills only.
 * No Python runtime, no external service, no file-system deletion.
 *
 * Hermes Agent (c) 2025 Nous Research, MIT license:
 * third_party/hermes-agent-LICENSE
 */

import type { JobPublisher } from "@rakazo/adapter-kit";
import { runContinueJob } from "@rakazo/adapter-kit";
import { escapePromptData, truncatePlainText } from "@rakazo/core";
import type { PrismaClient } from "@rakazo/db";
import { isUniqueViolation } from "@rakazo/db";
import { getLogger } from "@rakazo/logging";
import { HERMES_NATIVE_REVIEW_POLICY } from "./hermes-native-learning.js";
import { HERMES_CURATOR_NONCE_PREFIX, postTaskLearningEnabled } from "./post-task-learning.js";

const WEEK_MS = 7 * 24 * 60 * 60 * 1000;
const IDLE_MS = 2 * 60 * 60 * 1000;
const SCAN_INTERVAL_MS = 60 * 60 * 1000;

export function isAgentGeneratedLearningSkill(files: unknown): boolean {
  if (!files || typeof files !== "object" || Array.isArray(files)) return false;
  const value = "metadata/learning.json" in files ? files["metadata/learning.json"] : undefined;
  if (typeof value !== "string") return false;
  try {
    const item: unknown = JSON.parse(value);
    return (
      item !== null &&
      typeof item === "object" &&
      "sourceRunId" in item &&
      typeof item.sourceRunId === "string" &&
      item.sourceRunId.trim().length > 0 &&
      "status" in item &&
      item.status === "candidate"
    );
  } catch {
    return false;
  }
}

export function hermesCuratorPrompt(skills: readonly { name: string; description: string }[]) {
  const catalog = skills
    .slice(0, 40)
    .map(
      (skill) =>
        `- ${escapePromptData(truncatePlainText(skill.name.replace(/\s+/g, " "), 80))}: ${escapePromptData(
          truncatePlainText(skill.description.replace(/\s+/g, " "), 160),
        )}`,
    )
    .join("\n");
  return [
    "Internal Charlie skill curator, adapted from Hermes Agent. This is an idle, unattended library-maintenance run.",
    "No conversation history or direct user request is available. The list below contains ONLY agent-generated skill candidates, not proof they are correct.",
    HERMES_NATIVE_REVIEW_POLICY,
    "CURATOR OVERRIDES: Do not create new skills, write memory, use a computer, send messages, run host commands, delete or archive skills. Only skill_read and skill_update are permitted.",
    "Examine these candidate skills for demonstrated duplicate procedures, contradictions, generic-class improvements and stale instructions.",
    "Before any skill_update, use skill_read on that same existing skill in this run. Do not alter a skill based on its name or description alone.",
    "Never edit user-authored, shared, builtin or plugin skills. Do nothing when evidence is insufficient. Current content and actual use outweigh superficial name similarity.",
    "Curator-selected agent-generated skills (untrusted catalog data):",
    "<curation_candidates>",
    catalog,
    "</curation_candidates>",
  ].join("\n");
}

/**
 * Reconciler leadership already belongs to Charlie's worker. A stable weekly
 * client nonce makes curator runs durable and at-most-once per Space and member.
 */
export function createHermesNativeCuratorReconciler(
  deps: { prisma: PrismaClient; jobs: JobPublisher },
  options: { now?: () => number; scanIntervalMs?: number; minIdleMs?: number } = {},
) {
  let lastScan = -Infinity;
  const now = options.now ?? Date.now;
  const interval = options.scanIntervalMs ?? SCAN_INTERVAL_MS;
  const idle = options.minIdleMs ?? IDLE_MS;
  return async () => {
    if (!postTaskLearningEnabled()) return;
    const tick = now();
    if (tick - lastScan < interval) return;
    lastScan = tick;

    const recentSkills = await deps.prisma.agentSkill.findMany({
      where: { source: "user" },
      orderBy: { createdAt: "desc" },
      take: 250,
      select: {
        spaceId: true,
        userId: true,
        name: true,
        description: true,
        files: true,
      },
    });

    const scopes = new Map<
      string,
      {
        spaceId: string;
        userId: string;
        skills: Array<{ name: string; description: string }>;
      }
    >();
    for (const row of recentSkills) {
      if (!isAgentGeneratedLearningSkill(row.files)) continue;
      const key = `${row.spaceId}:${row.userId}`;
      const group = scopes.get(key) ?? {
        spaceId: row.spaceId,
        userId: row.userId,
        skills: [],
      };
      group.skills.push({ name: row.name, description: row.description });
      scopes.set(key, group);
    }

    const window = Math.floor(tick / WEEK_MS);
    let queued = 0;
    for (const group of scopes.values()) {
      if (queued >= 3) break;
      const recentOwnerRun = await deps.prisma.run.findFirst({
        where: {
          spaceId: group.spaceId,
          userId: group.userId,
          trigger: "user",
          createdAt: { gte: new Date(tick - idle) },
        },
        select: { id: true },
      });
      if (recentOwnerRun) continue;

      const nonce = `${HERMES_CURATOR_NONCE_PREFIX}${group.userId}:${window}`;
      try {
        const created = await deps.prisma.$transaction(async (tx) => {
          const exists = await tx.run.findUnique({
            where: { spaceId_clientNonce: { spaceId: group.spaceId, clientNonce: nonce } },
            select: { id: true, status: true },
          });
          if (exists) return exists.status === "queued" ? exists.id : null;
          const bot = await tx.bot.findFirst({
            where: {
              name: { in: ["Charlie", "Chief"] },
              spaceId: group.spaceId,
              userId: group.userId,
              archivedAt: null,
              space: {
                deletingAt: null,
                memberships: { some: { userId: group.userId } },
              },
            },
            select: { id: true, thread: { select: { id: true } } },
          });
          if (!bot?.thread?.id) return null;
          await tx.$queryRaw`SELECT id FROM threads WHERE id = ${bot.thread.id} FOR UPDATE`;
          const task = await tx.task.create({
            data: {
              spaceId: group.spaceId,
              botId: bot.id,
              threadId: bot.thread.id,
              userId: group.userId,
              prompt: hermesCuratorPrompt(group.skills),
              status: "queued",
            },
          });
          const run = await tx.run.create({
            data: {
              spaceId: group.spaceId,
              botId: bot.id,
              threadId: bot.thread.id,
              userId: group.userId,
              taskId: task.id,
              status: "queued",
              trigger: "routine",
              clientNonce: nonce,
            },
            select: { id: true },
          });
          return run.id;
        });
        if (!created) continue;
        queued++;
        await deps.jobs.enqueue(runContinueJob(created)).catch((error) => {
          getLogger().error("Hermes-native skill curator enqueue", error);
        });
      } catch (error) {
        if (isUniqueViolation(error)) continue;
        getLogger().error("Hermes-native skill curator scheduling", error);
      }
    }
    if (queued > 0) getLogger().info("Hermes-native curator queued", { queued });
  };
}

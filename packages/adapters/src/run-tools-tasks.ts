import type { ProductEventType } from "@rakazo/contracts";
import { getLogger } from "@rakazo/logging";
import {
  desktopGuardApplies,
  desktopProtectionGuardMessage,
  protectedComputerLifecycleRefusal,
} from "./desktop-command-guard.js";
import {
  isHermesSkillCuratorRun,
  isInternalLearningRun,
  postTaskReviewSourceRunId,
} from "./post-task-learning.js";
import type { RunContext } from "./run-context.js";
import type { ToolHandlers } from "./run-tool-gate.js";
import {
  cancelScheduleFromTool,
  commandWatchFromTool,
  compactScheduleInput,
  createScheduleFromTool,
  isScheduleValueProvided,
  listSchedulesFromTool,
  scheduleCreateError,
  scheduleCreateFields,
  scheduleTimingArgs,
  updateScheduleFromTool,
} from "./schedule-tools.js";
import {
  addScratchpadItemFromTool,
  completeScratchpadItemFromTool,
  listScratchpadItemsFromTool,
  removeScratchpadItemFromTool,
  updateScratchpadItemFromTool,
} from "./scratchpad-tools.js";
import { announceSkillChange } from "./skill-change-announcement.js";
import {
  listAgentSkillRecords,
  skillCreateFromTool,
  skillDeleteFromTool,
  skillReadFromTool,
  skillUpdateFromTool,
} from "./skill-tools.js";
import { taskCatalogFromTool } from "./task-catalog.js";
import {
  commentTicket,
  createTicket,
  getTicket,
  listBoardTickets,
  updateTicket,
} from "./ticket-tools.js";

/** A command watch may not run what the desktop guard keeps the bot from running itself. */
function commandWatchGuardError(ctx: RunContext, watch: unknown): string | undefined {
  const command = commandWatchFromTool(watch);
  const refusal = command === undefined ? undefined : protectedComputerLifecycleRefusal(command);
  return desktopGuardApplies(ctx.computer) && refusal
    ? desktopProtectionGuardMessage(refusal)
    : undefined;
}

/**
 * What `schedule_create` refuses before saving anything. Checked before the approval gate,
 * so a routine that cannot be saved returns its error and shows no card; the handler checks again.
 */
export async function scheduleCreateRefusal(
  ctx: RunContext,
  args: Record<string, unknown>,
): Promise<{ error: string } | undefined> {
  const { deps, run, bot, thread } = ctx;
  const error =
    commandWatchGuardError(ctx, args.watch) ??
    (await scheduleCreateError(deps.prisma, {
      spaceId: run.spaceId,
      botId: bot.id,
      userId: run.userId,
      threadId: thread.id,
      ...scheduleCreateFields(args),
    }));
  return error ? { error } : undefined;
}

/** Store only skill identity and action evidence, never skill body or credentials. */
async function recordSkillEvidence(
  ctx: RunContext,
  type: ProductEventType,
  payload: { skillId?: string },
): Promise<void> {
  await ctx.deps.events
    .append({
      spaceId: ctx.run.spaceId,
      threadId: ctx.thread.id,
      botId: ctx.bot.id,
      runId: ctx.runId,
      type,
      payload,
    })
    .catch((error) => getLogger().error("skill evidence append", error));
}

function successfulSkillChange(result: unknown): { skillId?: string } | null {
  if (!result || typeof result !== "object") return null;
  const data = result as { ok?: unknown; id?: unknown; name?: unknown };
  if (data.ok !== true || typeof data.name !== "string") return null;
  return typeof data.id === "string" ? { skillId: data.id } : {};
}

/** The task catalog, scratchpad, ticket board, schedules and skills. */
export const taskTools: ToolHandlers = {
  async task_catalog(ctx) {
    const { deps, run, bot, thread } = ctx;
    return taskCatalogFromTool(deps, {
      spaceId: run.spaceId,
      botId: bot.id,
      userId: run.userId,
      ...(thread.groupId ? { groupThreadId: thread.id } : {}),
      tools: ctx.tools.offered,
    });
  },
  async scratchpad_list(ctx, call) {
    const { deps, run, bot } = ctx;
    const { args } = call;
    return listScratchpadItemsFromTool(deps, {
      spaceId: run.spaceId,
      botId: bot.id,
      includeDone: Boolean(args.includeDone),
    });
  },
  async scratchpad_add(ctx, call) {
    const { deps, run, bot } = ctx;
    const { args } = call;
    const created = await addScratchpadItemFromTool(deps, {
      spaceId: run.spaceId,
      botId: bot.id,
      userId: run.userId,
      title: String(args.title ?? ""),
      status: args.status ? String(args.status) : undefined,
      notes: args.notes !== undefined ? String(args.notes) : undefined,
    });
    return call.finish(created);
  },
  async scratchpad_update(ctx, call) {
    const { deps, run, bot } = ctx;
    const { args } = call;
    const updated = await updateScratchpadItemFromTool(deps, {
      spaceId: run.spaceId,
      botId: bot.id,
      userId: run.userId,
      itemId: String(args.itemId ?? ""),
      title: args.title !== undefined ? String(args.title) : undefined,
      status: args.status !== undefined ? String(args.status) : undefined,
      notes: args.notes !== undefined ? String(args.notes) : undefined,
    });
    return call.finish(updated);
  },
  async scratchpad_complete(ctx, call) {
    const { deps, run, bot } = ctx;
    const { args } = call;
    const completed = await completeScratchpadItemFromTool(deps, {
      spaceId: run.spaceId,
      botId: bot.id,
      userId: run.userId,
      itemId: String(args.itemId ?? ""),
    });
    return call.finish(completed);
  },
  async scratchpad_remove(ctx, call) {
    const { deps, run, bot } = ctx;
    const { args } = call;
    const removed = await removeScratchpadItemFromTool(deps, {
      spaceId: run.spaceId,
      botId: bot.id,
      userId: run.userId,
      itemId: String(args.itemId ?? ""),
    });
    return call.finish(removed);
  },
  async board_tickets(ctx, call) {
    const { deps, run } = ctx;
    const { args } = call;
    return call.finish(
      await listBoardTickets(deps, {
        spaceId: run.spaceId,
        status: args.status !== undefined ? String(args.status) : undefined,
        assigneeBotId: args.ownerBotId !== undefined ? String(args.ownerBotId) : undefined,
        cursor: args.cursor !== undefined ? String(args.cursor) : undefined,
      }),
    );
  },
  async ticket_get(ctx, call) {
    const { deps, run } = ctx;
    const { args } = call;
    return call.finish(
      await getTicket(deps, {
        spaceId: run.spaceId,
        ref: String(args.ref ?? ""),
      }),
    );
  },
  async ticket_create(ctx, call) {
    const { deps, run, bot } = ctx;
    const { args } = call;
    return call.finish(
      await createTicket(deps, {
        spaceId: run.spaceId,
        botId: bot.id,
        userId: run.userId,
        title: String(args.title ?? ""),
        description: args.description !== undefined ? String(args.description) : undefined,
        priority: args.priority !== undefined ? String(args.priority) : undefined,
        ownerBotId: args.ownerBotId !== undefined ? String(args.ownerBotId) : undefined,
      }),
    );
  },
  async ticket_update(ctx, call) {
    const { deps, run, bot } = ctx;
    const { args } = call;
    return call.finish(
      await updateTicket(deps, {
        spaceId: run.spaceId,
        botId: bot.id,
        userId: run.userId,
        id: String(args.id ?? ""),
        title: args.title !== undefined ? String(args.title) : undefined,
        description: args.description !== undefined ? String(args.description) : undefined,
        priority: args.priority !== undefined ? String(args.priority) : undefined,
        status: args.status !== undefined ? String(args.status) : undefined,
        ownerBotId: args.ownerBotId !== undefined ? String(args.ownerBotId) : undefined,
      }),
    );
  },
  async ticket_comment(ctx, call) {
    const { deps, run, bot } = ctx;
    const { args } = call;
    return call.finish(
      await commentTicket(deps, {
        spaceId: run.spaceId,
        botId: bot.id,
        userId: run.userId,
        id: String(args.id ?? ""),
        body: String(args.body ?? ""),
      }),
    );
  },
  async schedule_create(ctx, call) {
    const { deps, run, bot, thread } = ctx;
    const { args } = call;
    const refusal = commandWatchGuardError(ctx, args.watch);
    if (refusal) return call.finish({ error: refusal });
    const created = await createScheduleFromTool(deps, {
      spaceId: run.spaceId,
      botId: bot.id,
      userId: run.userId,
      threadId: thread.id,
      ...scheduleCreateFields(args),
    });
    return call.finish(created);
  },
  async schedule_update(ctx, call) {
    const { deps, run, bot, thread } = ctx;
    const { args } = call;
    return call.finish(
      await updateScheduleFromTool(deps, {
        spaceId: run.spaceId,
        botId: bot.id,
        userId: run.userId,
        threadId: thread.id,
        ...(thread.groupId ? { scopeThreadId: thread.id } : {}),
        routineId: String(args.routineId ?? ""),
        name: isScheduleValueProvided(args.name) ? String(args.name) : undefined,
        prompt: isScheduleValueProvided(args.prompt) ? String(args.prompt) : undefined,
        active: typeof args.active === "boolean" ? args.active : undefined,
        timezone: isScheduleValueProvided(args.timezone) ? String(args.timezone) : undefined,
        schedule: compactScheduleInput(scheduleTimingArgs(args)),
      }),
    );
  },
  async schedule_list(ctx) {
    const { deps, run, bot, thread } = ctx;
    return listSchedulesFromTool(deps, {
      spaceId: run.spaceId,
      botId: bot.id,
      ...(thread.groupId ? { groupThreadId: thread.id } : {}),
    });
  },
  async schedule_cancel(ctx, call) {
    const { deps, run, bot, thread } = ctx;
    const { args } = call;
    const cancelled = await cancelScheduleFromTool(deps, {
      spaceId: run.spaceId,
      botId: bot.id,
      ...(thread.groupId ? { threadId: thread.id } : {}),
      routineId: args.routineId ? String(args.routineId) : undefined,
      name: args.name ? String(args.name) : undefined,
    });
    return call.finish(cancelled);
  },
  async skill_read(ctx, call) {
    const { deps, run } = ctx;
    const { args } = call;
    const result = await skillReadFromTool(
      deps.prisma,
      { spaceId: run.spaceId, userId: run.userId },
      {
        name: args.name ? String(args.name) : undefined,
        skillId: args.skillId ? String(args.skillId) : undefined,
        file: args.file ? String(args.file) : undefined,
      },
    );
    const skillName = result.name;
    if (typeof skillName === "string" && !("error" in result)) {
      const records = await listAgentSkillRecords(deps.prisma, {
        spaceId: run.spaceId,
        userId: run.userId,
      });
      const skill = records.find((entry) => entry.name.toLowerCase() === skillName.toLowerCase());
      if (skill) {
        await recordSkillEvidence(ctx, "skill.consulted", { skillId: skill.id });
      }
    }
    return result;
  },
  async skill_create(ctx, call) {
    const { deps, run } = ctx;
    const { args } = call;
    const result = await call.finish(
      await skillCreateFromTool(
        deps.prisma,
        { spaceId: run.spaceId, userId: run.userId },
        {
          name: args.name ? String(args.name) : undefined,
          description: args.description ? String(args.description) : undefined,
          body: args.body ? String(args.body) : undefined,
          content: args.content ? String(args.content) : undefined,
          sourceRunId: postTaskReviewSourceRunId(run),
        },
      ),
    );
    const created = successfulSkillChange(result);
    if (created) {
      await recordSkillEvidence(ctx, "skill.created", created);
      await announceSkillChange(ctx, "created", result);
    }
    return result;
  },
  async skill_update(ctx, call) {
    const { deps, run } = ctx;
    const { args } = call;
    // Hermes' read-before-write invariant, scoped strictly to unattended reviews.
    // Explicit owner-directed skill updates retain their existing behavior.
    if (isInternalLearningRun(run)) {
      const catalog = await listAgentSkillRecords(deps.prisma, {
        spaceId: run.spaceId,
        userId: run.userId,
      });
      const target = catalog.find((skill) =>
        args.skillId
          ? skill.id === String(args.skillId)
          : skill.name.toLowerCase() === String(args.name ?? "").toLowerCase(),
      );
      if (!target) return { error: "Skill not found in this Space." };
      if (target.readOnly) return { error: "This skill is read-only." };
      if (isHermesSkillCuratorRun(run)) {
        // The weekly curator may touch only skills created by an unattended
        // learning review, never user-authored or shared skills.
        const stored = await deps.prisma.agentSkill.findFirst({
          where: { id: target.id, spaceId: run.spaceId, userId: run.userId, source: "user" },
          select: { files: true, allSpaces: true },
        });
        const files = stored?.files;
        const marker =
          files !== null && typeof files === "object" && !Array.isArray(files)
            ? files["metadata/learning.json"]
            : undefined;
        let provenance: unknown = null;
        if (typeof marker === "string") {
          try {
            provenance = JSON.parse(marker);
          } catch {
            provenance = null;
          }
        }
        const agentCreated =
          provenance !== null &&
          typeof provenance === "object" &&
          "sourceRunId" in provenance &&
          typeof provenance.sourceRunId === "string";
        if (!stored || stored.allSpaces || !agentCreated) {
          return { error: "Curator cannot alter user-authored or shared skills." };
        }
      }
      const reviews = await deps.prisma.event.findMany({
        where: { spaceId: run.spaceId, runId: run.id, type: "skill.consulted" },
        select: { payload: true },
        take: 100,
      });
      const readThisReview = reviews.some((event) => {
        const payload = event.payload;
        return (
          payload !== null &&
          typeof payload === "object" &&
          !Array.isArray(payload) &&
          "skillId" in payload &&
          payload.skillId === target.id
        );
      });
      if (!readThisReview) {
        return { error: "Read this skill with skill_read during this review before updating it." };
      }
    }
    const result = await call.finish(
      await skillUpdateFromTool(
        deps.prisma,
        { spaceId: run.spaceId, userId: run.userId },
        {
          name: args.name ? String(args.name) : undefined,
          skillId: args.skillId ? String(args.skillId) : undefined,
          newName: args.newName ? String(args.newName) : undefined,
          description: args.description !== undefined ? String(args.description) : undefined,
          body: args.body !== undefined ? String(args.body) : undefined,
          content: args.content ? String(args.content) : undefined,
        },
      ),
    );
    const updated = successfulSkillChange(result);
    if (updated) {
      await recordSkillEvidence(ctx, "skill.updated", updated);
      await announceSkillChange(ctx, "updated", result);
    }
    return result;
  },
  async skill_delete(ctx, call) {
    const { deps, run } = ctx;
    const { args } = call;
    const result = await call.finish(
      await skillDeleteFromTool(
        deps.prisma,
        { spaceId: run.spaceId, userId: run.userId },
        {
          name: args.name ? String(args.name) : undefined,
          skillId: args.skillId ? String(args.skillId) : undefined,
        },
      ),
    );
    const removed = successfulSkillChange(result);
    if (removed) await recordSkillEvidence(ctx, "skill.deleted", removed);
    return result;
  },
};

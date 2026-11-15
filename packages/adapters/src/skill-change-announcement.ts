import type { MessageBlock } from "@rakazo/contracts";
import { isUniqueViolation } from "@rakazo/db";
import { getLogger } from "@rakazo/logging";
import { isPostTaskReview } from "./post-task-learning.js";
import type { RunContext } from "./run-context.js";
import { publishMessage } from "./run-messages.js";

type SkillChangeBlock = Extract<MessageBlock, { kind: "skill_change" }>;
type SkillChangeAction = SkillChangeBlock["action"];

/** Only a successful database-backed skill tool result may produce this chat card. */
export function skillChangeBlock(
  action: SkillChangeAction,
  result: unknown,
  background: boolean,
): SkillChangeBlock | null {
  if (!result || typeof result !== "object") return null;
  const saved = result as {
    ok?: unknown;
    id?: unknown;
    name?: unknown;
    description?: unknown;
  };
  if (
    saved.ok !== true ||
    typeof saved.id !== "string" ||
    !saved.id.trim() ||
    typeof saved.name !== "string" ||
    !saved.name.trim()
  )
    return null;
  return {
    kind: "skill_change",
    action,
    skillId: saved.id,
    name: saved.name.trim().slice(0, 160),
    description:
      typeof saved.description === "string" ? saved.description.trim().slice(0, 600) : "",
    background,
  };
}

/**
 * A skill change, unlike an ordinary learning review, belongs in the conversation.
 * Persist one durable message with a deterministic nonce; do not mark it unread,
 * send a notification, or let the model invent the acknowledgement.
 *
 * This is best-effort after the skill commit. Failed publication is logged and
 * never reverses the skill write or changes the tool's verified result.
 */
export async function announceSkillChange(
  ctx: RunContext,
  action: SkillChangeAction,
  result: unknown,
): Promise<void> {
  const block = skillChangeBlock(action, result, isPostTaskReview(ctx.run));
  if (!block) return;
  const nonce = `skill-change:${ctx.run.id}:${action}:${block.skillId}`;
  try {
    await publishMessage(ctx.deps, ctx.run, "bot", [block], false, nonce);
  } catch (error) {
    // A tool replay must not duplicate a card after the original DB commit.
    if (isUniqueViolation(error)) return;
    getLogger().error("skill change chat card", error);
  }
}

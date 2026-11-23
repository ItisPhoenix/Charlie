/**
 * Single source of truth for Charlie's Goal Fabric executive authorization.
 *
 * The only trusted signal is the deployment-supplied bot id in
 * CHARLIE_OWNER_CHIEF_BOT_ID. Bot names are never consulted: they are mutable
 * display text and cannot authorize durable goal management. When the variable
 * is unset or blank we fail closed, so no bot is treated as the executive.
 *
 * The production id is supplied through deployment configuration, never in
 * application source, and tests use synthetic ids only.
 */

export const CHIEF_BOT_ID_ENV = "CHARLIE_OWNER_CHIEF_BOT_ID";

/** The configured executive bot id, or undefined when it is unset/blank. */
export function configuredChiefBotId(env: NodeJS.ProcessEnv = process.env): string | undefined {
  const id = env[CHIEF_BOT_ID_ENV]?.trim();
  return id ? id : undefined;
}

export interface GoalFabricRunIdentity {
  /** The bot id supplied by the executor (bot.id), never the bot's display name. */
  botId: string | null | undefined;
  /** True only for a run started directly by the space owner. */
  ownerStartedRun: boolean;
  /** Non-null for group runs, which can never manage goals. */
  groupId?: string | null;
  /** True for messaging-channel / cross-owner runs. */
  messagingChannelRun?: boolean;
}

/**
 * True only for a direct, owner-started run of the configured executive bot.
 * Shared by tool selection and by the tool handlers, so hiding a tool in the
 * model prompt and authorizing the handler use exactly the same predicate.
 */
export function isGoalFabricExecutiveRun(
  identity: GoalFabricRunIdentity,
  env: NodeJS.ProcessEnv = process.env,
): boolean {
  if (!identity.ownerStartedRun) return false;
  if (identity.groupId) return false;
  if (identity.messagingChannelRun) return false;
  const configured = configuredChiefBotId(env);
  if (!configured || !identity.botId) return false;
  return identity.botId === configured;
}

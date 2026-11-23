/**
 * Single source of truth for Charlie's Goal Fabric executive authorization.
 *
 * Only the deployment-supplied bot id in CHARLIE_OWNER_CHIEF_BOT_ID can identify
 * the executive. Bot names are never consulted: they are mutable display text
 * and cannot authorize durable goal management. A run is executive only when
 * the configured id matches bot.id AND the authenticated run user is the bot's
 * owner. Missing or blank identity fields fail closed.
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
  /** The authenticated user who started this run (run.userId). */
  runUserId: string | null | undefined;
  /** The owner of that bot (bot.userId), supplied by the executor. */
  botOwnerUserId: string | null | undefined;
  /** True only for a run started directly by the space owner. */
  ownerStartedRun: boolean;
  /** Non-null for group runs, which can never manage goals. */
  groupId?: string | null;
  /** True for messaging-channel / cross-owner runs. */
  messagingChannelRun?: boolean;
}

/**
 * True only for a direct, genuinely owner-started run of the configured Chief
 * bot, started by that bot's actual owner. Shared by tool selection and by
 * every goal handler, so hiding a tool in the model prompt and authorizing a
 * handler call (including direct invocation that bypasses selection) use the
 * exact same predicate.
 */
export function isGoalFabricExecutiveRun(
  identity: GoalFabricRunIdentity,
  env: NodeJS.ProcessEnv = process.env,
): boolean {
  // A trigger-derived boolean is a hint, not proof of ownership. Require the
  // authenticated run user and the bot's owner explicitly, and require both to
  // be present and equal.
  const runUserId = identity.runUserId?.trim();
  const botOwnerUserId = identity.botOwnerUserId?.trim();
  if (!runUserId || !botOwnerUserId) return false;
  if (runUserId !== botOwnerUserId) return false;

  if (!identity.ownerStartedRun) return false;
  if (identity.groupId) return false;
  if (identity.messagingChannelRun) return false;

  const configured = configuredChiefBotId(env);
  if (!configured || !identity.botId) return false;
  return identity.botId.trim() === configured;
}

import { connectorKindFromToolName, type ActionApprovalRule } from "@rakazo/core";
import {
  USER_COMPUTER_CLOSE_TOOL,
  USER_COMPUTER_LAUNCH_TOOL,
  USER_COMPUTER_WINDOW_LIST_TOOL,
  USER_COMPUTER_WINDOW_MANAGE_TOOL,
} from "./user-computer-tools.js";

/**
 * Only ordinary app/window operations are in this scope. Shell, screen
 * observation/actions, browser, files and destructive operations are never
 * generated from owner computerControl authority.
 */
const ORDINARY_APP_WINDOW_TOOLS: readonly string[] = [
  USER_COMPUTER_CLOSE_TOOL,
  USER_COMPUTER_LAUNCH_TOOL,
  USER_COMPUTER_WINDOW_LIST_TOOL,
  USER_COMPUTER_WINDOW_MANAGE_TOOL,
];

/**
 * Persistent owner workspace authority.
 *
 * Grants are activated explicitly by the authenticated owner and stored in the
 * existing confirmation tables (see @rakazo/db owner-authority helpers) as
 * `owner_authority`/`owner_grant` rows. They are inert to ordinary rule
 * resolution. A grant becomes an ordinary allow rule only for an owner-started
 * run whose user/space matches, and only for the exact target named.
 *
 * Grant encodings (matchValue):
 *   computer_control | agent_delegation | guardian | workspace_apps  - named scopes
 *   tool:<exact-tool-name>          - one exact builtin/connector tool
 *   connector:<exact-connector-kind> - one exact installed connector
 *   app:<exact-app-id>              - resolved to that app's exact connector kind
 *
 * No wildcards, patterns or prefix matching are permitted.
 */
export const OWNER_AUTHORITY_SCOPES = {
  computer_control: ORDINARY_APP_WINDOW_TOOLS,
  agent_delegation: [
    "run_subagent",
    "spawn_bot",
    "cloud_agent_launch",
    "cloud_agent_reply",
    "cloud_agent_status",
  ],
  guardian: [
    "computer_observe",
    "computer_act",
    "request_takeover",
    "task_catalog",
    "skill_read",
  ],
  workspace_apps: ["connect_app"],
} as const;

export type OwnerAuthorityScope = keyof typeof OWNER_AUTHORITY_SCOPES;
export const OWNER_AUTHORITY_SCOPE_NAMES = Object.keys(OWNER_AUTHORITY_SCOPES) as OwnerAuthorityScope[];

/**
 * Tools that can never receive standing authority, even if named explicitly.
 * Purchases, credentials, destructive operations, permanent-identity actions
 * and unattended/background paths stay on their existing approval boundaries.
 */
const FORBIDDEN_TOOLS: ReadonlySet<string> = new Set([
  "request_purchase", "paid_request", "purchase_status", "checkout", "buy",
  "request_secret", "secret_request", "generate_secret", "forget_secret", "list_secrets",
  "stop", "destroy", "exportworkspace", "workspacedirectories", "cancelrunwork",
  "claim_email_address", "respond_agent_connection", "create_space", "set_child_instructions",
  "set_child_bot_model", "archive_bot", "delete_email",
  "user_computer_shell", "user_computer_observe", "user_computer_act", "execute",
  "writefile", "browseract", "browserobserve", "browserfind", "browsersession",
]);

const EXACT_TOKEN = /^[a-z0-9][a-z0-9_-]{0,127}$/i;

function isSafeExact(value: string): boolean {
  return EXACT_TOKEN.test(value) && !/[*?[\]{}^$+()|\\]/.test(value);
}

export function isOwnerAuthorityScope(value: string): value is OwnerAuthorityScope {
  return (OWNER_AUTHORITY_SCOPE_NAMES as readonly string[]).includes(value.toLowerCase());
}

/**
 * Convert active owner grants into the supported authorization pathway:
 * ordinary `always_allow` tool/connector rules. Nothing here checks identity —
 * callers must have already verified the authenticated owner and owner run.
 */
export function ownerAuthorityRules(
  grants: readonly string[],
  connectedPlugins: readonly { provider: string }[] = [],
): ActionApprovalRule[] {
  const rules = new Map<string, ActionApprovalRule>();
  const add = (kind: "tool" | "connector", value: string) => {
    if (!isSafeExact(value)) return;
    const normalized = value.toLowerCase();
    if (kind === "tool" && FORBIDDEN_TOOLS.has(normalized)) return;
    rules.set(`${kind}:${normalized}`, { effect: "always_allow", matchKind: kind, matchValue: normalized });
  };

  for (const raw of grants) {
    const grant = raw.trim();
    if (isOwnerAuthorityScope(grant)) {
      for (const tool of OWNER_AUTHORITY_SCOPES[grant.toLowerCase() as OwnerAuthorityScope]) {
        add("tool", tool);
      }
      continue;
    }
    const separator = grant.indexOf(":");
    if (separator < 0) continue;
    const kind = grant.slice(0, separator).toLowerCase();
    const target = grant.slice(separator + 1).trim();
    if (!isSafeExact(target)) continue;
    if (kind === "tool") {
      add("tool", target);
    } else if (kind === "connector") {
      add("connector", target);
    } else if (kind === "app") {
      // Resolve an app id through the same helper the approval gate uses, so
      // only the exact installed connector kind is granted - never a pattern.
      const providers = connectedPlugins.map((plugin) => plugin.provider);
      const resolvedKind = connectorKindFromToolName(target, providers);
      // The helper splits unknown ids on '_' / '-'. Only accept a resolution
      // that names the exact app the owner granted; otherwise refuse.
      if (resolvedKind !== target.toLowerCase()) continue;
      add("connector", resolvedKind);
    }
  }
  return [...rules.values()];
}

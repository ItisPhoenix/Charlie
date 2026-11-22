import type { MessageBlock } from "@rakazo/contracts";
import type { ActionApprovalRule } from "@rakazo/core";
import {
  verifyWindowsComputerControlAuthority,
  verifyWindowsEnrollmentStillCurrent,
  type VerifiedAuthorityContext,
  type WindowsAuthorityVerification,
  type WindowsAuthorityVerifierDeps,
} from "./windows-owner-authority.js";
import {
  connectorKindFromToolName,
  inboundRoutinePrompts,
  SITE_SENDING_TOOLS,
  siteAlwaysAllowed,
} from "@rakazo/core";
import { sitesInText, urlSite } from "@rakazo/core/egress";
import {
  findAutoReviewPreference,
  listApprovalRules,
  listOwnerAuthorityScopes,
  storedBatchActions,
} from "@rakazo/db";
import { boundDirectApprovalDetails, catalogApprovalDetails } from "./approval-effect.js";
import { ownerAuthorityRules } from "./owner-workspace-authority.js";
import type { ExecutorDeps } from "./executor-deps.js";
import type { EffectiveModelRole } from "./model-roles.js";
import { effectiveModelRole } from "./model-roles.js";
import { routineTaskInstructions } from "./routine-watch.js";
import { CATALOG_APPROVAL_TOOL, PASSED_EFFECT_STATUSES } from "./run-effects.js";
import { BUILTIN_AGENT_TOOL_NAMES } from "./run-tool-selection.js";

/**
 * The connection a connector call reaches, for read trust. Installed APIs are told apart by their
 * resource, since their tool names share a prefix; other connectors by their tool-name kind.
 */
function connectorTrustKey(
  route: { connectorId?: string; resourceId?: string } | undefined,
  connectorKind: string,
): string {
  return route?.connectorId && route.resourceId
    ? `resource:${route.connectorId}:${route.resourceId}`
    : `kind:${connectorKind}`;
}

/**
 * Read trust for each app a batch reaches, since every batch shares one tool: a Gmail batch must
 * not make a later Slack read trusted, nor one server's batch a batch on another server. An action
 * outside every connected app keys by its own name.
 */
export function connectorTrustKeys(
  batchActions: readonly string[] | undefined,
  route: { connectorId?: string; resourceId?: string } | undefined,
  connectorKind: string,
  providers: string[],
): string[] {
  const connection = connectorTrustKey(route, connectorKind);
  if (!batchActions?.length) return [connection];
  const apps = providers.map((provider) => provider.toLowerCase());
  return batchActions.map((name) => {
    const action = name.toLowerCase();
    const app = apps
      .filter((kind) => action === kind || action.startsWith(`${kind}_`))
      .sort((left, right) => right.length - left.length)[0];
    return `${connection}:${app ?? action}`;
  });
}

/** Approval and trust lookups a run's tool calls share, each loaded at most once. */
export function createRunTrustLoaders(
  deps: ExecutorDeps,
  input: {
    run: { userId: string; spaceId: string; trigger: string };
    runId: string;
    botId: string;
    taskPrompt: string;
    ownerStartedRun: boolean;
    messagingChannelRun: boolean;
    sourceMessage: { role: string; blocks: unknown } | null;
    connectedPlugins: readonly { provider: string }[];
    windowsAuthority?: {
      attestation: unknown;
      context: VerifiedAuthorityContext;
      verifier: WindowsAuthorityVerifierDeps;
      /** Pre-verified by the ingress; never verify twice (the attestation is single use). */
      verification?: WindowsAuthorityVerification;
      /** Signed operations carried by the attestation. */
      operations?: readonly string[];
    };
    /** Clock for re-checking attestation expiry on every protected action. */
    now?: () => number;
  },
) {
  const {
    run,
    runId,
    botId,
    taskPrompt,
    ownerStartedRun,
    messagingChannelRun,
    sourceMessage,
    connectedPlugins,
    windowsAuthority,
    now = () => Math.floor(Date.now() / 1000),
  } = input;
  let approvalRulesPromise: Promise<ActionApprovalRule[]> | undefined;
  const loadApprovalRules = () => {
    approvalRulesPromise ??= listApprovalRules(deps.prisma, {
      userId: run.userId,
      spaceId: run.spaceId,
    }).then((rules) => rules as ActionApprovalRule[]);
    return approvalRulesPromise;
  };
  // Persistent owner authority is only usable by the authenticated owner, in
  // their own owner-started run, for their own user/space. A model, tool result,
  // channel, webhook, routine or delegated agent cannot activate or assert it.
  // The signature verification is memoized per attestation (it is single-use,
  // so verifying on every tool call would spend its nonce), while device enrollment,
  // revocation and expiry are re-read freshly on every call. Bindings are re-checked too.
  let verifiedWindows: { key: string; result: Promise<WindowsAuthorityVerification> } | undefined;
  const loadWindowsVerification = () => {
    if (!windowsAuthority) return Promise.resolve(null);
    if (windowsAuthority.verification) return Promise.resolve(windowsAuthority.verification);
    const key = JSON.stringify(windowsAuthority.attestation);
    if (verifiedWindows?.key === key) return verifiedWindows.result;
    const result = verifyWindowsComputerControlAuthority(
      windowsAuthority.attestation,
      windowsAuthority.context,
      windowsAuthority.verifier,
    );
    verifiedWindows = { key, result };
    return result;
  };
  const windowsRevoked = async (verification: WindowsAuthorityVerification): Promise<boolean> => {
    const depsVerifier = windowsAuthority!.verifier;
    const ids = [verification.authorityId, verification.activationTxn]
      .filter((value): value is string => Boolean(value));
    if (!ids.length) return true;
    if (depsVerifier.revokedAuthorities && ids.some((id) => depsVerifier.revokedAuthorities!.has(id))) return true;
    if (depsVerifier.revokedAuthorityLookup) {
      try {
        const revoked = await depsVerifier.revokedAuthorityLookup(ids);
        if (ids.some((id) => revoked.has(id))) return true;
      } catch {
        return true;
      }
    }
    return false;
  };
  /** The verified, still-current Windows authority for this owner run, or null. */
  const loadVerifiedWindowsAuthority = () => (async () => {
    if (!ownerStartedRun || messagingChannelRun || sourceMessage?.role !== "user") return null;
    if (!windowsAuthority) return null;
    const verification = await loadWindowsVerification();
    if (!verification?.ok || (await windowsRevoked(verification))) return null;
    // Enrollment can be revoked mid-run: re-read it and every binding each action.
    if (!(await verifyWindowsEnrollmentStillCurrent(
      windowsAuthority.attestation, windowsAuthority.context, windowsAuthority.verifier, now(),
    ))) return null;
    return {
      authorityId: verification.authorityId,
      activationTxn: verification.activationTxn,
      deviceId: windowsAuthority.context.authenticatedDeviceId,
      operations: windowsAuthority.operations ?? [],
      rules: verification.rules,
    };
  })();
  const loadOwnerAuthorityRules = () => (async () => {
    if (!ownerStartedRun || messagingChannelRun || sourceMessage?.role !== "user") return [];
    const scopes = await listOwnerAuthorityScopes(deps.prisma, {
      userId: run.userId,
      spaceId: run.spaceId,
    });
    const localRules = ownerAuthorityRules(scopes, connectedPlugins);
    // A verified Windows attestation can only add the exact ordinary app/window
    // tools it signed. It never widens local grants and never bypasses owner-run
    // checks above. Revocation stays fresh even though verification is cached.
    const verified = await loadVerifiedWindowsAuthority();
    if (!verified) return localRules;
    const seen = new Set(localRules.map((rule) => `${rule.matchKind}:${rule.matchValue}`));
    return [...localRules, ...verified.rules.filter((rule) => {
      const key = `${rule.matchKind}:${rule.matchValue}`;
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    })];
  })();
  let approvalModelPromise: Promise<EffectiveModelRole> | undefined;
  const loadApprovalModel = () =>
    (approvalModelPromise ??= effectiveModelRole(
      deps.prisma,
      { userId: run.userId, spaceId: run.spaceId },
      "approval",
      {},
    ));
  let autoReviewPreferencePromise:
    | Promise<{ enabled: boolean; skipApprovals: boolean }>
    | undefined;
  const loadAutoReviewPreference = () => {
    autoReviewPreferencePromise ??= findAutoReviewPreference(deps.prisma, {
      userId: run.userId,
      spaceId: run.spaceId,
    }).then((row) => ({
      enabled: row?.enabled ?? true,
      skipApprovals: row?.skipApprovals ?? false,
    }));
    return autoReviewPreferencePromise;
  };
  // The owner's own words for this run: the message they sent, or the instructions of the
  // routine that started it. Never a bot, channel or webhook message, or a tool result.
  // These name the sites a run is given, and are all Auto Review sees of a new site's run.
  let ownerWordsPromise: Promise<string> | undefined;
  const loadOwnerWords = () => {
    ownerWordsPromise ??= (async () => {
      if (ownerStartedRun && !messagingChannelRun && sourceMessage?.role === "user") {
        return ((sourceMessage.blocks ?? []) as MessageBlock[])
          .flatMap((block) => (block.kind === "text" ? [block.text] : []))
          .join("\n");
      }
      // Saved when the routine fired, so a later edit cannot change what this run judges.
      if (run.trigger === "routine") return routineTaskInstructions(taskPrompt);
      if (run.trigger === "webhook") {
        const routines = await deps.prisma.routine.findMany({
          where: { botId: botId, spaceId: run.spaceId, userId: run.userId },
          select: { name: true, prompt: true },
        });
        return inboundRoutinePrompts(taskPrompt, routines).join("\n\n");
      }
      return "";
    })();
    return ownerWordsPromise;
  };
  let trustedSitesPromise: Promise<Set<string>> | undefined;
  const loadTrustedSites = () => {
    trustedSitesPromise ??= deps.prisma.externalEffect
      .findMany({
        where: {
          runId,
          kind: { in: [...SITE_SENDING_TOOLS] },
          status: { in: PASSED_EFFECT_STATUSES },
        },
        select: { request: true },
      })
      .then(async (rows) => {
        const sites = sitesInText(await loadOwnerWords());
        for (const row of rows) {
          const url = (row.request as { url?: unknown } | null)?.url;
          const site = typeof url === "string" ? urlSite(url) : undefined;
          if (site) sites.add(site);
        }
        return sites;
      });
    return trustedSitesPromise;
  };
  const routineNamesNewSite = async (prompt: string) => {
    const trusted = await loadTrustedSites();
    const rules = await loadApprovalRules();
    return [...sitesInText(prompt)].some(
      (site) => !trusted.has(site) && !siteAlwaysAllowed(rules, site),
    );
  };
  let trustedConnectorsPromise: Promise<Set<string>> | undefined;
  const loadTrustedConnectors = () => {
    const providers = connectedPlugins.map((plugin) => plugin.provider);
    trustedConnectorsPromise ??= deps.prisma.externalEffect
      .findMany({
        where: { runId, status: { in: PASSED_EFFECT_STATUSES } },
        select: { kind: true, request: true, batchActions: true },
      })
      .then(
        (rows) =>
          new Set(
            rows
              .filter((row) => !BUILTIN_AGENT_TOOL_NAMES.has(row.kind))
              .flatMap((row) =>
                connectorTrustKeys(
                  storedBatchActions(row.batchActions),
                  boundDirectApprovalDetails(row.request, CATALOG_APPROVAL_TOOL)?.route ??
                    catalogApprovalDetails(row.request, CATALOG_APPROVAL_TOOL)?.route,
                  connectorKindFromToolName(row.kind, providers),
                  providers,
                ),
              ),
          ),
      );
    return trustedConnectorsPromise;
  };
  // Channel and webhook text this run took in mid-turn is not the owner's. Rows queued
  // before origins were recorded are recognized by their channel message.
  const receivedOutsideMessage = async () =>
    Boolean(
      await deps.prisma.steeringMessage.findFirst({
        where: {
          runId,
          claimedAt: { not: null },
          OR: [
            { originTrigger: { not: null } },
            { message: { blocks: { array_contains: [{ kind: "channel_message" }] } } },
          ],
        },
        select: { id: true },
      }),
    );
  return {
    loadApprovalRules,
    loadVerifiedWindowsAuthority,
    loadOwnerAuthorityRules,
    loadApprovalModel,
    loadAutoReviewPreference,
    loadOwnerWords,
    loadTrustedSites,
    routineNamesNewSite,
    loadTrustedConnectors,
    receivedOutsideMessage,
  };
}

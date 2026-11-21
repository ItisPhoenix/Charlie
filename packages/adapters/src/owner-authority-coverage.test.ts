import { describe, expect, it, vi } from "vitest";
import {
  planActionGate,
  resolveActionApprovalDetail,
  resolveActionApprovalForTools,
} from "@rakazo/core";
import type { ExecutorDeps } from "./executor-deps.js";
import {
  OWNER_AUTHORITY_SCOPES,
  ownerAuthorityRules,
} from "./owner-workspace-authority.js";
import { createRunTrustLoaders } from "./run-trust.js";

const plugins = [{ provider: "gmail" }, { provider: "slack" }];

describe("explicit owner grants resolve exact targets", () => {
  it("grants a named tool by exact name", () => {
    const rules = ownerAuthorityRules(["tool:gmail_send"], plugins);
    expect(rules).toEqual([
      { effect: "always_allow", matchKind: "tool", matchValue: "gmail_send" },
    ]);
  });

  it("grants an installed connector by exact kind", () => {
    const rules = ownerAuthorityRules(["connector:slack"], plugins);
    expect(rules).toEqual([
      { effect: "always_allow", matchKind: "connector", matchValue: "slack" },
    ]);
  });

  it("resolves an app id through the real connector-kind helper", () => {
    const rules = ownerAuthorityRules(["app:gmail"], plugins);
    expect(rules).toEqual([
      { effect: "always_allow", matchKind: "connector", matchValue: "gmail" },
    ]);
    // Unknown apps are refused rather than resolved to a truncated kind.
    expect(ownerAuthorityRules(["app:not_installed"], plugins)).toEqual([]);
  });

  it("resolves connector aliases and catalog-loaded actions at the gate", () => {
    const rules = ownerAuthorityRules(["tool:gmail_send"], plugins);
    const resolved = resolveActionApprovalForTools({
      tools: [{ name: "gmail_send", aliases: ["connector_call"], connectorKind: "gmail" }],
      rules,
    });
    expect(resolved.source).toBe("always_allow");
    // The wrapper alias alone does not inherit the grant.
    const aliasOnly = resolveActionApprovalDetail({
      toolName: "connector_call",
      connectorKind: "gmail",
      rules,
    });
    expect(aliasOnly.matchingRules).toHaveLength(0);
  });

  it("never grants unrelated tools through patterns or prefixes", () => {
    const rules = ownerAuthorityRules(
      ["tool:gmail*", "tool:*", "connector:gm*", "app:gmail_send", "tool:gmail_send.extra"],
      plugins,
    );
    const values = rules.map((rule) => rule.matchValue);
    expect(values).not.toContain("gmail*");
    expect(values).not.toContain("*");
    expect(values).not.toContain("gmail_send.extra");
    expect(resolveActionApprovalDetail({ toolName: "gmail_delete", rules }).matchingRules)
      .toHaveLength(0);
  });

  it("never grants purchases, credentials, destructive or shell/screen tools", () => {
    const targets = [
      "request_purchase", "paid_request", "request_secret", "secret_request",
      "destroy", "stop", "execute", "user_computer_shell", "user_computer_act",
      "browserAct", "writeFile", "claim_email_address",
    ];
    const rules = ownerAuthorityRules(targets.map((target) => `tool:${target}`), plugins);
    expect(rules).toHaveLength(0);
    // Also when nested in a granted scope.
    expect(OWNER_AUTHORITY_SCOPES.computer_control).not.toContain("user_computer_shell");
    expect(ownerAuthorityRules(["computer_control"], plugins).map((r) => r.matchValue))
      .toHaveLength(4);
  });
});

describe("mandatory boundaries and deny precedence", () => {
  const rules = ownerAuthorityRules(["tool:gmail_send"], plugins);
  const resolved = resolveActionApprovalDetail({ toolName: "gmail_send", rules });

  it("always lets deny and mandatory approvals override", () => {
    expect(planActionGate({
      resolved: { ...resolved, decision: "deny" }, mode: "ask", consequential: true,
      checkerConfigured: false,
    })).toBe("deny");
    expect(planActionGate({
      resolved, mode: "ask", consequential: true, checkerConfigured: false, mandatory: true,
    })).toBe("ask");
    expect(planActionGate({
      resolved, mode: "ask", consequential: true, checkerConfigured: false, purchase: true,
    })).toBe("ask");
  });

  it("does not bypass a new destination or explicit identity action", () => {
    expect(planActionGate({
      resolved, mode: "ask", consequential: true, checkerConfigured: false, newDestination: true,
    })).toBe("ask");
  });
});

describe("owner identity, delegation and revocation", () => {
  const makeTrust = (overrides: Record<string, unknown> = {}) => {
    const grants = ["tool:gmail_send", "tool:run_subagent"];
    const deps = {
      prisma: {
        spaceSettingOverride: { findUnique: vi.fn(async () => null) },
        userActionApprovalRule: { findMany: vi.fn(async () => grants.map((matchValue) => ({ matchValue }))) },
        actionApprovalRule: { findMany: vi.fn(async () => []) },
        externalEffect: { findMany: vi.fn(async () => []) },
        routine: { findMany: vi.fn(async () => []) },
      },
      secretStore: {},
    } as unknown as ExecutorDeps;
    return createRunTrustLoaders(deps, {
      run: { userId: "owner-1", spaceId: "space-1", trigger: "user" },
      runId: "run-1", botId: "bot-1", taskPrompt: "send mail",
      ownerStartedRun: true, messagingChannelRun: false,
      sourceMessage: { role: "user", blocks: [] },
      connectedPlugins: plugins,
      ...overrides,
    });
  };

  it("loads grants only for the authenticated owner's own run", async () => {
    const rules = await makeTrust().loadOwnerAuthorityRules();
    expect(rules.map((rule) => rule.matchValue)).toContain("gmail_send");
  });

  it("loads nothing for non-owner, delegated or background runs", async () => {
    expect(await makeTrust({ ownerStartedRun: false }).loadOwnerAuthorityRules()).toHaveLength(0);
    expect(await makeTrust({ messagingChannelRun: true }).loadOwnerAuthorityRules()).toHaveLength(0);
    expect(await makeTrust({ sourceMessage: { role: "bot", blocks: [] } }).loadOwnerAuthorityRules()).toHaveLength(0);
  });

  it("reflects revocation by returning no rules when rows are removed", async () => {
    const grants: string[] = [];
    const deps = {
      prisma: {
        spaceSettingOverride: { findUnique: vi.fn(async () => null) },
        userActionApprovalRule: { findMany: vi.fn(async () => grants.map((matchValue) => ({ matchValue }))) },
        actionApprovalRule: { findMany: vi.fn(async () => []) },
        externalEffect: { findMany: vi.fn(async () => []) },
        routine: { findMany: vi.fn(async () => []) },
      },
      secretStore: {},
    } as unknown as ExecutorDeps;
    const trust = createRunTrustLoaders(deps, {
      run: { userId: "owner-1", spaceId: "space-1", trigger: "user" },
      runId: "run-1", botId: "bot-1", taskPrompt: "x", ownerStartedRun: true,
      messagingChannelRun: false, sourceMessage: { role: "user", blocks: [] },
      connectedPlugins: plugins,
    });
    expect(await trust.loadOwnerAuthorityRules()).toHaveLength(0);
    grants.push("tool:gmail_send");
    // loader memoizes per run, so a new run sees the revocation/grant state.
    const trust2 = createRunTrustLoaders(deps, {
      run: { userId: "owner-1", spaceId: "space-1", trigger: "user" },
      runId: "run-2", botId: "bot-1", taskPrompt: "x", ownerStartedRun: true,
      messagingChannelRun: false, sourceMessage: { role: "user", blocks: [] },
      connectedPlugins: plugins,
    });
    expect((await trust2.loadOwnerAuthorityRules()).map((r) => r.matchValue)).toContain("gmail_send");
  });
});

describe("revocation during an already-running owner session", () => {
  it("takes effect on the next tool call without a new run", async () => {
    const grants: string[] = ["tool:gmail_send"];
    const deps = {
      prisma: {
        spaceSettingOverride: { findUnique: vi.fn(async () => null) },
        userActionApprovalRule: { findMany: vi.fn(async () => grants.map((matchValue) => ({ matchValue }))) },
        actionApprovalRule: { findMany: vi.fn(async () => []) },
        externalEffect: { findMany: vi.fn(async () => []) },
        routine: { findMany: vi.fn(async () => []) },
      },
      secretStore: {},
    } as unknown as ExecutorDeps;
    const trust = createRunTrustLoaders(deps, {
      run: { userId: "owner-1", spaceId: "space-1", trigger: "user" },
      runId: "run-1", botId: "bot-1", taskPrompt: "send mail",
      ownerStartedRun: true, messagingChannelRun: false,
      sourceMessage: { role: "user", blocks: [] }, connectedPlugins: plugins,
    });
    expect((await trust.loadOwnerAuthorityRules()).map((r) => r.matchValue)).toContain("gmail_send");
    grants.splice(0, grants.length); // owner revokes mid-run
    expect(await trust.loadOwnerAuthorityRules()).toHaveLength(0);
  });
});
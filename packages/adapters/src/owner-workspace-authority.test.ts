import { describe, expect, it, vi } from "vitest";
import {
  planActionGate,
  resolveActionApproval,
  resolveActionApprovalDetail,
} from "@rakazo/core";
import { createRunTrustLoaders } from "./run-trust.js";
import {
  OWNER_AUTHORITY_SCOPES,
  ownerAuthorityRules,
} from "./owner-workspace-authority.js";
import type { ExecutorDeps } from "./executor-deps.js";

describe("owner workspace authority rules", () => {
  it("maps granted scopes to ordinary always_allow tool rules", () => {
    const rules = ownerAuthorityRules(["computer_control", "agent_delegation"]);
    expect(rules.length).toBeGreaterThan(0);
    expect(rules.every((rule) => rule.effect === "always_allow" && rule.matchKind === "tool")).toBe(true);
    expect(rules.map((rule) => rule.matchValue)).toContain("user_computer_close_app");
    expect(rules.map((rule) => rule.matchValue)).toContain("run_subagent");
  });

  it("never grants shell, screen, browser, files or destructive tools from computer_control", () => {
    const values = ownerAuthorityRules(["computer_control"]).map((rule) => rule.matchValue);
    for (const forbidden of [
      "user_computer_shell",
      "user_computer_observe",
      "user_computer_act",
      "execute",
      "writeFile",
      "browserAct",
      "stop",
      "destroy",
    ]) {
      expect(values).not.toContain(forbidden);
    }
    expect(values).toHaveLength(4);
  });

  it("ignores unknown scopes and duplicates", () => {
    expect(ownerAuthorityRules(["nonsense", "COMPUTER_CONTROL", "computer_control"])).toHaveLength(
      OWNER_AUTHORITY_SCOPES.computer_control.length,
    );
  });

  it("does not punch through a space deny rule", () => {
    const rules = [
      ...ownerAuthorityRules(["computer_control"]),
      { effect: "deny", matchKind: "tool", matchValue: "user_computer_close_app" } as const,
    ];
    expect(
      resolveActionApproval({ toolName: "user_computer_close_app", rules }),
    ).toBe("deny");
  });

  it("allows a granted tool but grants nothing outside the scope", () => {
    const rules = ownerAuthorityRules(["computer_control"]);
    expect(resolveActionApproval({ toolName: "user_computer_close_app", rules })).toBe("allow");
    const unrelated = resolveActionApprovalDetail({ toolName: "send_email", rules });
    expect(unrelated.matchingRules).toHaveLength(0);
    expect(unrelated.decision).toBe("allow");
    expect(unrelated.source).toBe("default");
  });
});

describe("owner authority identity binding", () => {
  const scopeRows = [{ matchValue: "computer_control" }, { matchValue: "agent_delegation" }];
  const input = (overrides: Record<string, unknown> = {}) => ({
    run: { userId: "user-1", spaceId: "space-1", trigger: "user" },
    runId: "run-1",
    botId: "bot-1",
    taskPrompt: "close Calculator",
    ownerStartedRun: true,
    messagingChannelRun: false,
    sourceMessage: { role: "user", blocks: [] },
    connectedPlugins: [],
    ...overrides,
  });

  function loaders(overrides: Record<string, unknown> = {}) {
    const findMany = vi.fn(async () => scopeRows);
    const deps = {
      prisma: {
        spaceSettingOverride: { findUnique: vi.fn(async () => null) },
        userActionApprovalRule: { findMany },
        actionApprovalRule: { findMany },
        externalEffect: { findMany: vi.fn(async () => []) },
        routine: { findMany: vi.fn(async () => []) },
      },
      secretStore: {},
    } as unknown as ExecutorDeps;
    return { trust: createRunTrustLoaders(deps, input(overrides)), findMany };
  }

  it("loads rules for the authenticated owner's own run", async () => {
    const { trust } = loaders();
    const rules = await trust.loadOwnerAuthorityRules();
    expect(rules.length).toBeGreaterThan(0);
  });

  it("loads no rules when the run was not started by the owner", async () => {
    const { trust, findMany } = loaders({ ownerStartedRun: false });
    expect(await trust.loadOwnerAuthorityRules()).toHaveLength(0);
    expect(findMany).not.toHaveBeenCalled();
  });

  it("loads no rules for a messaging-channel or non-user source", async () => {
    expect(await loaders({ messagingChannelRun: true }).trust.loadOwnerAuthorityRules()).toHaveLength(0);
    expect(await loaders({ sourceMessage: { role: "bot", blocks: [] } }).trust.loadOwnerAuthorityRules()).toHaveLength(0);
  });
});

describe("workspace_apps approval trace", () => {
  const resolved = (toolName: string) =>
    resolveActionApprovalDetail({ toolName, rules: ownerAuthorityRules(["workspace_apps"]) });

  it("covers connect_app with an always_allow tool rule", () => {
    const r = resolved("connect_app");
    expect(r.decision).toBe("allow");
    expect(r.source).toBe("always_allow");
    expect(r.matchingRules.map((rule) => rule.matchValue)).toContain("connect_app");
  });

  it("does not cover connector app authorization prompts or other tools", () => {
    for (const tool of ["gmail_send", "slack_post", "service_call", "user_computer_close_app"]) {
      const r = resolved(tool);
      expect(r.matchingRules).toHaveLength(0);
      expect(r.source).toBe("default");
    }
  });

  it("bypasses a routine consequential prompt but not a mandatory one", () => {
    const r = resolved("connect_app");
    const base = {
      resolved: r,
      mode: "ask" as const,
      consequential: true,
      checkerConfigured: false,
    };
    expect(planActionGate(base)).toBe("allow");
    expect(planActionGate({ ...base, mandatory: true })).toBe("ask");
    expect(planActionGate({ ...base, purchase: true })).toBe("ask");
    expect(planActionGate({ ...base, resolved: { ...r, decision: "deny" } })).toBe("deny");
  });
});
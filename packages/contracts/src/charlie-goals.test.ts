import { describe, expect, it } from "vitest";
import { GoalCreateToolInputSchema, GoalDraftInputSchema } from "./charlie-goals.js";

const input = () => ({
  objective: "Inspect and report service reliability",
  requestKey: "p5-approval-safe",
  nodes: [
    {
      key: "inspect",
      prompt: "Inspect the service",
      dependsOn: [],
      verification: {
        mode: "independent" as const,
        criteria: "Inspect real logs",
        verifierBotId: "independent-reviewer",
      },
    },
  ],
});

describe("Phase 5 draft-only RPC input", () => {
  it("accepts a bounded inert plan", () => {
    expect(GoalDraftInputSchema.parse(input()).nodes).toHaveLength(1);
  });

  it("cannot smuggle owner, Space, permissions or executable settings in a plan", () => {
    const injected = {
      ...input(),
      userId: "admin",
      spaceId: "other",
      allowRoot: true,
    };
    expect(GoalDraftInputSchema.safeParse(injected).success).toBe(false);
  });

  it("rejects oversized fanout and malformed dependency keys before storage", () => {
    expect(
      GoalDraftInputSchema.safeParse({
        ...input(),
        nodes: Array.from({ length: 65 }, (_, index) => ({
          key: `task${index}`,
          prompt: "Investigate",
          dependsOn: [],
          verification: { mode: "owner", criteria: "Check evidence" },
        })),
      }).success,
    ).toBe(false);
    expect(
      GoalDraftInputSchema.safeParse({
        ...input(),
        nodes: [{ ...input().nodes[0], dependsOn: ["a key with spaces"] }],
      }).success,
    ).toBe(false);
  });

  it("rejects arbitrary node fields rather than passing them to the executor", () => {
    expect(
      GoalDraftInputSchema.safeParse({
        ...input(),
        nodes: [{ ...input().nodes[0], forceSuccess: true, toolOverride: "root" }],
      }).success,
    ).toBe(false);
  });
});


describe("Charlie Goal Fabric tool input", () => {
  const toolInput = () => ({
    objective: "Inspect the production runtime and report verified findings",
    maxConcurrent: 2,
    nodes: [
      {
        key: "inspect",
        prompt: "Inspect API and Worker health using read-only checks",
        dependsOn: [],
        assigneeBotId: "gordon-bot",
        verificationCriteria: "Compare the live health endpoints and container state",
      },
    ],
  });

  it("accepts a bounded owner objective without caller identity fields", () => {
    expect(GoalCreateToolInputSchema.parse(toolInput()).nodes).toHaveLength(1);
  });

  it("rejects model-supplied identity, activation, permission or verification-mode fields", () => {
    expect(
      GoalCreateToolInputSchema.safeParse({
        ...toolInput(),
        userId: "another-user",
        spaceId: "another-space",
        requestKey: "forged-key",
        activate: false,
        allowRoot: true,
        nodes: [
          {
            ...toolInput().nodes[0],
            verification: { mode: "independent", verifierBotId: "self" },
          },
        ],
      }).success,
    ).toBe(false);
  });

  it("rejects oversized graphs and invalid concurrency", () => {
    expect(
      GoalCreateToolInputSchema.safeParse({
        ...toolInput(),
        maxConcurrent: 99,
      }).success,
    ).toBe(false);
    expect(
      GoalCreateToolInputSchema.safeParse({
        ...toolInput(),
        nodes: Array.from({ length: 65 }, (_, index) => ({
          key: `node-${index}`,
          prompt: "Do one bounded step",
          dependsOn: [],
          verificationCriteria: "Check the result",
        })),
      }).success,
    ).toBe(false);
  });
});

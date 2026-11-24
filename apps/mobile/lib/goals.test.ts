import { describe, expect, it } from "vitest";
import type { GoalEffect, GoalNode } from "./goals";
import {
  canOwnerVerify,
  canReconcileRefusal,
  canRetryNode,
  goalNeedsAttention,
  goalProgressLabel,
} from "./goals";

const counts = {
  total: 3,
  verified: 1,
  awaitingVerification: 1,
  running: 1,
  pending: 0,
  failed: 0,
  uncertain: 0,
  cancelled: 0,
};

const node: GoalNode = {
  key: "collect",
  prompt: "Collect evidence",
  status: "awaiting_verification",
  generation: 1,
  assigneeName: "Gordon",
  assigneeBotId: "bot-1",
  dependsOn: ["prepare"],
  runId: "run-1",
  runStatus: "completed",
  verificationMode: "owner",
  criteria: "Owner checked the journal",
  attemptCount: 1,
};

const effect: GoalEffect = {
  id: "effect-1",
  outcome: "denied",
  status: "completed",
  summary: "Refused",
  refusalReason: "desktop-protection",
  operationSummary: "host.read",
  reconciliation: "none",
  evidenceDigest: "a".repeat(64),
};

describe("native goal presentation rules", () => {
  it("marks awaiting verification as needing owner attention", () => {
    expect(
      goalNeedsAttention({
        id: "goal-1",
        objective: "Objective",
        status: "paused",
        updatedAt: "2026-11-23T00:00:00Z",
        progress: counts,
      }),
    ).toBe(true);
    expect(
      goalProgressLabel({
        id: "goal-1",
        objective: "Objective",
        status: "paused",
        updatedAt: "2026-11-23T00:00:00Z",
        progress: counts,
      }),
    ).toContain("1/3 verified");
  });

  it("gates verification on a completed Run and owner mode", () => {
    expect(canOwnerVerify(node)).toBe(true);
    expect(canOwnerVerify({ ...node, runStatus: "running" })).toBe(false);
    expect(canOwnerVerify({ ...node, verificationMode: "independent" })).toBe(false);
    expect(canRetryNode({ ...node, status: "failed" })).toBe(true);
  });

  it("binds refusal reconciliation to a digest-matched refusal", () => {
    expect(canReconcileRefusal(effect)).toBe(true);
    expect(canReconcileRefusal({ ...effect, reconciliation: "audited" })).toBe(false);
    expect(canReconcileRefusal({ ...effect, evidenceDigest: "short" })).toBe(false);
  });
});

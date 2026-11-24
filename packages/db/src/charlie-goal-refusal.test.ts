import { createHash } from "node:crypto";
import { desktopProtectionGuardMessage } from "@rakazo/core";
import { describe, expect, it } from "vitest";
import type { ReconciliationRecord } from "./charlie-goal-refusal.js";
import {
  effectEvidenceDigest,
  reconciliationMatches,
  resultDigest,
  storedOperationDigest,
} from "./charlie-goal-refusal.js";

const message = desktopProtectionGuardMessage("protected command pkill");
const effect = {
  id: "effect-1",
  runId: "run-1",
  status: "completed",
  kind: "shell",
  request: { command: "pkill chromium" },
  result: { error: message, outcome: "failure" },
};
const operationDigest = storedOperationDigest(effect.kind, effect.request);
const evidence = {
  goalId: "goal-1",
  runId: effect.runId,
  effectId: effect.id,
  kind: effect.kind,
  status: effect.status,
  operationDigest,
  result: effect.result,
  reconciliation: "none" as const,
};
const reconciliation: ReconciliationRecord = {
  effectId: effect.id,
  runId: effect.runId,
  reason: "protected command pkill",
  message,
  operationDigest: operationDigest!,
  resultDigest: resultDigest(effect.result),
  note: "Owner inspected the stored command and the guard refusal reason.",
  reconciledBy: "owner-1",
  reconciledAt: "2026-11-24T00:00:00.000Z",
};

describe("effectEvidenceDigest", () => {
  it("binds the confirmation to the stored operation digest", () => {
    const shown = effectEvidenceDigest(evidence);
    expect(shown).toMatch(/^[0-9a-f]{64}$/);
    expect(shown).toBe(effectEvidenceDigest({ ...evidence }));
    expect(shown).not.toBe(
      effectEvidenceDigest({
        ...evidence,
        operationDigest: createHash("sha256").update("pkill firefox").digest("hex"),
      }),
    );
    expect(shown).not.toBe(effectEvidenceDigest({ ...evidence, operationDigest: undefined }));
    expect(shown).not.toBe(
      effectEvidenceDigest({ ...evidence, result: { ...effect.result, note: "changed" } }),
    );
  });
});

describe("reconciliationMatches", () => {
  it("accepts a record that matches the current operation and result", () => {
    expect(reconciliationMatches(reconciliation, effect)).toBe(true);
  });

  it("rejects stale records when the operation, result, run or status changed", () => {
    expect(
      reconciliationMatches(reconciliation, {
        ...effect,
        request: { command: "pkill firefox" },
      }),
    ).toBe(false);
    expect(
      reconciliationMatches(reconciliation, {
        ...effect,
        result: {
          error: desktopProtectionGuardMessage("protected command kill"),
          outcome: "failure",
        },
      }),
    ).toBe(false);
    expect(
      reconciliationMatches(reconciliation, {
        ...effect,
        result: { ...effect.result, note: "added after the audit" },
      }),
    ).toBe(false);
    expect(reconciliationMatches(reconciliation, { ...effect, status: "executing" })).toBe(false);
    expect(reconciliationMatches({ ...reconciliation, runId: "other-run" }, effect)).toBe(false);
    expect(
      reconciliationMatches({ ...reconciliation, message: "forged", reason: "unknown" }, effect),
    ).toBe(false);
  });
});

import { effectExecution } from "@rakazo/core";
import { describe, expect, it, vi } from "vitest";
import { completeExternalEffect, resolveDuplicateEffectGate } from "./approval-effect.js";
import { desktopProtectionRefusalResult } from "./desktop-command-guard.js";
import { effectOutcome, replayEffectResult, storeEffectOutcome } from "./effect-outcome.js";

describe("effectOutcome", () => {
  it("classifies a plain result as success", () => {
    expect(effectOutcome({ written: true })).toBe("success");
    expect(effectOutcome("ok")).toBe("success");
  });

  it("classifies an error result as failure", () => {
    expect(effectOutcome({ error: "computer disconnected" })).toBe("failure");
  });

  it("classifies an uncertain result as uncertain", () => {
    expect(effectOutcome({ error: "outcome unknown", uncertain: true })).toBe("uncertain");
  });

  it("classifies a legacy completed error result as failure without a stored marker", () => {
    // Mirrors the recorded Windows cancellation: status=completed, error result.
    expect(effectOutcome({ error: "The user's computer did not finish" })).toBe("failure");
  });

  it("classifies an MCP error result as failure", () => {
    expect(effectOutcome({ isError: true, content: [{ text: "failed" }] })).toBe("failure");
  });

  it("does not let a stale success marker mask an error or uncertainty", () => {
    expect(effectOutcome({ outcome: "success", error: "failed" })).toBe("failure");
    expect(effectOutcome({ outcome: "success", uncertain: true })).toBe("uncertain");
  });
});

describe("completeExternalEffect records an explicit outcome", () => {
  function store() {
    return { externalEffect: { updateMany: vi.fn().mockResolvedValue({ count: 1 }) } };
  }

  it.each([
    [{ written: true }, "success"],
    [{ error: "computer disconnected" }, "failure"],
    [{ error: "outcome unknown", uncertain: true }, "uncertain"],
  ] as const)(
    "stores outcome %s as %s while keeping status completed",
    async (result, expected) => {
      const s = store();
      await expect(completeExternalEffect(s, "effect-1", "executing", result)).resolves.toBe(true);
      expect(s.externalEffect.updateMany).toHaveBeenCalledWith({
        where: { id: "effect-1", status: "executing" },
        data: { status: "completed", result: { ...result, outcome: expected } },
      });
    },
  );

  it("leaves a non-object result unchanged", async () => {
    const s = store();
    await completeExternalEffect(s, "effect-1", "executing", "plain result");
    expect(s.externalEffect.updateMany).toHaveBeenCalledWith({
      where: { id: "effect-1", status: "executing" },
      data: { status: "completed", result: "plain result" },
    });
  });

  it("stores a guard refusal with a corroboratable attestation", async () => {
    const s = store();
    const result = desktopProtectionRefusalResult(
      "protected command pkill",
      "shell",
      "pkill chromium",
    );
    await expect(completeExternalEffect(s, "effect-1", "executing", result)).resolves.toBe(true);
    const stored = { ...result, outcome: "failure" };
    expect(s.externalEffect.updateMany).toHaveBeenCalledWith({
      where: { id: "effect-1", status: "executing" },
      data: { status: "completed", result: stored },
    });
    expect(effectOutcome(stored)).toBe("failure");
    // Proof is only accepted by the shared classifier with corroboration.
    expect(
      effectExecution({
        status: "completed",
        result: stored,
        nonExecutionProof: "guard",
      }),
    ).toBe("nonExecution");
    expect(
      effectExecution({
        status: "executing",
        result: stored,
        nonExecutionProof: "guard",
      }),
    ).toBe("uncertain");
  });
});

describe("replay of stored outcomes", () => {
  it("returns the original result shape without the outcome marker", () => {
    const original = { written: true };
    const stored = storeEffectOutcome(original);
    expect(effectOutcome(stored)).toBe("success");
    expect(replayEffectResult(stored)).toEqual(original);
    expect(resolveDuplicateEffectGate({ status: "completed", result: stored }, "tool")).toEqual({
      action: "return",
      result: original,
    });
  });

  it("does not replay an uncertain or failed outcome as success", () => {
    for (const result of [
      { error: "computer disconnected" },
      { error: "outcome unknown", uncertain: true },
    ]) {
      const stored = storeEffectOutcome(result);
      expect(effectOutcome(stored)).not.toBe("success");
      const gate = resolveDuplicateEffectGate({ status: "completed", result: stored }, "tool");
      expect(gate.action).toBe("return");
      if (gate.action === "return") expect(effectOutcome(gate.result)).not.toBe("success");
    }
  });

  it("keeps legacy results byte-for-byte on replay", () => {
    const legacy = { error: "computer disconnected" };
    expect(replayEffectResult(legacy)).toBe(legacy);
  });
});

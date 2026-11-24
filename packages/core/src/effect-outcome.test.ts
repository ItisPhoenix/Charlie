import { describe, expect, it } from "vitest";
import {
  DESKTOP_PROTECTION_REFUSAL_PREFIX,
  effectExecution,
  isNonExecutionResult,
  storeEffectOutcome,
} from "./effect-outcome.js";

describe("effectExecution", () => {
  it("classifies a completed successful result as successful execution", () => {
    expect(effectExecution("completed", { written: true, outcome: "success" })).toBe("success");
    expect(effectExecution("completed", storeEffectOutcome({ written: true }))).toBe("success");
  });

  it("classifies a completed failure as a failed execution, never a success", () => {
    expect(
      effectExecution("completed", { error: "computer disconnected", outcome: "failure" }),
    ).toBe("failure");
    expect(effectExecution("completed", { error: "computer disconnected" })).toBe("failure");
  });

  it("classifies proven non-execution from the durable marker", () => {
    // The guard result is an error result, but the marker records that nothing ran.
    const result = { error: "refused", nonExecution: true, outcome: "failure" };
    expect(isNonExecutionResult(result)).toBe(true);
    expect(effectExecution("completed", result)).toBe("nonExecution");
    expect(effectExecution("completed", { nonExecution: true })).toBe("nonExecution");
    expect(isNonExecutionResult({ nonExecution: "yes" })).toBe(false);
    expect(effectExecution("completed", { error: "refused" })).toBe("failure");
  });

  it("classifies legacy desktop-protection refusals as proven non-execution", () => {
    // Historical rows have the guard's message but no durable marker.
    const result = {
      error: `${DESKTOP_PROTECTION_REFUSAL_PREFIX}pkill chromium. Shell access is still available.`,
      outcome: "failure",
    };
    expect(effectExecution("completed", result)).toBe("nonExecution");
  });

  it("does not treat unrelated error text as proven non-execution", () => {
    expect(effectExecution("completed", { error: "the command was not run by the owner" })).toBe(
      "failure",
    );
    expect(
      effectExecution("completed", { error: { message: DESKTOP_PROTECTION_REFUSAL_PREFIX } }),
    ).toBe("failure");
  });

  it("keeps missing or malformed outcomes on completed rows consistent with effectOutcome", () => {
    // Historical completed effects can lack a stored marker; they keep their
    // original success classification rather than blocking every old run.
    expect(effectExecution("completed", undefined)).toBe("success");
    expect(effectExecution("completed", null)).toBe("success");
    expect(effectExecution("completed", { outcome: "unknown" })).toBe("success");
    expect(effectExecution("completed", { outcome: 1 })).toBe("success");
    expect(effectExecution("completed", { error: "failed" })).toBe("failure");
    expect(effectExecution("completed", { uncertain: true })).toBe("uncertain");
  });

  it("keeps uncertain executions uncertain", () => {
    expect(effectExecution("completed", { error: "outcome unknown", uncertain: true })).toBe(
      "uncertain",
    );
    expect(effectExecution("completed", { outcome: "uncertain" })).toBe("uncertain");
    expect(effectExecution("executing", {})).toBe("uncertain");
    expect(effectExecution("uncertain", {})).toBe("uncertain");
    expect(effectExecution("something_new", {})).toBe("uncertain");
  });

  it("keeps unexecuted effects pending", () => {
    expect(effectExecution("intended", {})).toBe("pending");
    expect(effectExecution("approved", {})).toBe("pending");
    expect(effectExecution("denied", { refused: "repeat" })).toBe("pending");
  });
});

import { describe, expect, it } from "vitest";
import {
  DESKTOP_PROTECTION_GUARD,
  desktopProtectionGuardMessage,
  desktopProtectionRefusalReason,
  effectExecution,
  guardedOperation,
  isGuardNonExecutionAttestation,
} from "./effect-outcome.js";

const attestation = {
  guard: DESKTOP_PROTECTION_GUARD,
  tool: "shell",
  reason: "protected command pkill",
  operationDigest: "a".repeat(64),
};

describe("effectExecution lifecycle gate", () => {
  it("never accepts non-execution from an unfinished effect", () => {
    for (const status of ["intended", "approved", "denied", "executing", "uncertain", "unknown"]) {
      expect(
        effectExecution({
          status,
          result: { nonExecution: attestation },
          nonExecutionProof: "guard",
        }),
      ).not.toBe("nonExecution");
    }
    expect(
      effectExecution({
        status: "intended",
        result: { nonExecution: attestation },
        nonExecutionProof: "guard",
      }),
    ).toBe("pending");
    expect(
      effectExecution({
        status: "executing",
        result: { nonExecution: attestation },
        nonExecutionProof: "guard",
      }),
    ).toBe("uncertain");
  });

  it("keeps explicit uncertainty blocking even beside proof or success", () => {
    for (const result of [
      { uncertain: true, outcome: "success", nonExecution: attestation },
      { outcome: "uncertain", nonExecution: attestation },
      { error: "unknown", uncertain: true },
    ]) {
      expect(effectExecution({ status: "completed", result, nonExecutionProof: "guard" })).toBe(
        "uncertain",
      );
    }
  });

  it("only accepts proven non-execution on a completed row", () => {
    expect(
      effectExecution({
        status: "completed",
        result: { error: desktopProtectionGuardMessage(attestation.reason) },
        nonExecutionProof: "guard",
      }),
    ).toBe("nonExecution");
    expect(
      effectExecution({
        status: "completed",
        result: { error: "This command was not run: desktop-protection guard: pkill" },
      }),
    ).toBe("failure");
  });
});

describe("effectExecution success evidence", () => {
  it("accepts an explicit stored success marker", () => {
    expect(effectExecution({ status: "completed", result: { outcome: "success" } })).toBe(
      "success",
    );
  });

  it("fails closed on null, missing, malformed and conflicting results", () => {
    for (const result of [
      null,
      undefined,
      {},
      "plain text",
      { outcome: "unknown" },
      { outcome: 1 },
    ]) {
      expect(effectExecution({ status: "completed", result })).toBe("failure");
    }
    expect(
      effectExecution({ status: "completed", result: { error: "computer disconnected" } }),
    ).toBe("failure");
    expect(
      effectExecution({
        status: "completed",
        result: { outcome: "success", error: "computer disconnected" },
      }),
    ).toBe("failure");
  });
});

describe("guard refusal provenance", () => {
  it("builds and parses the exact guard message", () => {
    const message = desktopProtectionGuardMessage("unresolved variable $f");
    expect(message).toContain("Shell access is still available.");
    expect(desktopProtectionRefusalReason(message)).toBe("unresolved variable $f");
    expect(
      desktopProtectionRefusalReason("This command was not run: desktop-protection guard: fake"),
    ).toBeUndefined();
    expect(desktopProtectionRefusalReason({ error: message })).toBeUndefined();
  });

  it("only takes guard-eligible stored operations", () => {
    expect(guardedOperation("shell", { command: "pkill chromium" })).toBe("pkill chromium");
    expect(guardedOperation("shell", { cmd: "pkill chromium" })).toBe("pkill chromium");
    expect(guardedOperation("write_file", { path: "scripts/activate" })).toBe("scripts/activate");
    expect(guardedOperation("phase5_test", { command: "pkill chromium" })).toBeUndefined();
    expect(guardedOperation("shell", { operation: "pkill chromium" })).toBeUndefined();
  });

  it("validates attestation shape without trusting a boolean marker", () => {
    expect(isGuardNonExecutionAttestation(attestation)).toBe(true);
    expect(isGuardNonExecutionAttestation({ nonExecution: true })).toBe(false);
    expect(isGuardNonExecutionAttestation({ ...attestation, operationDigest: "xyz" })).toBe(false);
    expect(isGuardNonExecutionAttestation({ ...attestation, guard: "forged" })).toBe(false);
  });
});

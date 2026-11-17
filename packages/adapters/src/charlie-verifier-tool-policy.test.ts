import { describe, expect, it } from "vitest";
import {
  isCharlieVerifierRun,
  VERIFIER_TOOL_DENIED,
  verifierToolAllowed,
} from "./charlie-verifier-tool-policy.js";
import { applyTool } from "./run-tools.js";

describe("Charlie independent verifier tool restrictions", () => {
  it("recognizes verifier Run identities", () => {
    expect(
      isCharlieVerifierRun({
        clientNonce: "charlie-verify:goal:inspect:g1",
      }),
    ).toBe(true);

    for (const clientNonce of [
      null,
      undefined,
      "charlie-goal:goal:inspect:g1",
      "charlie-verify-other:goal",
    ]) {
      expect(isCharlieVerifierRun({ clientNonce })).toBe(false);
    }
  });

  it("allows only explicitly selected local read operations", () => {
    expect(verifierToolAllowed("list_files")).toBe(true);
    expect(verifierToolAllowed("read_file")).toBe(true);

    for (const name of [
      "computer_act",
      "computer_shell",
      "user_computer_shell",
      "browser_act",
      "web_fetch",
      "message_bot",
      "run_subagent",
      "schedule_create",
      "write_file",
      "delete_file",
      "request_secret",
      "guardian_host_run",
      "guardian_root_direct",
      "guardian_host_inspect",
      "catalog_execute",
      "read_file_connector",
    ]) {
      expect(verifierToolAllowed(name)).toBe(false);
    }
  });

  it("blocks unauthorized calls before tool handlers run", async () => {
    const ctx = {
      run: {
        clientNonce: "charlie-verify:test:inspect:g1",
        trigger: "routine",
      },
      context: {
        signal: new AbortController().signal,
      },
      state: {
        handedOff: false,
        tainted: false,
      },
      tools: {
        disabled: new Set<string>(),
      },
    } as unknown as Parameters<typeof applyTool>[0];

    for (const name of [
      "guardian_root_direct",
      "guardian_host_run",
      "user_computer_shell",
      "message_bot",
      "catalog_execute",
      "write_file",
    ]) {
      const result = await applyTool(ctx, name, {}, `test-${name}`);

      expect(result).toEqual({
        error: VERIFIER_TOOL_DENIED,
      });
    }
  });
});

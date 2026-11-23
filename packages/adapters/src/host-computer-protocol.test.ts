import { describe, expect, it } from "vitest";
import { hostComputerRequest } from "./host-computer-protocol.js";

const base = { botId: "bot-1", runId: "run-1" };
const methods = ["appDiscover", "appLaunch", "appFocus", "appVerify", "appClose"] as const;

describe("hostComputerRequest typed app methods", () => {
  it.each(methods)("accepts a plain app label for %s", (method) => {
    const parsed = hostComputerRequest.safeParse({ ...base, method, app: "Calculator" });
    expect(parsed.success).toBe(true);
  });

  it.each([
    "C:\\Windows\\System32\\calc.exe",
    "/usr/bin/calc",
    "../calc",
    "calc; whoami",
    "calc | powershell",
    "",
    "x".repeat(121),
  ])("rejects unsafe app label %s", (app) => {
    const parsed = hostComputerRequest.safeParse({ ...base, method: "appLaunch", app });
    expect(parsed.success).toBe(false);
  });

  it("accepts an underscore in an app label, matching the Windows validator", () => {
    const parsed = hostComputerRequest.safeParse({ ...base, method: "appClose", app: "My_App" });
    expect(parsed.success).toBe(true);
  });

  it("does not confuse app methods with the shell execute method", () => {
    expect(hostComputerRequest.safeParse({ ...base, method: "appLaunch" }).success).toBe(false);
    expect(
      hostComputerRequest.safeParse({ ...base, method: "execute", command: { argv: ["calc"] } })
        .success,
    ).toBe(true);
  });
});

describe("authorityRevocation wire contract", () => {
  const directive = {
    ...base,
    method: "authorityRevocation",
    eventId: "rev-1",
    authorityId: "auth-1",
    activationTxn: "txn-1",
    userId: "owner-1",
    spaceId: "space-1",
    deviceId: "device-1",
    pairingId: "pair-1",
    scopes: ["computer:control"],
    origin: "ubuntu",
    nonce: "nonce-0123456789abcdef",
    issuedAt: 1000,
    expiresAt: 1300,
    envelope: "A".repeat(64),
  };

  it("requires a bounded base64url envelope", () => {
    expect(hostComputerRequest.safeParse(directive).success).toBe(true);
    const { envelope: _envelope, ...unsigned } = directive;
    expect(hostComputerRequest.safeParse(unsigned).success).toBe(false);
    expect(hostComputerRequest.safeParse({ ...directive, envelope: "" }).success).toBe(false);
    expect(hostComputerRequest.safeParse({ ...directive, envelope: "a".repeat(16 * 1024 + 1) }).success).toBe(false);
    expect(hostComputerRequest.safeParse({ ...directive, envelope: "not/base64+envelope" }).success).toBe(false);
  });
});

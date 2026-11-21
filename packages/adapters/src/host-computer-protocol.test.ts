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

import { describe, expect, it } from "vitest";
import {
  hostComputerDeadlineMs,
  hostComputerRequest,
} from "./host-computer-protocol.js";
import type { HostComputerRequest } from "./host-computer-protocol.js";
import type { RunContext } from "./run-context.js";
import type { ToolCall } from "./run-tool-gate.js";
import {
  USER_COMPUTER_APP_TOOLS,
  USER_COMPUTER_CLOSE_TOOL,
  USER_COMPUTER_CLOSE_TOOLS,
  USER_COMPUTER_LAUNCH_TOOL,
  USER_COMPUTER_TOOLS,
  USER_COMPUTER_WINDOW_LIST_TOOL,
  USER_COMPUTER_WINDOW_MANAGE_TOOL,
  userComputerCloseApp,
  userComputerGate,
  userComputerListWindows,
  userComputerManageWindow,
} from "./run-tools-user-computer.js";
import type { UserDeviceGateway } from "./user-device-protocol.js";
import { COMPUTER_MODE_TOOLS } from "./pi-runtime-computer-mode.js";

function setup(yielded: unknown[], connected = true) {
  const controller = new AbortController();
  const requests: HostComputerRequest[] = [];
  const effects: { kind: string; app?: string }[] = [];
  const gateway = {
    connected: async () =>
      connected ? { deviceId: "device-1", name: "Windows desktop", platform: "win32" } : null,
    pairedSince: async () => new Date(0),
    async *request<T>(
      _userId: string,
      request: HostComputerRequest,
      signal: AbortSignal,
      _deviceId?: string,
    ) {
      if (signal.aborted) throw new Error("aborted");
      requests.push(request);
      for (const value of yielded) yield value as T;
    },
  } as unknown as UserDeviceGateway;
  const prisma = {
    externalEffect: {
      findFirst: async ({ where }: { where: { kind: string } }) =>
        effects.some((e) => e.kind === where.kind) ? { id: "effect-1" } : null,
      findMany: async ({ where }: { where: { kind: string | { in: string[] } } }) => {
        const kinds = typeof where.kind === "string" ? [where.kind] : where.kind.in;
        return effects.filter((e) => kinds.includes(e.kind)).map((e, i) => ({ id: `e${i}`, request: e }));
      },
    },
  };
  const ctx = {
    deps: { userDevices: gateway, prisma },
    bot: { id: "bot-1" },
    run: { userId: "user-1", spaceId: "space-1" },
    runId: "run-1",
    source: { userComputerOwner: "user-1" },
    context: { signal: controller.signal },
    secrets: [],
  } as unknown as RunContext;
  const call = (name: string, args: Record<string, unknown>) =>
    ({ name, args, finish: async (result: unknown) => result }) as unknown as ToolCall;
  return { ctx, call, requests, effects, controller };
}

describe("hostComputerRequest typed window methods", () => {
  it("accepts appClose with a bare label and rejects a path", () => {
    expect(hostComputerRequest.safeParse({
      botId: "b", method: "appClose", app: "Calculator",
    }).success).toBe(true);
    expect(hostComputerRequest.safeParse({
      botId: "b", method: "appClose", app: "C:\\calc.exe",
    }).success).toBe(false);
  });

  it("accepts windowList without an app and windowManage with a safe action", () => {
    expect(hostComputerRequest.safeParse({ botId: "b", method: "windowList" }).success).toBe(true);
    expect(hostComputerRequest.safeParse({
      botId: "b", method: "windowManage", app: "Calculator", action: "restore",
    }).success).toBe(true);
    expect(hostComputerRequest.safeParse({
      botId: "b", method: "windowManage", app: "Calculator", action: "close",
    }).success).toBe(false);
  });

  it("uses the two-minute deadline for the new methods", () => {
    for (const method of ["appClose", "windowList", "windowManage"] as const) {
      const request = method === "windowList"
        ? { botId: "b", method }
        : method === "windowManage"
          ? { botId: "b", method, app: "Calculator", action: "minimize" as const }
          : { botId: "b", method, app: "Calculator" };
      expect(hostComputerDeadlineMs(hostComputerRequest.parse(request) as HostComputerRequest)).toBe(120_000);
    }
  });
});

describe("userComputerCloseApp", () => {
  it("sends a typed appClose and reports a verified close", async () => {
    const { ctx, call, requests } = setup([
      { ok: true, name: "Calculator", state: "closed", focus_verified: true },
    ]);
    const result = (await userComputerCloseApp(ctx, call(USER_COMPUTER_CLOSE_TOOL, { app: "Calculator" }))) as Record<string, unknown>;
    expect(requests).toEqual([
      { method: "appClose", app: "Calculator", botId: "bot-1", runId: "run-1" },
    ]);
    expect(result).toMatchObject({ ok: true, state: "closed", app: "Calculator" });
  });

  it("never reports a blocked close as success", async () => {
    const { ctx, call } = setup([
      { ok: false, name: "Notepad", state: "blocked", error: "window remained" },
    ]);
    const result = (await userComputerCloseApp(ctx, call(USER_COMPUTER_CLOSE_TOOL, { app: "Notepad" }))) as Record<string, unknown>;
    expect(result.ok).toBe(false);
    expect(String(result.error)).toContain("unsaved-work");
  });

  it("surfaces ambiguous matches with candidates and closes nothing", async () => {
    const { ctx, call } = setup([
      { ok: false, name: "Calculator", state: "ambiguous", candidates: ["Calculator", "Calculator (2)"] },
    ]);
    const result = (await userComputerCloseApp(ctx, call(USER_COMPUTER_CLOSE_TOOL, { app: "Calculator" }))) as Record<string, unknown>;
    expect(result.ok).toBe(false);
    expect(result.candidates).toEqual(["Calculator", "Calculator (2)"]);
  });

  it("refuses a stale identity", async () => {
    const { ctx, call } = setup([
      { ok: false, name: "Calculator", state: "stale", error: "stale target" },
    ]);
    const result = (await userComputerCloseApp(ctx, call(USER_COMPUTER_CLOSE_TOOL, { app: "Calculator" }))) as Record<string, unknown>;
    expect(result.ok).toBe(false);
    expect(String(result.error)).toContain("stale target");
  });

  it("refuses a path label before any device request", async () => {
    const { ctx, call, requests } = setup([]);
    const result = (await userComputerCloseApp(ctx, call(USER_COMPUTER_CLOSE_TOOL, { app: "../calc" }))) as Record<string, unknown>;
    expect(result.error).toBeTruthy();
    expect(requests).toEqual([]);
  });

  it("sends nothing when the device disconnects after the check", async () => {
    const { ctx, call, requests } = setup([], false);
    const result = (await userComputerCloseApp(ctx, call(USER_COMPUTER_CLOSE_TOOL, { app: "Calculator" }))) as Record<string, unknown>;
    expect(result.error).toBeTruthy();
    expect(requests).toEqual([]);
  });

  it("rethrows an abort so the run settles once instead of mutating twice", async () => {
    const { ctx, call, requests, controller } = setup([
      { ok: false, name: "Calculator", state: "blocked" },
    ]);
    controller.abort();
    await expect(
      userComputerCloseApp(ctx, call(USER_COMPUTER_CLOSE_TOOL, { app: "Calculator" })),
    ).rejects.toThrow();
    expect(requests).toEqual([]);
  });
});

describe("window tools", () => {
  it("lists windows with a typed request", async () => {
    const { ctx, call, requests } = setup([
      { ok: true, state: "listed", count: 1, windows: [
        { hwnd: 1, window_id: 1, title: "Calculator", pid: 2, process_name: "CalculatorApp.exe",
          executable: "C:\\Apps\\CalculatorApp.exe", create_time: 100 },
      ] },
    ]);
    const result = (await userComputerListWindows(ctx, call(USER_COMPUTER_WINDOW_LIST_TOOL, {}))) as Record<string, unknown>;
    expect(requests).toEqual([{ method: "windowList", botId: "bot-1", runId: "run-1" }]);
    expect(result).toMatchObject({ ok: true, count: 1 });
  });

  // Cross-platform contract: this is the exact response emitted by the Windows
  // Gateway (NativeExecutor.dispatch -> DeviceGateway._dispatch), mirrored in
  // deployment/contracts/window-list.response.json and its Python contract test.
  it("accepts the full Windows Gateway windowList response without reporting failure", async () => {
    const gatewayValue = {
      ok: true,
      name: "",
      state: "listed",
      windows: [
        { hwnd: 101, window_id: 101, title: "Calculator", pid: 2001,
          process_name: "CalculatorApp.exe", executable: "C:\\Apps\\CalculatorApp.exe",
          create_time: 1000.0 },
      ],
      count: 1,
    };
    const { ctx, call } = setup([gatewayValue]);
    const result = (await userComputerListWindows(ctx, call(USER_COMPUTER_WINDOW_LIST_TOOL, {}))) as Record<string, unknown>;
    expect(result.ok).toBe(true);
    expect(result.state).toBe("listed");
    expect(result.count).toBe(1);
    expect(result.windows).toEqual(gatewayValue.windows);
  });

  it("never sends a close action through windowManage", async () => {
    const { ctx, call, requests } = setup([]);
    const result = (await userComputerManageWindow(ctx, call(USER_COMPUTER_WINDOW_MANAGE_TOOL, {
      app: "Calculator", action: "close",
    }))) as Record<string, unknown>;
    expect(result.error).toBeTruthy();
    expect(requests).toEqual([]);
  });
});

describe("approval boundaries", () => {
  it("registers the new tools in computer mode", () => {
    for (const tool of [
      USER_COMPUTER_CLOSE_TOOL,
      USER_COMPUTER_WINDOW_LIST_TOOL,
      USER_COMPUTER_WINDOW_MANAGE_TOOL,
    ]) {
      expect(COMPUTER_MODE_TOOLS.has(tool)).toBe(true);
    }
  });

  it("keeps close out of the launch per-app set", () => {
    expect(USER_COMPUTER_APP_TOOLS.has(USER_COMPUTER_LAUNCH_TOOL)).toBe(true);
    expect(USER_COMPUTER_APP_TOOLS.has(USER_COMPUTER_CLOSE_TOOL)).toBe(false);
    expect(USER_COMPUTER_CLOSE_TOOLS.has(USER_COMPUTER_CLOSE_TOOL)).toBe(true);
    expect(USER_COMPUTER_TOOLS.has(USER_COMPUTER_CLOSE_TOOL)).toBe(true);
  });

  it("does not let a launch approval authorize a close", async () => {
    const { ctx, effects } = setup([]);
    effects.push({ kind: USER_COMPUTER_LAUNCH_TOOL, app: "Calculator" });
    expect(await userComputerGate(ctx, false, USER_COMPUTER_CLOSE_TOOL, { app: "Calculator" })).toBe("ask");
  });

  it("always asks for close, even after a dedicated close approval", async () => {
    const { ctx, effects } = setup([]);
    effects.push({ kind: USER_COMPUTER_CLOSE_TOOL, app: "Calculator" });
    expect(await userComputerGate(ctx, false, USER_COMPUTER_CLOSE_TOOL, { app: "Calculator" })).toBe("ask");
  });

  it("requires an observation approval for window listing", async () => {
    const { ctx } = setup([]);
    expect(await userComputerGate(ctx, false, USER_COMPUTER_WINDOW_LIST_TOOL, {})).toBe("ask");
  });
});

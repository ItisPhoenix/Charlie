import { describe, expect, it, vi } from "vitest";
import type { HostComputerRequest } from "./host-computer-protocol.js";
import type { RunContext } from "./run-context.js";
import type { ToolCall } from "./run-tool-gate.js";
import {
  USER_COMPUTER_APP_TOOLS,
  USER_COMPUTER_LAUNCH_TOOL,
  USER_COMPUTER_TOOLS,
  userComputerGate,
  userComputerLaunchApp,
} from "./run-tools-user-computer.js";
import type { UserDeviceGateway } from "./user-device-protocol.js";

const appResult = {
  ok: true,
  name: "Calculator",
  state: "focused",
  source: "visible-window",
  window_title: "Calculator",
  focus_verified: true,
};

function setup(
  connected: boolean,
  yielded: unknown[] | ((signal: AbortSignal) => AsyncIterable<unknown>) = [appResult],
) {
  const controller = new AbortController();
  const requests: HostComputerRequest[] = [];
  const deviceIds: (string | undefined)[] = [];
  const signals: AbortSignal[] = [];
  const gateway = {
    connected: async () =>
      connected ? { deviceId: "device-1", name: "Windows desktop", platform: "win32" } : null,
    pairedSince: async () => new Date(0),
    async *request<T>(
      _userId: string,
      request: HostComputerRequest,
      signal: AbortSignal,
      deviceId?: string,
    ) {
      requests.push(request);
      deviceIds.push(deviceId);
      signals.push(signal);
      if (typeof yielded === "function") {
        yield* yielded(signal) as AsyncIterable<T>;
      } else {
        for (const value of yielded) yield value as T;
      }
    },
  } as unknown as UserDeviceGateway;
  const ctx = {
    deps: { userDevices: gateway },
    bot: { id: "bot-1" },
    runId: "run-1",
    source: { userComputerOwner: "user-1" },
    context: { signal: controller.signal },
    secrets: [],
  } as unknown as RunContext;
  const call = (args: Record<string, unknown>) =>
    ({
      name: USER_COMPUTER_LAUNCH_TOOL,
      args,
      finish: async (result: unknown) => result,
    }) as unknown as ToolCall;
  return { ctx, call, requests, deviceIds, signals, controller };
}

describe("userComputerLaunchApp", () => {
  it("sends a typed appLaunch to the connected personal device", async () => {
    const { ctx, call, requests, deviceIds } = setup(true);
    const result = (await userComputerLaunchApp(ctx, call({ app: "Calculator" }))) as Record<
      string,
      unknown
    >;
    expect(requests).toEqual([
      { method: "appLaunch", app: "Calculator", botId: "bot-1", runId: "run-1" },
    ]);
    expect(deviceIds).toEqual(["device-1"]);
    expect(result).toMatchObject({ ok: true, app: "Calculator", state: "focused", focus_verified: true });
  });

  it.each(["C:\\Windows\\System32\\calc.exe", "../calc", "calc; whoami", "", "x".repeat(121)])(
    "refuses path-like or oversized label %s before any device request",
    async (app) => {
      const { ctx, call, requests } = setup(true);
      const result = (await userComputerLaunchApp(ctx, call({ app }))) as Record<string, unknown>;
      expect(result.error).toBeTruthy();
      expect(requests).toEqual([]);
    },
  );

  it("reports a disconnected or revoked device without sending a request", async () => {
    const { ctx, call, requests } = setup(false);
    const result = (await userComputerLaunchApp(ctx, call({ app: "Calculator" }))) as Record<
      string,
      unknown
    >;
    expect(String(result.error)).toContain("not connected");
    expect(requests).toEqual([]);
  });

  it("keeps an ambiguity refusal truthful with its candidates", async () => {
    const { ctx, call } = setup(true, [
      { ok: false, name: "Photos", state: "ambiguous", candidates: ["Photos"] },
    ]);
    const result = (await userComputerLaunchApp(ctx, call({ app: "Photos" }))) as Record<
      string,
      unknown
    >;
    expect(result).toMatchObject({ ok: false, state: "ambiguous", candidates: ["Photos"] });
  });

  it("propagates cancellation to the device request", async () => {
    const { ctx, call, controller, signals } = setup(
      true,
      async function* (signal) {
        await new Promise((resolve) => signal.addEventListener("abort", resolve, { once: true }));
        throw new Error("aborted");
      },
    );
    const pending = userComputerLaunchApp(ctx, call({ app: "Calculator" }));
    await vi.waitFor(() => expect(signals).toHaveLength(1));
    controller.abort();
    await expect(pending).rejects.toThrow();
  });

  it("is owner-gated and approved per app, not by shell standing consent", async () => {
    expect(USER_COMPUTER_TOOLS.has(USER_COMPUTER_LAUNCH_TOOL)).toBe(true);
    expect(USER_COMPUTER_APP_TOOLS.has(USER_COMPUTER_LAUNCH_TOOL)).toBe(true);
    const findMany = vi.fn(
      async (_args: { where: { kind: { in: string[] } } }) => [
        { id: "e1", kind: USER_COMPUTER_LAUNCH_TOOL, request: { app: "Calculator" } },
      ],
    );
    const ctx = {
      deps: {
        userDevices: { pairedSince: async () => new Date(0) },
        prisma: { externalEffect: { findMany } },
      },
      run: { spaceId: "space-1", userId: "user-1" },
    } as unknown as RunContext;
    await expect(
      userComputerGate(ctx, false, USER_COMPUTER_LAUNCH_TOOL, { app: "calculator" }),
    ).resolves.toBe("allow");
    const where = findMany.mock.calls[0]![0] as { where: { kind: { in: string[] } } };
    expect(where.where.kind.in).toContain(USER_COMPUTER_LAUNCH_TOOL);
  });
});

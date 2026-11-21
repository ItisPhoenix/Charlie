import path from "node:path";
import type { AgentToolExecutionResult, ProcessEvent } from "@rakazo/adapter-kit";
import { redactSecrets, sandboxCommandTimeoutMs } from "@rakazo/core";
import { z } from "zod";
import type { HostComputerEnvironment, HostComputerRequest } from "./host-computer-protocol.js";
import type {
  HostScreenAction,
  HostScreenActResult,
  HostScreenObservation,
} from "./host-screen.js";
import { HOST_SCREEN_MAX_ACTIONS, hostScreenAction } from "./host-screen.js";
import { nativeShellCommandArgv } from "./native-shell.js";
import type { RunContext } from "./run-context.js";
import type { ToolCall } from "./run-tool-gate.js";
import {
  isRunningShellCommand,
  observeShellCommand,
  SHELL_STILL_RUNNING_NOTICE,
} from "./shell-command-stream.js";
import {
  USER_COMPUTER_ACT_TOOL,
  USER_COMPUTER_APP_TOOLS,
  USER_COMPUTER_CLOSE_TOOL,
  USER_COMPUTER_CLOSE_TOOLS,
  USER_COMPUTER_LAUNCH_TOOL,
  USER_COMPUTER_OBSERVE_TOOL,
  USER_COMPUTER_READ_TOOLS,
  USER_COMPUTER_SCREEN_TOOLS,
  USER_COMPUTER_SHELL_TOOL,
  USER_COMPUTER_TOOLS,
  USER_COMPUTER_WINDOW_LIST_TOOL,
  USER_COMPUTER_WINDOW_MANAGE_TOOL,
  userComputerAppLabel,
  userComputerAppName,
} from "./user-computer-tools.js";

export {
  USER_COMPUTER_ACT_TOOL,
  USER_COMPUTER_APP_TOOLS,
  USER_COMPUTER_CLOSE_TOOL,
  USER_COMPUTER_CLOSE_TOOLS,
  USER_COMPUTER_LAUNCH_TOOL,
  USER_COMPUTER_OBSERVE_TOOL,
  USER_COMPUTER_READ_TOOLS,
  USER_COMPUTER_SCREEN_TOOLS,
  USER_COMPUTER_SHELL_TOOL,
  USER_COMPUTER_TOOLS,
  USER_COMPUTER_WINDOW_LIST_TOOL,
  USER_COMPUTER_WINDOW_MANAGE_TOOL,
  userComputerAppLabel,
  userComputerAppName,
};

/**
 * Routine app/window operations covered by persistent owner standing authority.
 * Screen and shell tools deliberately stay outside this set: their separate
 * approval boundaries are unchanged.
 */
const STANDING_AUTHORITY_TOOLS: Readonly<Record<string, string>> = {
  [USER_COMPUTER_CLOSE_TOOL]: "appClose",
  [USER_COMPUTER_LAUNCH_TOOL]: "appLaunch",
  [USER_COMPUTER_WINDOW_MANAGE_TOOL]: "windowManage",
  [USER_COMPUTER_WINDOW_LIST_TOOL]: "windowList",
};

/** Whether the run's owner has their desktop connected, or could connect one. */
export type UserComputerState = "connected" | "offline" | undefined;

const USER_COMPUTER_UNAVAILABLE =
  'The user\'s computer is not connected. If the task needs it, ask them to open the Rakazo desktop app and turn on "Let bots use this computer" in its settings.';

/**
 * Whose own computer this run may reach: the person whose message started it, when they own the
 * bot. Routines, webhooks, channels, other bots and other people's messages reach no one's.
 */
export function userComputerOwner(input: {
  trigger: string;
  sourceRole: string | undefined;
  messagingChannelRun: boolean;
  runUserId: string;
  botUserId: string;
}): string | undefined {
  if (input.trigger !== "user" && input.trigger !== "follow_up") return undefined;
  if (input.sourceRole !== "user" || input.messagingChannelRun) return undefined;
  return input.runUserId === input.botUserId ? input.runUserId : undefined;
}

/**
 * The user's own computer always asks a person first, in every approval mode and whatever the
 * rules allow, until they choose "Allow in this space"; a block still refuses it. These tools run
 * only in the user's own runs (see userComputerOwner), so any effect of them past "intended" in
 * this space traces back to that approval. Removing every paired computer ends it, so pairing again
 * asks again. Screen control is approved per app.
 */
export async function userComputerGate(
  ctx: RunContext,
  blocked: boolean,
  name: string,
  args: Record<string, unknown>,
): Promise<"deny" | "allow" | "ask"> {
  if (blocked) return "deny";
  const { deps, run } = ctx;
  const pairedSince = await deps.userDevices?.pairedSince(run.userId);
  if (!pairedSince) return "ask";
  const where = {
    spaceId: run.spaceId,
    status: { in: ["approved", "executing", "completed", "uncertain"] },
    createdAt: { gte: pairedSince },
    run: { userId: run.userId },
  };
  // Routine app/window operations use owner standing authority when the device
  // attests it. Deny rules were already applied above. Screen, shell and other
  // scopes keep their separate approvals; no effect or voice input grants here.
  const authorityOperation = STANDING_AUTHORITY_TOOLS[name];
  if (authorityOperation) {
    // The attestation was acquired over the authenticated device channel and
    // verified with enrolled keys, a verifier challenge, live revocation and a
    // durable replay guard. Recheck the device is still connected and is the
    // same one the authority was bound to.
    const connected = await connectedUserComputer(ctx);
    const verified = connected ? await ctx.trust?.loadVerifiedWindowsAuthority?.() ?? null : null;
    if (
      connected &&
      verified &&
      verified.deviceId === connected.deviceId &&
      verified.operations.includes(authorityOperation)
    )
      return "allow";
    // Close has no other authorization path. Other routine tools keep their
    // existing prior-effect path when standing authority is absent.
    if (USER_COMPUTER_CLOSE_TOOLS.has(name)) return "ask";
  }
  // Listing windows is a read. Require a prior observation approval, never shell consent.
  if (name === USER_COMPUTER_WINDOW_LIST_TOOL) {
    const allowed = await deps.prisma.externalEffect.findFirst({
      where: { ...where, kind: { in: [...USER_COMPUTER_READ_TOOLS] } },
      select: { id: true },
    });
    return allowed ? "allow" : "ask";
  }
  const perApp = USER_COMPUTER_SCREEN_TOOLS.has(name) || USER_COMPUTER_APP_TOOLS.has(name);
  if (!perApp) {
    const allowed = await deps.prisma.externalEffect.findFirst({
      where: { ...where, kind: USER_COMPUTER_SHELL_TOOL },
      select: { id: true },
    });
    return allowed ? "allow" : "ask";
  }
  const app = userComputerAppName(args.app).toLowerCase();
  if (!app) return "ask";
  // Every screen action records an effect, so page through them rather than cap the search.
  let cursor: string | undefined;
  for (;;) {
    const page = await deps.prisma.externalEffect.findMany({
      where: {
        ...where,
        kind: { in: [...USER_COMPUTER_SCREEN_TOOLS, ...USER_COMPUTER_APP_TOOLS] },
      },
      select: { id: true, request: true },
      orderBy: [{ createdAt: "desc" }, { id: "desc" }],
      take: SCREEN_APPROVAL_PAGE,
      ...(cursor ? { cursor: { id: cursor }, skip: 1 } : {}),
    });
    if (
      page.some(
        (effect) =>
          userComputerAppName((effect.request as { app?: unknown } | null)?.app).toLowerCase() ===
          app,
      )
    )
      return "allow";
    if (page.length < SCREEN_APPROVAL_PAGE) return "ask";
    cursor = page.at(-1)!.id;
  }
}

const SCREEN_APPROVAL_PAGE = 200;

/** The working directory on the user's computer: their home or a folder inside it. */
export function userComputerCwd(environment: HostComputerEnvironment, cwd: unknown): string {
  const paths = environment.platform === "win32" ? path.win32 : path.posix;
  const requested = typeof cwd === "string" ? cwd.trim() : "";
  if (!requested || requested === "~") return environment.home;
  const expanded = /^~[\\/]/.test(requested)
    ? paths.join(environment.home, requested.slice(2))
    : requested;
  const resolved = paths.resolve(environment.home, expanded);
  const relative = paths.relative(environment.home, resolved);
  if (relative === ".." || relative.startsWith(`..${paths.sep}`) || paths.isAbsolute(relative))
    throw new Error("cwd must be inside the user's home folder; cd elsewhere within the command");
  return resolved;
}

async function lastValue<T>(values: AsyncIterable<T>): Promise<T> {
  let result: { value: T } | undefined;
  for await (const value of values) result = { value };
  if (!result) throw new Error("no response");
  return result.value;
}

/** Checked again at execution: the desktop can disconnect or be revoked after the offer. */
async function connectedUserComputer(ctx: RunContext) {
  const owner = ctx.source?.userComputerOwner;
  const devices = ctx.deps.userDevices;
  const device = owner && devices ? await devices.connected(owner).catch(() => null) : null;
  return owner && devices && device ? { owner, devices, deviceId: device.deviceId } : undefined;
}

export async function userComputerShell(ctx: RunContext, call: ToolCall) {
  const { bot, runId } = ctx;
  const connected = await connectedUserComputer(ctx);
  if (!connected) return call.finish({ error: USER_COMPUTER_UNAVAILABLE });
  const { owner, devices, deviceId } = connected;
  const { signal } = ctx.context;
  const command = String(call.args.command ?? "");
  try {
    // The device only executes for a provisioned bot; provisioning is idempotent.
    await lastValue(
      devices.request(owner, { method: "provision", botId: bot.id, runId }, signal, deviceId),
    );
    const environment = await lastValue(
      devices.request<HostComputerEnvironment>(
        owner,
        { method: "environment", botId: bot.id, runId },
        signal,
        deviceId,
      ),
    );
    const observed = await observeShellCommand(
      devices.request<ProcessEvent>(
        owner,
        {
          method: "execute",
          botId: bot.id,
          runId,
          command: {
            argv: nativeShellCommandArgv(command, environment),
            cwd: userComputerCwd(environment, call.args.cwd),
            timeoutMs: sandboxCommandTimeoutMs(),
          },
        },
        signal,
        deviceId,
      ),
      { secrets: ctx.secrets },
    );
    if (!observed.completion) return call.finish(observed.result);
    void observed.completion.catch(() => undefined);
    const returned = await call.finish({ ...observed.result, notice: SHELL_STILL_RUNNING_NOTICE });
    if (isRunningShellCommand(returned)) call.observer?.onShellStillRunning?.(observed.completion);
    return returned;
  } catch (error) {
    if (signal.aborted) throw error;
    const reason = redactSecrets(
      error instanceof Error ? error.message : "command failed",
      ctx.secrets,
    );
    return call.finish({ error: `The user's computer did not finish the command: ${reason}` });
  }
}

const screenActions = z.array(hostScreenAction).min(1).max(HOST_SCREEN_MAX_ACTIONS);

export function userComputerObserve(ctx: RunContext, call: ToolCall) {
  const query = typeof call.args.query === "string" ? call.args.query.trim() : "";
  return userComputerScreen(ctx, call, {
    method: "screenObserve",
    app: userComputerAppName(call.args.app),
    ...(query ? { query } : {}),
  });
}

export function userComputerAct(ctx: RunContext, call: ToolCall) {
  const actions = screenActions.safeParse(call.args.actions);
  if (!actions.success) {
    const issue = actions.error.issues[0];
    const where = issue?.path.length ? `actions.${issue.path.join(".")}: ` : "actions: ";
    return call.finish({ error: `${where}${issue?.message ?? "invalid"}` });
  }
  return userComputerScreen(ctx, call, {
    method: "screenAct",
    app: userComputerAppName(call.args.app),
    actions: actions.data,
  });
}

type AppControlResult = {
  ok: boolean;
  name: string;
  state: string;
  source?: string;
  window_title?: string;
  focus_verified?: boolean;
  candidates?: string[];
  error?: string;
};

/** Open one named app on the owner's own Windows computer and confirm the foreground. */
export async function userComputerLaunchApp(ctx: RunContext, call: ToolCall) {
  const app = userComputerAppLabel(call.args.app);
  if (!app)
    return call.finish({ error: "app must be a plain app name, not a path or command text." });
  const connected = await connectedUserComputer(ctx);
  if (!connected) return call.finish({ error: USER_COMPUTER_UNAVAILABLE });
  const { owner, devices, deviceId } = connected;
  const { signal } = ctx.context;
  try {
    const value = await lastValue(
      devices.request<AppControlResult>(
        owner,
        { method: "appLaunch", app, botId: ctx.bot.id, runId: ctx.runId },
        signal,
        deviceId,
      ),
    );
    if (!value || typeof value !== "object")
      return call.finish({ error: "Your computer returned an invalid app-launch result." });
    return call.finish({
      ok: Boolean(value.ok),
      app: value.name || app,
      state: value.state || "unknown",
      ...(value.focus_verified === undefined ? {} : { focus_verified: value.focus_verified }),
      ...(value.candidates?.length ? { candidates: value.candidates } : {}),
      ...(value.error ? { error: redactSecrets(value.error, ctx.secrets) } : {}),
    });
  } catch (error) {
    if (signal.aborted) throw error;
    const reason = redactSecrets(
      error instanceof Error ? error.message : "app launch failed",
      ctx.secrets,
    );
    return call.finish({ error: `The user's computer did not launch the app: ${reason}` });
  }
}

type WindowIdentity = {
  hwnd: number;
  window_id: number;
  title: string;
  pid: number;
  process_name: string;
  executable: string;
  create_time: number;
};

type WindowListResult = {
  ok: boolean;
  name: string;
  state: string;
  windows: WindowIdentity[];
  count: number;
};

type WindowRequestFields =
  | { method: "appClose"; app: string }
  | { method: "windowList" }
  | { method: "windowManage"; app: string; action: "minimize" | "maximize" | "restore" };

/** Send one typed window request through the same preferred-device path as app control. */
async function userComputerWindowRequest<T>(
  ctx: RunContext,
  call: ToolCall,
  request: WindowRequestFields,
): Promise<{ value: T | undefined; aborted: boolean }> {
  const connected = await connectedUserComputer(ctx);
  if (!connected) return { value: undefined, aborted: false };
  const { owner, devices, deviceId } = connected;
  const { signal } = ctx.context;
  try {
    const value = await lastValue(
      devices.request<T>(
        owner,
        { ...request, botId: ctx.bot.id, runId: ctx.runId },
        signal,
        deviceId,
      ),
    );
    return { value, aborted: false };
  } catch (error) {
    if (signal.aborted) return { value: undefined, aborted: true };
    throw error;
  }
}

/** Close one named app on the owner's Windows computer, verifying the exact window. */
export async function userComputerCloseApp(ctx: RunContext, call: ToolCall) {
  const app = userComputerAppLabel(call.args.app);
  if (!app)
    return call.finish({ error: "app must be a plain app name, not a path or command text." });
  const connected = await connectedUserComputer(ctx);
  if (!connected) return call.finish({ error: USER_COMPUTER_UNAVAILABLE });
  const { value, aborted } = await userComputerWindowRequest<AppControlResult>(ctx, call, {
    method: "appClose",
    app,
  });
  if (aborted) throw new Error("close cancelled");
  if (!value || typeof value !== "object")
    return call.finish({ error: "Your computer returned an invalid app-close result." });
  // A blocked close must never be reported as success.
  const blocked = value.state === "blocked";
  return call.finish({
    ok: Boolean(value.ok) && !blocked,
    app: value.name || app,
    state: value.state || "unknown",
    ...(blocked ? { error: "Close blocked by an unsaved-work dialog; nothing was dismissed." } : {}),
    ...(value.state === "ambiguous" && value.candidates?.length
      ? { candidates: value.candidates, error: "More than one window matched; nothing was closed." }
      : {}),
    ...(value.state === "stale" ? { error: "The window identity changed; nothing was closed." } : {}),
    ...(value.window_title ? { window_title: value.window_title } : {}),
    ...(value.error && !blocked ? { error: redactSecrets(value.error, ctx.secrets) } : {}),
  });
}

/** List visible windows with verified identity; read-only. */
export async function userComputerListWindows(ctx: RunContext, call: ToolCall) {
  const { value } = await userComputerWindowRequest<WindowListResult>(ctx, call, {
    method: "windowList",
  });
  if (!value || typeof value !== "object" || !Array.isArray(value.windows))
    return call.finish({ error: "Your computer returned an invalid window list." });
  return call.finish({
    ok: Boolean(value.ok),
    state: value.state || "listed",
    windows: value.windows.slice(0, 32),
    count: value.count ?? value.windows.length,
  });
}

/** Minimize, maximize or restore one verified window. Never closes an app. */
export async function userComputerManageWindow(ctx: RunContext, call: ToolCall) {
  const app = userComputerAppLabel(call.args.app);
  if (!app)
    return call.finish({ error: "app must be a plain app name, not a path or command text." });
  const action = call.args.action;
  if (action !== "minimize" && action !== "maximize" && action !== "restore")
    return call.finish({ error: "action must be minimize, maximize or restore." });
  const connected = await connectedUserComputer(ctx);
  if (!connected) return call.finish({ error: USER_COMPUTER_UNAVAILABLE });
  const { value, aborted } = await userComputerWindowRequest<AppControlResult>(ctx, call, {
    method: "windowManage",
    app,
    action,
  });
  if (aborted) throw new Error("window action cancelled");
  if (!value || typeof value !== "object")
    return call.finish({ error: "Your computer returned an invalid window result." });
  return call.finish({
    ok: Boolean(value.ok),
    app: value.name || app,
    state: value.state || "unknown",
    ...(value.candidates?.length ? { candidates: value.candidates } : {}),
    ...(value.error ? { error: redactSecrets(value.error, ctx.secrets) } : {}),
  });
}

type ScreenRequest =
  | { method: "screenObserve"; app: string; query?: string }
  | { method: "screenAct"; app: string; actions: HostScreenAction[] };

/** The device gets the app name the approval card showed, never the raw argument. */
async function userComputerScreen(ctx: RunContext, call: ToolCall, request: ScreenRequest) {
  if (!request.app) return call.finish({ error: "app must name an app on the user's computer." });
  const connected = await connectedUserComputer(ctx);
  if (!connected) return call.finish({ error: USER_COMPUTER_UNAVAILABLE });
  const { owner, devices, deviceId } = connected;
  const { signal } = ctx.context;
  try {
    const value = await lastValue(
      devices.request<HostScreenObservation | HostScreenActResult>(
        owner,
        { ...request, botId: ctx.bot.id, runId: ctx.runId },
        signal,
        deviceId,
      ),
    );
    if (request.method === "screenObserve")
      return call.finish(screenToolResult(ctx, value as HostScreenObservation, "observed"));
    const acted = value as HostScreenActResult;
    const total = request.actions.length;
    const note = `completed ${acted.completed} of ${total} action${total === 1 ? "" : "s"}${
      acted.error ? `; stopped: ${redactSecrets(acted.error, ctx.secrets)}` : ""
    }`;
    return call.finish(
      acted.observation
        ? screenToolResult(ctx, acted.observation, note)
        : { completed: acted.completed, ...(acted.error ? { error: note } : {}) },
    );
  } catch (error) {
    if (signal.aborted) throw error;
    const reason = redactSecrets(
      error instanceof Error ? error.message : "screen control failed",
      ctx.secrets,
    );
    return call.finish({ error: `The user's computer did not finish: ${reason}` });
  }
}

/** Only the window's name and size are stored; the rows and screenshot reach the model alone. */
function screenToolResult(
  ctx: RunContext,
  observation: HostScreenObservation,
  note: string,
): AgentToolExecutionResult {
  const image = ctx.computer.acceptsImages ? observation.image : undefined;
  const details = {
    app: observation.app,
    ...(observation.title ? { title: redactSecrets(observation.title, ctx.secrets) } : {}),
    ...(image ? { width: image.width, height: image.height } : {}),
  };
  return {
    kind: "agent_tool_result",
    content: [
      {
        type: "text",
        text: `${note}\n${JSON.stringify(details)}\n${redactSecrets(observation.tree, ctx.secrets)}`,
      },
      ...(image ? [{ type: "image" as const, data: image.data, mimeType: image.mimeType }] : []),
    ],
    details,
  };
}

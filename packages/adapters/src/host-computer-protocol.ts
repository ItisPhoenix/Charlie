import { boundedSandboxCommandTimeoutMs } from "@rakazo/core";
import { z } from "zod";
import { hostScreenMethods } from "./host-screen.js";

export const HOST_COMPUTER_MAX_BYTES = 12 * 1024 * 1024;
export const HOST_COMPUTER_MAX_FILE_BYTES = 8 * 1024 * 1024;
const file = z.object({
  path: z.string().max(4096),
  content: z.string().max(HOST_COMPUTER_MAX_BYTES),
  executable: z.boolean().optional(),
});
const command = z.object({
  argv: z
    .array(z.string().max(1024 * 1024))
    .min(1)
    .max(1024),
  cwd: z.string().max(4096).optional(),
  env: z.record(z.string(), z.string()).optional(),
  unsetEnv: z.array(z.string()).optional(),
  timeoutMs: z.number().int().positive().optional(),
});
const directories = z.discriminatedUnion("action", [
  z.object({ action: z.literal("ensure"), paths: z.array(z.string().max(4096)).max(256) }),
  z.object({ action: z.literal("list") }),
  z.object({
    action: z.literal("remove"),
    parent: z.enum(["bots", ".browser-profiles"]),
    names: z.array(z.string().max(256)).max(256),
  }),
]);
const base = { botId: z.string().min(1).max(256), runId: z.string().min(1).max(256).optional() };
// Signed, single-use revocation directive carried by the authenticated paired
// device transport. The envelope is mandatory: there is no unsigned fallback.
const authorityRevocation = z.object({
  ...base,
  method: z.literal("authorityRevocation"),
  envelope: z.string().min(16).max(16 * 1024).regex(/^[A-Za-z0-9_-]+$/),
  eventId: z.string().min(1).max(128).regex(/^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/),
  authorityId: z.string().min(1).max(128).regex(/^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/),
  activationTxn: z.string().min(1).max(128).regex(/^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/),
  userId: z.string().min(1).max(128).regex(/^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/),
  spaceId: z.string().min(1).max(128).regex(/^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/),
  deviceId: z.string().min(1).max(128).regex(/^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/),
  pairingId: z.string().min(1).max(128).regex(/^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/),
  scopes: z.array(z.string().min(1).max(256).regex(/^[A-Za-z0-9_.:@-]{1,256}$/)).min(1).max(64),
  origin: z.enum(["ubuntu", "windows"]),
  nonce: z.string().min(16).max(128).regex(/^[A-Za-z0-9_-]+$/),
  issuedAt: z.number().int().nonnegative(),
  expiresAt: z.number().int().positive(),
});
// A bare app label, never a path or command text. Mirrors the Windows helper's validator.
const appLabel = z
  .string()
  .min(1)
  .max(120)
  .regex(/^[A-Za-z0-9][A-Za-z0-9 .&'_+-]{0,119}$/, "app label contains disallowed characters");
export const hostComputerRequest = z.discriminatedUnion("method", [
  z.object({
    ...base,
    method: z.enum([
      "provision",
      "prepare",
      "isRunning",
      "exportWorkspace",
      "snapshot",
      "stop",
      "destroy",
      "environment",
    ]),
  }),
  // Read-only: returns the device's signed standing-authority attestation,
  // bound to a fresh verifier-issued challenge. The device never chooses it.
  z.object({
    ...base,
    method: z.literal("computerControlAuthority"),
    challenge: z.string().min(16).max(128).regex(/^[A-Za-z0-9_-]+$/),
  }),
  z.object({ ...base, method: z.literal("execute"), command }),
  z.object({ ...base, method: z.literal("workspaceDirectories"), directories }),
  z.object({
    ...base,
    method: z.literal("cancelRunWork"),
    targetRunId: z.string().min(1).max(256),
  }),
  z.object({ ...base, method: z.literal("listFiles"), path: z.string().max(4096) }),
  z.object({
    ...base,
    method: z.literal("readFile"),
    path: z.string().max(4096),
    maxBytes: z.number().int().positive().max(HOST_COMPUTER_MAX_FILE_BYTES).optional(),
  }),
  z.object({ ...base, method: z.literal("writeFile"), file }),
  z.object({
    ...base,
    method: z.enum(["appDiscover", "appLaunch", "appFocus", "appVerify", "appClose"]),
    app: appLabel,
  }),
  z.object({ ...base, method: z.literal("windowList") }),
  z.object({
    ...base,
    method: z.literal("windowManage"),
    app: appLabel,
    action: z.enum(["minimize", "maximize", "restore"]),
  }),
  z.object({ ...base, method: z.literal("screenObserve"), ...hostScreenMethods.screenObserve }),
  z.object({ ...base, method: z.literal("screenAct"), ...hostScreenMethods.screenAct }),
  authorityRevocation,
]);
export type HostComputerRequest = z.infer<typeof hostComputerRequest>;

/**
 * Standing computerControl authority as attested by the authenticated device.
 * ubuntu never supplies identity to this method: the owner and device values
 * are asserted by Windows from its own protected pairing/policy state and are
 * checked here against the run owner and the connected device.
 */
export const computerControlAuthorityResult = z.discriminatedUnion("active", [
  z.object({
    active: z.literal(true),
    authorityId: z.string().min(1).max(128),
    version: z.literal(1),
    owner: z.string().min(1).max(256),
    deviceId: z.string().min(1).max(128),
    grantedBy: z.string().min(1).max(256),
    grantedAt: z.number().int().nonnegative(),
    operations: z.array(z.string().min(1).max(64)).max(32),
  }),
  z.object({ active: z.literal(false) }),
]);
export type ComputerControlAuthority = z.infer<typeof computerControlAuthorityResult>;

export interface HostComputerEnvironment {
  platform: string;
  home: string;
  shell: string;
}
export type HostComputerFrame<T> =
  | { value: T }
  | { done: true }
  | { error: string }
  | { heartbeat: true };

/** Leave time for the command timeout event and final response to cross the bridge. */
export function hostComputerDeadlineMs(request: HostComputerRequest) {
  if (request.method === "authorityRevocation") return 30_000;
  if (request.method === "execute")
    return boundedSandboxCommandTimeoutMs(request.command.timeoutMs) + 30_000;
  if (request.method.startsWith("screen") || request.method.startsWith("app") ||
      request.method.startsWith("window"))
    return 2 * 60_000;
  return 10 * 60_000;
}

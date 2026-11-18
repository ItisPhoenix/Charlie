// Tool names and the app label the approval card shows. Kept free of Node imports: the web
// approval-card fixture loads approval-ask.ts in the browser.
export const USER_COMPUTER_SHELL_TOOL = "user_computer_shell";
export const USER_COMPUTER_OBSERVE_TOOL = "user_computer_observe";
export const USER_COMPUTER_ACT_TOOL = "user_computer_act";
export const USER_COMPUTER_LAUNCH_TOOL = "user_computer_launch_app";
/** Both look at or drive one app, so one approval covers that app for the chat. */
export const USER_COMPUTER_SCREEN_TOOLS: ReadonlySet<string> = new Set([
  USER_COMPUTER_OBSERVE_TOOL,
  USER_COMPUTER_ACT_TOOL,
]);
/** Launching names one app too, so it shares the per-app approval, not shell standing consent. */
export const USER_COMPUTER_APP_TOOLS: ReadonlySet<string> = new Set([USER_COMPUTER_LAUNCH_TOOL]);
export const USER_COMPUTER_TOOLS: ReadonlySet<string> = new Set([
  USER_COMPUTER_SHELL_TOOL,
  ...USER_COMPUTER_SCREEN_TOOLS,
  ...USER_COMPUTER_APP_TOOLS,
]);

/** The app a screen call names, as its approval card shows it and later calls match it. */
export function userComputerAppName(value: unknown): string {
  return String(value ?? "")
    .replaceAll(/[^\p{L}\p{N} .&'+-]/gu, "")
    .replaceAll(/\s+/g, " ")
    .trim()
    .slice(0, 60);
}

/** A bare app label only: no path, separator, shell text or overlong value. */
export function userComputerAppLabel(value: unknown): string {
  const raw = typeof value === "string" ? value.trim() : "";
  if (!raw || raw.length > 120) return "";
  if (/[\\/;`$<>!\r\n\u0000]/.test(raw)) return "";
  const label = userComputerAppName(raw);
  return /^[A-Za-z0-9][A-Za-z0-9 .&'+-]{0,119}$/.test(label) ? label : "";
}

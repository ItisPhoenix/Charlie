/** Beside the cursor, or at the notch. */
export type Place = "cursor" | "notch";
type Theme = "dark" | "light" | "system";
/** Closed island style: the classic clock or the thin minimized line. */
export type ClosedStyle = "clock" | "line";
/** Legacy saved closed styles: the old small pill becomes the clock, mini/minimized becomes the line. */
export function normalizeClosedStyle(value: unknown): ClosedStyle {
  const key = typeof value === "string" ? value.trim().toLowerCase() : "";
  return key === "line" || key === "mini" || key === "minimized" ? "line" : "clock";
}
export type UiPrefs = { captions: Place; chat: Place; trail: boolean; rewind: boolean; theme: Theme; closedStyle: ClosedStyle; expandPlayer: boolean; ambientArt: boolean; debugBoxes: boolean; glassNotch: boolean; livePillPos: [number, number] | null; listeningStopped: boolean; showInRecordings: boolean };
export const DEFAULT_PREFS: UiPrefs = { captions: "cursor", chat: "cursor", trail: true, rewind: true, theme: "dark", closedStyle: "clock", expandPlayer: false, ambientArt: true, debugBoxes: false, glassNotch: false, livePillPos: null, listeningStopped: false, showInRecordings: false };

/** What the notch shows; the overlay that owns the turn sends it as Charlie listens, looks, speaks and acts. "hand" is control handed back to the user. */
export type ListenStyle = "hold" | "wake" | "always";
export type NotchState =
  | { kind: "idle" }
  | { kind: "listen"; continuous?: boolean; paused?: boolean; output?: string; audio_output?: string; style?: ListenStyle; cloud_audio?: boolean; screen_paused?: boolean }
  | { kind: "status"; caption: string; error?: boolean; retry_in_s?: number; reconnecting?: boolean; connecting?: boolean; output?: string; audio_output?: string; style?: ListenStyle; cloud_audio?: boolean; screen_paused?: boolean }
  | { kind: "think" }
  | { kind: "speak"; caption: string; output?: string; audio_output?: string }
  | { kind: "act"; caption: string; sub?: string; progress?: string; step?: number; total?: number; output?: string; audio_output?: string }
  | { kind: "hand"; caption: string; resume?: boolean; collapsed?: boolean }
  | { kind: "ask"; caption: string }
  | { kind: "paused"; caption?: string }
  | { kind: "reconnecting"; seconds?: number; caption?: string };
/** A state as an overlay sends it, with the overlay's label so a late "idle" from a monitor that lost the turn is ignored. */
export type NotchMessage = NotchState & { from: string };
export type Size = { width: number; height: number };

/** The window size while the shape animates: room for both the old and new shape, so nothing is clipped. */
export function windowDuring(window: Size, next: Size): Size {
  return { width: Math.max(window.width, next.width), height: Math.max(window.height, next.height) };
}

/** Which overlay owns the notch after a message: any active state claims it; only the owner can set it idle. */
export function acceptMessage(owner: string | null, message: NotchMessage): { accept: boolean; owner: string | null } {
  if (message.kind !== "idle") return { accept: true, owner: message.from };
  return owner === null || owner === message.from ? { accept: true, owner: null } : { accept: false, owner };
}

export const PILL_HEIGHT = 36;
/** Shoulder cut-outs beside hanging panels and the notch. */
/** Width of each curved shoulder (matches the island's). */
export const SHOULDER = 20;
export const CLOSED_NOTCH_SIZE: Size = { width: 176, height: 36 };
const PAUSED_SIZE: Size = { width: 240, height: 36 };
export const REWIND_CARD_HEIGHT = 96;
/** Floating always-listening controls: room for Pause/Resume and Stop beside the mic and screen buttons. */
export const LIVE_PILL_WIDTH = 300;

/** The OS window around a shape: the shape plus its shoulders and nothing else, so no transparent margin takes clicks. */
export function notchWindowSize(shape: Size): Size {
  return { width: shape.width + SHOULDER * 2, height: shape.height };
}

/** The island's hit rect already covers its shoulders, so the window is exactly that rect; a hidden island keeps no window that takes clicks. */
export function islandWindowSize(rect: Size | null): Size {
  return rect ? { width: rect.width, height: rect.height } : { width: 1, height: 1 };
}

/** True when the payload is active always listening (Gemini Live or a local/wake loop). */
export function isAlwaysListening(state: NotchState): boolean {
  if (state.kind !== "listen" || state.continuous !== true) return false;
  return state.style === "always" || state.style === "wake" || state.style === undefined;
}

/** Where a state is shown: the floating pill owns listening states/status while visible, everything else stays on the notch. */
type StateTarget = "pill" | "notch";

/** True when a state is a listening-session status/error from Gemini Live or the local loop. */
export function isListeningStatus(state: NotchState & { from?: string }): boolean {
  if (state.kind === "reconnecting") return state.from === undefined || state.from === "live" || state.from === "listen";
  if (state.kind !== "status") return false;
  if (state.from === "live" || state.from === "listen") return true;
  if (state.from !== undefined) return false;
  return state.reconnecting === true || state.retry_in_s !== undefined || state.caption.startsWith("Gemini Live:") || state.caption.startsWith("Listening unavailable:");
}

/** Pure: listening-session states/status go to the floating pill while it is visible, otherwise to the notch. */
export function stateTarget(state: NotchState & { from?: string }, pillVisible: boolean): StateTarget {
  if (!pillVisible) return "notch";
  return isAlwaysListening(state) || isListeningStatus(state) ? "pill" : "notch";
}

/** The floating notch pill takes the notch for Settings, Rewind and every active state except always listening, which leaves the island reachable. Listening status/errors stay off the notch while the floating pill owns them. */
export function notchPillShown(state: NotchState & { from?: string }, settingsOpen: boolean, rewindOpen: boolean, pillVisible = false): boolean {
  if (settingsOpen || rewindOpen) return true;
  if (isAlwaysListening(state)) return false;
  if (pillVisible && isListeningStatus(state)) return false;
  return state.kind !== "idle";
}

/** The island is visible whenever the floating notch pill does not take the notch. */
export function islandVisible(state: NotchState & { from?: string }, settingsOpen: boolean, rewindOpen: boolean, pillVisible = false): boolean {
  return !notchPillShown(state, settingsOpen, rewindOpen, pillVisible);
}

/** True when a speak/listen/status payload is accompanied by an audio output label. */
export function outputLabel(state: NotchState): string | undefined {
  return state.kind === "idle" || state.kind === "think" || state.kind === "hand" || state.kind === "ask" || state.kind === "paused" || state.kind === "reconnecting"
    ? undefined
    : state.output ?? state.audio_output;
}

/** The pill's width in Ink: fixed per state so controls never squeeze a label. */
export function pillWidth(state: NotchState, captions: Place, _live = false): number {
  switch (state.kind) {
    case "think":
      return 220;
    case "act":
      return 320;
    case "speak":
      return captions === "notch" && state.caption ? 380 : 208;
    case "status":
      return isReconnectingStatus(state) ? 290 : 360;
    case "reconnecting":
      return 290;
    case "paused":
      return PAUSED_SIZE.width;
    case "ask":
      return HAND_SIZE.width;
    case "hand":
      return state.collapsed ? HAND_COLLAPSED_SIZE.width : HAND_SIZE.width;
    case "listen":
      return isAlwaysListening(state) ? LIVE_PILL_WIDTH : 208;
    default:
      return 208;
  }
}

/** Pill caption naming the active listening style. */
export function listenCaption(style?: ListenStyle): string {
  if (style === "hold") return "Hold Ctrl+Alt";
  if (style === "wake") return 'Say "Hey Charlie"';
  return "Listening";
}

/** The line the open island shows for each listening style. */
export function listenLine(style?: ListenStyle): string {
  if (style === "hold") return "Hold Ctrl+Alt to talk";
  if (style === "always") return "Always listening";
  return 'Listening for "Hey Charlie"';
}

/** Short tag shown when microphone audio leaves the PC to Gemini Live. */
export function cloudAudioTag(cloudAudio?: boolean): string {
  return cloudAudio ? "To Gemini" : "";
}

/** Readable output label for the pill's aria/title, e.g. "Earphones" or "Speakers". */
export function withOutputLabel(base: string, output?: string): string {
  return output ? `${base} · Output: ${output}` : base;
}

/** Readable aria label that also names where audio goes when it leaves the PC. */
export function withCloudAudioLabel(base: string, cloudAudio?: boolean): string {
  return cloudAudio ? `${base} · To Gemini` : base;
}

/** Label and aria for the live pill's screen sharing pause/resume control. */
export function screenControl(paused: boolean): { label: string; aria: string } {
  return paused ? { label: "Screen on", aria: "Resume screen sharing" } : { label: "Screen off", aria: "Pause screen sharing" };
}

/** Label, aria and pressed state for the live pill's microphone pause/resume control. */
export function micControl(paused: boolean): { label: string; aria: string; pressed: boolean } {
  const label = paused ? "Resume the microphone" : "Pause the microphone";
  return { label, aria: label, pressed: paused };
}

/** Pill states whose face opens Settings when a click misses every control; hand and rewind keep their own actions. */
export function pillOpensSettings(kind: NotchState["kind"]): boolean {
  return kind === "listen" || kind === "speak" || kind === "think" || kind === "act" || kind === "status" || kind === "paused" || kind === "reconnecting";
}

/** Realtime pill controls stay hidden while Settings or Rewind owns the notch, so they never float over another panel. */
export function showsLiveControls(liveSession: boolean, settingsOpen: boolean, rewindOpen: boolean, kind: NotchState["kind"]): boolean {
  const liveState = kind === "listen" || kind === "speak" || kind === "think" || kind === "act";
  return liveSession && !settingsOpen && !rewindOpen && liveState;
}

/** The hand-back: grows for 3 s, then returns to idle (resume/paused) or collapses to a small amber pill (hard stop). */
export const HAND_SIZE = { width: 420, height: 86 };
export const HAND_COLLAPSED_SIZE = { width: 176, height: PILL_HEIGHT };
export const HAND_MS = 3000;
export const PAUSED_MS = 3000;

/** What clicking a hand-back pill does: resume paused steps, or dismiss a hard stop. */
export function handClick(state: NotchState): "resume" | "dismiss" | null {
  if (state.kind !== "hand") return null;
  return state.resume ? "resume" : "dismiss";
}

/** Whether an open question stays on the pill: listening and speech go on around it, and only a new act, a hand-back or its end replaces it. */
export function questionStays(state: NotchState, next: NotchState["kind"]): boolean {
  return state.kind === "ask" && next !== "ask" && next !== "act" && next !== "hand";
}

/** How long a hand-back or paused state shows before timing out; collapsed hard stops stay until dismissed. */
export function handLifetime(state: NotchState): number | null {
  if (state.kind === "paused") return PAUSED_MS;
  if (state.kind === "hand") return state.collapsed ? null : HAND_MS;
  return null;
}

/** Next notch state when the 3 s status timer fires. */
export function afterHandTimeout(state: NotchState): NotchState | null {
  if (state.kind === "paused") return { kind: "idle" };
  if (state.kind === "hand" && !state.collapsed) {
    return state.resume ? { kind: "idle" } : { ...state, collapsed: true };
  }
  return null;
}

/** How long one sentence takes to glide through the pill, roughly at speaking pace. */
export function tickerMs(text: string): number {
  return Math.round(2500 + text.length * 70);
}

/** True when a status payload is the Gemini Live reconnect countdown. */
export function isReconnectingStatus(state: NotchState): boolean {
  if (state.kind === "reconnecting") return true;
  if (state.kind !== "status") return false;
  return state.reconnecting === true || state.retry_in_s !== undefined || state.caption.startsWith("Gemini Live: reconnecting");
}

/** Reconnect caption in the exact design wording. */
export function reconnectCaption(seconds = 3): string {
  return `Gemini Live: reconnecting in ${seconds} s`;
}

/** A status or reconnecting payload rendered by the floating pill's status row. */
export type LiveStatusState = Extract<NotchState, { kind: "status" | "reconnecting" }>;
type ListeningStatusTone = "retrying" | "failed";
interface ListeningStatusSummary {
  /** Amber while connecting/retrying, red for a failure. */
  tone: ListeningStatusTone;
  /** One-line text shown in the pill; the full reason stays in `full`. */
  short: string;
  /** Complete reason shown on hover/tap and in the aria label. */
  full: string;
}

function shortStatusText(caption: string): string {
  const text = caption.replace(/^Gemini Live:\s*/i, "").replace(/^Listening unavailable:\s*/i, "").trim();
  const lower = text.toLowerCase();
  if (lower.includes("send timed out")) return "Send timed out";
  if (lower.includes("offline")) return "Offline";
  if (lower.includes("microphone")) return "Microphone unavailable";
  if (lower.includes("key") && (lower.includes("reject") || lower.includes("invalid") || lower.includes("not valid") || lower.includes("refused"))) return "Key rejected";
  if (lower.includes("refused")) return "Gemini Live refused";
  if (lower.includes("reconnecting")) return "Reconnecting…";
  if (lower.includes("connecting")) return "Connecting…";
  if (lower.includes("unavailable")) return "Listening unavailable";
  const first = text.split(/[.!?]\s/)[0]?.trim() || text || "Listening failed";
  return first.length > 48 ? `${first.slice(0, 45).trimEnd()}…` : first;
}

/** Pure: the pill's short status text, tone and full reason for a listening status/reconnecting state. */
export function listeningStatusSummary(state: LiveStatusState): ListeningStatusSummary {
  const seconds = state.kind === "reconnecting" ? state.seconds ?? 3 : state.retry_in_s;
  const raw = state.kind === "reconnecting"
    ? state.caption ?? reconnectCaption(seconds ?? 3)
    : state.caption.trim() || (state.connecting ? "Gemini Live: connecting" : reconnectCaption(seconds ?? 3));
  const full = raw;
  if (state.kind === "status" && state.error === true) {
    return { tone: "failed", short: shortStatusText(raw), full };
  }
  const connecting = state.kind === "status" && (state.connecting === true || (/connecting/i.test(raw) && !/reconnecting/i.test(raw)));
  if (connecting) return { tone: "retrying", short: "Connecting…", full };
  const retry = state.kind === "reconnecting" ? state.seconds : state.retry_in_s;
  const short = retry !== undefined ? `Reconnecting in ${Math.max(1, Math.ceil(retry))} s` : "Reconnecting…";
  return { tone: "retrying", short, full };
}

/** Default paused caption when Charlie hands control back after a mouse touch. */
export const PAUSED_CAPTION = 'Paused. Say "go on"';

/** The settings panel shape; the OS window matches the card bounds so no transparent margin swallows clicks. */
export const SETTINGS_PANEL: Size = { width: 900, height: 620 };
export const SETTINGS_SHADOW_PAD = { x: 0, bottom: 0 };
export const SETTINGS_SIZE: Size = {
  width: SETTINGS_PANEL.width + SETTINGS_SHADOW_PAD.x * 2,
  height: SETTINGS_PANEL.height + SETTINGS_SHADOW_PAD.bottom,
};

/** The welcome hangs from the notch like Settings, narrower. */
export const WELCOME_PANEL: Size = { width: 560, height: 620 };

/** Settings stays open when focus leaves; only Esc, the close X or the fold button dismiss it. */
type SettingsTrigger = "esc" | "x" | "fold" | "blur";
export function settingsClosesOn(trigger: SettingsTrigger): boolean {
  return trigger === "esc" || trigger === "x" || trigger === "fold";
}

/** A kept answer as Rewind lists it, newest first. */
export type RewindEntry = { ask: string; reply: string; at_ms: number };
export const REWIND_WIDTH = 368;

/** The answer time shown in the Rewind pill, in the same short form as the clock. */
export function rewindTime(atMs: number): string {
  return new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" }).format(new Date(atMs));
}

/** The answer a Rewind step lands on: older for a positive step, held at both ends. */
export function rewindStep(index: number, delta: number, count: number): number {
  return Math.min(Math.max(index + Math.sign(delta), 0), count - 1);
}

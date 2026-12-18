/** Beside the cursor, or at the notch. */
export type Place = "cursor" | "notch";
export type Theme = "dark" | "light" | "system";
export type UiPrefs = { captions: Place; chat: Place; trail: boolean; rewind: boolean; theme: Theme; minimized: boolean; expandPlayer: boolean; debugBoxes: boolean; glassNotch: boolean };
export const DEFAULT_PREFS: UiPrefs = { captions: "cursor", chat: "cursor", trail: true, rewind: true, theme: "dark", minimized: false, expandPlayer: false, debugBoxes: false, glassNotch: false };

/** What the notch shows; the overlay that owns the turn sends it as Charlie listens, looks, speaks and acts. "hand" is control handed back to the user. */
export type ListenStyle = "hold" | "wake" | "always";
export type PlanStep = { text?: string; label?: string; note?: string; risky?: boolean };
export type NotchState =
  | { kind: "idle" }
  | { kind: "listen"; continuous?: boolean; paused?: boolean; output?: string; audio_output?: string; style?: ListenStyle; cloud_audio?: boolean; screen_paused?: boolean }
  | { kind: "status"; caption: string; error?: boolean; retry_in_s?: number; output?: string; audio_output?: string; style?: ListenStyle; cloud_audio?: boolean; screen_paused?: boolean }
  | { kind: "think" }
  | { kind: "speak"; caption: string; output?: string; audio_output?: string }
  | { kind: "act"; caption: string; sub?: string; progress?: string; step?: number; total?: number; output?: string; audio_output?: string }
  | { kind: "hand"; caption: string; resume?: boolean }
  | { kind: "confirm"; id: number; prompt: string; label: string; seconds: number; action?: string }
  | { kind: "plan"; steps?: PlanStep[]; plan?: PlanStep[]; title?: string; id?: number }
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
/** Legacy spacing kept for callers that still read it; controls now live inside the pill itself. */
export const LIVE_CONTROLS_RESERVE = 0;
/** Shoulder cut-outs beside hanging panels and the notch. */
export const SHOULDER = 14;
/** Padding around the shape so the nSh shadow is never clipped by its transparent window. */
export const NOTCH_SHADOW_PAD = { x: 22, bottom: 32 };
export const NOTCH_SHADOW_BOTTOM = NOTCH_SHADOW_PAD.bottom;
export const CLOSED_NOTCH_SIZE: Size = { width: 176, height: 36 };
export const PAUSED_SIZE: Size = { width: 240, height: 36 };
export const PLAN_SIZE: Size = { width: 420, height: 184 };
export const REWIND_CARD_HEIGHT = 96;

/** The full OS window around a shape: room for shoulders and shadow. */
export function notchWindowSize(shape: Size): Size {
  const side = Math.max(SHOULDER, NOTCH_SHADOW_PAD.x);
  return { width: shape.width + side * 2, height: shape.height + NOTCH_SHADOW_PAD.bottom };
}

/** The island's hit rect already covers its shoulders; this adds the remaining shadow room. */
export function islandWindowSize(rect: Size): Size {
  return {
    width: rect.width + Math.max(0, NOTCH_SHADOW_PAD.x - SHOULDER) * 2,
    height: rect.height + NOTCH_SHADOW_PAD.bottom,
  };
}

/** True when the payload is an always-listening Gemini Live pill with its own controls. */
export function isLiveGeminiListen(state: NotchState): boolean {
  if (state.kind !== "listen") return false;
  return Boolean(state.cloud_audio) && (state.continuous !== false || state.style === "always");
}

/** True when a speak/listen/status payload is accompanied by an audio output label. */
export function outputLabel(state: NotchState): string | undefined {
  return state.kind === "idle" || state.kind === "think" || state.kind === "hand" || state.kind === "confirm" || state.kind === "plan" || state.kind === "paused" || state.kind === "reconnecting"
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
    case "plan":
      return PLAN_SIZE.width;
    case "hand":
      return HAND_SIZE.width;
    case "confirm":
      return CONFIRM_SIZE.width;
    case "listen":
      return isLiveGeminiListen(state) ? 330 : 208;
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

/** Pill states whose face opens Settings when a click misses every control; hand, rewind, confirm and plan keep their own actions. */
export function pillOpensSettings(kind: NotchState["kind"]): boolean {
  return kind === "listen" || kind === "speak" || kind === "think" || kind === "act" || kind === "status" || kind === "paused" || kind === "reconnecting";
}

/** Realtime pill controls stay hidden while Settings or Rewind owns the notch, so they never float over another panel. */
export function showsLiveControls(liveSession: boolean, settingsOpen: boolean, rewindOpen: boolean, kind: NotchState["kind"]): boolean {
  const liveState = kind === "listen" || kind === "speak" || kind === "think" || kind === "act";
  return liveSession && !settingsOpen && !rewindOpen && liveState;
}

/** The hand-back: the one time the notch grows on its own, until the user has had time to read it. */
export const HAND_SIZE = { width: 420, height: 86 };
export const HAND_MS = 6000;

/** What clicking a hand-back pill does: resume paused steps, or dismiss a hard stop. */
export function handClick(state: NotchState): "resume" | "dismiss" | null {
  if (state.kind !== "hand") return null;
  return state.resume ? "resume" : "dismiss";
}

/** How long a hand-back stands on its own; a paused plan waits until clicked. */
export function handLifetime(state: NotchState): number | null {
  return state.kind === "hand" && state.resume ? null : HAND_MS;
}

/** How long one sentence takes to glide through the pill, roughly at speaking pace. */
export function tickerMs(text: string): number {
  return Math.round(2500 + text.length * 70);
}

/** The confirmation pill: prompt, countdown and Cancel/Now, never an approval card. */
export const CONFIRM_SIZE = { width: 468, height: 44 };

/** Text naming exactly what is being approved. */
export function confirmText(state: Extract<NotchState, { kind: "confirm" }>): string {
  const prompt = state.prompt.trim();
  const label = state.label.trim();
  if (!prompt) return label;
  if (!label || prompt.includes(label)) return prompt;
  return `${prompt} ${label}`;
}

/** Whole seconds left on a confirmation countdown, never negative. */
export function confirmSecondsLeft(seconds: number, elapsedMs: number): number {
  return Math.max(0, Math.ceil(seconds - elapsedMs / 1000));
}

/** The confirm timeout cancels: once the ring runs out the pill cancels the action. */
export function confirmExpired(seconds: number, elapsedMs: number): boolean {
  return elapsedMs >= Math.max(0, seconds) * 1000 || confirmSecondsLeft(seconds, elapsedMs) <= 0;
}

/** True when a status payload is the Gemini Live reconnect countdown. */
export function isReconnectingStatus(state: NotchState): boolean {
  if (state.kind === "reconnecting") return true;
  if (state.kind !== "status") return false;
  return state.retry_in_s !== undefined || state.caption.startsWith("Gemini Live: reconnecting");
}

/** Reconnect caption in the exact design wording. */
export function reconnectCaption(seconds = 3): string {
  return `Gemini Live: reconnecting in ${seconds} s`;
}

/** Default paused caption when Charlie hands control back after a mouse touch. */
export const PAUSED_CAPTION = 'Paused. Say "go on"';

/** The settings panel shape and the larger OS window that holds its shadow. */
export const SETTINGS_PANEL: Size = { width: 900, height: 620 };
export const SETTINGS_SHADOW_PAD = { x: 60, bottom: 84 };
export const SETTINGS_SIZE: Size = {
  width: SETTINGS_PANEL.width + SETTINGS_SHADOW_PAD.x * 2,
  height: SETTINGS_PANEL.height + SETTINGS_SHADOW_PAD.bottom,
};

/** Settings stays open when focus leaves; only Esc, the close X or the fold button dismiss it. */
export type SettingsTrigger = "esc" | "x" | "fold" | "blur";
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

/** Beside the cursor, or at the notch. */
export type Place = "cursor" | "notch";
export type Theme = "dark" | "light";
export type UiPrefs = { captions: Place; chat: Place; trail: boolean; rewind: boolean; theme: Theme; minimized: boolean; expandPlayer: boolean; debugBoxes: boolean };
export const DEFAULT_PREFS: UiPrefs = { captions: "cursor", chat: "cursor", trail: true, rewind: true, theme: "dark", minimized: false, expandPlayer: false, debugBoxes: false };

/** What the notch shows; the overlay that owns the turn sends it as Charlie listens, looks, speaks and acts. "hand" is control handed back to the user. */
export type ListenStyle = "hold" | "wake" | "always";
export type NotchState =
  | { kind: "idle" }
  | { kind: "listen"; continuous?: boolean; paused?: boolean; output?: string; style?: ListenStyle; cloud_audio?: boolean; screen_paused?: boolean }
  | { kind: "status"; caption: string; error?: boolean; retry_in_s?: number; output?: string; style?: ListenStyle; cloud_audio?: boolean; screen_paused?: boolean }
  | { kind: "think" }
  | { kind: "speak"; caption: string; output?: string }
  | { kind: "act"; caption: string }
  | { kind: "hand"; caption: string; resume?: boolean }
  | { kind: "confirm"; id: number; prompt: string; label: string; seconds: number };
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
export const LIVE_CONTROLS_RESERVE = 200;

/** The pill's width: a little wider only while a sentence scrolls through it; more room for the Realtime pause/screen/stop controls. */
export function pillWidth(state: NotchState, captions: Place, live = false): number {
  const listenBase = state.kind === "listen" && (state.style !== undefined || state.cloud_audio) ? 320 : 208;
  const base =
    state.kind === "status"
      ? 360
      : state.kind === "act"
        ? 320
        : state.kind === "speak" && captions === "notch" && state.caption
          ? 380
          : listenBase;
  return live ? Math.max(base, 296) + LIVE_CONTROLS_RESERVE : base;
}

/** Pill caption naming the active listening style. */
export function listenCaption(style?: ListenStyle): string {
  if (style === "hold") return "Hold Ctrl+Alt";
  if (style === "wake") return 'Say "Hey Charlie"';
  return "Listening";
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

/** Whole seconds left on a confirmation countdown, never negative. */
export function confirmSecondsLeft(seconds: number, elapsedMs: number): number {
  return Math.max(0, Math.ceil(seconds - elapsedMs / 1000));
}

/** The notch grown into Settings. */
export const SETTINGS_SIZE = { width: 900, height: 620 };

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

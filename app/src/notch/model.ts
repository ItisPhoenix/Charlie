/** Beside the cursor, or at the notch. */
export type Place = "cursor" | "notch";
export type UiPrefs = { captions: Place; chat: Place; trail: boolean; rewind: boolean };
export const DEFAULT_PREFS: UiPrefs = { captions: "cursor", chat: "cursor", trail: true, rewind: true };

/** What the notch shows; the overlay that owns the turn sends it as Charlie listens, looks, speaks and acts. "hand" is control handed back to the user. */
export type NotchState = { kind: "idle" } | { kind: "listen" } | { kind: "think" } | { kind: "speak" | "act" | "hand"; caption: string };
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

export const PILL_HEIGHT = 34;

/** The pill's width: a little wider only while a sentence scrolls through it. */
export function pillWidth(state: NotchState, captions: Place): number {
  if (state.kind === "act") return 300;
  return state.kind === "speak" && captions === "notch" && state.caption ? 360 : 200;
}

/** The hand-back: the one time the notch grows on its own, until the user has had time to read it. */
export const HAND_SIZE = { width: 400, height: 76 };
export const HAND_MS = 6000;

/** How long one sentence takes to glide through the pill, roughly at speaking pace. */
export function tickerMs(text: string): number {
  return Math.round(2500 + text.length * 70);
}

/** The notch grown into Settings. */
export const SETTINGS_SIZE = { width: 780, height: 460 };

/** A kept answer as Rewind lists it, newest first. */
export type RewindEntry = { ask: string; reply: string; at_ms: number };
export const REWIND_WIDTH = 330;

/** The answer a Rewind step lands on: older for a positive step, held at both ends. */
export function rewindStep(index: number, delta: number, count: number): number {
  return Math.min(Math.max(index + Math.sign(delta), 0), count - 1);
}

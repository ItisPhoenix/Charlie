export type Captions = "cursor" | "notch";
export type UiPrefs = { captions: Captions; trail: boolean };
export const DEFAULT_PREFS: UiPrefs = { captions: "cursor", trail: true };

/** What the notch shows; the overlay that owns the turn sends it as Charlie listens, looks and speaks. */
export type NotchState = { kind: "idle" } | { kind: "listen" } | { kind: "think" } | { kind: "speak"; caption: string };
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
export function pillWidth(state: NotchState, captions: Captions): number {
  return state.kind === "speak" && captions === "notch" && state.caption ? 360 : 200;
}

/** How long one sentence takes to glide through the pill, roughly at speaking pace. */
export function tickerMs(text: string): number {
  return Math.round(2500 + text.length * 70);
}

/** The notch grown into Settings. */
export const SETTINGS_SIZE = { width: 780, height: 460 };

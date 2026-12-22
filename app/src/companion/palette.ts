// Aurora brand pointer (lavender to mint) with an ink outline; each state has its own pastel pair.
export const AURORA: readonly [string, string] = ["#c4b5fd", "#a5f3d0"];
export const POINTER_FILL = AURORA[0];
export const POINTER_OUTLINE = "#1a1a1a";
export const SUPPORT = "#8a877f";
export const INK = "#f4f1ea";

export type CometState = "idle" | "listen" | "think" | "act" | "done" | "hand";

/** The pastel pairs the comet drifts between; amber is reserved for "your turn" hand-backs. */
export const PALETTE: ReadonlyArray<readonly [string, string]> = [
  ["#a78bfa", "#22d3ee"],
  ["#818cf8", "#f0abfc"],
  ["#60a5fa", "#5eead4"],
  ["#c084fc", "#fda4af"],
  ["#38bdf8", "#a5b4fc"],
  ["#2dd4bf", "#93c5fd"],
  ["#f472b6", "#c4b5fd"],
  ["#7dd3fc", "#bef264"],
];
export const STATE_COLORS: Readonly<Record<CometState, readonly [string, string]>> = {
  idle: AURORA,
  listen: ["#60a5fa", "#5eead4"],
  think: ["#c084fc", "#fda4af"],
  act: ["#818cf8", "#f0abfc"],
  done: [SUPPORT, INK],
  hand: ["#fbbf24", "#fde68a"],
};
export const HAND: readonly [string, string] = STATE_COLORS.hand;
export const BLEND_MS = 450;

export type ActionKind = "press" | "type" | "move" | "open" | "look" | "hand";

/** Colour pairs for each kind of control work; unknown actions fall back to `press`. */
export const ACTION_COLORS: Readonly<Record<ActionKind, readonly [string, string]>> = {
  press: ["#818cf8", "#f0abfc"],
  type: ["#2dd4bf", "#93c5fd"],
  move: ["#60a5fa", "#5eead4"],
  open: ["#a78bfa", "#22d3ee"],
  look: ["#c084fc", "#fda4af"],
  hand: HAND,
};

type Rgb = [number, number, number];

function hexToRgb(hex: string): Rgb {
  return [1, 3, 5].map((i) => Number.parseInt(hex.slice(i, i + 2), 16)) as Rgb;
}

/** A random palette index that is never the current one. */
export function nextIndex(current: number, random: () => number = Math.random): number {
  const offset = 1 + Math.floor(random() * (PALETTE.length - 1));
  return (current + offset) % PALETTE.length;
}

/** Smoothly blends between colour pairs; `shift` starts a new blend from wherever the last one is. */
export class Blend {
  private from: Rgb[];
  private to: Rgb[];
  private since = 0;
  index = 0;

  constructor() {
    this.from = PALETTE[0].map(hexToRgb);
    this.to = this.from;
  }

  shift(now: number, pair?: readonly [string, string]): void {
    this.from = this.mix(now);
    if (!pair) this.index = nextIndex(this.index);
    this.to = (pair ?? PALETTE[this.index]).map(hexToRgb);
    this.since = now;
  }

  blending(now: number): boolean {
    return now - this.since < BLEND_MS;
  }

  colors(now: number): [string, string] {
    const [a, b] = this.mix(now).map((c) => `rgb(${c.map(Math.round).join(",")})`);
    return [a, b];
  }

  private mix(now: number): Rgb[] {
    const k = Math.min(1, Math.max(0, (now - this.since) / BLEND_MS));
    const e = k * k * (3 - 2 * k);
    return this.from.map((c, i) => c.map((v, j) => v + (this.to[i][j] - v) * e) as Rgb);
  }
}

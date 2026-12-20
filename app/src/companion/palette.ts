// Brand highlighter pointer, with state pairs kept inside the Margin notes palette.
export const POINTER_FILL = "#ffd84d";
export const POINTER_OUTLINE = "#1a1a1a";
export const SUPPORT = "#8a877f";
export const INK = "#f4f1ea";
export const HIGHLIGHT = POINTER_FILL;
export const HIGHLIGHT_LIGHT = "#ffe680";
export const HIGHLIGHT_DEEP = "#f0be3c";
export const HIGHLIGHT_AMBER = "#e6b93f";

export type CometState = "idle" | "listen" | "think" | "act" | "done" | "hand";

/** Soft colour pairs the comet drifts between; amber is reserved for "your turn" hand-backs. */
export const PALETTE: ReadonlyArray<readonly [string, string]> = [
  [HIGHLIGHT, HIGHLIGHT_LIGHT],
  [HIGHLIGHT, HIGHLIGHT_DEEP],
  [HIGHLIGHT_LIGHT, HIGHLIGHT],
  [HIGHLIGHT, HIGHLIGHT_AMBER],
];
export const STATE_COLORS: Readonly<Record<CometState, readonly [string, string]>> = {
  idle: [HIGHLIGHT, HIGHLIGHT],
  listen: [HIGHLIGHT, HIGHLIGHT_LIGHT],
  think: [HIGHLIGHT, HIGHLIGHT_DEEP],
  act: [HIGHLIGHT, HIGHLIGHT_AMBER],
  done: [SUPPORT, INK],
  hand: ["#fbbf24", "#fde68a"],
};
export const HAND: readonly [string, string] = STATE_COLORS.hand;
export const BLEND_MS = 450;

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

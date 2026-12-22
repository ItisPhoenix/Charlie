import { ACTION_COLORS, Blend } from "./palette";

/** Control lifecycle events sent by the backend on `companion://control`. */
export type ControlEvent =
  | { kind: "start"; action: string }
  | { kind: "press" }
  | { kind: "hold" }
  | { kind: "release" }
  | { kind: "hand" }
  | { kind: "end" };

export const LIGHT_FADE_IN_MS = 160;
export const LIGHT_FADE_OUT_MS = 260;
export const ORBIT_PERIOD_MS = 2400;
export const LIGHT_OFFSET = { x: 5, y: 8 } as const;
/** The halo is a ring of overlapping glows: enough of them to look like one light. */
export const HALO_GLOWS = 12;
export const HALO_RADIUS = 18;
export const GLOW_RADIUS = 17;
export const HOLE_RADIUS = 9;
export const PEAK_ALPHA = 0.55;
export const WATCH_ALPHA = 0.25;
export const PRESS_CONTRACT_MS = 70;
export const PRESS_BLOOM_MS = 320;
export const BLOOM_MAX_RADIUS = 46;
export const RELEASE_MS = 220;
export const TYPE_BREATH_MS = 700;
export const HAND_PULSE_COUNT = 2;
export const HAND_PULSE_MS = 450;
export const WATCHDOG_MS = 12_000;
export const WATCHDOG_WATCH_MS = 60_000;
const TRAIL_MS = 380;

const TYPE_ACTIONS = new Set(["type", "key", "press", "hotkey", "paste", "copy"]);
const MOVE_ACTIONS = new Set(["scroll", "drag", "resize", "move", "snap", "swipe", "wheel"]);
const OPEN_ACTIONS = new Set(["open", "focus", "switch", "launch", "close", "window", "tab"]);
const LOOK_ACTIONS = new Set(["look", "photo", "wait", "track", "repeat", "watch", "screenshot", "read", "see"]);
const WATCH_ACTIONS = new Set(["wait", "track", "repeat"]);

/** Colour pair for an action name; unknown actions fall back to the pressing pair. */
export function actionColors(action: string): readonly [string, string] {
  const key = action.trim().toLowerCase();
  if (key === "hand") return ACTION_COLORS.hand;
  if (TYPE_ACTIONS.has(key)) return ACTION_COLORS.type;
  if (MOVE_ACTIONS.has(key)) return ACTION_COLORS.move;
  if (OPEN_ACTIONS.has(key)) return ACTION_COLORS.open;
  if (LOOK_ACTIONS.has(key)) return ACTION_COLORS.look;
  return ACTION_COLORS.press;
}

/** True for actions that watch an area where Charlie's light must stay still and quiet. */
export function isWatchAction(action: string): boolean {
  return WATCH_ACTIONS.has(action.trim().toLowerCase());
}

/** True for typing and key-press actions that gently breathe. */
export function isTypeAction(action: string): boolean {
  return TYPE_ACTIONS.has(action.trim().toLowerCase());
}

function clamp01(value: number): number {
  return Math.min(1, Math.max(0, value));
}

function easeOut(t: number): number {
  const k = clamp01(t);
  return 1 - (1 - k) ** 3;
}

function easeInOut(t: number): number {
  const k = clamp01(t);
  return k * k * (3 - 2 * k);
}

/** The channels of an `rgb(r,g,b)` or `#rrggbb` colour. */
function channels(color: string): number[] {
  return color.startsWith("#")
    ? [1, 3, 5].map((at) => Number.parseInt(color.slice(at, at + 2), 16))
    : (color.match(/\d+/g) ?? []).slice(0, 3).map(Number);
}

/** Converts an `rgb(r,g,b)` or `#rrggbb` colour to `rgba(r,g,b,a)`. */
export function withAlpha(color: string, alpha: number): string {
  return `rgba(${channels(color).join(",")},${clamp01(alpha).toFixed(3)})`;
}

/** The colour `k` (0..1) of the way from `a` to `b`. */
function mixRgb(a: string, b: string, k: number): string {
  const to = channels(b);
  return `rgb(${channels(a).map((v, i) => Math.round(v + (to[i] - v) * k)).join(",")})`;
}

/** Soft filled radial bloom wave shared between the Hands-on control light and Background actor cursor. */
export function drawSoftBloom(
  g: CanvasRenderingContext2D,
  x: number,
  y: number,
  elapsedMs: number,
  colorA: string,
  colorB: string,
  alphaScale = 1,
): void {
  if (elapsedMs < 0 || elapsedMs > PRESS_BLOOM_MS || alphaScale <= 0.001) return;
  const t = clamp01(elapsedMs / PRESS_BLOOM_MS);
  const e = easeOut(t);
  const radius = HOLE_RADIUS + (BLOOM_MAX_RADIUS - HOLE_RADIUS) * e;
  const alpha = (1 - t) * (1 - t) * PEAK_ALPHA * alphaScale;
  if (alpha <= 0.002) return;
  const grad = g.createRadialGradient?.(x, y, 0, x, y, radius);
  if (!grad) return;
  grad.addColorStop(0, withAlpha(colorB, alpha * 0.25));
  grad.addColorStop(0.55, withAlpha(colorA, alpha));
  grad.addColorStop(1, withAlpha(colorA, 0));
  g.save();
  g.fillStyle = grad;
  g.beginPath();
  g.arc(x, y, radius, 0, Math.PI * 2);
  g.fill();
  g.restore();
}

type Phase = "idle" | "in" | "active" | "out";
type Point = { x: number; y: number };
type TrailPoint = { x: number; y: number; t: number };

/**
 * Pure canvas rendering and state machine for Charlie's colour-and-light control indicator.
 * Replaces the comet arrow around the Windows pointer while Charlie acts, with no outlines or boxes.
 */
export class ControlLight {
  private phase: Phase = "idle";
  private phaseSince = 0;
  private outSince = 0;
  private outFrom: Point = { x: 0, y: 0 };
  private _action = "click";
  private _hand = false;
  private handSince = 0;
  private lastEventAt = 0;
  private pressAt = Number.NEGATIVE_INFINITY;
  private holding = false;
  private grabPoint: Point = { x: 0, y: 0 };
  private releaseAt = Number.NEGATIVE_INFINITY;
  private pointer: Point = { x: 0, y: 0 };
  private rest: Point = { x: 0, y: 0 };
  private reducedMotion = false;
  private showInRecordings = false;
  private readonly blend = new Blend();
  private trail: TrailPoint[] = [];

  get active(): boolean {
    return this.phase === "in" || this.phase === "active";
  }

  get isHand(): boolean {
    return this._hand && this.active;
  }

  get action(): string {
    return this._action;
  }

  setReducedMotion(enabled: boolean): void {
    this.reducedMotion = enabled;
  }

  setShowInRecordings(enabled: boolean): void {
    this.showInRecordings = enabled;
  }

  setRest(x: number, y: number): void {
    this.rest = { x, y };
  }

  setPointer(x: number, y: number, now?: number): void {
    const moved = Math.hypot(x - this.pointer.x, y - this.pointer.y);
    this.pointer = { x, y };
    if (this.active && !this.reducedMotion && moved > 1 && now !== undefined && !isWatchAction(this._action)) {
      this.trail.push({ x, y, t: now });
    }
  }

  handle(event: ControlEvent, now: number): void {
    if (event.kind === "start") {
      this._action = event.action || "click";
      this._hand = false;
      this.lastEventAt = now;
      this.blend.shift(now, actionColors(this._action));
      if (this.phase === "idle" || this.phase === "out") {
        this.phase = "in";
        this.phaseSince = now;
        this.trail = [];
      }
      return;
    }
    if (event.kind === "hand") {
      this._hand = true;
      this.handSince = now;
      this.lastEventAt = now;
      this.blend.shift(now, ACTION_COLORS.hand);
      if (this.phase === "idle" || this.phase === "out") {
        this.phase = "in";
        this.phaseSince = now;
      }
      return;
    }
    if (event.kind === "press") {
      this.pressAt = now;
      this.lastEventAt = now;
      return;
    }
    if (event.kind === "hold") {
      this.holding = true;
      this.grabPoint = { ...this.pointer };
      this.releaseAt = Number.NEGATIVE_INFINITY;
      this.lastEventAt = now;
      return;
    }
    if (event.kind === "release") {
      if (this.holding) {
        this.holding = false;
        this.releaseAt = now;
      }
      this.lastEventAt = now;
      return;
    }
    if (event.kind === "end") {
      if (this.phase === "idle" || this.phase === "out") return;
      this._hand = false;
      this.holding = false;
      this.releaseAt = Number.NEGATIVE_INFINITY;
      this.outFrom = { ...this.pointer };
      this.outSince = now;
      this.phase = "out";
    }
  }

  /** Advances phase transitions and watchdog. Returns true if the watchdog ended an active session. */
  update(now: number): boolean {
    let timedOut = false;
    if (this.phase === "in" && now - this.phaseSince >= LIGHT_FADE_IN_MS) {
      this.phase = "active";
    } else if (this.phase === "out" && now - this.outSince >= LIGHT_FADE_OUT_MS) {
      this.phase = "idle";
      this.trail = [];
    }
    if (this.active && !this._hand) {
      const limit = isWatchAction(this._action) ? WATCHDOG_WATCH_MS : WATCHDOG_MS;
      if (now - this.lastEventAt >= limit) {
        this.handle({ kind: "end" }, now);
        timedOut = true;
      }
    }
    this.trail = this.trail.filter((point) => now - point.t < TRAIL_MS);
    return timedOut;
  }

  /** Whether another animation frame is needed; idle returns false so overlays cost nothing. */
  animating(now: number): boolean {
    if (this.phase === "idle") return false;
    if (this.phase === "in" || this.phase === "out") return true;
    if (this.blend.blending(now)) return true;
    if (this.trail.length > 0) return true;
    if (this.holding) return true;
    if (now - this.releaseAt < RELEASE_MS) return true;
    if (now - this.pressAt < PRESS_CONTRACT_MS + PRESS_BLOOM_MS) return true;
    if (this._hand) return now - this.handSince < HAND_PULSE_COUNT * HAND_PULSE_MS;
    if (this.reducedMotion || isWatchAction(this._action)) return false;
    return true;
  }

  /** Comet arrow opacity (1 when idle, fading to 0 while Charlie controls, fading back on end). */
  cometOpacity(now: number): number {
    if (this.phase === "idle") return 1;
    if (this.phase === "in") return 1 - easeOut((now - this.phaseSince) / LIGHT_FADE_IN_MS);
    if (this.phase === "out") return easeOut((now - this.outSince) / LIGHT_FADE_OUT_MS);
    return 0;
  }

  /** Current blended RGB colour pair. */
  colors(now: number): [string, string] {
    return this.blend.colors(now);
  }

  /** Current light centre in overlay CSS coordinates. */
  private center(now: number): Point {
    const base = { x: this.pointer.x + LIGHT_OFFSET.x, y: this.pointer.y + LIGHT_OFFSET.y };
    if (this.phase !== "out") return base;
    const e = easeInOut((now - this.outSince) / LIGHT_FADE_OUT_MS);
    const from = { x: this.outFrom.x + LIGHT_OFFSET.x, y: this.outFrom.y + LIGHT_OFFSET.y };
    return {
      x: from.x + (this.rest.x - from.x) * e,
      y: from.y + (this.rest.y - from.y) * e,
    };
  }

  /** Overall light visibility multiplier (0..1) including fade, watch dimming and hand pulse. */
  private alpha(now: number): number {
    if (this.phase === "idle") return 0;
    const fade =
      this.phase === "in"
        ? easeOut((now - this.phaseSince) / LIGHT_FADE_IN_MS)
        : this.phase === "out"
          ? 1 - easeOut((now - this.outSince) / LIGHT_FADE_OUT_MS)
          : 1;
    if (this._hand) {
      const pulseElapsed = now - this.handSince;
      if (!this.reducedMotion && pulseElapsed >= 0 && pulseElapsed < HAND_PULSE_COUNT * HAND_PULSE_MS) {
        const wave = 0.72 + 0.28 * Math.sin((pulseElapsed / HAND_PULSE_MS) * Math.PI * 2);
        return PEAK_ALPHA * fade * wave;
      }
      return PEAK_ALPHA * fade;
    }
    const base = isWatchAction(this._action) ? WATCH_ALPHA : PEAK_ALPHA;
    return base * fade;
  }

  /** Scale factor for press contraction and typing breath. */
  private scale(now: number): number {
    if (this.reducedMotion) return 1;
    const pressElapsed = now - this.pressAt;
    if (pressElapsed >= 0 && pressElapsed < PRESS_CONTRACT_MS) {
      return 1 - 0.4 * easeOut(pressElapsed / PRESS_CONTRACT_MS);
    }
    if (pressElapsed >= PRESS_CONTRACT_MS && pressElapsed < PRESS_CONTRACT_MS + PRESS_BLOOM_MS) {
      const rebound = clamp01((pressElapsed - PRESS_CONTRACT_MS) / (PRESS_BLOOM_MS * 0.45));
      return 0.6 + 0.4 * easeOut(rebound);
    }
    if (!this._hand && isTypeAction(this._action)) {
      const phase = ((now - this.phaseSince) % TYPE_BREATH_MS) / TYPE_BREATH_MS;
      return 1 + 0.08 * Math.sin(phase * Math.PI * 2);
    }
    return 1;
  }

  draw(g: CanvasRenderingContext2D, now: number): void {
    if (this.phase === "idle") return;
    if (this.showInRecordings && !this._hand && isWatchAction(this._action)) return;
    const alpha = this.alpha(now);
    if (alpha <= 0.002) return;

    const [colorA, colorB] = this.blend.colors(now);
    const center = this.center(now);
    const scale = this.scale(now);
    const still = this.reducedMotion || (!this._hand && isWatchAction(this._action));

    // Fast-move trail drawn in the current pair.
    this.drawTrail(g, now, colorA, colorB, Math.min(1, alpha / PEAK_ALPHA));

    // Drag ribbon between grab point and pointer.
    this.drawRibbon(g, now, colorA, colorB);

    this.drawHalo(g, center, scale, still ? 0 : ((now % ORBIT_PERIOD_MS) / ORBIT_PERIOD_MS) * Math.PI * 2, colorA, colorB, alpha);

    // Press bloom wave (never delays clicking).
    if (!this.reducedMotion) {
      const bloomElapsed = now - this.pressAt - PRESS_CONTRACT_MS;
      if (bloomElapsed >= 0 && bloomElapsed < PRESS_BLOOM_MS) {
        drawSoftBloom(g, this.pointer.x, this.pointer.y, bloomElapsed, colorA, colorB, Math.min(1, alpha / PEAK_ALPHA));
      }
    }
  }

  /** One soft halo whose colours swirl from A to B and back. Its glows never reach the centre, so the pointer stays clear without a cut edge. */
  private drawHalo(g: CanvasRenderingContext2D, center: Point, scale: number, turn: number, colorA: string, colorB: string, alpha: number): void {
    g.save();
    for (let i = 0; i < HALO_GLOWS; i += 1) {
      const angle = turn + (i / HALO_GLOWS) * Math.PI * 2;
      const x = center.x + Math.cos(angle) * HALO_RADIUS * scale;
      const y = center.y + Math.sin(angle) * HALO_RADIUS * scale;
      const radius = GLOW_RADIUS * scale;
      const grad = g.createRadialGradient?.(x, y, 0, x, y, radius);
      if (!grad) break;
      const color = mixRgb(colorA, colorB, (1 - Math.cos((i / HALO_GLOWS) * Math.PI * 2)) / 2);
      grad.addColorStop(0, withAlpha(color, alpha * 0.62));
      grad.addColorStop(0.5, withAlpha(color, alpha * 0.25));
      grad.addColorStop(1, withAlpha(color, 0));
      g.fillStyle = grad;
      g.beginPath();
      g.arc(x, y, radius, 0, Math.PI * 2);
      g.fill();
    }
    g.restore();
  }

  private drawRibbon(g: CanvasRenderingContext2D, now: number, colorA: string, colorB: string): void {
    let alpha = 0.5;
    let start = this.grabPoint;
    if (!this.holding) {
      const elapsed = now - this.releaseAt;
      if (this.reducedMotion || elapsed < 0 || elapsed >= RELEASE_MS) return;
      const t = easeOut(elapsed / RELEASE_MS);
      alpha = 0.5 * (1 - t);
      start = {
        x: this.grabPoint.x + (this.pointer.x - this.grabPoint.x) * t,
        y: this.grabPoint.y + (this.pointer.y - this.grabPoint.y) * t,
      };
    }
    const end = this.pointer;
    const dx = end.x - start.x;
    const dy = end.y - start.y;
    const len = Math.hypot(dx, dy);
    if (len < 2 || alpha <= 0.005) return;

    const nx = -dy / len;
    const ny = dx / len;
    const halfStart = 5; // 10 px at grab point
    const halfEnd = 1.5; // 3 px at pointer
    const lift = Math.min(24, len * 0.12);
    const cx = (start.x + end.x) * 0.5 + nx * lift;
    const cy = (start.y + end.y) * 0.5 + ny * lift;
    const halfMid = (halfStart + halfEnd) * 0.5;

    const grad = g.createLinearGradient?.(start.x, start.y, end.x, end.y);
    g.save();
    g.globalAlpha = alpha;
    if (grad) {
      grad.addColorStop(0, colorA);
      grad.addColorStop(1, colorB);
      g.fillStyle = grad;
    } else {
      g.fillStyle = colorA;
    }
    g.beginPath();
    g.moveTo(start.x + nx * halfStart, start.y + ny * halfStart);
    g.quadraticCurveTo(cx + nx * halfMid, cy + ny * halfMid, end.x + nx * halfEnd, end.y + ny * halfEnd);
    g.lineTo(end.x - nx * halfEnd, end.y - ny * halfEnd);
    g.quadraticCurveTo(cx - nx * halfMid, cy - ny * halfMid, start.x - nx * halfStart, start.y - ny * halfStart);
    // A round tail end instead of a cut one.
    g.quadraticCurveTo(start.x - (dx / len) * 9, start.y - (dy / len) * 9, start.x + nx * halfStart, start.y + ny * halfStart);
    g.closePath();
    g.fill();
    g.restore();
  }

  private drawTrail(g: CanvasRenderingContext2D, now: number, colorA: string, colorB: string, fade: number): void {
    if (this.trail.length < 2 || fade <= 0.01) return;
    g.save();
    g.lineCap = "round";
    for (let i = 1; i < this.trail.length; i += 1) {
      const a = this.trail[i - 1];
      const b = this.trail[i];
      const life = 1 - (now - b.t) / TRAIL_MS;
      if (life <= 0) continue;
      g.strokeStyle = i % 2 ? colorA : colorB;
      g.globalAlpha = life * life * 0.4 * fade;
      g.lineWidth = 3.5 * life;
      g.beginPath();
      g.moveTo(a.x, a.y);
      g.lineTo(b.x, b.y);
      g.stroke();
    }
    g.restore();
  }
}

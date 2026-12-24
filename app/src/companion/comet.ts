import { Blend, POINTER_OUTLINE, STATE_COLORS, type CometState } from "./palette";

const TRAIL_MS = 380;
/** It stays this long after the last word or step, then goes; until then a pause in the talk does not hide it. */
export const LINGER_MS = 3000;
const COME_MS = 200;
const RESTS: ReadonlySet<CometState> = new Set(["idle", "listen"]);
export const LEAVE_MS = 300;
/** One more frame after it has gone, which wipes the screen. */
const WIPE_MS = 50;
const REST_ANGLE = -0.75;
const FLIGHT_LIFT = 0.2;
const FLIGHT_GROW = 0.22;
const FLIGHT_MIN_MS = 50;
const FLIGHT_MAX_MS = 90;
/** Slightly smaller than the Windows pointer it rests beside, so the user's own pointer always leads. */
export const COMET_BASE_SCALE = 1.35;
/** Where the comet's tip rests from the Windows pointer's tip: clear of the arrow, so what is being clicked stays visible. */
export const REST_OFFSET = { x: 22, y: 18 } as const;
/** Room the resting comet needs on its right and below. */
const REST_ROOM = 24;
/** Hysteresis band (px) before the comet flips back from a screen edge, preventing flicker. */
export const REST_HYSTERESIS = 12;

export type RestSide = { left: boolean; up: boolean };

type TrailPoint = { x: number; y: number; t: number };
type FlightPoint = { x: number; y: number };

/** Ease in/out for comet point flights. */
function easeInOut(t: number): number {
  const x = Math.min(1, Math.max(0, t));
  return x * x * (3 - 2 * x);
}

/** Quadratic Bezier control point: the midpoint lifted by ~20% of the travel distance. */
export function flightControl(from: FlightPoint, to: FlightPoint): FlightPoint {
  const distance = Math.hypot(to.x - from.x, to.y - from.y);
  return { x: (from.x + to.x) * 0.5, y: (from.y + to.y) * 0.5 - distance * FLIGHT_LIFT };
}

export function flightDuration(distance: number): number {
  return Math.max(FLIGHT_MIN_MS, Math.min(FLIGHT_MAX_MS, FLIGHT_MIN_MS + Math.max(0, distance) * 0.04));
}

/** Point along the quadratic Bezier flight at eased progress `t`. */
export function flightPoint(from: FlightPoint, control: FlightPoint, to: FlightPoint, t: number): FlightPoint {
  const e = easeInOut(t);
  const u = 1 - e;
  return {
    x: u * u * from.x + 2 * u * e * control.x + e * e * to.x,
    y: u * u * from.y + 2 * u * e * control.y + e * e * to.y,
  };
}

/** Slight scale-up mid-flight, settling back to 1 at the target. */
export function flightScale(t: number): number {
  const x = Math.min(1, Math.max(0, t));
  return 1 + FLIGHT_GROW * Math.sin(Math.PI * x);
}

/** Determines which side of the pointer the comet should rest on, with hysteresis to avoid edge flicker. */
export function restSide(
  pointer: FlightPoint,
  view: { width: number; height: number },
  prev: RestSide = { left: false, up: false },
): RestSide {
  const right = pointer.x + REST_OFFSET.x + REST_ROOM;
  const bottom = pointer.y + REST_OFFSET.y + REST_ROOM;
  return {
    left: prev.left ? right + REST_HYSTERESIS > view.width : right > view.width,
    up: prev.up ? bottom + REST_HYSTERESIS > view.height : bottom > view.height,
  };
}

/** The comet's resting tip beside the pointer, switching sides at the right and bottom edges so it is never cut off. */
export function restBeside(
  pointer: FlightPoint,
  view: { width: number; height: number },
  prev?: RestSide,
): FlightPoint {
  const { x, y } = pointer;
  const side = restSide(pointer, view, prev);
  const rawX = side.left ? x - REST_OFFSET.x - REST_ROOM / 2 : x + REST_OFFSET.x;
  const rawY = side.up ? y - REST_OFFSET.y - REST_ROOM / 2 : y + REST_OFFSET.y;
  const maxX = Math.max(0, view.width - REST_ROOM);
  const maxY = Math.max(0, view.height - REST_ROOM);
  return {
    x: Math.min(maxX, Math.max(0, rawX)),
    y: Math.min(maxY, Math.max(0, rawY)),
  };
}

export class Comet {
  x = 0;
  y = 0;
  private angle = REST_ANGLE;
  private target = { x: 0, y: 0 };
  private visible = false;
  private trail: TrailPoint[] = [];
  /** The Settings choice to draw the soft tail behind the comet. */
  showTrail = true;
  /** Overall arrow opacity (0..1); fades out while Charlie's control light wraps the Windows pointer. */
  opacity = 1;
  private state: CometState = "idle";
  private stateSince = 0;
  private working = false;
  private pointing = false;
  private cameAt = -Infinity;
  private awakeUntil = -Infinity;
  private reducedMotion = false;
  private flight: { from: FlightPoint; control: FlightPoint; to: FlightPoint; start: number; duration: number } | null = null;
  private readonly blend = new Blend();

  setReducedMotion(enabled: boolean): void {
    this.reducedMotion = enabled;
    if (enabled && this.flight) {
      this.x = this.flight.to.x;
      this.y = this.flight.to.y;
      this.flight = null;
      this.trail = [];
    }
  }

  private get busy(): boolean {
    return this.working || this.pointing || !RESTS.has(this.state);
  }

  /** Shows it, for a moment if nothing keeps it here. */
  wake(now: number): void {
    if (this.presence(now) === 0) this.cameAt = now;
    this.awakeUntil = now + LINGER_MS;
  }

  /** Charlie speaks or has a job: it stays until that is over. */
  setWorking(working: boolean, now: number): void {
    this.wake(now);
    this.working = working;
  }

  /** From 0, gone, to 1, all there. */
  private presence(now: number): number {
    if (this.busy || now < this.awakeUntil) return Math.min(1, Math.max(0.01, (now - this.cameAt) / COME_MS));
    return Math.max(0, 1 - (now - this.awakeUntil) / LEAVE_MS);
  }

  /** How solid it is now. */
  strength(now: number): number {
    return this.opacity * this.presence(now);
  }

  isShown(now: number): boolean {
    return this.visible && this.strength(now) > 0.001;
  }

  /** Moves the comet to its resting spot with no easing, so it keeps up with the Windows pointer. */
  follow(x: number, y: number, inside: boolean, now = performance.now()): void {
    const wasVisible = this.visible;
    const prevX = this.x;
    const prevY = this.y;
    this.target = { x, y };
    if (this.pointing) this.wake(now);
    this.pointing = false;
    this.x = x;
    this.y = y;
    this.angle = REST_ANGLE;
    this.flight = null;
    if (inside && !wasVisible) {
      this.trail = [];
    } else if (inside && this.showTrail && Math.hypot(x - prevX, y - prevY) > 1) {
      this.trail.push({ x, y, t: performance.now() });
    }
    this.visible = inside;
  }

  /** Flies the comet along a lifted quadratic Bezier to a pointed spot, then holds there until the cursor moves. */
  flyTo(x: number, y: number, now: number): void {
    this.visible = true;
    this.wake(now);
    this.pointing = true;
    this.target = { x, y };
    if (this.reducedMotion) {
      this.x = x;
      this.y = y;
      this.flight = null;
      this.trail = [];
      this.angle = REST_ANGLE;
      return;
    }
    const from = { x: this.x, y: this.y };
    const to = { x, y };
    const distance = Math.hypot(to.x - from.x, to.y - from.y);
    this.flight = { from, control: flightControl(from, to), to, start: now, duration: flightDuration(distance) };
  }

  /** Going between the two resting states does not show it. */
  setState(state: CometState, now: number): void {
    if (!RESTS.has(state) || !RESTS.has(this.state)) this.wake(now);
    this.state = state;
    this.stateSince = now;
    this.blend.shift(now, STATE_COLORS[state]);
  }

  /** Whether another frame changes anything; idle frames are skipped so the overlay stays cheap. */
  animating(now: number): boolean {
    if (this.flight) return true;
    const goes = !this.busy && now >= this.awakeUntil && now < this.awakeUntil + LEAVE_MS + WIPE_MS;
    if (goes || now - this.cameAt < COME_MS) return true;
    if (!this.isShown(now)) return false;
    const moving = Math.hypot(this.target.x - this.x, this.target.y - this.y) > 0.5;
    // Listening is the resting state in Realtime mode, so it draws nothing extra and needs no frames.
    return moving || this.trail.length > 0 || (this.state !== "idle" && this.state !== "listen") || this.blend.blending(now);
  }

  update(now: number): void {
    if (this.flight) {
      const flight = this.flight;
      const t = Math.min(1, Math.max(0, (now - flight.start) / flight.duration));
      const eased = easeInOut(t);
      const u = 1 - eased;
      this.x = u * u * flight.from.x + 2 * u * eased * flight.control.x + eased * eased * flight.to.x;
      this.y = u * u * flight.from.y + 2 * u * eased * flight.control.y + eased * eased * flight.to.y;
      const dx = 2 * u * (flight.control.x - flight.from.x) + 2 * eased * (flight.to.x - flight.control.x);
      const dy = 2 * u * (flight.control.y - flight.from.y) + 2 * eased * (flight.to.y - flight.control.y);
      if (Math.hypot(dx, dy) > 1) this.angle = Math.atan2(dy, dx);
      if (this.showTrail) this.trail.push({ x: this.x, y: this.y, t: now });
      if (t >= 1) {
        this.x = flight.to.x;
        this.y = flight.to.y;
        this.flight = null;
      }
      this.trail = this.trail.filter((point) => now - point.t < TRAIL_MS);
      return;
    }
    if (Math.hypot(this.target.x - this.x, this.target.y - this.y) > 1 && this.showTrail) this.trail.push({ x: this.target.x, y: this.target.y, t: now });
    this.x = this.target.x;
    this.y = this.target.y;
    this.angle = REST_ANGLE;
    this.trail = this.trail.filter((p) => now - p.t < TRAIL_MS);
  }

  draw(g: CanvasRenderingContext2D, now: number): void {
    if (!this.isShown(now)) return;
    const [c1, c2] = this.blend.colors(now);
    const el = (now - this.stateSince) / 1000;
    this.drawTrail(g, now, c1);
    g.save();
    g.globalAlpha = this.strength(now);
    g.translate(this.x, this.y);
    g.rotate(this.angle - REST_ANGLE);
    const grow = this.flight ? flightScale((now - this.flight.start) / this.flight.duration) : 1;
    const size = COMET_BASE_SCALE * grow * (this.reducedMotion ? 1 : 0.35 + 0.65 * easeInOut(this.presence(now)));
    g.scale(size, size);
    roundedCursor(g);
    // A white edge with a soft shadow reads on both light and dark screens; a dark edge vanishes on a dark one.
    g.shadowColor = "rgba(0, 0, 0, .3)";
    g.shadowBlur = 5;
    g.shadowOffsetY = 1.5;
    g.strokeStyle = "#ffffff";
    g.lineWidth = 2.6 / size;
    g.lineJoin = "round";
    g.stroke();
    g.shadowColor = "transparent";
    g.fillStyle = cursorFill(g, c1, c2);
    g.fill();
    if (this.state === "think") {
      const k = (el * 1.6) % 1;
      g.fillStyle = POINTER_OUTLINE;
      g.globalAlpha = this.strength(now) * Math.sin(k * Math.PI);
      g.beginPath();
      g.arc(1.5 + k * 5, 4 + k * 6, 1.4, 0, Math.PI * 2);
      g.fill();
      g.globalAlpha = this.strength(now);
    }
    if (this.state === "done") {
      g.strokeStyle = POINTER_OUTLINE;
      g.lineWidth = 1.4 / size;
      g.beginPath();
      g.moveTo(2.4, 8.2);
      g.lineTo(4.2, 10.2);
      g.lineTo(7.4, 6.4);
      g.stroke();
    }
    g.restore();
  }

  private drawTrail(g: CanvasRenderingContext2D, now: number, color: string): void {
    g.save();
    g.lineCap = "butt";
    g.strokeStyle = color;
    for (let i = 1; i < this.trail.length; i++) {
      const a = this.trail[i - 1];
      const b = this.trail[i];
      const life = 1 - (now - b.t) / TRAIL_MS;
      if (life <= 0) continue;
      g.globalAlpha = this.strength(now) * life * life * 0.4;
      g.lineWidth = 3.5 * life;
      g.beginPath();
      g.moveTo(a.x, a.y);
      g.lineTo(b.x, b.y);
      g.stroke();
    }
    g.restore();
  }
}

/** The pointer's two-colour fill, running from its tip to its tail. */
export function cursorFill(g: CanvasRenderingContext2D, from: string, to: string): CanvasGradient | string {
  const fill = g.createLinearGradient?.(0, 0, 13.3, 16);
  if (!fill) return from;
  fill.addColorStop(0, from);
  fill.addColorStop(1, to);
  return fill;
}

/** Symmetric arrow-cursor vertices with the tip at the origin and equal wings (±28° around the inner notch). */
export const CURSOR_VERTICES: readonly [number, number][] = [
  [0, 0],
  [0, 16],
  [4.8, 9.0],
  [13.3, 8.95],
];

/** Symmetric arrow-cursor silhouette with a crisp tip at the origin and softly rounded wings. */
export function roundedCursor(g: CanvasRenderingContext2D): void {
  const p = CURSOR_VERTICES;
  const radii = [0.7, 1.6, 1.1, 1.6];
  g.beginPath();
  g.moveTo((p[0][0] + p[1][0]) / 2, (p[0][1] + p[1][1]) / 2);
  for (let i = 1; i <= p.length; i++) {
    const idx = i % p.length;
    const a = p[idx];
    const b = p[(idx + 1) % p.length];
    g.arcTo(a[0], a[1], b[0], b[1], radii[idx]);
  }
  g.closePath();
}

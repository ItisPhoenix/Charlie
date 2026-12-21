import { Blend, POINTER_OUTLINE, STATE_COLORS, type CometState } from "./palette";

const TRAIL_MS = 380;
const REST_ANGLE = -0.75;
const FLIGHT_LIFT = 0.2;
const FLIGHT_GROW = 0.22;
const FLIGHT_MIN_MS = 50;
const FLIGHT_MAX_MS = 90;
/** Base scale for the symmetric pointer silhouette (~1.5x the previous 1.4 scale). */
export const COMET_BASE_SCALE = 2.1;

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

export class Comet {
  x = 0;
  y = 0;
  private angle = REST_ANGLE;
  private target = { x: 0, y: 0 };
  private visible = false;
  private trail: TrailPoint[] = [];
  /** The Settings choice to draw the soft tail behind the comet. */
  showTrail = true;
  private state: CometState = "idle";
  private stateSince = 0;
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

  /** Snaps the comet tip directly onto the Windows pointer with no easing. */
  follow(x: number, y: number, inside: boolean): void {
    const wasVisible = this.visible;
    const prevX = this.x;
    const prevY = this.y;
    this.target = { x, y };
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

  setState(state: CometState, now: number): void {
    this.state = state;
    this.stateSince = now;
    this.blend.shift(now, STATE_COLORS[state]);
  }

  /** Whether another frame changes anything; idle frames are skipped so the overlay stays cheap. */
  animating(now: number): boolean {
    if (this.flight) return true;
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
    if (!this.visible) return;
    const [c1, c2] = this.blend.colors(now);
    const el = (now - this.stateSince) / 1000;
    this.drawTrail(g, now, c1, c2);
    g.save();
    g.translate(this.x, this.y);
    g.rotate(this.angle - REST_ANGLE);
    const grow = this.flight ? flightScale((now - this.flight.start) / this.flight.duration) : 1;
    const size = COMET_BASE_SCALE * grow;
    g.scale(size, size);
    g.fillStyle = cursorFill(g, c1, c2);
    roundedCursor(g);
    g.fill();
    g.strokeStyle = POINTER_OUTLINE;
    g.lineWidth = 1.5 / size;
    g.lineJoin = "round";
    g.stroke();
    if (this.state === "think") {
      const k = (el * 1.6) % 1;
      g.fillStyle = POINTER_OUTLINE;
      g.globalAlpha = Math.sin(k * Math.PI);
      g.beginPath();
      g.arc(1.5 + k * 5, 4 + k * 6, 1.4, 0, Math.PI * 2);
      g.fill();
      g.globalAlpha = 1;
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

  private drawTrail(g: CanvasRenderingContext2D, now: number, c1: string, c2: string): void {
    g.lineCap = "round";
    for (let i = 1; i < this.trail.length; i++) {
      const a = this.trail[i - 1];
      const b = this.trail[i];
      const life = 1 - (now - b.t) / TRAIL_MS;
      g.strokeStyle = i % 2 ? c1 : c2;
      g.globalAlpha = life * 0.55;
      g.lineWidth = 6 * life;
      g.beginPath();
      g.moveTo(a.x, a.y);
      g.lineTo(b.x, b.y);
      g.stroke();
    }
    g.globalAlpha = 1;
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

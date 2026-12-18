import { Blend, HAND } from "./palette";

export type CometState = "idle" | "listen" | "think" | "act" | "done" | "hand";

/** Rest offset from the system cursor, in CSS pixels, so the comet rides beside it. */
export const OFFSET = { x: 22, y: 24 };
const TRAIL_MS = 380;
const REST_ANGLE = -0.75;
const FLIGHT_LIFT = 0.2;
const FLIGHT_GROW = 0.22;
const FLIGHT_MIN_MS = 420;
const FLIGHT_MAX_MS = 1200;

type TrailPoint = { x: number; y: number; t: number };
export type FlightPoint = { x: number; y: number };

/** Ease in/out for comet point flights. */
export function easeInOut(t: number): number {
  const x = Math.min(1, Math.max(0, t));
  return x * x * (3 - 2 * x);
}

/** Quadratic Bezier control point: the midpoint lifted by ~20% of the travel distance. */
export function flightControl(from: FlightPoint, to: FlightPoint): FlightPoint {
  const distance = Math.hypot(to.x - from.x, to.y - from.y);
  return { x: (from.x + to.x) * 0.5, y: (from.y + to.y) * 0.5 - distance * FLIGHT_LIFT };
}

export function flightDuration(distance: number): number {
  return Math.max(FLIGHT_MIN_MS, Math.min(FLIGHT_MAX_MS, 320 + distance * 0.9));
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

/** One spring step toward the target; returns the new position and velocity. */
export function springStep(pos: number, vel: number, target: number, dt: number): [number, number] {
  const v = (vel + (target - pos) * 0.16 * dt) * Math.pow(0.62, dt);
  return [pos + v * dt, v];
}

export class Comet {
  x = 0;
  y = 0;
  private vx = 0;
  private vy = 0;
  private angle = REST_ANGLE;
  private target = { x: 0, y: 0 };
  private visible = false;
  private trail: TrailPoint[] = [];
  /** The Settings choice to draw the soft tail behind the comet. */
  showTrail = true;
  private state: CometState = "idle";
  private stateSince = 0;
  private last = 0;
  private reducedMotion = false;
  private flight: { from: FlightPoint; control: FlightPoint; to: FlightPoint; start: number; duration: number } | null = null;
  private readonly blend = new Blend();

  setReducedMotion(enabled: boolean): void {
    this.reducedMotion = enabled;
    if (enabled && this.flight) {
      this.x = this.flight.to.x;
      this.y = this.flight.to.y;
      this.vx = 0;
      this.vy = 0;
      this.flight = null;
      this.trail = [];
    }
  }

  follow(x: number, y: number, inside: boolean): void {
    this.target = { x: x + OFFSET.x, y: y + OFFSET.y };
    if (inside && !this.visible) {
      this.x = this.target.x;
      this.y = this.target.y;
      this.trail = [];
    }
    this.visible = inside;
    this.flight = null;
  }

  /** Flies the comet along a lifted quadratic Bezier to a pointed spot, then holds there until the cursor moves. */
  flyTo(x: number, y: number, now: number): void {
    this.visible = true;
    this.vx = 0;
    this.vy = 0;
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
    this.blend.shift(now, state === "hand" ? HAND : undefined);
  }

  /** Whether another frame changes anything; idle frames are skipped so the overlay stays cheap. */
  animating(now: number): boolean {
    if (this.flight) return true;
    const moving = Math.hypot(this.vx, this.vy) > 0.05 || Math.hypot(this.target.x - this.x, this.target.y - this.y) > 0.5;
    return moving || this.trail.length > 0 || this.state !== "idle" || this.blend.blending(now);
  }

  update(now: number): void {
    const dt = this.last ? Math.min(32, now - this.last) / 16.67 : 1;
    this.last = now;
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
    [this.x, this.vx] = springStep(this.x, this.vx, this.target.x, dt);
    [this.y, this.vy] = springStep(this.y, this.vy, this.target.y, dt);
    if (Math.hypot(this.vx, this.vy) > 2.5) {
      if (this.showTrail) this.trail.push({ x: this.x, y: this.y, t: now });
      this.angle = Math.atan2(this.vy, this.vx);
    } else {
      this.angle += (REST_ANGLE - this.angle) * 0.08;
    }
    this.trail = this.trail.filter((p) => now - p.t < TRAIL_MS);
  }

  draw(g: CanvasRenderingContext2D, now: number): void {
    if (!this.visible) return;
    const [c1, c2] = this.blend.colors(now);
    const el = (now - this.stateSince) / 1000;
    const pulse = this.state === "listen" ? 1 + Math.sin(el * 8) * 0.12 : 1;
    this.drawTrail(g, now, c1, c2);
    g.save();
    g.translate(this.x, this.y);
    g.rotate(this.angle + 0.75);
    if (this.state === "listen") {
      const k = (el * 1.3) % 1;
      g.strokeStyle = c2;
      g.globalAlpha = 0.45 * (1 - k);
      g.lineWidth = 2;
      g.beginPath();
      g.arc(4, 7, 10 + k * 14, 0, Math.PI * 2);
      g.stroke();
      g.globalAlpha = 1;
    }
    g.rotate(-0.12);
    const grow = this.flight ? flightScale((now - this.flight.start) / this.flight.duration) : 1;
    const size = 1.4 * pulse * grow;
    g.scale(size, size);
    const fill = g.createLinearGradient(0, 0, 11, 15);
    fill.addColorStop(0, c1);
    fill.addColorStop(1, c2);
    g.shadowColor = c1;
    g.shadowBlur = 18;
    g.fillStyle = fill;
    roundedCursor(g);
    g.fill();
    g.shadowBlur = 0;
    g.strokeStyle = "rgba(255,255,255,.85)";
    g.lineWidth = 1;
    g.lineJoin = "round";
    g.stroke();
    if (this.state === "think") {
      const k = (el * 1.6) % 1;
      g.fillStyle = "#fff";
      g.globalAlpha = Math.sin(k * Math.PI);
      g.beginPath();
      g.arc(1.5 + k * 5, 4 + k * 6, 1.4, 0, Math.PI * 2);
      g.fill();
      g.globalAlpha = 1;
    }
    if (this.state === "done") {
      g.strokeStyle = "#fff";
      g.lineWidth = 1.4;
      g.beginPath();
      g.moveTo(2, 8);
      g.lineTo(4, 10.2);
      g.lineTo(7.5, 6.2);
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

/** Arrow-cursor silhouette with rounded corners, tip at the origin. */
export function roundedCursor(g: CanvasRenderingContext2D): void {
  const p = [
    [0, 0],
    [0, 15.5],
    [4.3, 11.6],
    [11.2, 11],
  ];
  g.beginPath();
  g.moveTo((p[0][0] + p[1][0]) / 2, (p[0][1] + p[1][1]) / 2);
  for (let i = 1; i <= p.length; i++) {
    const a = p[i % p.length];
    const b = p[(i + 1) % p.length];
    g.arcTo(a[0], a[1], b[0], b[1], 2.2);
  }
  g.closePath();
}

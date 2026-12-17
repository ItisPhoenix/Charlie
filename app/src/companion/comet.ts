import { Blend, HAND } from "./palette";

export type CometState = "idle" | "listen" | "think" | "act" | "done" | "hand";

/** Rest offset from the system cursor, in CSS pixels, so the comet rides beside it. */
export const OFFSET = { x: 22, y: 24 };
const TRAIL_MS = 380;
const REST_ANGLE = -0.75;

type TrailPoint = { x: number; y: number; t: number };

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
  private readonly blend = new Blend();

  follow(x: number, y: number, inside: boolean): void {
    this.target = { x: x + OFFSET.x, y: y + OFFSET.y };
    if (inside && !this.visible) {
      this.x = this.target.x;
      this.y = this.target.y;
      this.trail = [];
    }
    this.visible = inside;
  }

  setState(state: CometState, now: number): void {
    this.state = state;
    this.stateSince = now;
    this.blend.shift(now, state === "hand" ? HAND : undefined);
  }

  /** Whether another frame changes anything; idle frames are skipped so the overlay stays cheap. */
  animating(now: number): boolean {
    const moving = Math.hypot(this.vx, this.vy) > 0.05 || Math.hypot(this.target.x - this.x, this.target.y - this.y) > 0.5;
    return moving || this.trail.length > 0 || this.state !== "idle" || this.blend.blending(now);
  }

  update(now: number): void {
    const dt = this.last ? Math.min(32, now - this.last) / 16.67 : 1;
    this.last = now;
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
    g.scale(1.4 * pulse, 1.4 * pulse);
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

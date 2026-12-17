import { roundedCursor } from "./comet";

/** A target rectangle in the overlay's CSS pixels. */
export type ActorRect = { x: number; y: number; width: number; height: number };

/** Events the backend sends while Charlie acts through Background UI Automation. */
export type ActorEvent =
  | { kind: "move"; x: number; y: number; action?: string; rect?: ActorRect }
  | { kind: "click"; x: number; y: number; action?: string; rect?: ActorRect }
  | { kind: "clear" };

export const ACTOR_MOVE_MS = 280;
const ACTOR_FADE_MS = 180;
const ACTOR_TRAIL_MS = 260;
const CLICK_RING_MS = 560;
const ACTOR_IDLE_CLEAR_MS = 4500;
const COLOR_A = "#818cf8";
const COLOR_B = "#22d3ee";

/** Smooth ease for Charlie's independent cursor glide. */
export function easeOutCubic(t: number): number {
  const k = Math.min(1, Math.max(0, t));
  return 1 - (1 - k) ** 3;
}

function samePoint(a: { x: number; y: number }, b: { x: number; y: number }): boolean {
  return Math.hypot(a.x - b.x, a.y - b.y) < 0.5;
}

/**
 * Charlie's own cursor for Background mode: it glides from the top notch (or the last target) to a control,
 * shows a subtle target outline, then presses and ripples while UI Automation activates the control.
 * It never moves the user's real pointer.
 */
export class CharlieCursor {
  private pos = { x: 0, y: 0 };
  private from = { x: 0, y: 0 };
  private to = { x: 0, y: 0 };
  private clickAt = Number.NEGATIVE_INFINITY;
  private pulses = 0;
  private action = "click";
  private rect: ActorRect | null = null;
  private moveStart = 0;
  private moving = false;
  private active = false;
  private opacity = 0;
  private lastEventAt = 0;
  private last = 0;
  private trail: { x: number; y: number; t: number }[] = [];

  get x(): number {
    return this.pos.x;
  }

  get y(): number {
    return this.pos.y;
  }

  get visible(): boolean {
    return this.opacity > 0.01;
  }

  /** Applies an event from the backend. `viewport` is the overlay's CSS size, used to start a fresh glide from the top notch. */
  handle(event: ActorEvent, now: number, viewport: { width: number; height: number }): void {
    this.update(now);
    if (event.kind === "clear") {
      this.active = false;
      this.lastEventAt = now;
      return;
    }
    const target = { x: event.x, y: event.y };
    if (event.kind === "move") {
      this.action = event.action ?? "click";
      this.rect = event.rect ?? null;
      this.lastEventAt = now;
      if (!this.active && this.opacity <= 0.01) {
        this.pos = { x: viewport.width / 2, y: 0 };
        this.opacity = 0;
      }
      this.active = true;
      this.from = { ...this.pos };
      this.to = target;
      this.moveStart = now;
      this.moving = !samePoint(this.from, this.to);
      this.trail = [];
      this.pulses = 0;
      return;
    }
    // Click: the move usually arrived first; snap to the target if something skipped or interrupted the glide.
    this.action = event.action ?? this.action;
    this.rect = event.rect ?? this.rect;
    this.lastEventAt = now;
    if (!this.active && this.opacity <= 0.01) {
      this.pos = { ...target };
      this.opacity = 0;
    } else if (!samePoint(this.pos, target)) {
      this.pos = { ...target };
    }
    this.from = { ...target };
    this.to = { ...target };
    this.moving = false;
    this.trail = [];
    this.active = true;
    this.clickAt = now;
    this.pulses = this.action === "double_click" ? 2 : 1;
  }

  /** Advances fades, glide and trail; returns whether the overlay should keep drawing frames. */
  update(now: number): void {
    const dt = this.last ? Math.min(32, now - this.last) : 16.67;
    this.last = now;
    if (this.moving) {
      const k = Math.min(1, Math.max(0, (now - this.moveStart) / ACTOR_MOVE_MS));
      const e = easeOutCubic(k);
      const next = {
        x: this.from.x + (this.to.x - this.from.x) * e,
        y: this.from.y + (this.to.y - this.from.y) * e,
      };
      if (!samePoint(next, this.pos)) this.trail.push({ ...next, t: now });
      this.pos = next;
      if (k >= 1) {
        this.pos = { ...this.to };
        this.moving = false;
      }
    }
    this.trail = this.trail.filter((point) => now - point.t < ACTOR_TRAIL_MS);
    if (this.active && now - this.lastEventAt > ACTOR_IDLE_CLEAR_MS) this.active = false;
    const target = this.active ? 1 : 0;
    const step = dt / ACTOR_FADE_MS;
    this.opacity = target > this.opacity ? Math.min(target, this.opacity + step) : Math.max(target, this.opacity - step);
  }

  /** Whether another frame changes the cursor or its ripples. */
  animating(now: number): boolean {
    if (this.opacity <= 0.001 && !this.active) return false;
    if (this.moving || this.trail.length > 0) return true;
    if (this.active ? this.opacity < 0.999 : this.opacity > 0.001) return true;
    return now - this.clickAt < CLICK_RING_MS + 140;
  }

  draw(g: CanvasRenderingContext2D, now: number): void {
    if (this.opacity <= 0.01) return;
    g.save();
    g.globalAlpha = this.opacity;
    if (this.rect) this.drawTarget(g, now);
    this.drawPulses(g, now);
    this.drawTrail(g, now);
    const pressed = now - this.clickAt;
    const press = pressed >= 0 && pressed < 170 ? 1 - 0.12 * Math.sin(Math.PI * (pressed / 170)) : 1;
    g.save();
    g.translate(this.pos.x, this.pos.y);
    g.scale(1.35 * press, 1.35 * press);
    const fill = g.createLinearGradient(0, 0, 11, 15);
    fill.addColorStop(0, COLOR_A);
    fill.addColorStop(1, COLOR_B);
    g.shadowColor = COLOR_A;
    g.shadowBlur = 18;
    g.fillStyle = fill;
    roundedCursor(g);
    g.fill();
    g.shadowBlur = 0;
    g.strokeStyle = "rgba(255,255,255,.9)";
    g.lineWidth = 1;
    g.lineJoin = "round";
    g.stroke();
    g.restore();
    g.restore();
  }

  private drawTarget(g: CanvasRenderingContext2D, now: number): void {
    const rect = this.rect;
    if (!rect || rect.width < 2 || rect.height < 2) return;
    const elapsed = now - this.clickAt;
    const pulse = elapsed >= 0 && elapsed < CLICK_RING_MS ? 1 - elapsed / CLICK_RING_MS : 0;
    g.save();
    g.globalAlpha = this.opacity * (0.32 + pulse * 0.55);
    g.strokeStyle = COLOR_B;
    g.lineWidth = 1.6 + pulse * 1.2;
    if (pulse > 0) {
      g.shadowColor = COLOR_A;
      g.shadowBlur = 12;
    }
    roundedRect(g, rect.x, rect.y, rect.width, rect.height, Math.min(10, Math.min(rect.width, rect.height) / 2));
    g.stroke();
    g.restore();
  }

  private drawPulses(g: CanvasRenderingContext2D, now: number): void {
    for (let i = 0; i < this.pulses; i += 1) {
      const start = this.clickAt + i * 130;
      const t = (now - start) / CLICK_RING_MS;
      if (t < 0 || t > 1) continue;
      const e = easeOutCubic(t);
      g.save();
      g.globalAlpha = this.opacity * (1 - t) * 0.85;
      g.strokeStyle = COLOR_B;
      g.lineWidth = 2.4 * (1 - t * 0.6);
      g.shadowColor = COLOR_A;
      g.shadowBlur = 10;
      g.beginPath();
      g.arc(this.to.x, this.to.y, 7 + 24 * e, 0, Math.PI * 2);
      g.stroke();
      g.restore();
      if (i === 0 && t < 0.45) {
        g.save();
        g.globalAlpha = this.opacity * (1 - t / 0.45) * 0.55;
        g.fillStyle = COLOR_B;
        g.beginPath();
        g.arc(this.to.x, this.to.y, 4.5 * (1 - t / 0.45), 0, Math.PI * 2);
        g.fill();
        g.restore();
      }
    }
  }

  private drawTrail(g: CanvasRenderingContext2D, now: number): void {
    if (this.trail.length < 2) return;
    g.save();
    g.lineCap = "round";
    for (let i = 1; i < this.trail.length; i += 1) {
      const a = this.trail[i - 1];
      const b = this.trail[i];
      const life = 1 - (now - b.t) / ACTOR_TRAIL_MS;
      if (life <= 0) continue;
      g.strokeStyle = i % 2 ? COLOR_A : COLOR_B;
      g.globalAlpha = this.opacity * life * 0.55;
      g.lineWidth = 5 * life;
      g.beginPath();
      g.moveTo(a.x, a.y);
      g.lineTo(b.x, b.y);
      g.stroke();
    }
    g.restore();
  }
}

function roundedRect(g: CanvasRenderingContext2D, x: number, y: number, width: number, height: number, radius: number): void {
  const r = Math.max(0, Math.min(radius, width / 2, height / 2));
  g.beginPath();
  g.moveTo(x + r, y);
  g.arcTo(x + width, y, x + width, y + height, r);
  g.arcTo(x + width, y + height, x, y + height, r);
  g.arcTo(x, y + height, x, y, r);
  g.arcTo(x, y, x + width, y, r);
  g.closePath();
}

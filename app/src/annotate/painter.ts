import { DEFAULT_INK, type ActiveMark, type DrawOp, type DrawPayload, type ProjectedLabel } from "./types";

const DEFAULT_REVEAL_MS = 520;
const FADE_OUT_MS = 650;
const GLOW_COLOR = "#22d3ee";
const GLIDE_TAU_MS = 80;
const GLIDE_SNAP_EPS = 0.5;

/** Per-group animated offset in source-canvas coordinates; ops themselves are never mutated. */
interface GroupOffsetState {
  currentX: number;
  currentY: number;
  targetX: number;
  targetY: number;
  lastAt: number | null;
}

function easeOutCubic(t: number): number {
  const clamped = Math.min(1, Math.max(0, t));
  return 1 - (1 - clamped) ** 3;
}

function easeOutBack(t: number): number {
  const x = Math.min(1, Math.max(0, t));
  const c3 = 2.25;
  return 1 + c3 * (x - 1) ** 3 + 1.25 * (x - 1) ** 2;
}

/** Deterministic subtle wobble so strokes look hand-drawn without jittering across frames. */
function wobbleAt(seed: number, i: number, amplitude = 1.35): number {
  return Math.sin(seed * 1.7 + i * 1.85) * amplitude;
}

/** Stroke the current path twice: a wide translucent cyan glow pass, then the ink pass. */
function strokeGlow(ctx: CanvasRenderingContext2D): void {
  const width = ctx.lineWidth;
  ctx.save();
  ctx.strokeStyle = GLOW_COLOR;
  ctx.globalAlpha *= 0.3;
  ctx.lineWidth = width * 2.4 + 1.5;
  ctx.stroke();
  ctx.restore();
  ctx.stroke();
}

/** Build a crisp polyline path (preserving sharp corners) up to `progress` (0..1). */
function tracePolyline(
  ctx: CanvasRenderingContext2D,
  points: ReadonlyArray<readonly [number, number]>,
  progress: number,
  closed = false,
): boolean {
  if (points.length < 2 || progress <= 0) return false;
  let totalLen = 0;
  for (let i = 1; i < points.length; i++) {
    totalLen += Math.hypot(points[i][0] - points[i - 1][0], points[i][1] - points[i - 1][1]);
  }
  if (totalLen <= 0) return false;
  const targetLen = totalLen * Math.min(1, progress);
  let drawn = 0;

  ctx.beginPath();
  ctx.moveTo(points[0][0], points[0][1]);
  for (let i = 1; i < points.length; i++) {
    const seg = Math.hypot(points[i][0] - points[i - 1][0], points[i][1] - points[i - 1][1]);
    if (drawn + seg <= targetLen) {
      ctx.lineTo(points[i][0], points[i][1]);
      drawn += seg;
    } else {
      const t = seg > 0 ? (targetLen - drawn) / seg : 0;
      ctx.lineTo(
        points[i - 1][0] + (points[i][0] - points[i - 1][0]) * t,
        points[i - 1][1] + (points[i][1] - points[i - 1][1]) * t,
      );
      break;
    }
  }
  if (closed && progress >= 0.99) {
    ctx.closePath();
  }
  return true;
}

function strokePolyline(
  ctx: CanvasRenderingContext2D,
  points: ReadonlyArray<readonly [number, number]>,
  progress: number,
  closed = false,
): void {
  if (tracePolyline(ctx, points, progress, closed)) strokeGlow(ctx);
}

/** Build a smooth quadratic spline path through dense `points` up to `progress` (0..1). */
function traceSmoothPath(
  ctx: CanvasRenderingContext2D,
  points: ReadonlyArray<readonly [number, number]>,
  progress: number,
): boolean {
  if (points.length < 2 || progress <= 0) return false;
  const count = Math.min(points.length, Math.max(2, Math.ceil(points.length * progress)));

  ctx.beginPath();
  ctx.moveTo(points[0][0], points[0][1]);
  for (let i = 1; i < count - 1; i++) {
    const mx = (points[i][0] + points[i + 1][0]) * 0.5;
    const my = (points[i][1] + points[i + 1][1]) * 0.5;
    ctx.quadraticCurveTo(points[i][0], points[i][1], mx, my);
  }
  const last = points[count - 1];
  ctx.lineTo(last[0], last[1]);
  return true;
}

function strokeSmoothPath(
  ctx: CanvasRenderingContext2D,
  points: ReadonlyArray<readonly [number, number]>,
  progress: number,
): void {
  if (traceSmoothPath(ctx, points, progress)) strokeGlow(ctx);
}

/**
 * Greedy word wrap using `measure`. Explicit newlines start a new paragraph; words wider
 * than `maxWidth` are broken by character. Whitespace-only paragraphs produce no lines.
 */
export function wrapTextLines(
  measure: (text: string) => number,
  text: string,
  maxWidth: number,
): string[] {
  const limit = Number.isFinite(maxWidth) && maxWidth > 0 ? maxWidth : Number.POSITIVE_INFINITY;
  const lines: string[] = [];
  for (const paragraph of text.split("\n")) {
    const words = paragraph.split(/\s+/).filter((word) => word.length > 0);
    let line = "";
    const pushLine = (): void => {
      if (line) {
        lines.push(line);
        line = "";
      }
    };
    for (const word of words) {
      if (line && measure(`${line} ${word}`) <= limit) {
        line = `${line} ${word}`;
        continue;
      }
      pushLine();
      if (measure(word) <= limit) {
        line = word;
        continue;
      }
      let chunk = "";
      for (const ch of word) {
        if (chunk && measure(chunk + ch) > limit) {
          lines.push(chunk);
          chunk = ch;
        } else {
          chunk += ch;
        }
      }
      line = chunk;
    }
    pushLine();
  }
  return lines;
}

/** Clockwise perimeter points of a rounded rectangle, starting on the top edge. */
function roundedRectPerimeterPoints(
  x: number,
  y: number,
  w: number,
  h: number,
  radius: number,
): Array<[number, number]> {
  const r = Math.max(0, Math.min(radius, w / 2, h / 2));
  const pts: Array<[number, number]> = [];
  const push = (px: number, py: number): void => {
    const last = pts.at(-1);
    if (!last || last[0] !== px || last[1] !== py) pts.push([px, py]);
  };
  const arc = (cx: number, cy: number, startAngle: number): void => {
    const steps = 3;
    for (let i = 0; i <= steps; i++) {
      const angle = startAngle + (i / steps) * (Math.PI / 2);
      push(cx + Math.cos(angle) * r, cy + Math.sin(angle) * r);
    }
  };
  push(x + r, y);
  push(x + w - r, y);
  arc(x + w - r, y + r, -Math.PI / 2);
  push(x + w, y + h - r);
  arc(x + w - r, y + h - r, 0);
  push(x + r, y + h);
  arc(x + r, y + h - r, Math.PI / 2);
  push(x, y + r);
  arc(x + r, y + r, Math.PI);
  return pts;
}

export function scalePoint(
  x: number,
  y: number,
  canvasWidth: number,
  canvasHeight: number,
  viewWidth: number,
  viewHeight: number,
): { x: number; y: number } {
  const sx = canvasWidth > 0 ? viewWidth / canvasWidth : 1;
  const sy = canvasHeight > 0 ? viewHeight / canvasHeight : 1;
  return { x: x * sx, y: y * sy };
}

/** Manages active draw marks and paints them onto a transparent Canvas2D overlay. */
export class AnnotationPainter {
  private marks: ActiveMark[] = [];
  private offsets = new Map<string, GroupOffsetState>();
  private enabled = true;
  private reducedMotion = false;
  private defaultColor = DEFAULT_INK;
  private markProgress = 1;
  private labelThreshold = 0.45;

  setEnabled(enabled: boolean): void {
    this.enabled = enabled;
    if (!enabled) this.clear();
  }

  /** When enabled, pen reveals complete instantly and group offsets snap to their targets. */
  setReducedMotion(enabled: boolean): void {
    this.reducedMotion = enabled;
    if (enabled) {
      for (const off of this.offsets.values()) {
        off.currentX = off.targetX;
        off.currentY = off.targetY;
      }
    }
  }

  isReducedMotion(): boolean {
    return this.reducedMotion;
  }

  setDefaultColor(color: string): void {
    if (/^#[0-9a-f]{6}$/i.test(color)) this.defaultColor = color.toLowerCase();
  }

  isEnabled(): boolean {
    return this.enabled;
  }

  activeCount(): number {
    return this.marks.length;
  }

  /** Current interpolated offset for a group (source-canvas units); `{x: 0, y: 0}` when unset. */
  groupOffset(groupId: string): { x: number; y: number } {
    const off = groupId ? this.offsets.get(groupId) : undefined;
    return off ? { x: off.currentX, y: off.currentY } : { x: 0, y: 0 };
  }

  clear(): void {
    this.marks = [];
    this.offsets.clear();
  }

  removeGroup(groupId: string): void {
    if (!groupId) return;
    this.marks = this.marks.filter((mark) => mark.groupId !== groupId);
    this.offsets.delete(groupId);
  }

  hasGroup(groupId: string): boolean {
    return Boolean(groupId) && this.marks.some((mark) => mark.groupId === groupId);
  }

  /**
   * Accumulate `dx`/`dy` (source-canvas units) onto the group's target offset. Rendering
   * glides the current offset toward the target; op coordinates are never mutated, so lesson
   * recordings of the original ops stay clean. Non-finite components count as 0.
   */
  shiftGroup(groupId: string, dx: number, dy: number): void {
    if (!groupId) return;
    const safeDx = Number.isFinite(dx) ? dx : 0;
    const safeDy = Number.isFinite(dy) ? dy : 0;
    if (safeDx === 0 && safeDy === 0) return;
    if (!this.marks.some((mark) => mark.groupId === groupId)) return;
    let off = this.offsets.get(groupId);
    if (!off) {
      off = { currentX: 0, currentY: 0, targetX: 0, targetY: 0, lastAt: null };
      this.offsets.set(groupId, off);
    }
    off.targetX += safeDx;
    off.targetY += safeDy;
    if (this.reducedMotion) {
      off.currentX = off.targetX;
      off.currentY = off.targetY;
    }
  }

  enqueue(payload: DrawPayload, now = performance.now()): void {
    if (!this.enabled) return;
    const width = payload.canvasWidth > 0 ? payload.canvasWidth : 1280;
    const height = payload.canvasHeight > 0 ? payload.canvasHeight : 720;

    for (let i = 0; i < payload.ops.length; i++) {
      const op = payload.ops[i];
      if (op.kind === "clear") {
        this.clear();
        continue;
      }
      this.marks.push({
        op,
        groupId: payload.groupId,
        canvasWidth: width,
        canvasHeight: height,
        createdAt: now + Math.max(op.delay_ms ?? 0, i * 90),
        durationMs: DEFAULT_REVEAL_MS,
        slot: i,
      });
    }
  }

  private isSettled(off: GroupOffsetState): boolean {
    return (
      Math.abs(off.targetX - off.currentX) <= GLIDE_SNAP_EPS &&
      Math.abs(off.targetY - off.currentY) <= GLIDE_SNAP_EPS
    );
  }

  prune(now = performance.now()): boolean {
    const before = this.marks.length;
    this.marks = this.marks.filter((m) => now - m.createdAt < m.op.ttl_ms);
    for (const [groupId, off] of this.offsets) {
      if (this.isSettled(off) && !this.marks.some((m) => m.groupId === groupId)) {
        this.offsets.delete(groupId);
      }
    }
    return this.marks.length !== before;
  }

  /** Swap one group's marks in place, keeping each mark's reveal start when the count still lines up. */
  replaceGroup(payload: DrawPayload, _now = performance.now()): void {
    if (!this.enabled) return;
    const width = payload.canvasWidth > 0 ? payload.canvasWidth : 1280;
    const height = payload.canvasHeight > 0 ? payload.canvasHeight : 720;
    const existing = this.marks.filter((mark) => mark.groupId === payload.groupId);
    // Follow updates only refresh marks still on screen; an update arriving after TTL/clear must not resurrect them.
    if (existing.length === 0) return;
    const bySlot = new Map(existing.map((mark) => [mark.slot, mark]));
    const next: ActiveMark[] = [];
    for (let i = 0; i < payload.ops.length; i++) {
      const op = payload.ops[i];
      if (op.kind === "clear") continue;
      const prior = bySlot.get(i);
      if (!prior) continue;
      next.push({
        op,
        groupId: payload.groupId,
        canvasWidth: width,
        canvasHeight: height,
        createdAt: prior.createdAt,
        durationMs: prior.durationMs,
        slot: i,
      });
    }
    this.marks = [...this.marks.filter((mark) => mark.groupId !== payload.groupId), ...next];
  }

  /** Move every group offset toward its target; returns true while any glide is unfinished. */
  private advanceGroupOffsets(now: number): boolean {
    if (this.offsets.size === 0) return false;
    let animating = false;
    for (const [groupId, off] of this.offsets) {
      if (this.reducedMotion) {
        off.currentX = off.targetX;
        off.currentY = off.targetY;
      } else if (off.lastAt !== null) {
        const dt = Math.max(0, now - off.lastAt);
        if (dt > 0) {
          const k = 1 - Math.exp(-dt / GLIDE_TAU_MS);
          off.currentX += (off.targetX - off.currentX) * k;
          off.currentY += (off.targetY - off.currentY) * k;
        }
      }
      off.lastAt = now;
      if (this.isSettled(off)) {
        off.currentX = off.targetX;
        off.currentY = off.targetY;
        if (!this.marks.some((m) => m.groupId === groupId)) this.offsets.delete(groupId);
      } else {
        animating = true;
      }
    }
    return animating;
  }

  drawProjectedLabels(
    ctx: CanvasRenderingContext2D,
    labels: ReadonlyArray<ProjectedLabel>,
    viewWidth: number,
    viewHeight: number,
  ): void {
    if (!this.enabled || labels.length === 0) return;
    ctx.save();
    ctx.globalAlpha = 1;
    for (const label of labels) {
      this.drawPillLabel(ctx, label.x - 12, label.y - 30, label.text, viewWidth, viewHeight);
    }
    ctx.restore();
  }

  render(ctx: CanvasRenderingContext2D, viewWidth: number, viewHeight: number, now = performance.now()): boolean {
    this.prune(now);
    const animating = this.advanceGroupOffsets(now);
    ctx.clearRect(0, 0, viewWidth, viewHeight);
    if (!this.enabled || this.marks.length === 0) return animating;

    for (const mark of this.marks) {
      const age = now - mark.createdAt;
      if (age < 0) continue;

      const prog = this.reducedMotion ? 1 : easeOutCubic(age / mark.durationMs);
      const remaining = mark.op.ttl_ms - age;
      const alpha = remaining < FADE_OUT_MS ? Math.max(0, remaining / FADE_OUT_MS) : 1;

      this.drawMark(ctx, mark, viewWidth, viewHeight, prog, alpha);
    }
    return true;
  }

  private drawMark(
    ctx: CanvasRenderingContext2D,
    mark: ActiveMark,
    viewWidth: number,
    viewHeight: number,
    progress: number,
    alpha: number,
  ): void {
    const { op, canvasWidth, canvasHeight } = mark;
    const off = this.offsets.get(mark.groupId);
    const offX = off ? off.currentX : 0;
    const offY = off ? off.currentY : 0;
    const pos = scalePoint(op.x + offX, op.y + offY, canvasWidth, canvasHeight, viewWidth, viewHeight);
    const size = scalePoint(op.w, op.h, canvasWidth, canvasHeight, viewWidth, viewHeight);
    const to = scalePoint(op.to_x + offX, op.to_y + offY, canvasWidth, canvasHeight, viewWidth, viewHeight);
    const seed = (op.x + op.y) * 0.03;

    const ink = !op.color || op.color.toLowerCase() === DEFAULT_INK ? this.defaultColor : op.color;
    this.markProgress = progress;
    this.labelThreshold = op.kind === "label" ? 0 : op.kind === "frame" || op.kind === "path" ? 0.5 : 0.45;
    ctx.save();
    ctx.globalAlpha = alpha;
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    ctx.strokeStyle = ink;
    ctx.shadowBlur = 0;
    ctx.lineWidth = op.line_width && op.line_width > 0 ? op.line_width : 3.25;

    switch (op.kind) {
      case "circle": {
        const rx = Math.max(18, size.x * 0.5 + 10);
        const ry = Math.max(14, size.y * 0.5 + 8);
        const pts: Array<[number, number]> = [];
        const steps = 40;
        for (let i = 0; i <= steps; i++) {
          const angle = (i / steps) * Math.PI * 2.07 - 0.35;
          const wob = wobbleAt(seed, i);
          pts.push([pos.x + Math.cos(angle) * (rx + wob), pos.y + Math.sin(angle) * (ry + wob)]);
        }
        strokeSmoothPath(ctx, pts, progress);
        if (op.text && progress > 0.45) {
          this.drawPillLabel(ctx, pos.x - rx * 0.6, Math.max(14, pos.y - ry - 32), op.text, viewWidth, viewHeight);
        }
        break;
      }
      case "target": {
        const rx = Math.max(18, size.x * 0.5 + 10);
        const ry = Math.max(14, size.y * 0.5 + 8);
        const fractions = [1, 0.62, 0.3];
        for (let ring = 0; ring < fractions.length; ring++) {
          const ringProgress = Math.min(1, Math.max(0, progress * fractions.length - ring));
          if (ringProgress <= 0) continue;
          const pts: Array<[number, number]> = [];
          const steps = 36;
          for (let i = 0; i <= steps; i++) {
            const angle = (i / steps) * Math.PI * 2.02 - 0.3;
            const wob = wobbleAt(seed + ring * 3, i, 1.1);
            pts.push([
              pos.x + Math.cos(angle) * (rx * fractions[ring] + wob),
              pos.y + Math.sin(angle) * (ry * fractions[ring] + wob),
            ]);
          }
          ctx.lineWidth = Math.max(1.5, (op.line_width && op.line_width > 0 ? op.line_width : 3.25) * (ring === 0 ? 1 : 0.8));
          strokeSmoothPath(ctx, pts, ringProgress);
        }
        if (progress > 0.75) {
          ctx.beginPath();
          ctx.arc(pos.x, pos.y, 4.5, 0, Math.PI * 2);
          ctx.fillStyle = ink;
          ctx.fill();
        }
        if (op.text && progress > 0.45) {
          this.drawPillLabel(ctx, pos.x - rx * 0.6, Math.max(14, pos.y - ry - 32), op.text, viewWidth, viewHeight);
        }
        break;
      }
      case "connect": {
        const cx = (pos.x + to.x) * 0.5 + 12;
        const cy = (pos.y + to.y) * 0.5 - 18;
        const pts: Array<[number, number]> = [];
        const steps = 22;
        for (let i = 0; i <= steps; i++) {
          const t = i / steps;
          const x = (1 - t) * (1 - t) * pos.x + 2 * (1 - t) * t * cx + t * t * to.x;
          const y = (1 - t) * (1 - t) * pos.y + 2 * (1 - t) * t * cy + t * t * to.y;
          pts.push([x, y]);
        }
        strokeSmoothPath(ctx, pts, progress);
        if (progress > 0.9) {
          for (const point of [pos, to]) {
            ctx.beginPath();
            ctx.arc(point.x, point.y, 4, 0, Math.PI * 2);
            ctx.fillStyle = ink;
            ctx.fill();
          }
        }
        if (op.text && progress > 0.45) {
          this.drawPillLabel(ctx, (pos.x + to.x) * 0.5, Math.max(14, Math.min(pos.y, to.y) - 30), op.text, viewWidth, viewHeight);
        }
        break;
      }
      case "check": {
        const pts: Array<[number, number]> = [
          [pos.x + size.x * 0.05, pos.y + size.y * 0.48],
          [pos.x + size.x * 0.38, pos.y + size.y * 0.8],
          [pos.x + size.x * 0.95, pos.y + size.y * 0.15],
        ];
        strokePolyline(ctx, pts, progress);
        if (op.text && progress > 0.45) {
          this.drawPillLabel(ctx, pos.x, Math.max(14, pos.y - 30), op.text, viewWidth, viewHeight);
        }
        break;
      }
      case "cross": {
        const first: Array<[number, number]> = [
          [pos.x + size.x * 0.12, pos.y + size.y * 0.12],
          [pos.x + size.x * 0.88, pos.y + size.y * 0.88],
        ];
        const second: Array<[number, number]> = [
          [pos.x + size.x * 0.88, pos.y + size.y * 0.12],
          [pos.x + size.x * 0.12, pos.y + size.y * 0.88],
        ];
        strokePolyline(ctx, first, Math.min(1, progress * 2));
        strokePolyline(ctx, second, Math.max(0, progress * 2 - 1));
        if (op.text && progress > 0.45) {
          this.drawPillLabel(ctx, pos.x, Math.max(14, pos.y - 30), op.text, viewWidth, viewHeight);
        }
        break;
      }
      case "write": {
        if (op.text && progress > 0.25) {
          const reveal = Math.min(1, (progress - 0.25) / 0.75);
          ctx.save();
          ctx.font = '600 15px "Segoe UI", system-ui, sans-serif';
          ctx.shadowBlur = 0;
          const measure = (t: string): number => ctx.measureText(t).width;
          const fallbackW = scalePoint(160, 0, canvasWidth, canvasHeight, viewWidth, viewHeight).x;
          const maxW = Math.min(size.x > 0 ? size.x : fallbackW, Math.max(24, viewWidth - 16));
          const lines = wrapTextLines(measure, op.text, maxW);
          if (lines.length > 0) {
            const lineH = 19;
            const startX = Math.min(Math.max(pos.x, 4), Math.max(4, viewWidth - maxW - 4));
            const top = Math.min(
              Math.max(pos.y, 4),
              Math.max(4, viewHeight - lines.length * lineH - 4),
            );
            const totalChars = lines.reduce((sum, line) => sum + line.length, 0);
            let budget = Math.max(1, Math.ceil(totalChars * reveal));
            ctx.fillStyle = ink;
            for (let i = 0; i < lines.length && budget > 0; i++) {
              const shownLine = lines[i].slice(0, budget);
              budget -= shownLine.length;
              const y = top + 16 + i * lineH;
              ctx.fillText(shownLine, startX, y);
              ctx.beginPath();
              ctx.moveTo(startX, y + 6);
              ctx.lineTo(startX + measure(shownLine), y + 6);
              strokeGlow(ctx);
            }
          }
          ctx.restore();
        }
        break;
      }
      case "arrow": {
        const cx = (pos.x + to.x) * 0.5 + 16;
        const cy = (pos.y + to.y) * 0.5 - 24;
        const pts: Array<[number, number]> = [];
        const steps = 22;
        for (let i = 0; i <= steps; i++) {
          const t = i / steps;
          const x = (1 - t) * (1 - t) * pos.x + 2 * (1 - t) * t * cx + t * t * to.x;
          const y = (1 - t) * (1 - t) * pos.y + 2 * (1 - t) * t * cy + t * t * to.y;
          pts.push([x, y]);
        }
        strokeSmoothPath(ctx, pts, progress);
        if (progress > 0.85) {
          const angle = Math.atan2(to.y - cy, to.x - cx);
          ctx.beginPath();
          ctx.moveTo(to.x, to.y);
          ctx.lineTo(to.x - 13 * Math.cos(angle - 0.45), to.y - 13 * Math.sin(angle - 0.45));
          ctx.moveTo(to.x, to.y);
          ctx.lineTo(to.x - 13 * Math.cos(angle + 0.45), to.y - 13 * Math.sin(angle + 0.45));
          strokeGlow(ctx);
        }
        if (op.text && progress > 0.45) {
          this.drawPillLabel(ctx, pos.x, Math.max(14, pos.y - 30), op.text, viewWidth, viewHeight);
        }
        break;
      }
      case "underline": {
        const pts: Array<[number, number]> = [];
        const steps = 20;
        for (let i = 0; i <= steps; i++) {
          const t = i / steps;
          pts.push([pos.x + size.x * t, pos.y + Math.sin(t * 9 + seed) * 1.6]);
        }
        strokeSmoothPath(ctx, pts, progress);
        break;
      }
      case "frame": {
        const perimeter = roundedRectPerimeterPoints(pos.x, pos.y, size.x, size.y, 10);
        strokePolyline(ctx, perimeter, progress, true);
        if (op.text && progress > 0.5) {
          this.drawPillLabel(ctx, pos.x, Math.max(14, pos.y - 30), op.text, viewWidth, viewHeight);
        }
        break;
      }
      case "label": {
        if (op.text) {
          this.drawPillLabel(ctx, pos.x, pos.y, op.text, viewWidth, viewHeight);
        }
        break;
      }
      case "path": {
        const rawPts = op.points ?? [];
        if (rawPts.length >= 2) {
          const scaled: Array<[number, number]> = rawPts.map(([px, py]) => {
            const sp = scalePoint(px + offX, py + offY, canvasWidth, canvasHeight, viewWidth, viewHeight);
            return [sp.x, sp.y];
          });
          if (op.closed && scaled.length >= 3) {
            scaled.push(scaled[0]);
          }
          if (op.fill && op.closed && progress > 0.35) {
            ctx.save();
            ctx.globalAlpha = alpha * Math.min(0.28, (progress - 0.35) * 0.45);
            ctx.fillStyle = op.fill;
            ctx.beginPath();
            ctx.moveTo(scaled[0][0], scaled[0][1]);
            for (let i = 1; i < scaled.length; i++) {
              ctx.lineTo(scaled[i][0], scaled[i][1]);
            }
            ctx.closePath();
            ctx.fill();
            ctx.restore();
          }
          strokePolyline(ctx, scaled, progress, Boolean(op.closed));
          if (op.text && progress > 0.5) {
            this.drawPillLabel(ctx, scaled[0][0], Math.max(14, scaled[0][1] - 30), op.text, viewWidth, viewHeight);
          }
        }
        break;
      }
      case "point": {
        const radius = Math.max(9, Math.min(20, Math.min(size.x, size.y) * 0.22 || 12));
        const grow = this.reducedMotion ? 1 : easeOutBack(Math.min(1, progress * 1.25));
        ctx.beginPath();
        ctx.arc(pos.x, pos.y, Math.max(2, radius * grow), 0, Math.PI * 2);
        strokeGlow(ctx);
        if (progress > 0.2) {
          ctx.beginPath();
          ctx.arc(pos.x, pos.y, 4.5, 0, Math.PI * 2);
          ctx.fillStyle = ink;
          ctx.fill();
        }
        if (op.text && progress > 0.45) {
          this.drawPillLabel(ctx, pos.x - radius, Math.max(14, pos.y - radius - 32), op.text, viewWidth, viewHeight);
        }
        break;
      }
      case "clear":
        break;
    }

    ctx.restore();
  }

  private drawPillLabel(
    ctx: CanvasRenderingContext2D,
    x: number,
    y: number,
    text: string,
    viewWidth: number,
    viewHeight: number,
  ): void {
    ctx.save();
    ctx.font = '600 12.5px "Segoe UI", system-ui, sans-serif';
    const textWidth = ctx.measureText(text).width;
    const padX = 10;
    const pillW = textWidth + padX * 2;
    const pillH = 26;
    const left = Math.max(8, Math.min(x, Math.max(8, viewWidth - pillW - 8)));
    const top = Math.max(8, Math.min(y, Math.max(8, viewHeight - pillH - 8)));

    if (!this.reducedMotion) {
      const pop = Math.min(1, Math.max(0, (this.markProgress - this.labelThreshold) / 0.3));
      const scale = 0.88 + 0.12 * easeOutBack(pop);
      if (Math.abs(scale - 1) > 0.002) {
        const cx = left + pillW / 2;
        const cy = top + pillH / 2;
        ctx.translate(cx, cy);
        ctx.scale(scale, scale);
        ctx.translate(-cx, -cy);
      }
    }
    ctx.shadowBlur = 0;
    ctx.fillStyle = "rgba(15, 19, 30, 0.92)";
    ctx.beginPath();
    ctx.roundRect(left, top, pillW, pillH, 999);
    ctx.fill();
    ctx.save();
    ctx.globalAlpha *= 0.35;
    ctx.strokeStyle = GLOW_COLOR;
    ctx.lineWidth = 4.2;
    ctx.stroke();
    ctx.restore();
    ctx.strokeStyle = GLOW_COLOR;
    ctx.lineWidth = 1.4;
    ctx.stroke();

    ctx.fillStyle = "#eef2ff";
    ctx.fillText(text, left + padX, top + 17);
    ctx.restore();
  }
}

export type { DrawOp, DrawPayload };

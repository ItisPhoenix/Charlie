import { describe, expect, it } from "vitest";
import { AnnotationPainter, scalePoint, wrapTextLines } from "../src/annotate/painter";

interface RecordedPoint {
  x: number;
  y: number;
}

/** Canvas2D stub that records text/points and every shadowBlur assignment. */
function makeRecordingCtx() {
  const rec = {
    fillText: [] as Array<{ text: string; x: number; y: number }>,
    moveTo: [] as RecordedPoint[],
    lineTo: [] as RecordedPoint[],
    shadowBlurValues: [] as number[],
    globalAlphaValues: [] as number[],
    strokeCount: 0,
    fillCount: 0,
  };
  const target: Record<string, unknown> = {
    measureText: (text: string) => ({ width: text.length * 7 }),
    fillText: (text: string, x: number, y: number) => {
      rec.fillText.push({ text, x, y });
    },
    moveTo: (x: number, y: number) => {
      rec.moveTo.push({ x, y });
    },
    lineTo: (x: number, y: number) => {
      rec.lineTo.push({ x, y });
    },
    stroke: () => {
      rec.strokeCount += 1;
    },
    fill: () => {
      rec.fillCount += 1;
    },
  };
  const ctx = new Proxy(target, {
    get(t, prop) {
      if (typeof prop === "string" && prop in t) return t[prop];
      return () => undefined;
    },
    set(t, prop, value) {
      t[prop as string] = value;
      if (prop === "shadowBlur") rec.shadowBlurValues.push(value as number);
      if (prop === "globalAlpha") rec.globalAlphaValues.push(value as number);
      return true;
    },
  }) as unknown as CanvasRenderingContext2D;
  return { ctx, rec };
}

describe("AnnotationPainter", () => {
  it("scales 1280x720 virtual coordinates to monitor viewport", () => {
    const pt = scalePoint(640, 360, 1280, 720, 1920, 1080);
    expect(pt).toEqual({ x: 960, y: 540 });
  });

  it("enqueues ops, honors clear, and expires marks after ttl_ms", () => {
    const painter = new AnnotationPainter();
    painter.enqueue(
      {
        groupId: "g1",
        canvasWidth: 1280,
        canvasHeight: 720,
        ops: [
          { kind: "circle", x: 300, y: 200, w: 80, h: 40, to_x: 300, to_y: 200, color: "#7a2cff", ttl_ms: 2000 },
          { kind: "label", x: 300, y: 150, w: 80, h: 24, to_x: 300, to_y: 150, text: "Click", color: "#7a2cff", ttl_ms: 2000 },
        ],
      },
      1000,
    );
    expect(painter.activeCount()).toBe(2);

    painter.prune(3200);
    expect(painter.activeCount()).toBe(0);

    painter.enqueue(
      {
        groupId: "g2",
        canvasWidth: 1280,
        canvasHeight: 720,
        ops: [
          { kind: "underline", x: 100, y: 100, w: 120, h: 12, to_x: 100, to_y: 100, color: "#7a2cff", ttl_ms: 5000 },
          { kind: "clear", x: 0, y: 0, w: 0, h: 0, to_x: 0, to_y: 0, color: "#7a2cff", ttl_ms: 500 },
        ],
      },
      4000,
    );
    expect(painter.activeCount()).toBe(0);
  });

  it("drops marks when disabled and renders every helper kind without shadowBlur", () => {
    const painter = new AnnotationPainter();
    const { ctx, rec } = makeRecordingCtx();
    const circle = { kind: "circle" as const, x: 300, y: 200, w: 80, h: 40, to_x: 300, to_y: 200, color: "#7a2cff", ttl_ms: 5000 };
    painter.enqueue(
      {
        groupId: "helpers",
        canvasWidth: 1280,
        canvasHeight: 720,
        ops: [
          circle,
          { kind: "target", x: 300, y: 200, w: 80, h: 40, to_x: 300, to_y: 200, color: "#7a2cff", ttl_ms: 5000 },
          { kind: "connect", x: 100, y: 100, w: 20, h: 20, to_x: 300, to_y: 200, color: "#22d3ee", ttl_ms: 5000 },
          { kind: "arrow", x: 100, y: 300, w: 20, h: 20, to_x: 300, to_y: 350, color: "#7a2cff", ttl_ms: 5000 },
          { kind: "underline", x: 100, y: 400, w: 120, h: 12, to_x: 0, to_y: 0, color: "#7a2cff", ttl_ms: 5000 },
          { kind: "point", x: 300, y: 220, w: 80, h: 40, to_x: 0, to_y: 0, color: "#7a2cff", ttl_ms: 5000 },
          { kind: "frame", x: 100, y: 450, w: 120, h: 60, to_x: 0, to_y: 0, color: "#7a2cff", ttl_ms: 5000 },
          { kind: "check", x: 100, y: 100, w: 50, h: 50, to_x: 0, to_y: 0, color: "#7a2cff", ttl_ms: 5000 },
          { kind: "cross", x: 200, y: 100, w: 50, h: 50, to_x: 0, to_y: 0, color: "#7a2cff", ttl_ms: 5000 },
          { kind: "path", x: 0, y: 0, w: 0, h: 0, to_x: 0, to_y: 0, points: [[400, 100], [450, 150], [400, 200]] as Array<[number, number]>, closed: true, fill: "#22d3ee", color: "#7a2cff", ttl_ms: 5000 },
          { kind: "write", x: 400, y: 300, w: 120, h: 30, to_x: 0, to_y: 0, text: "Try this", color: "#7a2cff", ttl_ms: 5000 },
          { kind: "label", x: 1260, y: 710, w: 50, h: 20, to_x: 0, to_y: 0, text: "Edge", color: "#7a2cff", ttl_ms: 5000 },
        ],
      },
      1000,
    );
    expect(painter.render(ctx, 1280, 720, 3000)).toBe(true);
    expect(rec.strokeCount).toBeGreaterThan(0);
    expect(rec.shadowBlurValues.length).toBeGreaterThan(0);
    expect(rec.shadowBlurValues.every((value) => value === 0)).toBe(true);
    painter.setEnabled(false);
    expect(painter.activeCount()).toBe(0);
    painter.enqueue(
      {
        groupId: "blocked",
        canvasWidth: 1280,
        canvasHeight: 720,
        ops: [{ kind: "circle", x: 300, y: 200, w: 80, h: 40, to_x: 0, to_y: 0, color: "#7a2cff", ttl_ms: 5000 }],
      },
      2000,
    );
    expect(painter.activeCount()).toBe(0);
  });

  it("glides group offsets without mutating ops, accumulates shifts, and ignores bad shifts", () => {
    const { ctx } = makeRecordingCtx();
    const make = (groupId: string, x: number) => ({
      groupId,
      canvasWidth: 1280,
      canvasHeight: 720,
      ops: [
        { kind: "circle" as const, x, y: 100, w: 40, h: 40, to_x: x, to_y: 100, color: "#7a2cff", ttl_ms: 5000 },
        { kind: "path" as const, x: 0, y: 0, w: 0, h: 0, to_x: 0, to_y: 0, points: [[x, 100], [x + 10, 110]] as Array<[number, number]>, color: "#7a2cff", ttl_ms: 5000 },
      ],
    });
    const painter = new AnnotationPainter();
    const payloadA = make("a", 100);
    const payloadB = make("b", 300);
    painter.enqueue(payloadA, 1000);
    painter.enqueue(payloadB, 1000);

    painter.shiftGroup("a", 25, -10);
    // Not yet rendered: the glide has not moved, and the source ops are untouched.
    expect(painter.groupOffset("a")).toEqual({ x: 0, y: 0 });
    expect([payloadA.ops[0].x, payloadA.ops[0].y]).toEqual([100, 100]);
    expect(payloadA.ops[1].points?.[0]).toEqual([100, 100]);

    painter.render(ctx, 1280, 720, 1100);
    expect(painter.groupOffset("a")).toEqual({ x: 0, y: 0 });

    painter.render(ctx, 1280, 720, 1180);
    const mid = painter.groupOffset("a");
    expect(mid.x).toBeGreaterThan(0);
    expect(mid.x).toBeLessThan(25);
    expect(mid.x).toBeCloseTo(25 * (1 - Math.exp(-1)), 1);
    expect(mid.y).toBeCloseTo(-10 * (1 - Math.exp(-1)), 1);
    expect([payloadA.ops[0].x, payloadA.ops[0].y]).toEqual([100, 100]);
    expect(payloadA.ops[1].points?.[0]).toEqual([100, 100]);

    painter.render(ctx, 1280, 720, 2500);
    expect(painter.groupOffset("a")).toEqual({ x: 25, y: -10 });
    expect(painter.groupOffset("b")).toEqual({ x: 0, y: 0 });
    expect([payloadB.ops[0].x, payloadB.ops[0].y]).toEqual([300, 100]);

    // Repeated shifts accumulate onto the target; zero/non-finite/unknown-group shifts are no-ops.
    painter.shiftGroup("a", 5, 5);
    painter.shiftGroup("a", 0, 0);
    painter.shiftGroup("a", Number.NaN, Number.POSITIVE_INFINITY);
    painter.shiftGroup("missing", 10, 10);
    painter.render(ctx, 1280, 720, 2580);
    expect(painter.groupOffset("a").x).toBeCloseTo(25 + 5 * (1 - Math.exp(-1)), 1);
    painter.render(ctx, 1280, 720, 4000);
    expect(painter.groupOffset("a")).toEqual({ x: 30, y: -5 });
    expect(painter.groupOffset("missing")).toEqual({ x: 0, y: 0 });
  });

  it("resets offsets on removeGroup and clear", () => {
    const { ctx } = makeRecordingCtx();
    const painter = new AnnotationPainter();
    const mark = (groupId: string) => ({
      groupId,
      canvasWidth: 1280,
      canvasHeight: 720,
      ops: [
        { kind: "circle" as const, x: 100, y: 100, w: 40, h: 40, to_x: 100, to_y: 100, color: "#7a2cff", ttl_ms: 5000 },
        { kind: "label" as const, x: 120, y: 80, w: 40, h: 20, to_x: 120, to_y: 80, text: groupId, color: "#7a2cff", ttl_ms: 5000 },
      ],
    });
    painter.enqueue(mark("a"), 1000);
    painter.enqueue(mark("b"), 1000);
    painter.shiftGroup("a", 10, 10);
    painter.shiftGroup("b", -5, 3);
    painter.render(ctx, 1280, 720, 1100);
    painter.render(ctx, 1280, 720, 3000);
    expect(painter.groupOffset("a")).toEqual({ x: 10, y: 10 });
    expect(painter.groupOffset("b")).toEqual({ x: -5, y: 3 });

    painter.removeGroup("a");
    expect(painter.activeCount()).toBe(2);
    expect(painter.groupOffset("a")).toEqual({ x: 0, y: 0 });
    expect(painter.groupOffset("b")).toEqual({ x: -5, y: 3 });

    painter.clear();
    expect(painter.activeCount()).toBe(0);
    expect(painter.groupOffset("b")).toEqual({ x: 0, y: 0 });
  });

  it("keeps rendering while a glide outlives its expired marks", () => {
    const { ctx } = makeRecordingCtx();
    const painter = new AnnotationPainter();
    painter.enqueue(
      {
        groupId: "g",
        canvasWidth: 1280,
        canvasHeight: 720,
        ops: [{ kind: "circle", x: 100, y: 100, w: 40, h: 40, to_x: 100, to_y: 100, color: "#7a2cff", ttl_ms: 300 }],
      },
      1000,
    );
    painter.shiftGroup("g", 40, 0);
    expect(painter.render(ctx, 1280, 720, 1100)).toBe(true);
    // Mark expired at 1300, but the glide is still travelling.
    expect(painter.render(ctx, 1280, 720, 1350)).toBe(true);
    expect(painter.activeCount()).toBe(0);
    const mid = painter.groupOffset("g");
    expect(mid.x).toBeGreaterThan(0);
    expect(mid.x).toBeLessThan(40);
    expect(painter.render(ctx, 1280, 720, 1600)).toBe(false);
    expect(painter.groupOffset("g")).toEqual({ x: 0, y: 0 });
  });

  it("snaps offsets and completes pen reveals instantly under reduced motion", () => {
    const painter = new AnnotationPainter();
    painter.setReducedMotion(true);
    expect(painter.isReducedMotion()).toBe(true);
    const { ctx, rec } = makeRecordingCtx();
    painter.enqueue(
      {
        groupId: "g",
        canvasWidth: 1280,
        canvasHeight: 720,
        ops: [
          { kind: "write", x: 100, y: 100, w: 400, h: 30, to_x: 0, to_y: 0, text: "Hello world this is reduced", color: "#7a2cff", ttl_ms: 2000 },
        ],
      },
      1000,
    );
    painter.shiftGroup("g", 30, -20);
    expect(painter.groupOffset("g")).toEqual({ x: 30, y: -20 });

    // 10ms after creation a normal reveal would show nothing yet (gated at progress 0.25).
    expect(painter.render(ctx, 1280, 720, 1010)).toBe(true);
    expect(rec.fillText.map((call) => call.text)).toContain("Hello world this is reduced");

    // Fades are still time-based: near expiry the recorded alpha drops below 1.
    expect(painter.render(ctx, 1280, 720, 2900)).toBe(true);
    expect(rec.globalAlphaValues.some((value) => value > 0 && value < 1)).toBe(true);

    // Enabling reduced motion mid-glide snaps the current offset to target.
    const gliding = new AnnotationPainter();
    const glideCtx = makeRecordingCtx();
    gliding.enqueue(
      {
        groupId: "g",
        canvasWidth: 1280,
        canvasHeight: 720,
        ops: [{ kind: "circle", x: 100, y: 100, w: 40, h: 40, to_x: 100, to_y: 100, color: "#7a2cff", ttl_ms: 5000 }],
      },
      1000,
    );
    gliding.shiftGroup("g", 20, 0);
    gliding.render(glideCtx.ctx, 1280, 720, 1100);
    gliding.render(glideCtx.ctx, 1280, 720, 1180);
    expect(gliding.groupOffset("g").x).toBeGreaterThan(0);
    expect(gliding.groupOffset("g").x).toBeLessThan(20);
    gliding.setReducedMotion(true);
    expect(gliding.groupOffset("g")).toEqual({ x: 20, y: 0 });
  });

  it("wraps write text within op.w and clamps the block inside the viewport", () => {
    const painter = new AnnotationPainter();
    const { ctx, rec } = makeRecordingCtx();
    const text = "one two three four five six seven eight nine";
    painter.enqueue(
      {
        groupId: "g",
        canvasWidth: 1280,
        canvasHeight: 720,
        ops: [{ kind: "write", x: 1200, y: 690, w: 160, h: 30, to_x: 0, to_y: 0, text, color: "#7a2cff", ttl_ms: 5000 }],
      },
      1000,
    );
    expect(painter.render(ctx, 1280, 720, 1900)).toBe(true);
    expect(rec.fillText.length).toBeGreaterThan(1);
    expect(rec.fillText.map((call) => call.text).join(" ")).toBe(text);
    for (const call of rec.fillText) {
      expect(call.x).toBeGreaterThanOrEqual(4);
      expect(call.x + call.text.length * 7).toBeLessThanOrEqual(1280);
      expect(call.y).toBeLessThanOrEqual(720);
    }
  });

  it("traces the fixed frame perimeter instead of growing from the top-left", () => {
    const framePainter = new AnnotationPainter();
    const partial = makeRecordingCtx();
    framePainter.enqueue(
      {
        groupId: "g",
        canvasWidth: 1280,
        canvasHeight: 720,
        ops: [{ kind: "frame", x: 100, y: 100, w: 200, h: 100, to_x: 0, to_y: 0, color: "#7a2cff", ttl_ms: 5000 }],
      },
      1000,
    );
    // Partial progress already reaches the right edge of the fixed rect.
    expect(framePainter.render(partial.ctx, 1280, 720, 1130)).toBe(true);
    const partialMaxX = Math.max(...partial.rec.lineTo.map((pt) => pt.x));
    expect(partialMaxX).toBeCloseTo(300, 0);
    // Trace starts on the top edge (after the corner radius), not at the corner itself.
    expect(partial.rec.moveTo[0].y).toBe(100);
    expect(partial.rec.moveTo[0].x).toBeGreaterThan(100);

    const full = makeRecordingCtx();
    expect(framePainter.render(full.ctx, 1280, 720, 2000)).toBe(true);
    const xs = [...full.rec.moveTo, ...full.rec.lineTo].map((pt) => pt.x);
    const ys = [...full.rec.moveTo, ...full.rec.lineTo].map((pt) => pt.y);
    expect(Math.min(...xs)).toBe(100);
    expect(Math.max(...xs)).toBe(300);
    expect(Math.min(...ys)).toBe(100);
    expect(Math.max(...ys)).toBe(200);
  });
});

describe("AnnotationPainter follow updates", () => {
  const mark = (x: number) => ({ kind: "circle" as const, x, y: 200, w: 80, h: 40, to_x: x, to_y: 200, color: "#7a2cff", ttl_ms: 5000 });

  it("updates an existing group in place and ignores updates for expired or cleared groups", () => {
    const painter = new AnnotationPainter();
    const { ctx } = makeRecordingCtx();
    painter.enqueue({ groupId: "g1", canvasWidth: 1280, canvasHeight: 720, ops: [mark(100)] }, 1000);
    painter.replaceGroup({ groupId: "g1", canvasWidth: 1280, canvasHeight: 720, ops: [mark(160)] }, 1200);
    expect(painter.activeCount()).toBe(1);
    expect(painter.render(ctx, 1280, 720, 1300)).toBe(true);
    // An update arriving after the TTL must not resurrect the expired mark.
    painter.prune(7000);
    expect(painter.activeCount()).toBe(0);
    painter.replaceGroup({ groupId: "g1", canvasWidth: 1280, canvasHeight: 720, ops: [mark(220)] }, 7100);
    expect(painter.activeCount()).toBe(0);
    painter.replaceGroup({ groupId: "never", canvasWidth: 1280, canvasHeight: 720, ops: [mark(220)] }, 7200);
    expect(painter.activeCount()).toBe(0);
  });

  it("keeps only surviving slots when a partial group update arrives after one mark expired", () => {
    const painter = new AnnotationPainter();
    const { ctx } = makeRecordingCtx();
    const short = { ...mark(100), ttl_ms: 1000 };
    const long = { ...mark(300), ttl_ms: 5000 };
    painter.enqueue({ groupId: "g2", canvasWidth: 1280, canvasHeight: 720, ops: [short, long] }, 1000);
    painter.prune(2500);
    expect(painter.activeCount()).toBe(1);
    painter.replaceGroup({ groupId: "g2", canvasWidth: 1280, canvasHeight: 720, ops: [mark(120), mark(320)] }, 2600);
    expect(painter.activeCount()).toBe(1);
    expect(painter.render(ctx, 1280, 720, 2700)).toBe(true);
  });
});

describe("wrapTextLines", () => {
  const measure = (text: string): number => text.length * 10;

  it("wraps greedily on word boundaries", () => {
    expect(wrapTextLines(measure, "the quick brown fox", 50)).toEqual(["the", "quick", "brown", "fox"]);
    expect(wrapTextLines(measure, "aa bb cc", 50)).toEqual(["aa bb", "cc"]);
  });

  it("breaks words wider than the limit by character", () => {
    expect(wrapTextLines(measure, "abcdefghij", 30)).toEqual(["abc", "def", "ghi", "j"]);
  });

  it("honors explicit newlines and skips blank paragraphs", () => {
    expect(wrapTextLines(measure, "ab\ncd ef", 50)).toEqual(["ab", "cd ef"]);
    expect(wrapTextLines(measure, "ab\n\ncd", 50)).toEqual(["ab", "cd"]);
    expect(wrapTextLines(measure, "", 50)).toEqual([]);
    expect(wrapTextLines(measure, "   ", 50)).toEqual([]);
  });

  it("keeps a single line when the width is not finite-positive", () => {
    expect(wrapTextLines(measure, "aa bb", 0)).toEqual(["aa bb"]);
    expect(wrapTextLines(measure, "aa bb", Number.NaN)).toEqual(["aa bb"]);
  });
});

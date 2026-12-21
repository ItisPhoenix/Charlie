import { describe, expect, it } from "vitest";
import { ACTOR_MOVE_MS, CharlieCursor, easeOutCubic } from "../src/companion/actor";
import { COMET_BASE_SCALE, CURSOR_VERTICES, Comet, flightControl, flightDuration, flightPoint, flightScale } from "../src/companion/comet";
import { debugBoxesEnabled, debugSourceColor, drawDebugBoxes } from "../src/companion/debugBoxes";
import { lassoRegion } from "../src/companion/lasso";
import { AURORA, Blend, BLEND_MS, HAND, INK, PALETTE, POINTER_FILL, POINTER_OUTLINE, STATE_COLORS, SUPPORT, nextIndex } from "../src/companion/palette";
import { DEFAULT_PREFS } from "../src/notch/model";

describe("comet palette", () => {
  it("never picks the colour it already has", () => {
    for (let current = 0; current < PALETTE.length; current++) {
      for (const r of [0, 0.3, 0.5, 0.999]) expect(nextIndex(current, () => r)).not.toBe(current);
    }
  });

  it("can reach every other colour", () => {
    const seen = new Set(Array.from({ length: 200 }, (_, i) => nextIndex(0, () => i / 200)));
    expect(seen.size).toBe(PALETTE.length - 1);
  });

  it("blends to the hand-back amber and settles there", () => {
    const blend = new Blend();
    blend.shift(0, HAND);
    expect(blend.blending(BLEND_MS / 2)).toBe(true);
    expect(blend.colors(BLEND_MS)).toEqual(["rgb(251,191,36)", "rgb(253,230,138)"]);
  });

  it("uses the Aurora pointer with an ink outline and a pastel pair per state", () => {
    expect(AURORA).toEqual(["#c4b5fd", "#a5f3d0"]);
    expect(POINTER_FILL).toBe(AURORA[0]);
    expect(POINTER_OUTLINE).toBe("#1a1a1a");
    expect(STATE_COLORS.idle).toEqual(AURORA);
    const pairs = new Set((["idle", "listen", "think", "act", "done", "hand"] as const).map((s) => STATE_COLORS[s].join()));
    expect(pairs.size).toBe(6);
    expect(STATE_COLORS.done).toEqual([SUPPORT, INK]);
    expect(STATE_COLORS.hand).toEqual(["#fbbf24", "#fde68a"]);
  });
});

describe("comet follow", () => {
  it("flies a lifted quadratic Bezier to a point, holds, and respects reduced motion", () => {
    const from = { x: 0, y: 0 };
    const to = { x: 300, y: 100 };
    const control = flightControl(from, to);
    const distance = Math.hypot(to.x - from.x, to.y - from.y);
    expect(control.x).toBeCloseTo(150, 5);
    expect(control.y).toBeCloseTo(50 - distance * 0.2, 5);
    const mid = flightPoint(from, control, to, 0.5);
    expect(mid.x).toBeCloseTo(150, 5);
    expect(mid.y).toBeLessThan(50);
    expect(flightScale(0)).toBe(1);
    expect(flightScale(0.5)).toBeGreaterThan(1);
    expect(flightScale(1)).toBe(1);

    // Flights stay snappy (at most 90 ms) and never block clicks.
    expect(flightDuration(0)).toBeGreaterThanOrEqual(50);
    expect(flightDuration(0)).toBeLessThanOrEqual(90);
    expect(flightDuration(distance)).toBeLessThanOrEqual(90);
    expect(flightDuration(5000)).toBeLessThanOrEqual(90);

    const comet = new Comet();
    comet.showTrail = false;
    comet.flyTo(300, 100, 0);
    expect(comet.animating(0)).toBe(true);
    const duration = flightDuration(distance);
    comet.update(duration / 2);
    expect(comet.x).toBeGreaterThan(0);
    expect(comet.x).toBeLessThan(300);
    expect(comet.y).toBeLessThan(50);
    comet.update(duration);
    expect(comet.x).toBe(300);
    expect(comet.y).toBe(100);
    expect(comet.animating(duration + 1000)).toBe(false);
  });

  it("reduced_motion_disables_flight", () => {
    const comet = new Comet();
    comet.setReducedMotion(true);
    comet.flyTo(300, 200, 0);
    expect(comet.x).toBe(300);
    expect(comet.y).toBe(200);
    expect(comet.animating(1000)).toBe(false);
    comet.update(200);
    expect(comet.x).toBe(300);
    expect(comet.y).toBe(200);
    // Turning reduced motion on mid-flight snaps to the final point.
    const flying = new Comet();
    flying.flyTo(280, 120, 0);
    flying.update(20);
    expect(flying.x).toBeLessThan(280);
    flying.setReducedMotion(true);
    expect(flying.x).toBe(280);
    expect(flying.y).toBe(120);
    expect(flying.animating(1000)).toBe(false);
  });
});

describe("debug boxes", () => {
  it("debug_boxes_off_by_default", () => {
    expect(debugBoxesEnabled(DEFAULT_PREFS)).toBe(false);
    expect(debugBoxesEnabled(undefined)).toBe(false);
    expect(debugBoxesEnabled({ ...DEFAULT_PREFS, debugBoxes: true })).toBe(true);
  });

  it("draws each snapshot item with its source colour and id", () => {
    const colors = ["uia", "ocr", "icon", "ground"].map(debugSourceColor);
    expect(new Set(colors).size).toBe(4);
    const calls = { strokes: [] as Array<[number, number, number, number]>, labels: [] as string[], styles: [] as string[] };
    const target: Record<string, unknown> = {
      measureText: (text: string) => ({ width: text.length * 6 }),
      strokeRect: (x: number, y: number, width: number, height: number) => calls.strokes.push([x, y, width, height]),
      fillText: (text: string) => calls.labels.push(text),
    };
    const ctx = new Proxy(target, {
      get(object, prop) {
        if (typeof prop === "string" && prop in object) return object[prop];
        return () => undefined;
      },
      set(object, prop, value) {
        if (prop === "strokeStyle" || prop === "fillStyle") calls.styles.push(String(value));
        if (typeof prop === "string") object[prop] = value;
        return true;
      },
    }) as unknown as CanvasRenderingContext2D;
    drawDebugBoxes(
      ctx,
      [
        { id: 4, source: "uia", rect: { x: 10, y: 20, width: 80, height: 30 } },
        { id: 7, source: "ocr", rect: { x: 120, y: 200, width: 60, height: 20 } },
        { id: 8, source: "bad", rect: { x: Number.NaN, y: 0, width: 10, height: 10 } },
      ],
      640,
      480,
    );
    expect(calls.strokes).toHaveLength(2);
    expect(calls.labels).toEqual(["#4 uia", "#7 ocr"]);
    expect(calls.styles).toContain(debugSourceColor("uia"));
    expect(calls.styles).toContain(debugSourceColor("ocr"));
  });
});

describe("Charlie's own background cursor", () => {
  it("eases smoothly to a target and fades out when the run ends", () => {
    expect(easeOutCubic(0)).toBe(0);
    expect(easeOutCubic(1)).toBe(1);
    let last = 0;
    for (let i = 1; i <= 10; i += 1) {
      const value = easeOutCubic(i / 10);
      expect(value).toBeGreaterThanOrEqual(last);
      last = value;
    }
    const actor = new CharlieCursor();
    actor.handle({ kind: "move", x: 400, y: 300, rect: { x: 360, y: 280, width: 80, height: 40 } }, 1000, { width: 1000, height: 800 });
    actor.update(1016);
    expect(actor.visible).toBe(true);
    expect(actor.x).toBeLessThan(500);
    actor.update(1000 + ACTOR_MOVE_MS);
    expect(actor.x).toBeCloseTo(400, 1);
    expect(actor.y).toBeCloseTo(300, 1);
    actor.handle({ kind: "click", x: 400, y: 300, action: "double_click" }, 1400, { width: 1000, height: 800 });
    expect(actor.animating(1400)).toBe(true);
    actor.handle({ kind: "clear" }, 1700, { width: 1000, height: 800 });
    for (let t = 1700; t <= 2300; t += 16) actor.update(t);
    expect(actor.visible).toBe(false);
  });
});

describe("circle to ask", () => {
  const ring = Array.from({ length: 12 }, (_, i) => ({ x: 200 + 50 * Math.cos(i / 2), y: 100 + 30 * Math.sin(i / 2) }));

  it("turns a circle into its bounding box", () => {
    const r = lassoRegion(ring);
    expect(r?.width).toBeGreaterThan(90);
    expect(r?.height).toBeGreaterThan(50);
  });

  it("ignores clicks and tiny scribbles", () => {
    expect(lassoRegion(ring.slice(0, 3))).toBeNull();
    expect(lassoRegion(ring.map((p) => ({ x: p.x / 10, y: p.y / 10 })))).toBeNull();
  });
});

describe("speech", () => {
  it("marks land as the sentence starts and the turn waits for it to end", async () => {
    const { speak } = await import("../src/companion/speech");
    globalThis.SpeechSynthesisUtterance = class {
      onstart: (() => void) | null = null;
      onend: (() => void) | null = null;
      onerror: (() => void) | null = null;
      constructor(public text: string) {}
    } as unknown as typeof SpeechSynthesisUtterance;
    const spoken: SpeechSynthesisUtterance[] = [];
    let started = false;
    const done = speak("Click Save.", () => (started = true), { speak: (u) => spoken.push(u), cancel: () => {} });
    expect(started).toBe(false);
    spoken[0].onstart?.({} as SpeechSynthesisEvent);
    expect(started).toBe(true);
    spoken[0].onend?.({} as SpeechSynthesisEvent);
    await expect(done).resolves.toBeUndefined();
  });
});

describe("speech failure", () => {
  it("still shows the caption and marks when the voice cannot play", async () => {
    const { speak } = await import("../src/companion/speech");
    const spoken: SpeechSynthesisUtterance[] = [];
    let starts = 0;
    const done = speak("Hi.", () => (starts += 1), { speak: (u) => spoken.push(u), cancel: () => {} });
    spoken[0].onerror?.({} as SpeechSynthesisErrorEvent);
    await done;
    expect(starts).toBe(1);
  });
});

describe("comet on the pointer", () => {
  it("snaps directly to the Windows pointer tip with no easing and keeps the trail setting", () => {
    const comet = new Comet();
    comet.follow(100, 100, true);
    expect([comet.x, comet.y]).toEqual([100, 100]);
    comet.follow(400, 250, true);
    // Immediate snap before update() runs.
    expect([comet.x, comet.y]).toEqual([400, 250]);
    expect(comet.animating(performance.now())).toBe(true);
    comet.update(performance.now() + 16);
    expect([comet.x, comet.y]).toEqual([400, 250]);

    const noTrail = new Comet();
    noTrail.showTrail = false;
    noTrail.follow(50, 50, true);
    noTrail.follow(250, 250, true);
    expect([noTrail.x, noTrail.y]).toEqual([250, 250]);
    expect(noTrail.animating(performance.now())).toBe(false);
  });

  it("uses a larger symmetric arrow silhouette with tip at the origin", () => {
    expect(COMET_BASE_SCALE).toBeCloseTo(2.1, 2);
    const [tip, leftWing, _notch, rightWing] = CURSOR_VERTICES;
    expect(tip).toEqual([0, 0]);
    const leftLen = Math.hypot(leftWing[0] - tip[0], leftWing[1] - tip[1]);
    const rightLen = Math.hypot(rightWing[0] - tip[0], rightWing[1] - tip[1]);
    expect(leftLen).toBeCloseTo(rightLen, 1);
  });
});

import { describe, expect, it } from "vitest";
import { ACTOR_MOVE_MS, CharlieCursor, easeOutCubic } from "../src/companion/actor";
import { springStep } from "../src/companion/comet";
import { lassoRegion } from "../src/companion/lasso";
import { Blend, BLEND_MS, HAND, PALETTE, nextIndex } from "../src/companion/palette";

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
});

describe("comet follow", () => {
  it("springs onto the target without overshooting forever", () => {
    let pos = 0;
    let vel = 0;
    for (let i = 0; i < 120; i++) [pos, vel] = springStep(pos, vel, 100, 1);
    expect(pos).toBeCloseTo(100, 1);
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

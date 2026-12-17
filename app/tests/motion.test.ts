import { describe, expect, it } from "vitest";
import { clamp01, easeOutBack, easeOutCubic, fadeAlpha, floatOffset, introProgress, labelIntro, partIntro } from "../src/annotate/motion";

describe("motion helpers", () => {
  it("clamps and eases cleanly", () => {
    expect(clamp01(-1)).toBe(0);
    expect(clamp01(2)).toBe(1);
    expect(easeOutCubic(0)).toBe(0);
    expect(easeOutCubic(1)).toBe(1);
    expect(easeOutCubic(0.5)).toBeCloseTo(0.875, 5);
    expect(easeOutBack(1)).toBeCloseTo(1, 5);
    expect(easeOutBack(0)).toBeCloseTo(0, 5);
  });

  it("staggers intro progress by delay", () => {
    expect(introProgress(100, 200, 500)).toBe(0);
    expect(introProgress(350, 200, 500)).toBeCloseTo(0.3, 5);
    expect(introProgress(900, 200, 500)).toBe(1);
    expect(introProgress(10, 50, 0)).toBe(1);
  });

  it("fades out over the last window and never goes negative", () => {
    expect(fadeAlpha(1000, 600)).toBe(1);
    expect(fadeAlpha(300, 600)).toBeCloseTo(0.5, 5);
    expect(fadeAlpha(-50, 600)).toBe(0);
    expect(fadeAlpha(0, 0)).toBe(0);
    expect(fadeAlpha(10, 0)).toBe(1);
  });

  it("parts overshoot slightly while their alpha catches up", () => {
    const start = partIntro(0, 0, 500);
    expect(start.scale).toBeCloseTo(0.25, 5);
    expect(start.alpha).toBe(0);
    const mid = partIntro(250, 0, 500);
    expect(mid.scale).toBeGreaterThan(0.9);
    expect(mid.scale).toBeLessThanOrEqual(1.1);
    expect(mid.alpha).toBeGreaterThan(0.7);
    expect(partIntro(500, 0, 500).scale).toBeCloseTo(1, 5);
    expect(partIntro(500, 0, 500).alpha).toBe(1);
  });

  it("labels rise from 85% to full size", () => {
    expect(labelIntro(0, 100, 300)).toEqual({ scale: 0.85, alpha: 0 });
    expect(labelIntro(250, 100, 300).scale).toBeCloseTo(0.98125, 5);
    expect(labelIntro(400, 100, 300).scale).toBeCloseTo(1, 5);
    expect(labelIntro(400, 100, 300).alpha).toBeCloseTo(1, 5);
  });

  it("float offset stays subtle and periodic", () => {
    expect(Math.abs(floatOffset(0))).toBeLessThan(0.001);
    expect(Math.abs(floatOffset(1.2))).toBeLessThanOrEqual(0.045);
    expect(floatOffset(0, 1)).toBeCloseTo(Math.sin(1) * 0.045, 8);
  });
});

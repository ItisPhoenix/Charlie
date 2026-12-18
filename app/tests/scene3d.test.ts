import { afterEach, describe, expect, it, vi } from "vitest";
import { buildScene, scenePlacement } from "../src/annotate/scene3d";
import type { Scene3d } from "../src/annotate/types";

const scene = (overrides: Partial<Scene3d> = {}): Scene3d => ({
  clear: false,
  parts: [{ shape: "box", pos: [0, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#22d3ee", outline: true }],
  labels: [{ pos: [0, 1.2, 0], text: "Live" }],
  mode: "studio",
  x: 640,
  y: 360,
  w: 400,
  h: 300,
  spin_y: 0.012,
  title: "Demo",
  ttl_ms: 30000,
  ...overrides,
});

describe("Scene3dPainter scene building", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("builds valid parts, edges, labels and a title", () => {
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
    const built = buildScene(scene({
      parts: [
        { shape: "box", pos: [0, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#22d3ee", outline: true },
        { shape: "cylinder", pos: [1, 0, 0], rot: [0, 0, 0.4], scale: [0.8, 1.2, 0.8], color: "#7a2cff", outline: false },
      ],
    }));
    expect(built).not.toBeNull();
    expect(built?.parts).toHaveLength(2);
    expect(built?.parts[0].edge).not.toBeNull();
    expect(built?.parts[1].edge).toBeNull();
    expect(built?.labelItems).toHaveLength(2);
    expect(built?.body.children.length).toBeGreaterThanOrEqual(2);
  });

  it("returns null when no part can be built", () => {
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
    expect(buildScene(scene({ parts: [] }))).toBeNull();
    expect(buildScene(scene({ parts: [{ shape: "lathe", pos: [0, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#fff", outline: false, profile: [] }] }))).toBeNull();
  });

  it("supports lathe, extrude and tube geometry", () => {
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
    const built = buildScene(scene({
      parts: [
        { shape: "lathe", pos: [0, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#fff", outline: false, profile: [[0.2, 0], [0.5, 0.5], [0.2, 1]] },
        { shape: "extrude", pos: [0, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#fff", outline: false, profile: [[0, 0], [1, 0], [1, 1]] },
        { shape: "tube", pos: [0, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#fff", outline: false, path: [[0, 0, 0], [0.5, 0.5, 0], [1, 0, 0]] },
      ],
      labels: [],
      title: undefined,
    }));
    expect(built?.parts).toHaveLength(3);
  });

  it("places a region-anchored scene centered and fitted inside its region", () => {
    const placement = scenePlacement(
      scene({ x: 640, y: 360, w: 500, h: 400, anchor: { kind: "region", x: 100, y: 80, w: 300, h: 200 } }),
      1280,
      720,
    );
    expect(placement.left).toBe(100);
    expect(placement.top).toBe(80);
    expect(placement.width).toBe(300);
    expect(placement.height).toBe(200);
    const itemPlacement = scenePlacement(scene({ x: 704, y: 378, w: 320, h: 240, anchor: { kind: "item", id: 4 } }), 1280, 720);
    expect(itemPlacement.left + itemPlacement.width / 2).toBeCloseTo(704, 5);
    expect(itemPlacement.top + itemPlacement.height / 2).toBeCloseTo(378, 5);
  });
});

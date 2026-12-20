import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  buildScene,
  createPartGeometry,
  createPartMaterial,
  extrudeShape,
  filterLatheHoles,
  gearOutlinePoints,
  gearShape,
  labelPhraseSpoken,
  materialPreset,
  materialPresetFor,
  scenePlacement,
  shouldRenderScene3d,
} from "../src/annotate/scene3d";
import type { Part3d, Scene3d } from "../src/annotate/types";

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

  it("maps material presets and defaults parts to plastic", () => {
    expect(materialPreset("metal")).toMatchObject({ metalness: 1, roughness: 0.28, transmission: 0 });
    expect(materialPreset("brushed").metalness).toBeGreaterThan(0.8);
    expect(materialPreset("gloss")).toMatchObject({ clearcoat: 1, roughness: 0.16 });
    expect(materialPreset("glass")).toMatchObject({ transmission: 1, thickness: 0.6, ior: 1.45 });
    expect(materialPreset("glow").emissiveIntensity).toBeGreaterThan(0);
    expect(materialPreset("rubber").roughness).toBeGreaterThan(0.9);
    expect(materialPreset("matte").roughness).toBeGreaterThan(0.8);
    expect(materialPresetFor({ shape: "box", pos: [0, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#fff", outline: false })).toBe("plastic");
    expect(materialPreset("plastic")).toMatchObject({ metalness: 0.08, roughness: 0.48 });
    const glossy = createPartMaterial({ shape: "sphere", pos: [0, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#ff5a36", outline: false, material: "gloss" });
    expect(glossy.userData.preset).toBe("gloss");
    expect(glossy.transparent).toBe(true);
    const davinci = createPartMaterial({ shape: "box", pos: [0, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#fff", outline: false, material: "glass" }, "davinci");
    expect(davinci.type).toBe("MeshLambertMaterial");
  });

  it("builds gear outlines with deterministic point counts and holes", () => {
    expect(gearOutlinePoints(12, 1, 0.75)).toHaveLength(48);
    expect(gearOutlinePoints(4, 1, 0.75)).toHaveLength(16);
    const shape = gearShape(14, 1, 0.78, 0.28);
    expect(shape.holes).toHaveLength(6);
    const gear = createPartGeometry({ shape: "gear", pos: [0, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#c9ccd2", outline: false, teeth: 14, outer_radius: 1, inner_radius: 0.78, hole_radius: 0.28, material: "metal" });
    expect(gear).not.toBeNull();
    expect(gear?.getAttribute("position").count).toBeGreaterThan(100);
    expect(createPartGeometry({ shape: "rounded_box", pos: [0, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#fff", outline: false, radius: 0.2 })).not.toBeNull();
    expect(createPartGeometry({ shape: "capsule", pos: [0, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#fff", outline: false, radius: 0.35 })).not.toBeNull();
  });

  it("cuts holes through extrude and lathe outlines and builds subtract children", () => {
    const square: Part3d = {
      shape: "extrude",
      pos: [0, 0, 0],
      rot: [0, 0, 0],
      scale: [1, 1, 1],
      color: "#fff",
      outline: false,
      profile: [[-1, -1], [1, -1], [1, 1], [-1, 1]],
      holes: [{ x: 0, y: 0, r: 0.3 }, { points: [[-0.2, -0.2], [0.2, -0.2], [0.2, 0.2]] }],
    };
    const withHoles = extrudeShape(square);
    expect(withHoles?.holes).toHaveLength(2);
    const plain = createPartGeometry({ ...square, holes: [] });
    const holed = createPartGeometry(square);
    expect(holed).not.toBeNull();
    expect(holed!.getAttribute("position").count).toBeGreaterThan(plain!.getAttribute("position").count);
    const lathe: Part3d = { shape: "lathe", pos: [0, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#fff", outline: false, profile: [[0, 0], [0.6, 0], [0.6, 1], [0, 1]] };
    const base = createPartGeometry(lathe)!;
    const hole = { x: 0.6, y: 0.5, r: 0.3 };
    const perforated = createPartGeometry({ ...lathe, holes: [hole] })!;
    expect(perforated.getIndex()!.count).toBeLessThan(base.getIndex()!.count);
    const filtered = filterLatheHoles(base.clone(), [hole]);
    expect(filtered.getIndex()!.count).toBe(perforated.getIndex()!.count);
    const shape: Part3d = {
      shape: "shape",
      pos: [0, 0, 0],
      rot: [0, 0, 0],
      scale: [1, 1, 1],
      color: "#fff",
      outline: false,
      outline2d: [{ x: 0, y: 0 }, { arc: { x: 0.5, y: 0.5, r: 0.5, from: Math.PI, to: 0 } }, { x: 1, y: 0 }],
    };
    expect(createPartGeometry(shape)).not.toBeNull();

    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
    const built = buildScene(scene({
      parts: [
        { shape: "extrude", pos: [0, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#fff", outline: false, material: "metal", profile: [[-1, -1], [1, -1], [1, 1], [-1, 1]] },
        { shape: "extrude", pos: [0, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#fff", outline: false, parent: 0, subtract: true, profile: [[-0.3, -0.3], [0.3, -0.3], [0.3, 0.3], [-0.3, 0.3]] },
        { shape: "sphere", pos: [0, 1, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#ff5a36", outline: false, material: "gloss", parent: 0 },
        { shape: "gear", pos: [1, 0, 0], rot: [0, 0, 0], scale: [1, 1, 1], color: "#9fe1cb", outline: false, material: "glass", teeth: 8 },
      ],
      labels: [{ part: 2, text: "Ball", say: "this ball" }],
    }));
    expect(built?.parts).toHaveLength(3);
    const builtParts = built?.parts ?? [];
    const presetOf = (index: number): string | undefined => (builtParts[index].material as { userData: { preset?: string } }).userData.preset;
    expect(presetOf(0)).toBe("metal");
    expect(presetOf(1)).toBe("gloss");
    expect(presetOf(2)).toBe("glass");
  });

  it("only renders 3D while a scene is active and phrases match spoken text", () => {
    expect(shouldRenderScene3d(0, false)).toBe(false);
    expect(shouldRenderScene3d(1, false)).toBe(true);
    expect(shouldRenderScene3d(0, true)).toBe(true);
    expect(labelPhraseSpoken("this gear", "Here is this gear turning.")).toBe(true);
    expect(labelPhraseSpoken("this gear", "This is the outer ring.")).toBe(false);
    const overlay = readFileSync("src/companion/overlay.ts", "utf8");
    expect(overlay).toContain("shouldRenderScene3d");
    expect(overlay).toContain("if (sceneActive) scene3d?.render(now, innerWidth, innerHeight)");
    expect(overlay).toContain("if (kit.visibleCount() > 0) kit.render(now)");
    const sceneOut = readFileSync("src/annotate/scene3d.ts", "utf8");
    expect(sceneOut).toContain("if (this.active.size === 0)");
    expect(sceneOut).toContain("if (this.needsClear) this.clearCanvas()");
  });
});

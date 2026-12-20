import * as THREE from "three";
import { RoomEnvironment } from "three/examples/jsm/environments/RoomEnvironment.js";
import { RoundedBoxGeometry } from "three/examples/jsm/geometries/RoundedBoxGeometry.js";
import { EffectComposer } from "three/examples/jsm/postprocessing/EffectComposer.js";
import { RenderPass } from "three/examples/jsm/postprocessing/RenderPass.js";
import { UnrealBloomPass } from "three/examples/jsm/postprocessing/UnrealBloomPass.js";
import { OutputPass } from "three/examples/jsm/postprocessing/OutputPass.js";
import { clamp01, fadeAlpha, floatOffset, labelIntro, partIntro } from "./motion";
export { shouldRenderScene3d } from "./motion";
import { anchorLabels } from "./real3dMeta";
import { prepareRealModel } from "./real3d";
import type { Bevel3d, Draw3dPayload, Hole3d, Material3d, OutlineStep, Part3d, Scene3d } from "./types";

const PART_INTRO_MS = 520;
const LABEL_INTRO_MS = 320;
const TTL_FADE_MS = 650;
const MAX_DPR = 2;
const DEFAULT_CAMERA = { yaw: 0.6056, pitch: 0.3935, distance: 6.838 };

/** Material parameters per validated material preset; used by createPartMaterial and unit tests. */
export interface MaterialPresetSpec {
  metalness: number;
  roughness: number;
  clearcoat: number;
  clearcoatRoughness: number;
  transmission: number;
  thickness: number;
  ior: number;
  emissiveIntensity: number;
}

export function materialPreset(name: Material3d): MaterialPresetSpec {
  const base: MaterialPresetSpec = { metalness: 0, roughness: 0.5, clearcoat: 0, clearcoatRoughness: 0.1, transmission: 0, thickness: 0, ior: 1.5, emissiveIntensity: 0 };
  switch (name) {
    case "metal":
      return { ...base, metalness: 1, roughness: 0.28 };
    case "brushed":
      return { ...base, metalness: 0.92, roughness: 0.42 };
    case "plastic":
      return { ...base, metalness: 0.08, roughness: 0.48 };
    case "gloss":
      return { ...base, metalness: 0.05, roughness: 0.16, clearcoat: 1, clearcoatRoughness: 0.06 };
    case "glass":
      return { ...base, metalness: 0, roughness: 0.05, transmission: 1, thickness: 0.6, ior: 1.45 };
    case "rubber":
      return { ...base, metalness: 0, roughness: 0.95 };
    case "matte":
      return { ...base, metalness: 0, roughness: 0.85 };
    case "glow":
      return { ...base, metalness: 0, roughness: 0.35, emissiveIntensity: 1.6 };
  }
}

export function materialPresetFor(part: Part3d): Material3d {
  return part.material ?? "plastic";
}

/** Builds a part material from its preset; davinci scenes keep the flat stylised look. */
export function createPartMaterial(part: Part3d, mode: Scene3d["mode"] = "studio"): THREE.MeshPhysicalMaterial | THREE.MeshLambertMaterial {
  if (mode === "davinci") {
    return new THREE.MeshLambertMaterial({ color: part.color, flatShading: true, transparent: true });
  }
  const preset = materialPresetFor(part);
  const spec = materialPreset(preset);
  const color = new THREE.Color(part.color);
  const material = new THREE.MeshPhysicalMaterial({
    color,
    metalness: spec.metalness,
    roughness: spec.roughness,
    clearcoat: spec.clearcoat,
    clearcoatRoughness: spec.clearcoatRoughness,
    transmission: spec.transmission,
    thickness: spec.thickness,
    ior: spec.ior,
    emissive: preset === "glow" ? color.clone() : new THREE.Color(0x000000),
    emissiveIntensity: preset === "glow" ? spec.emissiveIntensity : 0,
    transparent: true,
  });
  material.userData.preset = preset;
  return material;
}

/** Deterministic gear outline: four points per tooth (valley, two crest edges, valley). */
export function gearOutlinePoints(teeth: number, outer: number, inner: number): Array<[number, number]> {
  const count = Math.max(4, Math.min(64, Math.round(teeth)));
  const points: Array<[number, number]> = [];
  const step = (Math.PI * 2) / count;
  for (let i = 0; i < count; i++) {
    const base = i * step;
    const parts: Array<[number, number]> = [
      [base, inner],
      [base + step * 0.18, outer],
      [base + step * 0.32, outer],
      [base + step * 0.5, inner],
    ];
    for (const [angle, radius] of parts) points.push([Math.cos(angle) * radius, Math.sin(angle) * radius]);
  }
  return points;
}

/** Extruded gear shape with a centre hole and five bolt holes. */
export function gearShape(teeth: number, outer: number, inner: number, holeRadius: number): THREE.Shape {
  const shape = new THREE.Shape(gearOutlinePoints(teeth, outer, inner).map(([x, y]) => new THREE.Vector2(x, y)));
  shape.closePath();
  const gotHole = (cx: number, cy: number, radius: number): void => {
    if (radius <= 0.001) return;
    const path = new THREE.Path();
    path.absarc(cx, cy, radius, 0, Math.PI * 2, true);
    shape.holes.push(path);
  };
  gotHole(0, 0, holeRadius);
  const bolt = Math.min(holeRadius * 0.42, inner * 0.09);
  const orbit = inner * 0.62;
  if (bolt > 0.006 && orbit - bolt > holeRadius + 0.005) {
    for (let k = 0; k < 5; k++) {
      const angle = (k / 5) * Math.PI * 2;
      gotHole(Math.cos(angle) * orbit, Math.sin(angle) * orbit, bolt);
    }
  }
  return shape;
}

/** Expands typed 2D outline steps (points and arcs) into polygon/profile points. */
export function outlineStepPoints(steps: OutlineStep[]): Array<[number, number]> {
  const points: Array<[number, number]> = [];
  for (const step of steps) {
    if (step.arc) {
      const { x, y, r, from, to } = step.arc;
      const segments = Math.max(2, Math.min(32, Math.ceil((Math.abs(to - from) * 6) / Math.PI) + 1));
      for (let i = 0; i <= segments; i++) {
        const angle = from + ((to - from) * i) / segments;
        points.push([x + Math.cos(angle) * r, y + Math.sin(angle) * r]);
      }
    } else if (step.x !== undefined && step.y !== undefined) {
      points.push([step.x, step.y]);
    }
  }
  return points;
}

export function profileShape(profile: Array<[number, number]>): THREE.Shape {
  const shape = new THREE.Shape(profile.map(([x, y]) => new THREE.Vector2(x, y)));
  shape.closePath();
  return shape;
}

/** Adds validated circles and polygons as holes cut through a THREE.Shape outline. */
export function applyHoles(shape: THREE.Shape, holes: Hole3d[]): void {
  for (const hole of holes) {
    if (hole.points && hole.points.length >= 3) {
      const path = new THREE.Path(hole.points.map(([x, y]) => new THREE.Vector2(x, y)));
      path.closePath();
      shape.holes.push(path);
    } else if (hole.x !== undefined && hole.y !== undefined && hole.r !== undefined && hole.r > 0) {
      const path = new THREE.Path();
      path.absarc(hole.x, hole.y, hole.r, 0, Math.PI * 2, true);
      shape.holes.push(path);
    }
  }
}

/** Outline shape for extrude/shape parents, with declared holes and subtract-child holes applied. */
export function extrudeShape(part: Part3d, extraHoles: Hole3d[] = []): THREE.Shape | null {
  if (part.shape === "extrude") {
    if (!part.profile || part.profile.length < 3) return null;
    const shape = profileShape(part.profile);
    applyHoles(shape, [...(part.holes ?? []), ...extraHoles]);
    return shape;
  }
  if (part.shape === "shape") {
    if (part.lathe) return null;
    const points = outlineStepPoints(part.outline2d ?? []);
    if (points.length < 3) return null;
    const shape = profileShape(points);
    applyHoles(shape, [...(part.holes ?? []), ...extraHoles]);
    return shape;
  }
  return null;
}

export function subtractOutlinePoints(part: Part3d): Array<[number, number]> | null {
  if (part.shape === "extrude") return part.profile && part.profile.length >= 3 ? part.profile : null;
  if (part.shape === "shape") {
    const points = outlineStepPoints(part.outline2d ?? []);
    return points.length >= 3 ? points : null;
  }
  if (part.shape === "gear") {
    return gearOutlinePoints(part.teeth ?? 12, part.outer_radius ?? 0.9, part.inner_radius ?? 0.7);
  }
  return null;
}

function pointInPolygon(x: number, y: number, points: Array<[number, number]>): boolean {
  let inside = false;
  for (let i = 0, j = points.length - 1; i < points.length; j = i++) {
    const [xi, yi] = points[i];
    const [xj, yj] = points[j];
    if (yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi) inside = !inside;
  }
  return inside;
}

function insideHole(x: number, y: number, holes: Hole3d[]): boolean {
  for (const hole of holes) {
    if (hole.points && hole.points.length >= 3) {
      if (pointInPolygon(x, y, hole.points)) return true;
    } else if (hole.x !== undefined && hole.y !== undefined && hole.r !== undefined && hole.r > 0) {
      if (Math.hypot(x - hole.x, y - hole.y) <= hole.r) return true;
    }
  }
  return false;
}

/** Removes lathe triangles whose profile-plane centroid falls inside a hole (no CSG library). */
export function filterLatheHoles(geometry: THREE.BufferGeometry, holes: Hole3d[]): THREE.BufferGeometry {
  if (holes.length === 0) return geometry;
  const position = geometry.getAttribute("position");
  const index = geometry.getIndex();
  if (!position || !index) return geometry;
  const kept: number[] = [];
  for (let i = 0; i + 2 < index.count; i += 3) {
    const a = index.getX(i);
    const b = index.getX(i + 1);
    const c = index.getX(i + 2);
    const radius = (Math.hypot(position.getX(a), position.getZ(a)) + Math.hypot(position.getX(b), position.getZ(b)) + Math.hypot(position.getX(c), position.getZ(c))) / 3;
    const y = (position.getY(a) + position.getY(b) + position.getY(c)) / 3;
    if (insideHole(radius, y, holes)) continue;
    kept.push(a, b, c);
  }
  geometry.setIndex(kept);
  return geometry;
}

function extrudeOptions(depth: number, bevel?: Bevel3d): THREE.ExtrudeGeometryOptions {
  const size = bevel && bevel.size > 0 ? bevel.size : 0;
  return {
    depth,
    bevelEnabled: size > 0,
    bevelSize: size,
    bevelThickness: size,
    bevelSegments: bevel ? Math.max(1, Math.min(6, Math.round(bevel.segments))) : 0,
    curveSegments: 12,
    steps: 1,
  };
}

function latheProfileGeometry(points: THREE.Vector2[], holes: Hole3d[]): THREE.BufferGeometry {
  const geometry = new THREE.LatheGeometry(points, 32);
  return filterLatheHoles(geometry, holes);
}

/** Typed geometry builder for every validated 3D part shape (exported for tests). */
export function createPartGeometry(part: Part3d, extraHoles: Hole3d[] = []): THREE.BufferGeometry | null {
  switch (part.shape) {
    case "box":
      return new THREE.BoxGeometry(1, 1, 1);
    case "rounded_box":
      return new RoundedBoxGeometry(1, 1, 1, 4, Math.max(0.01, Math.min(0.5, part.radius ?? 0.12)));
    case "sphere":
      return new THREE.SphereGeometry(0.55, 32, 24);
    case "cylinder":
      return new THREE.CylinderGeometry(0.5, 0.5, 1, 32);
    case "cone":
      return new THREE.ConeGeometry(0.55, 1.1, 32);
    case "torus":
      return new THREE.TorusGeometry(0.5, 0.18, 16, 48);
    case "capsule": {
      const radius = Math.max(0.05, Math.min(0.5, part.radius ?? 0.35));
      const length = Math.max(0.05, 0.95 - radius * 2);
      return new THREE.CapsuleGeometry(radius, length, 6, 24);
    }
    case "lathe": {
      if (!part.profile || part.profile.length < 2) return null;
      const points = part.profile.map(([x, y]) => new THREE.Vector2(x, y));
      return latheProfileGeometry(points, [...(part.holes ?? []), ...extraHoles]);
    }
    case "extrude": {
      const shape = extrudeShape(part, extraHoles);
      if (!shape) return null;
      return new THREE.ExtrudeGeometry(shape, extrudeOptions(part.depth ?? 0.45, part.bevel));
    }
    case "gear": {
      const shape = gearShape(part.teeth ?? 12, part.outer_radius ?? 0.9, part.inner_radius ?? 0.7, part.hole_radius ?? 0.25);
      applyHoles(shape, extraHoles);
      const bevel = part.bevel ?? { size: 0.04, segments: 4 };
      return new THREE.ExtrudeGeometry(shape, extrudeOptions(part.depth ?? 0.35, bevel));
    }
    case "shape": {
      const points = outlineStepPoints(part.outline2d ?? []);
      if (part.lathe) {
        if (points.length < 2) return null;
        const profile = points.map(([x, y]) => new THREE.Vector2(Math.abs(x), y));
        return latheProfileGeometry(profile, [...(part.holes ?? []), ...extraHoles]);
      }
      if (points.length < 3) return null;
      const shape = profileShape(points);
      applyHoles(shape, [...(part.holes ?? []), ...extraHoles]);
      return new THREE.ExtrudeGeometry(shape, extrudeOptions(part.depth ?? 0.45, part.bevel));
    }
    case "tube": {
      if (!part.path || part.path.length < 2) return null;
      const curve = new THREE.CatmullRomCurve3(part.path.map(([x, y, z]) => new THREE.Vector3(x, y, z)));
      return new THREE.TubeGeometry(curve, 40, 0.12, 10, false);
    }
    default:
      return null;
  }
}

function labelSprite(text: string): THREE.Sprite {
  const canvas = document.createElement("canvas");
  const context = canvas.getContext("2d");
  const fontSize = 42;
  const font = `600 ${fontSize}px "Segoe UI", system-ui, sans-serif`;
  canvas.width = 512;
  canvas.height = 128;
  let width = 200;
  if (context) {
    context.font = font;
    width = Math.min(480, Math.ceil(context.measureText(text).width) + 36);
    canvas.width = width;
    context.font = font;
    context.fillStyle = "rgba(12, 14, 24, 0.82)";
    context.beginPath();
    context.roundRect(2, 22, width - 4, 84, 20);
    context.fill();
    context.fillStyle = "#f4f4fb";
    context.textBaseline = "middle";
    context.fillText(text, 18, 65);
  }
  const texture = new THREE.CanvasTexture(canvas);
  texture.colorSpace = THREE.SRGBColorSpace;
  const sprite = new THREE.Sprite(new THREE.SpriteMaterial({ map: texture, transparent: true, depthTest: false, opacity: 0 }));
  // Preserve the canvas aspect so label text never stretches horizontally.
  sprite.scale.set(0.42 * (width / 128), 0.42, 1);
  return sprite;
}

interface AnimatedPart {
  mesh: THREE.Mesh;
  edge: THREE.LineSegments | null;
  basePos: THREE.Vector3;
  baseScale: THREE.Vector3;
  delayMs: number;
  material: THREE.MeshPhysicalMaterial | THREE.MeshLambertMaterial;
  edgeMaterial: THREE.LineBasicMaterial | null;
}

interface AnimatedLabel {
  sprite: THREE.Sprite;
  baseScale: THREE.Vector3;
  delayMs: number;
  say?: string;
  part?: number;
  revealAt: number | null;
}

interface Orbit {
  baseYaw: number;
  basePitch: number;
  baseDistance: number;
  userYaw: number;
  userPitch: number;
  zoom: number;
}

interface ActiveScene {
  scene: Scene3d;
  stage: THREE.Scene;
  body: THREE.Group;
  labels: THREE.Group;
  parts: AnimatedPart[];
  labelItems: AnimatedLabel[];
  startedAt: number;
  expiresAt: number;
  camera: THREE.PerspectiveCamera;
  orbit: Orbit;
  focus: THREE.Vector3;
  targetFocus: THREE.Vector3;
  partFocus: Map<number, THREE.Vector3>;
  keyLight: THREE.DirectionalLight;
  glow: boolean;
  composer: EffectComposer | null;
  bloomPass: UnrealBloomPass | null;
  lastAt: number;
}

interface BuiltScene {
  body: THREE.Group;
  labels: THREE.Group;
  parts: AnimatedPart[];
  labelItems: AnimatedLabel[];
  partFocus: Map<number, THREE.Vector3>;
}

export function buildScene(scene: Scene3d): BuiltScene | null {
  const body = new THREE.Group();
  const labels = new THREE.Group();
  const parts: AnimatedPart[] = [];
  const labelItems: AnimatedLabel[] = [];
  const roots: Array<THREE.Group | null> = [];
  const partFocus = new Map<number, THREE.Vector3>();
  const subtractHoles = new Map<number, Hole3d[]>();
  scene.parts.forEach((part) => {
    if (!part.subtract || part.parent === undefined) return;
    const outline = subtractOutlinePoints(part);
    if (!outline || outline.length < 3) return;
    const list = subtractHoles.get(part.parent) ?? [];
    list.push({ points: outline });
    subtractHoles.set(part.parent, list);
  });
  for (let index = 0; index < scene.parts.length; index++) {
    const part = scene.parts[index];
    const root = new THREE.Group();
    root.position.set(part.pos[0], part.pos[1], part.pos[2]);
    root.rotation.set(part.rot[0], part.rot[1], part.rot[2]);
    const parentRoot = part.parent !== undefined ? roots[part.parent] : null;
    if (part.parent !== undefined && !parentRoot) {
      roots[index] = null;
      continue;
    }
    if (parentRoot) parentRoot.add(root);
    else body.add(root);
    roots[index] = root;
    if (part.subtract) continue;
    const geometry = createPartGeometry(part, subtractHoles.get(index) ?? []);
    if (!geometry) continue;
    const material = createPartMaterial(part, scene.mode ?? "studio");
    const mesh = new THREE.Mesh(geometry, material);
    mesh.castShadow = true;
    mesh.receiveShadow = true;
    const baseScale = new THREE.Vector3(part.scale[0], part.scale[1], part.scale[2]);
    mesh.scale.copy(baseScale);
    root.add(mesh);
    let edge: THREE.LineSegments | null = null;
    let edgeMaterial: THREE.LineBasicMaterial | null = null;
    if (part.outline) {
      edgeMaterial = new THREE.LineBasicMaterial({ color: scene.mode === "davinci" ? 0x14141c : 0xf1f5f9, transparent: true, opacity: 0.85 });
      edge = new THREE.LineSegments(new THREE.EdgesGeometry(geometry, 28), edgeMaterial);
      edge.scale.copy(baseScale);
      root.add(edge);
    }
    parts.push({
      mesh,
      edge,
      basePos: new THREE.Vector3(0, 0, 0),
      baseScale,
      delayMs: Math.min(parts.length * 95, 760),
      material,
      edgeMaterial,
    });
  }
  if (parts.length === 0) return null;
  body.updateMatrixWorld(true);
  const bounds = new THREE.Box3().setFromObject(body);
  const world = new THREE.Vector3();
  for (const [index, root] of roots.entries()) {
    if (!root) continue;
    root.getWorldPosition(world);
    partFocus.set(index, world.clone());
  }
  let labelCursor = Math.max(...parts.map((part) => part.delayMs)) + 200;
  for (const label of scene.labels ?? []) {
    const sprite = labelSprite(label.text);
    let position = new THREE.Vector3(label.pos?.[0] ?? 0, label.pos?.[1] ?? 1, label.pos?.[2] ?? 0);
    if (label.part !== undefined && roots[label.part]) {
      const anchor = partFocus.get(label.part) ?? new THREE.Vector3();
      const scaleY = scene.parts[label.part]?.scale[1] ?? 1;
      const offset = label.pos ?? [0, 0, 0];
      position = new THREE.Vector3(anchor.x + offset[0], anchor.y + offset[1] + Math.max(0.45, scaleY * 0.72), anchor.z + offset[2]);
    }
    sprite.position.copy(position);
    labels.add(sprite);
    labelItems.push({ sprite, baseScale: sprite.scale.clone(), delayMs: labelCursor, say: label.say, part: label.part, revealAt: null });
    labelCursor += 70;
  }
  if (scene.title) {
    const title = labelSprite(scene.title);
    const center = bounds.getCenter(new THREE.Vector3());
    title.position.set(center.x, bounds.max.y + 0.5, center.z);
    title.scale.multiplyScalar(1.12);
    labels.add(title);
    labelItems.push({ sprite: title, baseScale: title.scale.clone(), delayMs: labelCursor + 120, revealAt: 0 });
  }
  return { body, labels, parts, labelItems, partFocus };
}

/** Pure helper: whether a label's say phrase has been spoken in `text`. */
export function labelPhraseSpoken(phrase: string | undefined, text: string): boolean {
  const clean = (value: string): string => value.toLowerCase().replaceAll(/[^a-z0-9\s]/g, " ").replaceAll(/\s+/g, " ").trim();
  const needle = clean(phrase ?? "");
  if (!needle) return false;
  return clean(text).includes(needle);
}

/** Viewport rectangle for a canvas-placed scene; a region anchor fits and centers the scene inside the region. */
export function scenePlacement(scene: Scene3d, viewWidth: number, viewHeight: number): { left: number; top: number; width: number; height: number } {
  let cx = scene.x;
  let cy = scene.y;
  let canvasW = scene.w;
  let canvasH = scene.h;
  if (scene.anchor?.kind === "region") {
    const region = scene.anchor;
    canvasW = Math.min(canvasW, region.w);
    canvasH = Math.min(canvasH, region.h);
    cx = region.x + region.w * 0.5;
    cy = region.y + region.h * 0.5;
  }
  const scaleX = viewWidth / 1280;
  const scaleY = viewHeight / 720;
  const width = Math.max(1, canvasW * scaleX);
  const height = Math.max(1, canvasH * scaleY);
  const left = Math.max(0, Math.min(viewWidth - width, cx * scaleX - width * 0.5));
  const top = Math.max(0, Math.min(viewHeight - height, cy * scaleY - height * 0.5));
  return { left, top, width, height };
}

/** Scene body yaw: spin is motion, so reduced motion keeps the figure still. */
export function sceneRotationY(seconds: number, spinY: number, reducedMotion: boolean): number {
  return reducedMotion ? 0 : seconds * spinY * 60 + Math.sin(seconds * 0.5) * 0.04;
}

/** Renders validated typed 3D figure scenes in the overlay with Three.js; animated build-in, spin, float and fade-out. */
export class Scene3dPainter {
  private renderer: THREE.WebGLRenderer | null = null;
  private canvas: HTMLCanvasElement | null = null;
  private active = new Map<string, ActiveScene>();
  private failed = false;
  private reducedMotion = false;
  private environmentTarget: THREE.WebGLRenderTarget | null = null;
  private environment: THREE.Texture | null = null;
  private pmrem: THREE.PMREMGenerator | null = null;
  private blitScene: THREE.Scene | null = null;
  private blitCamera: THREE.Camera | null = null;
  private blitMaterial: THREE.ShaderMaterial | null = null;
  private blitGeometry: THREE.BufferGeometry | null = null;
  /** True after a scene expired or cleared so the next render clears the canvas once. */
  private needsClear = false;

  constructor() {
    this.reducedMotion = typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    try {
      const canvas = document.createElement("canvas");
      canvas.className = "scene3d";
      canvas.style.position = "fixed";
      canvas.style.inset = "0";
      canvas.style.pointerEvents = "none";
      const first = document.querySelector("canvas");
      if (first?.parentNode) first.parentNode.insertBefore(canvas, first);
      else document.body.append(canvas);
      this.canvas = canvas;
      this.renderer = new THREE.WebGLRenderer({ canvas, alpha: true, antialias: true });
      this.renderer.setClearColor(0x000000, 0);
      this.renderer.outputColorSpace = THREE.SRGBColorSpace;
      this.renderer.toneMapping = THREE.ACESFilmicToneMapping;
      this.renderer.toneMappingExposure = 1.05;
      this.renderer.shadowMap.enabled = true;
      this.renderer.shadowMap.type = THREE.PCFSoftShadowMap;
      this.renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, MAX_DPR));
      this.pmrem = new THREE.PMREMGenerator(this.renderer);
      const room = new RoomEnvironment();
      this.environmentTarget = this.pmrem.fromScene(room, 0.04);
      this.environment = this.environmentTarget.texture;
      (room as { dispose?: () => void }).dispose?.();
      this.pmrem.dispose();
      this.pmrem = null;
      this.buildBlit();
    } catch {
      this.failed = true;
      this.renderer = null;
    }
  }

  private buildBlit(): void {
    const material = new THREE.ShaderMaterial({
      uniforms: { tDiffuse: { value: null } },
      vertexShader: "varying vec2 vUv; void main() { vUv = uv; gl_Position = vec4(position.xy, 0.0, 1.0); }",
      fragmentShader: "uniform sampler2D tDiffuse; varying vec2 vUv; void main() { vec4 c = texture2D(tDiffuse, vUv); float coverage = max(c.a, max(c.r, max(c.g, c.b))); gl_FragColor = vec4(c.rgb, clamp(coverage, 0.0, 1.0)); }",
      transparent: true,
      depthTest: false,
      depthWrite: false,
      toneMapped: false,
      blending: THREE.CustomBlending,
      blendEquation: THREE.AddEquation,
      blendSrc: THREE.OneFactor,
      blendDst: THREE.OneMinusSrcAlphaFactor,
      blendSrcAlpha: THREE.OneFactor,
      blendDstAlpha: THREE.OneMinusSrcAlphaFactor,
    });
    const geometry = new THREE.PlaneGeometry(2, 2);
    const scene = new THREE.Scene();
    scene.add(new THREE.Mesh(geometry, material));
    const camera = new THREE.OrthographicCamera(-1, 1, 1, -1, 0, 1);
    this.blitGeometry = geometry;
    this.blitMaterial = material;
    this.blitScene = scene;
    this.blitCamera = camera;
  }

  /** When enabled, spin, float and build-in animation stop and the figure holds still. */
  setReducedMotion(enabled: boolean): void {
    this.reducedMotion = enabled;
  }

  /** Each active scene owns its stage so one scene's scissored pass cannot draw another scene's contents. */
  private makeStage(active: { body: THREE.Group; labels: THREE.Group; bounds: THREE.Box3 }): { stage: THREE.Scene; key: THREE.DirectionalLight } {
    const stage = new THREE.Scene();
    if (this.environment) stage.environment = this.environment;
    const ambient = new THREE.AmbientLight(0xffffff, 0.22);
    const key = new THREE.DirectionalLight(0xffffff, 2.2);
    const center = active.bounds.isEmpty() ? new THREE.Vector3() : active.bounds.getCenter(new THREE.Vector3());
    const size = active.bounds.isEmpty() ? new THREE.Vector3(2, 2, 2) : active.bounds.getSize(new THREE.Vector3());
    const radius = Math.max(2.5, Math.max(size.x, size.y, size.z) * 0.8);
    key.position.set(center.x + radius * 0.6, center.y + radius * 1.1, center.z + radius * 0.8);
    key.target.position.copy(center);
    key.castShadow = true;
    key.shadow.mapSize.set(2048, 2048);
    key.shadow.radius = 6;
    key.shadow.bias = -0.0005;
    key.shadow.normalBias = 0.02;
    key.shadow.camera.near = 0.5;
    key.shadow.camera.far = radius * 6 + 12;
    key.shadow.camera.left = -radius * 1.4;
    key.shadow.camera.right = radius * 1.4;
    key.shadow.camera.top = radius * 1.4;
    key.shadow.camera.bottom = -radius * 1.4;
    key.shadow.camera.updateProjectionMatrix();
    const rim = new THREE.DirectionalLight(0x93c5fd, 0.65);
    rim.position.set(center.x - radius, center.y + radius * 0.5, center.z - radius * 0.7);
    const fill = new THREE.PointLight(0x8b5cf6, 0.35, radius * 8);
    fill.position.set(center.x - radius * 0.4, center.y - radius * 0.4, center.z + radius * 0.6);
    stage.add(ambient, key, key.target, rim, fill);
    const ground = new THREE.Mesh(
      new THREE.PlaneGeometry(radius * 8, radius * 8),
      new THREE.ShadowMaterial({ color: 0x000000, opacity: 0.32, transparent: true }),
    );
    ground.rotation.x = -Math.PI / 2;
    const groundY = active.bounds.isEmpty() ? 0 : active.bounds.min.y - 0.02;
    ground.position.set(center.x, groundY, center.z);
    ground.receiveShadow = true;
    stage.add(ground);
    stage.add(active.body, active.labels);
    return { stage, key };
  }

  enqueue(payload: Draw3dPayload, now = performance.now()): void {
    if (this.failed || !this.renderer) return;
    const previous = this.active.get(payload.groupId);
    if (previous) {
      this.active.delete(payload.groupId);
      this.removeScene(previous);
    }
    const scene = payload.scene;
    if (scene.clear) {
      this.clear();
      return;
    }
    const built = buildScene(scene);
    if (!built) return;
    built.body.updateMatrixWorld(true);
    const bounds = new THREE.Box3().setFromObject(built.body);
    const { stage, key } = this.makeStage({ body: built.body, labels: built.labels, bounds });
    const camera = new THREE.PerspectiveCamera(36, 1, 0.05, 120);
    const center = bounds.isEmpty() ? new THREE.Vector3() : bounds.getCenter(new THREE.Vector3());
    const glow = scene.parts.some((part) => !part.subtract && materialPresetFor(part) === "glow");
    const active: ActiveScene = {
      scene,
      stage,
      body: built.body,
      labels: built.labels,
      parts: built.parts,
      labelItems: built.labelItems,
      startedAt: now,
      expiresAt: now + (Number.isFinite(scene.ttl_ms) ? scene.ttl_ms : 0),
      camera,
      orbit: { baseYaw: DEFAULT_CAMERA.yaw, basePitch: DEFAULT_CAMERA.pitch, baseDistance: DEFAULT_CAMERA.distance, userYaw: 0, userPitch: 0, zoom: 1 },
      focus: center.clone(),
      targetFocus: center.clone(),
      partFocus: built.partFocus,
      keyLight: key,
      glow,
      composer: null,
      bloomPass: null,
      lastAt: now,
    };
    if (glow) this.ensureBloom(active);
    this.active.set(payload.groupId, active);
    this.needsClear = true;
    this.applyMotion(active, now, true);
    for (const item of active.labelItems) item.sprite.material.opacity = 0;
  }

  private ensureBloom(active: ActiveScene): void {
    if (!this.renderer || active.composer) return;
    try {
      const target = new THREE.WebGLRenderTarget(1, 1, { type: THREE.HalfFloatType });
      const composer = new EffectComposer(this.renderer, target);
      composer.setPixelRatio(1);
      composer.renderToScreen = false;
      composer.addPass(new RenderPass(active.stage, active.camera));
      const bloom = new UnrealBloomPass(new THREE.Vector2(1, 1), 0.65, 0.45, 0.8);
      composer.addPass(bloom);
      composer.addPass(new OutputPass());
      active.composer = composer;
      active.bloomPass = bloom;
      active.stage.userData.bloom = { composer, bloom };
    } catch {
      active.composer = null;
      active.bloomPass = null;
    }
  }

  activeCount(): number {
    return this.active.size;
  }

  /** Set a scene's user orbit (kit object3d drag/wheel interaction); values are absolute. */
  setOrbit(groupId: string, yaw = 0, pitch = 0, zoom = 1): void {
    const active = this.active.get(groupId);
    if (!active) return;
    if (Number.isFinite(yaw)) active.orbit.userYaw = yaw;
    if (Number.isFinite(pitch)) active.orbit.userPitch = Math.max(-1.1, Math.min(1.1, pitch));
    if (Number.isFinite(zoom) && zoom > 0) active.orbit.zoom = Math.max(0.45, Math.min(2.2, zoom));
  }

  /** Removes one scene (a kit object3d item closing) without touching other active scenes. */
  remove(groupId: string): void {
    const active = this.active.get(groupId);
    if (!active) return;
    this.active.delete(groupId);
    this.removeScene(active);
    if (this.active.size === 0) this.clearCanvas();
    else this.needsClear = true;
  }

  /** Moves/sizes an active scene (kit object3d drag or resize) without rebuilding its model. */
  setScenePlacement(groupId: string, placement: { x: number; y: number; w: number; h: number }): boolean {
    const active = this.active.get(groupId);
    if (!active) return false;
    active.scene.x = placement.x;
    active.scene.y = placement.y;
    active.scene.w = placement.w;
    active.scene.h = placement.h;
    return true;
  }

  /**
   * Replaces a parts-built scene with a downloaded free-licence glTF model, keeping labels
   * re-anchored to its meshes. Returns false and leaves the parts-built scene untouched when
   * the model has no meshes or any label cannot be anchored.
   */
  replaceWithModel(groupId: string, rawRoot: THREE.Object3D): boolean {
    const active = this.active.get(groupId);
    if (!active) return false;
    const prepared = prepareRealModel(rawRoot);
    if (!prepared) return false;
    const partPositions: Array<[number, number, number]> = active.scene.parts.map((part, index) => {
      const focus = active.partFocus.get(index);
      return focus ? [focus.x, focus.y, focus.z] : [part.pos[0], part.pos[1], part.pos[2]];
    });
    const anchored = anchorLabels(active.scene.labels ?? [], prepared.meshes, partPositions);
    if (!anchored) return false;
    const labels = new THREE.Group();
    const labelItems: AnimatedLabel[] = [];
    const partFocus = new Map<number, THREE.Vector3>();
    let labelCursor = 160;
    for (const label of anchored) {
      const sprite = labelSprite(label.text);
      sprite.position.set(label.position[0], label.position[1], label.position[2]);
      labels.add(sprite);
      labelItems.push({ sprite, baseScale: sprite.scale.clone(), delayMs: labelCursor, say: label.say, part: label.part, revealAt: null });
      labelCursor += 70;
      if (label.part !== undefined) partFocus.set(label.part, new THREE.Vector3(label.position[0], label.position[1], label.position[2]));
    }
    if (active.scene.title) {
      const title = labelSprite(active.scene.title);
      const center = prepared.bounds.getCenter(new THREE.Vector3());
      title.position.set(center.x, prepared.bounds.max.y + 0.5, center.z);
      title.scale.multiplyScalar(1.12);
      labels.add(title);
      labelItems.push({ sprite: title, baseScale: title.scale.clone(), delayMs: labelCursor + 120, revealAt: 0 });
    }
    const { stage, key } = this.makeStage({ body: prepared.root, labels, bounds: prepared.bounds });
    active.composer?.dispose();
    active.bloomPass?.dispose();
    this.disposeStage(active.stage);
    active.body.removeFromParent();
    active.labels.removeFromParent();
    active.stage.clear();
    active.stage = stage;
    active.body = prepared.root;
    active.labels = labels;
    active.parts = [];
    active.labelItems = labelItems;
    active.partFocus = partFocus;
    active.keyLight = key;
    active.composer = null;
    active.bloomPass = null;
    active.glow = false;
    const center = prepared.bounds.isEmpty() ? new THREE.Vector3() : prepared.bounds.getCenter(new THREE.Vector3());
    active.focus.copy(center);
    active.targetFocus.copy(center);
    this.needsClear = true;
    this.applyMotion(active, performance.now(), true);
    return true;
  }

  resetOrbit(groupId: string): void {
    const active = this.active.get(groupId);
    if (!active) return;
    active.orbit.userYaw = 0;
    active.orbit.userPitch = 0;
    active.orbit.zoom = 1;
    active.targetFocus.copy(active.focus);
  }

  /** Reveals each not-yet-shown label whose say phrase is in the spoken sentence and turns the camera to its part. */
  saySpoken(text: string, now = performance.now()): number {
    let revealed = 0;
    for (const active of this.active.values()) {
      for (const item of active.labelItems) {
        if (!item.say || item.revealAt !== null) continue;
        if (!labelPhraseSpoken(item.say, text)) continue;
        item.revealAt = now;
        revealed += 1;
        if (item.part !== undefined) {
          const target = active.partFocus.get(item.part);
          if (target) active.targetFocus.copy(target);
        }
      }
    }
    return revealed;
  }

  private disposeStage(root: THREE.Object3D): void {
    root.traverse((child) => {
      if (!(child as THREE.Sprite).isSprite) {
        const geometry = (child as THREE.Mesh).geometry;
        geometry?.dispose?.();
      }
      const material = (child as THREE.Mesh).material;
      const disposeOne = (item: THREE.Material): void => {
        const map = (item as THREE.SpriteMaterial).map;
        map?.dispose?.();
        item.dispose();
      };
      if (Array.isArray(material)) material.forEach(disposeOne);
      else if (material) disposeOne(material);
    });
  }

  private removeScene(active: ActiveScene): void {
    active.composer?.dispose();
    active.bloomPass?.dispose();
    this.disposeStage(active.stage);
    active.body.removeFromParent();
    active.labels.removeFromParent();
    active.stage.clear();
  }

  clear(): void {
    for (const active of this.active.values()) this.removeScene(active);
    this.active.clear();
    this.clearCanvas();
  }

  /** Releases the renderer, environment and canvas (tests/teardown). */
  dispose(): void {
    this.clear();
    this.environmentTarget?.dispose();
    this.environmentTarget = null;
    this.environment = null;
    this.pmrem?.dispose();
    this.pmrem = null;
    this.blitGeometry?.dispose();
    this.blitGeometry = null;
    this.blitMaterial?.dispose();
    this.blitMaterial = null;
    this.blitScene = null;
    this.blitCamera = null;
    this.renderer?.dispose();
    this.renderer = null;
    this.canvas?.remove();
    this.canvas = null;
    this.failed = true;
  }

  private clearCanvas(): void {
    const renderer = this.renderer;
    if (!renderer) return;
    renderer.setRenderTarget(null);
    renderer.setScissorTest(false);
    renderer.setClearColor(0x000000, 0);
    renderer.clear();
    this.needsClear = false;
  }

  private applyMotion(active: ActiveScene, now: number, forceDone = false): void {
    const age = Math.max(0, now - active.startedAt);
    const remaining = active.expiresAt - now;
    const ttlAlpha = forceDone || this.reducedMotion ? 1 : fadeAlpha(remaining, TTL_FADE_MS);
    const seconds = this.reducedMotion ? 0 : age / 1000;
    const float = floatOffset(seconds);
    active.body.position.y = float;
    active.labels.position.set(0, float * 0.6, 0);
    const yaw = sceneRotationY(seconds, active.scene.spin_y, this.reducedMotion);
    active.body.rotation.y = yaw;
    active.body.rotation.x = this.reducedMotion ? 0 : Math.sin(seconds * 0.8) * 0.035;
    active.labels.rotation.copy(active.body.rotation);
    for (const part of active.parts) {
      const intro = forceDone || this.reducedMotion ? { scale: 1, alpha: 1 } : partIntro(age, part.delayMs, PART_INTRO_MS);
      const scale = part.baseScale.clone().multiplyScalar(intro.scale);
      part.mesh.scale.copy(scale);
      const rise = (1 - clamp01(intro.scale)) * 0.22;
      part.mesh.position.copy(part.basePos);
      part.mesh.position.y -= rise;
      part.mesh.castShadow = true;
      part.material.opacity = intro.alpha * ttlAlpha;
      if (part.edge) {
        part.edge.scale.copy(scale);
        part.edge.position.copy(part.mesh.position);
        if (part.edgeMaterial) {
          part.edgeMaterial.opacity = 0.85 * intro.alpha * ttlAlpha;
          part.edgeMaterial.transparent = true;
        }
      }
    }
    for (const item of active.labelItems) {
      if (item.say && item.revealAt === null) {
        item.sprite.scale.copy(item.baseScale).multiplyScalar(0.85);
        item.sprite.material.opacity = 0;
        continue;
      }
      const intro = item.revealAt !== null && item.say
        ? this.reducedMotion || forceDone ? { scale: 1, alpha: 1 } : labelIntro(now - item.revealAt, 0, LABEL_INTRO_MS)
        : forceDone || this.reducedMotion ? { scale: 1, alpha: 1 } : labelIntro(age, item.delayMs, LABEL_INTRO_MS);
      item.sprite.scale.copy(item.baseScale).multiplyScalar(intro.scale);
      item.sprite.material.opacity = intro.alpha * ttlAlpha;
    }
  }

  private updateCamera(active: ActiveScene, now: number): void {
    const driftYaw = this.reducedMotion ? 0 : Math.sin((now / 1000) * 0.22) * 0.035;
    const driftPitch = this.reducedMotion ? 0 : Math.sin((now / 1000) * 0.17) * 0.015;
    const yaw = active.orbit.baseYaw + active.orbit.userYaw + driftYaw;
    const pitch = Math.max(-1.25, Math.min(1.25, active.orbit.basePitch + active.orbit.userPitch + driftPitch));
    const distance = active.orbit.baseDistance * active.orbit.zoom;
    const blend = this.reducedMotion ? 1 : 0.08;
    active.focus.lerp(active.targetFocus, blend);
    active.camera.position.set(
      active.focus.x + distance * Math.cos(pitch) * Math.sin(yaw),
      active.focus.y + distance * Math.sin(pitch),
      active.focus.z + distance * Math.cos(pitch) * Math.cos(yaw),
    );
    active.camera.lookAt(active.focus);
  }

  private renderBloom(active: ActiveScene, renderer: THREE.WebGLRenderer, stage: { left: number; top: number; width: number; height: number }, viewHeight: number, dpr: number): void {
    if (!active.composer || !this.blitScene || !this.blitCamera || !this.blitMaterial) {
      renderer.render(active.stage, active.camera);
      return;
    }
    const pxW = Math.max(1, Math.round(stage.width * dpr));
    const pxH = Math.max(1, Math.round(stage.height * dpr));
    active.composer.setPixelRatio(1);
    active.composer.setSize(pxW, pxH);
    const viewport = [stage.left, viewHeight - stage.top - stage.height, stage.width, stage.height] as const;
    renderer.setScissorTest(false);
    active.composer.render();
    renderer.setRenderTarget(null);
    renderer.setViewport(viewport[0], viewport[1], viewport[2], viewport[3]);
    renderer.setScissor(viewport[0], viewport[1], viewport[2], viewport[3]);
    renderer.setScissorTest(true);
    this.blitMaterial.uniforms.tDiffuse.value = active.composer.readBuffer.texture;
    const previousAutoClear = renderer.autoClear;
    renderer.autoClear = false;
    renderer.render(this.blitScene, this.blitCamera);
    renderer.autoClear = previousAutoClear;
  }

  render(now: number, width: number, height: number): void {
    const renderer = this.renderer;
    if (!renderer) return;
    for (const [id, active] of this.active) {
      if (now >= active.expiresAt) {
        this.removeScene(active);
        this.active.delete(id);
      }
    }
    if (this.active.size === 0) {
      if (this.needsClear) this.clearCanvas();
      return;
    }
    if (width <= 0 || height <= 0) return;
    const dpr = Math.min(window.devicePixelRatio || 1, MAX_DPR);
    const pixelWidth = Math.round(width * dpr);
    const pixelHeight = Math.round(height * dpr);
    if (renderer.domElement.width !== pixelWidth || renderer.domElement.height !== pixelHeight || renderer.getPixelRatio() !== dpr) {
      renderer.setPixelRatio(dpr);
    }
    renderer.setSize(width, height, false);
    // Clear the whole transparent canvas before per-scene scissor rects; clearing while scissored only wipes the last scene's rect.
    renderer.setRenderTarget(null);
    renderer.setScissorTest(false);
    renderer.setClearColor(0x000000, 0);
    renderer.clear();
    this.needsClear = false;
    renderer.setScissorTest(true);
    for (const active of this.active.values()) {
      this.applyMotion(active, now);
      const stage = scenePlacement(active.scene, width, height);
      active.camera.aspect = stage.width / stage.height;
      active.camera.updateProjectionMatrix();
      this.updateCamera(active, now);
      renderer.setViewport(stage.left, height - stage.top - stage.height, stage.width, stage.height);
      renderer.setScissor(stage.left, height - stage.top - stage.height, stage.width, stage.height);
      if (active.glow && active.composer) this.renderBloom(active, renderer, stage, height, dpr);
      else renderer.render(active.stage, active.camera);
    }
  }
}

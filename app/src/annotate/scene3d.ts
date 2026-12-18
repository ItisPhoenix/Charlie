import * as THREE from "three";
import { clamp01, fadeAlpha, floatOffset, labelIntro, partIntro } from "./motion";
import type { Draw3dPayload, Part3d, Scene3d } from "./types";

const PART_INTRO_MS = 520;
const LABEL_INTRO_MS = 320;
const TTL_FADE_MS = 650;

interface AnimatedPart {
  mesh: THREE.Mesh;
  edge: THREE.LineSegments | null;
  basePos: THREE.Vector3;
  baseScale: THREE.Vector3;
  delayMs: number;
  material: THREE.MeshStandardMaterial | THREE.MeshLambertMaterial;
  edgeMaterial: THREE.LineBasicMaterial | null;
}

interface AnimatedLabel {
  sprite: THREE.Sprite;
  baseScale: THREE.Vector3;
  delayMs: number;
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
}

interface BuiltScene {
  body: THREE.Group;
  labels: THREE.Group;
  parts: AnimatedPart[];
  labelItems: AnimatedLabel[];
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

function partGeometry(part: Part3d): THREE.BufferGeometry | null {
  switch (part.shape) {
    case "box":
      return new THREE.BoxGeometry(1, 1, 1);
    case "sphere":
      return new THREE.SphereGeometry(0.55, 24, 18);
    case "cylinder":
      return new THREE.CylinderGeometry(0.5, 0.5, 1, 24);
    case "cone":
      return new THREE.ConeGeometry(0.55, 1.1, 24);
    case "torus":
      return new THREE.TorusGeometry(0.5, 0.18, 14, 32);
    case "lathe": {
      if (!part.profile || part.profile.length < 2) return null;
      return new THREE.LatheGeometry(part.profile.map(([x, y]) => new THREE.Vector2(x, y)), 28);
    }
    case "extrude": {
      if (!part.profile || part.profile.length < 3) return null;
      const shape = new THREE.Shape(part.profile.map(([x, y]) => new THREE.Vector2(x, y)));
      return new THREE.ExtrudeGeometry(shape, { depth: 0.45, bevelEnabled: false });
    }
    case "tube": {
      if (!part.path || part.path.length < 2) return null;
      const curve = new THREE.CatmullRomCurve3(part.path.map(([x, y, z]) => new THREE.Vector3(x, y, z)));
      return new THREE.TubeGeometry(curve, 32, 0.12, 8, false);
    }
    default:
      return null;
  }
}

export function buildScene(scene: Scene3d): BuiltScene | null {
  const body = new THREE.Group();
  const labels = new THREE.Group();
  const parts: AnimatedPart[] = [];
  const labelItems: AnimatedLabel[] = [];
  for (const part of scene.parts) {
    const geometry = partGeometry(part);
    if (!geometry) continue;
    const material = scene.mode === "davinci"
      ? new THREE.MeshLambertMaterial({ color: part.color, flatShading: true, transparent: true })
      : new THREE.MeshStandardMaterial({ color: part.color, roughness: 0.45, metalness: 0.1, transparent: true });
    const mesh = new THREE.Mesh(geometry, material);
    mesh.position.set(part.pos[0], part.pos[1], part.pos[2]);
    mesh.rotation.set(part.rot[0], part.rot[1], part.rot[2]);
    mesh.scale.set(part.scale[0], part.scale[1], part.scale[2]);
    body.add(mesh);
    let edge: THREE.LineSegments | null = null;
    let edgeMaterial: THREE.LineBasicMaterial | null = null;
    if (part.outline) {
      edgeMaterial = new THREE.LineBasicMaterial({ color: scene.mode === "davinci" ? 0x14141c : 0xf1f5f9, transparent: true, opacity: 0.85 });
      edge = new THREE.LineSegments(new THREE.EdgesGeometry(geometry, 28), edgeMaterial);
      edge.position.copy(mesh.position);
      edge.rotation.copy(mesh.rotation);
      edge.scale.copy(mesh.scale);
      body.add(edge);
    }
    parts.push({
      mesh,
      edge,
      basePos: mesh.position.clone(),
      baseScale: new THREE.Vector3(part.scale[0], part.scale[1], part.scale[2]),
      delayMs: Math.min(parts.length * 95, 760),
      material,
      edgeMaterial,
    });
  }
  if (parts.length === 0) return null;
  body.updateMatrixWorld(true);
  const bounds = new THREE.Box3().setFromObject(body);
  let labelCursor = Math.max(...parts.map((part) => part.delayMs)) + 200;
  for (const label of scene.labels ?? []) {
    const sprite = labelSprite(label.text);
    sprite.position.set(label.pos[0], label.pos[1], label.pos[2]);
    labels.add(sprite);
    labelItems.push({ sprite, baseScale: sprite.scale.clone(), delayMs: labelCursor });
    labelCursor += 70;
  }
  if (scene.title) {
    const title = labelSprite(scene.title);
    const center = bounds.getCenter(new THREE.Vector3());
    title.position.set(center.x, bounds.max.y + 0.5, center.z);
    title.scale.multiplyScalar(1.12);
    labels.add(title);
    labelItems.push({ sprite: title, baseScale: title.scale.clone(), delayMs: labelCursor + 120 });
  }
  return { body, labels, parts, labelItems };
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
  private camera = new THREE.PerspectiveCamera(36, 1, 0.05, 120);
  private active = new Map<string, ActiveScene>();
  private failed = false;
  private reducedMotion = false;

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
      this.renderer = new THREE.WebGLRenderer({ canvas, alpha: true, antialias: true });
      this.renderer.setClearColor(0x000000, 0);
      this.renderer.outputColorSpace = THREE.SRGBColorSpace;
      this.renderer.toneMapping = THREE.ACESFilmicToneMapping;
      this.renderer.toneMappingExposure = 1.08;
      this.camera.position.set(3.6, 2.6, 5.2);
      this.camera.lookAt(0, 0, 0);
    } catch {
      this.failed = true;
      this.renderer = null;
    }
  }

  /** When enabled, spin, float and build-in animation stop and the figure holds still. */
  setReducedMotion(enabled: boolean): void {
    this.reducedMotion = enabled;
  }

  /** Each active scene owns its stage so one scene's scissored pass cannot draw another scene's contents. */
  private makeStage(): THREE.Scene {
    const stage = new THREE.Scene();
    const ambient = new THREE.AmbientLight(0xffffff, 0.6);
    const key = new THREE.DirectionalLight(0xffffff, 2.1);
    key.position.set(3, 5, 4);
    const rim = new THREE.DirectionalLight(0x93c5fd, 0.95);
    rim.position.set(-4, 2, -3);
    const fill = new THREE.PointLight(0x8b5cf6, 0.55, 12);
    fill.position.set(-1.5, -2, 2.5);
    stage.add(ambient, key, rim, fill);
    return stage;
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
    const ttl = Number.isFinite(scene.ttl_ms) ? scene.ttl_ms : 0;
    const stage = this.makeStage();
    stage.add(built.body, built.labels);
    const active: ActiveScene = {
      scene,
      stage,
      body: built.body,
      labels: built.labels,
      parts: built.parts,
      labelItems: built.labelItems,
      startedAt: now,
      expiresAt: now + ttl,
    };
    this.applyMotion(active, now, true);
    for (const item of built.labelItems) item.sprite.material.opacity = this.reducedMotion ? 1 : 0;
    this.active.set(payload.groupId, active);
  }

  activeCount(): number {
    return this.active.size;
  }

  private disposeGroup(group: THREE.Group): void {
    group.traverse((child) => {
      // Sprites share one module-level geometry in Three.js, so only meshes and line segments own geometry to dispose.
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
    group.removeFromParent();
  }

  private removeScene(active: ActiveScene): void {
    this.disposeGroup(active.body);
    this.disposeGroup(active.labels);
  }

  clear(): void {
    for (const active of this.active.values()) this.removeScene(active);
    this.active.clear();
    this.clearCanvas();
  }

  private clearCanvas(): void {
    const renderer = this.renderer;
    if (!renderer) return;
    renderer.setScissorTest(false);
    renderer.clear();
  }

  private applyMotion(active: ActiveScene, now: number, forceDone = false): void {
    const age = Math.max(0, now - active.startedAt);
    const remaining = active.expiresAt - now;
    const ttlAlpha = forceDone || this.reducedMotion ? 1 : fadeAlpha(remaining, TTL_FADE_MS);
    const seconds = this.reducedMotion ? 0 : age / 1000;
    const float = floatOffset(seconds);
    active.body.position.y = float;
    active.labels.position.y = float * 0.6;
    active.body.rotation.y = sceneRotationY(seconds, active.scene.spin_y, this.reducedMotion);
    active.body.rotation.x = this.reducedMotion ? 0 : Math.sin(seconds * 0.8) * 0.035;
    for (const part of active.parts) {
      const intro = forceDone || this.reducedMotion ? { scale: 1, alpha: 1 } : partIntro(age, part.delayMs, PART_INTRO_MS);
      const scale = part.baseScale.clone().multiplyScalar(intro.scale);
      part.mesh.scale.copy(scale);
      const rise = (1 - clamp01(intro.scale)) * 0.22;
      part.mesh.position.copy(part.basePos);
      part.mesh.position.y -= rise;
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
      const intro = forceDone || this.reducedMotion ? { scale: 1, alpha: 1 } : labelIntro(age, item.delayMs, LABEL_INTRO_MS);
      item.sprite.scale.copy(item.baseScale).multiplyScalar(intro.scale);
      item.sprite.material.opacity = intro.alpha * ttlAlpha;
    }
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
    if (this.active.size === 0 || width <= 0 || height <= 0) {
      this.clearCanvas();
      return;
    }
    const dpr = window.devicePixelRatio || 1;
    const pixelWidth = Math.round(width * dpr);
    const pixelHeight = Math.round(height * dpr);
    if (renderer.domElement.width !== pixelWidth || renderer.domElement.height !== pixelHeight) renderer.setPixelRatio(dpr);
    renderer.setSize(width, height, false);
    // Clear the whole transparent canvas before per-scene scissor rects; clearing while scissored only wipes the last scene's rect.
    renderer.setScissorTest(false);
    renderer.setClearColor(0x000000, 0);
    renderer.clear();
    renderer.setScissorTest(true);
    const seconds = now / 1000;
    this.camera.position.set(
      3.6 + (this.reducedMotion ? 0 : Math.sin(seconds * 0.22) * 0.22),
      2.6 + (this.reducedMotion ? 0 : Math.sin(seconds * 0.17) * 0.07),
      5.2,
    );
    this.camera.lookAt(0, 0, 0);
    for (const active of this.active.values()) {
      this.applyMotion(active, now);
      const stage = scenePlacement(active.scene, width, height);
      renderer.setViewport(stage.left, height - stage.top - stage.height, stage.width, stage.height);
      renderer.setScissor(stage.left, height - stage.top - stage.height, stage.width, stage.height);
      this.camera.aspect = stage.width / stage.height;
      this.camera.updateProjectionMatrix();
      renderer.render(active.stage, this.camera);
    }
  }
}

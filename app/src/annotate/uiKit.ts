import { invoke } from "@tauri-apps/api/core";
import type { Object3D } from "three";
import { errorDetail, plainError } from "../ui/plainError";
import type { Draw3dPayload, Part3d, Scene3d, UiComponent, UiOp, UiPayload } from "./types";
import { modelCreditLine, realModelQuery, type RealModelFindResult, type RealModelMeta } from "./real3dMeta";

interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

interface Point {
  x: number;
  y: number;
}

/** Minimal Scene3dPainter surface the kit uses; the real painter is loaded lazily. */
interface Scene3dLike {
  enqueue(payload: Draw3dPayload, now?: number): void;
  remove(groupId: string): void;
  setReducedMotion(enabled: boolean): void;
  saySpoken(text: string, now?: number): number;
  setOrbit(groupId: string, yaw?: number, pitch?: number, zoom?: number): void;
  resetOrbit(groupId: string): void;
  activeCount(): number;
  render(now: number, width: number, height: number): void;
  replaceWithModel(groupId: string, model: Object3D): boolean;
  setScenePlacement(groupId: string, placement: { x: number; y: number; w: number; h: number }): boolean;
}

interface UiKitHost {
  ensureScene3d: () => Promise<Scene3dLike | null>;
  getScene3d: () => Scene3dLike | null;
  removeScene3d: (groupId: string) => void;
  saveNote: (title: string, text: string) => Promise<string>;
  captureImage: (rect: { x: number; y: number; w: number; h: number }) => Promise<string>;
  realModelsEnabled: () => boolean;
  onRegionsChanged: () => void;
  viewport: () => { width: number; height: number };
  cursor: () => Point;
}

const MAX_UI_OPS = 8;
const MAX_CHART_POINTS = 200;
const MAX_NOTES = 64;
const REAL3D_DELAY_MS = 650;
let realModelSeq = 0;

interface RealModelState {
  state: "loading" | "swapped" | "kept";
  token: number;
  meta?: RealModelMeta;
}

function record(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : null;
}

function clip(value: unknown, max: number): string | undefined {
  return typeof value === "string" ? Array.from(value.trim()).slice(0, max).join("") : undefined;
}

function finite(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) && Math.abs(value) <= 1_000_000 ? value : undefined;
}

function listText(value: unknown, maxItems: number, maxChars: number): string[] | undefined {
  if (!Array.isArray(value) || value.length > maxItems) return undefined;
  return value.map((item) => clip(item, maxChars) ?? "").filter((item) => item.length > 0);
}

function normalizeNote(data: Record<string, unknown>, append: boolean): Record<string, unknown> | null {
  const out: Record<string, unknown> = {};
  const title = clip(data.title, 80);
  if (!append && title !== undefined) out.title = title;
  const text = clip(data.text, 4000);
  if (text !== undefined && text.length > 0) out.text = text;
  if (data.bullets !== undefined && data.bullets !== null) {
    const bullets = listText(data.bullets, 12, 240);
    if (!bullets) return null;
    out.bullets = bullets;
  }
  if (data.checklist !== undefined && data.checklist !== null) {
    if (!Array.isArray(data.checklist) || data.checklist.length > 12) return null;
    const items: Array<{ text: string; done: boolean }> = [];
    for (const entry of data.checklist) {
      if (typeof entry === "string") items.push({ text: entry.trim().slice(0, 240), done: false });
      else {
        const object = record(entry);
        const text = object ? clip(object.text, 240) : undefined;
        if (!object || !text) return null;
        items.push({ text, done: object.done === true });
      }
    }
    out.checklist = items.filter((item) => item.text.length > 0);
  }
  if (typeof data.pinned === "boolean" && !append) out.pinned = data.pinned;
  if (append) {
    const hasContent = typeof out.text === "string" && out.text.length > 0 || (Array.isArray(out.bullets) && out.bullets.length > 0) || (Array.isArray(out.checklist) && out.checklist.length > 0);
    if (!hasContent) return null;
  }
  if (Object.keys(out).length === 0) return null;
  return out;
}

function normalizeCard(data: Record<string, unknown>): Record<string, unknown> | null {
  const out: Record<string, unknown> = {};
  const title = clip(data.title, 80);
  if (title) out.title = title;
  const text = clip(data.text, 4000);
  if (text) out.text = text;
  if (data.bullets !== undefined && data.bullets !== null) {
    const bullets = listText(data.bullets, 12, 240);
    if (!bullets) return null;
    out.bullets = bullets;
  }
  if (data.rows !== undefined && data.rows !== null) {
    if (!Array.isArray(data.rows) || data.rows.length > 12) return null;
    const rows: Array<{ label: string; value: string }> = [];
    for (const entry of data.rows) {
      const object = record(entry);
      if (!object) return null;
      const label = clip(object.label ?? object.key, 160) ?? "";
      const value = clip(object.value, 160) ?? "";
      if (label || value) rows.push({ label, value });
    }
    out.rows = rows;
  }
  if (data.image !== undefined && data.image !== null) {
    const image = record(data.image);
    const x = image ? finite(image.x) : undefined;
    const y = image ? finite(image.y) : undefined;
    const w = image ? finite(image.w) : undefined;
    const h = image ? finite(image.h) : undefined;
    if (!image || x === undefined || y === undefined || w === undefined || h === undefined || w <= 0 || h <= 0) return null;
    out.image = { x: Math.max(0, Math.min(1279, x)), y: Math.max(0, Math.min(719, y)), w: Math.max(1, Math.min(1280, w)), h: Math.max(1, Math.min(720, h)) };
  }
  if (data.sources !== undefined && data.sources !== null) {
    const sources = listText(data.sources, 4, 160);
    if (!sources) return null;
    out.sources = sources;
  }
  return Object.keys(out).length ? out : null;
}

function chartLabels(value: unknown): string[] | undefined {
  if (value === undefined || value === null) return undefined;
  if (!Array.isArray(value) || value.length > MAX_CHART_POINTS) return undefined;
  const labels: string[] = [];
  for (const item of value) {
    if (typeof item === "string") labels.push(item.trim().slice(0, 48));
    else {
      const object = record(item);
      const text = object ? clip(object.text, 48) : undefined;
      if (text === undefined) return undefined;
      labels.push(text);
    }
  }
  return labels;
}

function normalizeChart(data: Record<string, unknown>, append: boolean): Record<string, unknown> | null {
  const out: Record<string, unknown> = {};
  if (!append) {
    if (data.kind !== undefined && data.kind !== null) {
      if (!["bar", "line", "pie", "donut", "area"].includes(String(data.kind))) return null;
      out.kind = data.kind;
    }
    const title = clip(data.title, 80);
    if (title) out.title = title;
    const units = clip(data.units, 16);
    if (units) out.units = units;
  }
  if (data.labels !== undefined && data.labels !== null) {
    const labels = chartLabels(data.labels);
    if (!labels) return null;
    out.labels = labels;
  }
  if (data.values !== undefined && data.values !== null) {
    if (!Array.isArray(data.values) || data.values.length > MAX_CHART_POINTS) return null;
    const values: number[] = [];
    for (const value of data.values) {
      if (typeof value !== "number" || !Number.isFinite(value) || Math.abs(value) > 1e12) return null;
      values.push(value);
    }
    if (!append && values.length === 0) return null;
    out.values = values;
  }
  if (data.sources !== undefined && data.sources !== null) {
    const sources = listText(data.sources, 4, 160);
    if (!sources) return null;
    out.sources = sources;
  }
  if (!append && !(out.values as number[] | undefined)?.length) return null;
  if (append && !(out.values as number[] | undefined)?.length && !(out.labels as string[] | undefined)?.length) return null;
  return out;
}

function normalizeSteps(data: Record<string, unknown>, append: boolean): Record<string, unknown> | null {
  const out: Record<string, unknown> = {};
  if (!append) {
    const title = clip(data.title, 80);
    if (title) out.title = title;
  }
  if (data.steps !== undefined && data.steps !== null) {
    if (!Array.isArray(data.steps) || data.steps.length > 20) return null;
    const steps: Array<{ text: string; detail: string }> = [];
    for (const item of data.steps) {
      if (typeof item === "string") {
        const text = clip(item, 220) ?? "";
        if (text) steps.push({ text, detail: "" });
      } else {
        const object = record(item);
        if (!object) return null;
        const text = clip(object.text, 220);
        if (text === undefined) return null;
        if (object.detail !== undefined && object.detail !== null && typeof object.detail !== "string") return null;
        if (text) steps.push({ text, detail: clip(object.detail, 220) ?? "" });
      }
    }
    out.steps = steps.filter((step) => step.text.length > 0);
  }
  if (!append && !(out.steps as unknown[] | undefined)?.length) return null;
  if (append && !(out.steps as unknown[] | undefined)?.length) return null;
  return out;
}

function normalizeObject3d(data: Record<string, unknown>): Record<string, unknown> | null {
  if (!Array.isArray(data.parts) || data.parts.length === 0 || data.parts.length > 64) return null;
  const parts: Part3d[] = [];
  for (const entry of data.parts) {
    const part = record(entry);
    const shape = part?.shape;
    if (!part || !["cylinder", "cone", "box", "sphere", "torus", "lathe", "extrude", "tube", "rounded_box", "capsule", "gear", "shape"].includes(String(shape))) return null;
    parts.push(entry as Part3d);
  }
  return { ...data, clear: false, parts };
}

export function validateUiOps(raw: unknown): UiOp[] {
  if (!Array.isArray(raw)) return [];
  const out: UiOp[] = [];
  for (const entry of raw.slice(0, MAX_UI_OPS)) {
    const op = record(entry);
    if (!op) continue;
    const rawOp = op.op === "close" ? "remove" : op.op;
    if (!["create", "update", "append", "remove", "focus"].includes(String(rawOp))) continue;
    const id = typeof op.id === "string" ? op.id.trim() : "";
    if (!id || !/^[A-Za-z0-9_-]{1,40}$/.test(id)) continue;
    const kind = rawOp as UiOp["op"];
    if (kind === "remove" || kind === "focus") {
      out.push({ op: kind, id, data: null });
      continue;
    }
    const component = op.component;
    if (!["note", "card", "chart", "steps", "object3d"].includes(String(component))) continue;
    const data = record(op.data);
    if (!data) continue;
    let normalized: Record<string, unknown> | null = null;
    switch (component as UiComponent) {
      case "note":
        normalized = normalizeNote(data, kind === "append");
        break;
      case "card":
        normalized = normalizeCard(data);
        break;
      case "chart":
        normalized = normalizeChart(data, kind === "append");
        break;
      case "steps":
        normalized = normalizeSteps(data, kind === "append");
        break;
      case "object3d":
        if (kind === "append") normalized = null;
        else normalized = normalizeObject3d(data);
        break;
    }
    if (!normalized) continue;
    out.push({ op: kind, id, component: component as UiComponent, data: normalized });
  }
  return out;
}

/** Clamps a rectangle inside the viewport, shrinking it when it does not fit. */
function clampRect(rect: Rect, viewport: { width: number; height: number }): Rect {
  const margin = 8;
  const maxW = Math.max(160, viewport.width - margin * 2);
  const maxH = Math.max(120, viewport.height - margin * 2);
  const w = Math.min(rect.w, maxW);
  const h = Math.min(rect.h, maxH);
  return {
    x: Math.max(margin, Math.min(viewport.width - w - margin, rect.x)),
    y: Math.max(margin, Math.min(viewport.height - h - margin, rect.y)),
    w,
    h,
  };
}

function overlaps(a: Rect, b: Rect, pad = 0): boolean {
  return a.x < b.x + b.w + pad && a.x + a.w + pad > b.x && a.y < b.y + b.h + pad && a.y + a.h + pad > b.y;
}

/**
 * Largest free rect near the cursor/focused element that does not cover the explained element
 * or existing kit items. Pure and deterministic for unit tests.
 */
export function placeUiRect(
  viewport: { width: number; height: number },
  preferred: { w: number; h: number },
  near: Point,
  avoid: Rect | null = null,
  obstacles: Rect[] = [],
): Rect {
  const gap = 14;
  const margin = 8;
  const maxW = Math.max(160, viewport.width - margin * 2);
  const maxH = Math.max(120, viewport.height - margin * 2);
  let best: { rect: Rect; score: number } | null = null;
  const sizes = [
    { w: Math.min(preferred.w, maxW), h: Math.min(preferred.h, maxH) },
    { w: Math.min(preferred.w, maxW) * 0.85, h: Math.min(preferred.h, maxH) * 0.85 },
    { w: Math.min(preferred.w, maxW) * 0.7, h: Math.min(preferred.h, maxH) * 0.7 },
  ];
  for (const size of sizes) {
    const w = Math.max(160, Math.round(size.w));
    const h = Math.max(120, Math.round(size.h));
    const xs: number[] = [margin, viewport.width - w - margin, near.x + 18, near.x - w - 18, near.x - w / 2];
    const ys: number[] = [margin, viewport.height - h - margin, near.y + 18, near.y - h - 18, near.y - h / 2];
    if (avoid) {
      xs.push(avoid.x + avoid.w + gap, avoid.x - w - gap, avoid.x, avoid.x + avoid.w - w);
      ys.push(avoid.y + avoid.h + gap, avoid.y - h - gap, avoid.y, avoid.y + avoid.h - h);
    }
    for (const ox of xs) {
      for (const oy of ys) {
        const rect = clampRect({ x: ox, y: oy, w, h }, viewport);
        if (avoid && overlaps(rect, avoid, 4)) continue;
        if (obstacles.some((obstacle) => overlaps(rect, obstacle, 4))) continue;
        const cx = rect.x + rect.w / 2;
        const cy = rect.y + rect.h / 2;
        const distance = Math.hypot(cx - near.x, cy - near.y);
        const score = rect.w * rect.h - distance * 6;
        if (!best || score > best.score) best = { rect, score };
      }
    }
  }
  if (best) return best.rect;
  const fallback = clampRect({ x: near.x + 18, y: near.y + 18, w: Math.min(preferred.w, maxW), h: Math.min(preferred.h, maxH) }, viewport);
  if (avoid && overlaps(fallback, avoid, 4)) {
    return clampRect({ x: viewport.width - fallback.w - margin, y: margin, w: fallback.w, h: fallback.h }, viewport);
  }
  return fallback;
}

const TOPIC_STOPWORDS = new Set(["the", "and", "for", "that", "this", "with", "what", "how", "why", "when", "where", "from", "into", "about", "your", "you", "can", "show", "me", "please", "explain", "tell", "does", "did", "are", "was", "were", "have", "has", "had", "not", "but", "all", "any", "our", "out", "its", "it's", "on", "in", "of", "to", "a", "an", "is", "it"]);

export function topicTokens(text: string): Set<string> {
  return new Set(
    text
      .toLowerCase()
      .split(/[^a-z0-9]+/)
      .filter((word) => word.length >= 3 && !TOPIC_STOPWORDS.has(word)),
  );
}

/** Pure heuristic: a new request is clearly unrelated when it shares no meaningful words with the item. */
export function unrelatedTopic(topic: string, itemText: string): boolean {
  const next = topicTokens(topic);
  if (next.size === 0) return false;
  const current = topicTokens(itemText);
  if (current.size === 0) return false;
  for (const word of next) if (current.has(word)) return false;
  return true;
}

/** Text persisted for a live note card. */
export function noteDocumentText(data: Record<string, unknown>): string {
  const lines: string[] = [];
  if (typeof data.text === "string" && data.text.trim()) lines.push(data.text.trim());
  if (Array.isArray(data.bullets)) for (const bullet of data.bullets) if (typeof bullet === "string" && bullet.trim()) lines.push(`- ${bullet}`);
  if (Array.isArray(data.checklist)) {
    for (const item of data.checklist) {
      const object = record(item);
      if (object && typeof object.text === "string") lines.push(`${object.done === true ? "[x]" : "[ ]"} ${object.text}`);
    }
  }
  return lines.join("\n");
}

const DEFAULT_SIZES: Record<UiComponent, { w: number; h: number }> = {
  note: { w: 300, h: 220 },
  card: { w: 340, h: 240 },
  chart: { w: 420, h: 300 },
  steps: { w: 440, h: 240 },
  object3d: { w: 420, h: 380 },
};

interface KitItem {
  id: string;
  component: UiComponent;
  data: Record<string, unknown>;
  rect: Rect;
  z: number;
  element: HTMLDivElement;
  title: string;
  topicText: string;
  pinned: boolean;
  createdAt: number;
  animStartedAt: number;
  savedPath: string;
  saveError: string;
  saveSeq: number;
  objectGroupId: string | null;
  lastEnqueueAt: number;
  orbitYaw: number;
  orbitPitch: number;
  orbitZoom: number;
  realModel: RealModelState | null;
  dispose: () => void;
}

const STYLE = `
.ui-kit-layer { position: fixed; inset: 0; z-index: 20; pointer-events: none; font: 13px/1.4 var(--ink-font, "Geist", system-ui, sans-serif); color: var(--ink-pFg); }
.ui-kit-item { position: fixed; box-sizing: border-box; pointer-events: auto; border-radius: 18px; border: 1px solid var(--ink-pLine); background: var(--ink-cBg); box-shadow: var(--ink-nSh); overflow: visible; user-select: none; touch-action: none; }
.ui-kit-item.ui-kit-note { background: var(--ink-cBg); border-color: var(--ink-pLine); }
.ui-kit-head { display: flex; align-items: center; gap: 8px; padding: 8px 10px 6px 12px; cursor: grab; }
.ui-kit-head:active { cursor: grabbing; }
.ui-kit-title { flex: 1 1 auto; min-width: 0; font-weight: 650; font-size: 13px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.ui-kit-btn { border: 1px solid var(--ink-pLine); background: var(--ink-b2Bg); color: var(--ink-b2Fg); border-radius: 10px; padding: 2px 7px; font: inherit; font-size: 11px; line-height: 1.4; cursor: pointer; }
.ui-kit-btn:hover { color: var(--ink-pFg); border-color: var(--ink-pFg2); }
.ui-kit-btn:focus-visible { outline: 2px solid var(--ink-focus); outline-offset: 2px; }
.ui-kit-btn.on { color: var(--ink-bFg); border-color: var(--ink-bBg); background: var(--ink-bBg); }
.ui-kit-body { position: relative; padding: 4px 12px 12px; overflow: hidden; height: calc(100% - 34px); box-sizing: border-box; }
.ui-kit-note .ui-kit-body, .ui-kit-card .ui-kit-body { overflow-y: auto; scrollbar-width: thin; scrollbar-color: var(--ink-pLine) transparent; }
.ui-kit-text { white-space: pre-wrap; overflow-wrap: anywhere; color: var(--ink-pFg); }
.ui-kit-bullets { margin: 6px 0 0; padding-left: 18px; }
.ui-kit-bullets li { margin: 2px 0; overflow-wrap: anywhere; }
.ui-kit-checks { list-style: none; margin: 6px 0 0; padding: 0; }
.ui-kit-checks li { display: flex; gap: 7px; align-items: flex-start; margin: 3px 0; overflow-wrap: anywhere; }
.ui-kit-checks .box { width: 13px; height: 13px; margin-top: 2px; border-radius: 4px; border: 1px solid var(--ink-pFg2); display: inline-grid; place-items: center; font-size: 10px; color: var(--ink-pBg); flex: none; }
.ui-kit-checks .box.done { background: var(--ink-pFg); border-color: var(--ink-pFg); }
.ui-kit-rows { display: grid; grid-template-columns: minmax(48px, max-content) 1fr; gap: 4px 12px; margin: 8px 0 0; }
.ui-kit-rows dt { color: var(--ink-pFg2); overflow-wrap: anywhere; }
.ui-kit-rows dd { margin: 0; color: var(--ink-pFg); overflow-wrap: anywhere; }
.ui-kit-sources { margin-top: 8px; font-size: 11px; color: var(--ink-pFg2); overflow-wrap: anywhere; }
.ui-kit-image { display: block; max-width: 100%; max-height: 120px; margin-top: 8px; border-radius: 12px; border: 1px solid var(--ink-pLine); object-fit: cover; }
.ui-kit-chart { display: block; width: 100%; height: 100%; }
.ui-kit-steps { display: flex; flex-wrap: wrap; align-items: stretch; gap: 6px; margin-top: 4px; }
.ui-kit-step { flex: 1 1 100px; min-width: 84px; padding: 7px 8px; border-radius: 12px; border: 1px solid var(--ink-pLine); background: var(--ink-segBg); opacity: 0; transform: translateY(5px); transition: opacity .25s ease, transform .25s ease; overflow-wrap: anywhere; }
.ui-kit-step.shown { opacity: 1; transform: none; }
.ui-kit-step b { display: block; font-size: 10px; color: var(--ink-pFg2); margin-bottom: 2px; }
.ui-kit-step small { display: block; color: var(--ink-pFg2); margin-top: 2px; }
.ui-kit-arrow { align-self: center; color: var(--ink-pFg2); opacity: 0; transition: opacity .2s ease; }
.ui-kit-arrow.shown { opacity: 1; }
.ui-kit-foot { display: flex; gap: 8px; align-items: center; margin-top: 8px; font-size: 10.5px; color: var(--ink-pFg2); }
.ui-kit-save { min-width: 0; overflow-wrap: anywhere; }
.ui-kit-save.error { color: var(--brand-pencil); }
.ui-kit-resize { position: absolute; right: 1px; bottom: 1px; width: 16px; height: 16px; cursor: nwse-resize; opacity: .55; }
.ui-kit-resize::after { content: ""; position: absolute; right: 4px; bottom: 4px; width: 7px; height: 7px; border-right: 1.5px solid var(--ink-pFg2); border-bottom: 1.5px solid var(--ink-pFg2); }
.ui-kit-object3d { background: transparent; border-color: transparent; box-shadow: none; }
.ui-kit-object3d.focused { border-color: var(--ink-pLine); }
.ui-kit-object3d .ui-kit-head { background: var(--ink-cBg); border-radius: 16px 16px 0 0; border-bottom: 1px solid var(--ink-pLine); }
.ui-kit-object3d .ui-kit-body { padding: 0; cursor: grab; }
.ui-kit-object3d .ui-kit-body:active { cursor: grabbing; }
.ui-kit-credit { position: absolute; left: 8px; right: 8px; bottom: 5px; font-size: 10px; line-height: 1.3; color: var(--ink-pFg2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; pointer-events: none; }
.ui-kit-focus { outline: 2px solid var(--ink-focus); outline-offset: 2px; }
@media (prefers-reduced-motion: reduce) {
  .ui-kit-step, .ui-kit-arrow { transition: none !important; }
}
`;

const reduceMotion = (): boolean =>
  typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

export class UiKit {
  private layer: HTMLDivElement;
  private style: HTMLStyleElement;
  private items = new Map<string, KitItem>();
  private nextZ = 1;

  constructor(private readonly host: UiKitHost) {
    this.style = document.createElement("style");
    this.style.textContent = STYLE;
    document.head.append(this.style);
    this.layer = document.createElement("div");
    this.layer.className = "ui-kit-layer";
    document.body.append(this.layer);
  }

  visibleCount(): number {
    return this.items.size;
  }

  /** Regions whose own rectangles take the mouse (single click-through owner consumes this list). */
  regions(): Rect[] {
    return [...this.items.values()].map((item) => ({ ...item.rect }));
  }

  animating(now = performance.now()): boolean {
    if (reduceMotion()) return false;
    for (const item of this.items.values()) {
      if (item.component === "chart" && now - item.animStartedAt < 900) return true;
      if (item.component === "steps") {
        const steps = Array.isArray(item.data.steps) ? item.data.steps.length : 0;
        if (now - item.animStartedAt < steps * 190 + 260) return true;
      }
    }
    return false;
  }

  /** Applies validated UI-kit ops; invalid ops are ignored. */
  applyOps(raw: UiPayload | UiOp[] | unknown, near?: Point, avoid: Rect | null = null, now = performance.now()): number {
    const source = Array.isArray(raw) ? raw : record(raw)?.ops;
    const ops = validateUiOps(source);
    let changed = 0;
    for (const op of ops) {
      if (op.op === "remove") {
        if (this.remove(op.id)) changed += 1;
        continue;
      }
      if (op.op === "focus") {
        const item = this.items.get(op.id);
        if (item) {
          this.bringToFront(item);
          item.element.classList.add("ui-kit-focus");
          window.setTimeout(() => item.element.classList.remove("ui-kit-focus"), 700);
          changed += 1;
        }
        continue;
      }
      const existing = this.items.get(op.id);
      if (op.op === "create" && !existing) {
        if (!op.component) continue;
        const data = (op.data ?? {}) as Record<string, unknown>;
        const placed = placeUiRect(this.host.viewport(), DEFAULT_SIZES[op.component], near ?? this.host.cursor(), avoid, this.regions());
        this.createItem(op.id, op.component, data, placed, now);
        changed += 1;
      } else if (existing && op.component === existing.component) {
        if (op.op === "create" || op.op === "update") {
          existing.data = mergeData(existing.component, existing.data, (op.data ?? {}) as Record<string, unknown>, false);
          this.updateItem(existing, now);
          changed += 1;
        } else if (op.op === "append") {
          existing.data = mergeData(existing.component, existing.data, (op.data ?? {}) as Record<string, unknown>, true);
          existing.animStartedAt = now;
          this.updateItem(existing, now);
          changed += 1;
        }
      }
    }
    if (changed > 0) this.host.onRegionsChanged();
    return changed;
  }

  private createItem(id: string, component: UiComponent, data: Record<string, unknown>, rect: Rect, now: number): void {
    if (this.items.size >= MAX_NOTES) {
      const oldest = [...this.items.values()].sort((a, b) => a.createdAt - b.createdAt)[0];
      if (oldest) this.remove(oldest.id);
    }
    const element = document.createElement("div");
    element.className = `ui-kit-item ui-kit-${component}`;
    element.dataset.id = id;
    const item: KitItem = {
      id,
      component,
      data,
      rect,
      z: this.nextZ++,
      element,
      title: titleOf(component, data),
      topicText: topicOf(component, data),
      pinned: data.pinned === true,
      createdAt: now,
      animStartedAt: now,
      savedPath: "",
      saveError: "",
      saveSeq: 0,
      objectGroupId: component === "object3d" ? `ui-${id}` : null,
      lastEnqueueAt: 0,
      orbitYaw: 0,
      orbitPitch: 0,
      orbitZoom: 1,
      realModel: null,
      dispose: () => undefined,
    };
    element.style.cssText = `left:${rect.x}px;top:${rect.y}px;width:${rect.w}px;height:${rect.h}px;z-index:${item.z};`;
    this.items.set(id, item);
    element.addEventListener("pointerdown", () => this.bringToFront(item));
    this.layer.append(element);
    this.renderItem(item, now);
    if (component === "note") this.saveNote(item);
    if (component === "object3d") {
      this.enqueueObject(item, now, true);
      this.scheduleRealModel(item);
    }
  }

  private updateItem(item: KitItem, now: number): void {
    item.title = titleOf(item.component, item.data);
    item.topicText = topicOf(item.component, item.data);
    if (item.component === "note") {
      item.pinned = item.data.pinned === true || item.pinned;
      this.saveNote(item);
    }
    this.renderItem(item, now);
    if (item.component === "object3d") {
      item.realModel = null;
      item.element.querySelector(".ui-kit-credit")?.remove();
      this.enqueueObject(item, now, false);
      this.scheduleRealModel(item);
    } else item.animStartedAt = now;
  }

  private saveNote(item: KitItem): void {
    const title = typeof item.data.title === "string" && item.data.title ? item.data.title : "Note";
    const text = noteDocumentText(item.data);
    const seq = ++item.saveSeq;
    item.saveError = "";
    void this.host
      .saveNote(title, text)
      .then((path) => {
        if (seq !== item.saveSeq) return;
        item.savedPath = path;
        const foot = item.element.querySelector<HTMLElement>(".ui-kit-save");
        if (foot) {
          foot.classList.remove("error");
          foot.removeAttribute("title");
          foot.textContent = "Saved";
        }
      })
      .catch((error: unknown) => {
        if (seq !== item.saveSeq) return;
        item.savedPath = "";
        item.saveError = errorDetail(error) || "Save failed";
        const foot = item.element.querySelector<HTMLElement>(".ui-kit-save");
        if (foot) {
          const info = plainError(item.saveError, "Couldn't save the note. Try again.");
          foot.classList.add("error");
          foot.title = info.detail;
          foot.textContent = info.text;
        }
      });
  }

  private bringToFront(item: KitItem): void {
    item.z = this.nextZ++;
    item.element.style.zIndex = String(item.z);
  }

  remove(id: string): boolean {
    const item = this.items.get(id);
    if (!item) return false;
    item.dispose();
    if (item.objectGroupId) this.host.removeScene3d(item.objectGroupId);
    item.element.remove();
    this.items.delete(id);
    this.host.onRegionsChanged();
    return true;
  }

  closeTop(): boolean {
    const top = [...this.items.values()].sort((a, b) => b.z - a.z)[0];
    return top ? this.remove(top.id) : false;
  }

  /** Closes unpinned items when a clearly unrelated new topic arrives. */
  newTopic(text: string, now = performance.now()): number {
    if (!text.trim()) return 0;
    let closed = 0;
    const ids = [...this.items.keys()];
    for (const id of ids) {
      const item = this.items.get(id);
      if (!item || item.pinned) continue;
      const haystack = `${item.title} ${item.topicText}`;
      if (unrelatedTopic(text, haystack)) {
        if (this.remove(id)) closed += 1;
      }
    }
    if (closed > 0) this.host.onRegionsChanged();
    void now;
    return closed;
  }

  saySpoken(text: string, now = performance.now()): number {
    const scene = this.host.getScene3d();
    return scene ? scene.saySpoken(text, now) : 0;
  }

  /** Re-enqueues object3d kit scenes after a shared scene clear. */
  refreshScenes(now = performance.now()): void {
    for (const item of this.items.values()) {
      if (item.component === "object3d") this.enqueueObject(item, now, true);
    }
  }

  /** Retries real model swaps after the Island setting is turned on. */
  realModelsChanged(): void {
    if (!this.host.realModelsEnabled()) return;
    for (const item of this.items.values()) {
      if (item.component === "object3d" && item.realModel === null) this.scheduleRealModel(item);
    }
  }

  render(now: number): void {
    for (const item of this.items.values()) {
      if (item.component === "chart") drawChart(item, now);
      if (item.component === "steps") revealSteps(item, now);
      if (item.component === "object3d" && item.realModel?.state !== "swapped" && now - item.lastEnqueueAt > 90_000) this.enqueueObject(item, now, true);
    }
  }

  private renderItem(item: KitItem, now: number): void {
    const element = item.element;
    element.innerHTML = "";
    const head = document.createElement("div");
    head.className = "ui-kit-head";
    const title = document.createElement("span");
    title.className = "ui-kit-title";
    title.textContent = item.title || defaultTitle(item.component);
    title.title = title.textContent;
    head.append(title);
    if (item.component === "note") {
      const pin = document.createElement("button");
      pin.type = "button";
      pin.className = `ui-kit-btn${item.pinned ? " on" : ""}`;
      pin.textContent = item.pinned ? "Pinned" : "Pin";
      pin.setAttribute("aria-pressed", String(item.pinned));
      pin.addEventListener("click", (event) => {
        event.stopPropagation();
        item.pinned = !item.pinned;
        item.data.pinned = item.pinned;
        pin.textContent = item.pinned ? "Pinned" : "Pin";
        pin.setAttribute("aria-pressed", String(item.pinned));
        pin.classList.toggle("on", item.pinned);
        this.saveNote(item);
      });
      head.append(pin);
      const copy = document.createElement("button");
      copy.type = "button";
      copy.className = "ui-kit-btn";
      copy.textContent = "Copy";
      copy.addEventListener("click", (event) => {
        event.stopPropagation();
        const text = [item.title, noteDocumentText(item.data)].filter(Boolean).join("\n");
        void navigator.clipboard?.writeText(text).catch(() => undefined);
      });
      head.append(copy);
    }
    const close = document.createElement("button");
    close.type = "button";
    close.className = "ui-kit-btn";
    close.setAttribute("aria-label", "Close");
    close.title = "Close";
    close.textContent = "×";
    close.addEventListener("click", (event) => {
      event.stopPropagation();
      this.remove(item.id);
    });
    head.append(close);
    const body = document.createElement("div");
    body.className = "ui-kit-body";
    element.append(head, body);
    const handle = document.createElement("div");
    handle.className = "ui-kit-resize";
    element.append(handle);
    this.wireDrag(item, head, handle, body);
    switch (item.component) {
      case "note":
        this.renderNote(item, body);
        break;
      case "card":
        this.renderCard(item, body);
        break;
      case "chart": {
        const canvas = document.createElement("canvas");
        canvas.className = "ui-kit-chart";
        body.append(canvas);
        item.dispose = () => undefined;
        drawChart(item, now);
        break;
      }
      case "steps":
        renderSteps(item, body);
        revealSteps(item, now);
        break;
      case "object3d":
        body.title = "Drag to rotate, wheel to zoom";
        break;
    }
  }

  private wireDrag(item: KitItem, head: HTMLElement, handle: HTMLElement, body: HTMLElement): void {
    const startMove = (event: PointerEvent): void => {
      if (event.button !== 0) return;
      if ((event.target as HTMLElement | null)?.closest("button")) return;
      event.preventDefault();
      const startX = event.clientX;
      const startY = event.clientY;
      const origin = { ...item.rect };
      const move = (next: PointerEvent): void => {
        const viewport = this.host.viewport();
        item.rect = clampRect({ x: origin.x + (next.clientX - startX), y: origin.y + (next.clientY - startY), w: origin.w, h: origin.h }, viewport);
        item.element.style.left = `${item.rect.x}px`;
        item.element.style.top = `${item.rect.y}px`;
        this.host.onRegionsChanged();
      };
      const up = (): void => {
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
        if (item.component === "object3d") this.enqueueObject(item, performance.now(), false);
      };
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
    };
    head.addEventListener("pointerdown", startMove);
    const startResize = (event: PointerEvent): void => {
      if (event.button !== 0) return;
      event.preventDefault();
      event.stopPropagation();
      const startX = event.clientX;
      const startY = event.clientY;
      const origin = { ...item.rect };
      const move = (next: PointerEvent): void => {
        const viewport = this.host.viewport();
        const w = Math.max(180, Math.min(viewport.width - origin.x - 8, origin.w + (next.clientX - startX)));
        const h = Math.max(130, Math.min(viewport.height - origin.y - 8, origin.h + (next.clientY - startY)));
        item.rect = { x: origin.x, y: origin.y, w, h };
        item.element.style.width = `${w}px`;
        item.element.style.height = `${h}px`;
        if (item.component === "chart") drawChart(item, performance.now());
        this.host.onRegionsChanged();
      };
      const up = (): void => {
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
        if (item.component === "object3d") this.enqueueObject(item, performance.now(), false);
        else if (item.component === "chart") drawChart(item, performance.now());
      };
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
    };
    handle.addEventListener("pointerdown", startResize);
    if (item.component === "object3d") {
      const startRotate = (event: PointerEvent): void => {
        const groupId = item.objectGroupId;
        if (event.button !== 0 || !groupId) return;
        event.preventDefault();
        const scene = this.host.getScene3d();
        if (!scene) return;
        const startX = event.clientX;
        const startY = event.clientY;
        const baseYaw = item.orbitYaw;
        const basePitch = item.orbitPitch;
        const move = (next: PointerEvent): void => {
          item.orbitYaw = baseYaw + (next.clientX - startX) * 0.008;
          item.orbitPitch = Math.max(-1.1, Math.min(1.1, basePitch + (next.clientY - startY) * 0.008));
          scene.setOrbit(groupId, item.orbitYaw, item.orbitPitch, 1);
        };
        const up = (): void => {
          window.removeEventListener("pointermove", move);
          window.removeEventListener("pointerup", up);
        };
        window.addEventListener("pointermove", move);
        window.addEventListener("pointerup", up);
      };
      body.addEventListener("pointerdown", startRotate);
      item.element.addEventListener(
        "wheel",
        (event) => {
          event.preventDefault();
          const scene = this.host.getScene3d();
          item.orbitZoom = Math.max(0.45, Math.min(2.2, item.orbitZoom * (event.deltaY > 0 ? 1.08 : 0.92)));
          if (scene && item.objectGroupId) scene.setOrbit(item.objectGroupId, item.orbitYaw, item.orbitPitch, item.orbitZoom);
        },
        { passive: false },
      );
    }
  }

  private renderNote(item: KitItem, body: HTMLElement): void {
    const data = item.data;
    if (typeof data.text === "string" && data.text) {
      const text = document.createElement("div");
      text.className = "ui-kit-text";
      text.textContent = data.text;
      body.append(text);
    }
    if (Array.isArray(data.bullets) && data.bullets.length > 0) {
      const list = document.createElement("ul");
      list.className = "ui-kit-bullets";
      for (const bullet of data.bullets) {
        const li = document.createElement("li");
        li.textContent = String(bullet);
        list.append(li);
      }
      body.append(list);
    }
    if (Array.isArray(data.checklist) && data.checklist.length > 0) {
      const list = document.createElement("ul");
      list.className = "ui-kit-checks";
      for (const entry of data.checklist) {
        const object = record(entry);
        if (!object) continue;
        const li = document.createElement("li");
        const box = document.createElement("span");
        box.className = `box${object.done === true ? " done" : ""}`;
        box.textContent = object.done === true ? "✓" : "";
        const text = document.createElement("span");
        text.textContent = String(object.text ?? "");
        li.append(box, text);
        list.append(li);
      }
      body.append(list);
    }
    const foot = document.createElement("div");
    foot.className = "ui-kit-foot";
    const saved = document.createElement("span");
    saved.className = `ui-kit-save${item.saveError ? " error" : ""}`;
    if (item.saveError) {
      const info = plainError(item.saveError, "Couldn't save the note. Try again.");
      saved.textContent = info.text;
      saved.title = info.detail;
    } else {
      saved.textContent = item.savedPath ? "Saved" : "Saving…";
    }
    foot.append(saved);
    body.append(foot);
  }

  private renderCard(item: KitItem, body: HTMLElement): void {
    const data = item.data;
    if (typeof data.text === "string" && data.text) {
      const text = document.createElement("div");
      text.className = "ui-kit-text";
      text.textContent = data.text;
      body.append(text);
    }
    if (Array.isArray(data.bullets) && data.bullets.length > 0) {
      const list = document.createElement("ul");
      list.className = "ui-kit-bullets";
      for (const bullet of data.bullets) {
        const li = document.createElement("li");
        li.textContent = String(bullet);
        list.append(li);
      }
      body.append(list);
    }
    if (Array.isArray(data.rows) && data.rows.length > 0) {
      const rows = document.createElement("dl");
      rows.className = "ui-kit-rows";
      for (const entry of data.rows) {
        const object = record(entry);
        if (!object) continue;
        const dt = document.createElement("dt");
        dt.textContent = String(object.label ?? "");
        const dd = document.createElement("dd");
        dd.textContent = String(object.value ?? "");
        rows.append(dt, dd);
      }
      body.append(rows);
    }
    if (Array.isArray(data.sources) && data.sources.length > 0) {
      const sources = document.createElement("div");
      sources.className = "ui-kit-sources";
      sources.textContent = `Sources: ${(data.sources as unknown[]).map(String).join(", ")}`;
      body.append(sources);
    }
    const image = record(data.image);
    if (image) {
      const x = Number(image.x);
      const y = Number(image.y);
      const w = Number(image.w);
      const h = Number(image.h);
      const img = document.createElement("img");
      img.className = "ui-kit-image";
      img.alt = "Screen crop";
      body.append(img);
      void this.host
        .captureImage({ x, y, w, h })
        .then((src) => {
          if (img.isConnected && this.items.get(item.id) === item) img.src = src;
        })
        .catch(() => undefined);
    }
  }

  private scheduleRealModel(item: KitItem): void {
    window.setTimeout(() => {
      if (this.items.get(item.id) !== item || item.component !== "object3d") return;
      void this.swapRealModel(item);
    }, REAL3D_DELAY_MS);
  }

  private async fetchModelBytes(sha256: string): Promise<ArrayBuffer | null> {
    try {
      const data: unknown = await invoke<unknown>("models3d_file", { sha256 });
      if (ArrayBuffer.isView(data)) {
        const view = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
        const copy = new Uint8Array(view.byteLength);
        copy.set(view);
        return copy.buffer;
      }
      if (data && typeof data === "object" && "byteLength" in data && typeof data.byteLength === "number") {
        return data as ArrayBuffer;
      }
      return null;
    } catch {
      return null;
    }
  }

  private async parseDownloadedModel(bytes: ArrayBuffer, format: "glb" | "gltf"): Promise<Object3D | null> {
    const { parseRealModel } = await import("./real3d");
    return parseRealModel(bytes, format);
  }

  private async swapRealModel(item: KitItem): Promise<void> {
    if (item.component !== "object3d" || !this.host.realModelsEnabled()) return;
    if (item.realModel) return;
    const query = realModelQuery(item.data, item.title);
    const token = ++realModelSeq;
    if (!query) {
      item.realModel = { state: "kept", token };
      return;
    }
    item.realModel = { state: "loading", token };
    let result: RealModelFindResult;
    try {
      result = await invoke<RealModelFindResult>("models3d_find", { query });
    } catch {
      if (item.realModel?.token === token) item.realModel = { state: "kept", token };
      return;
    }
    if (this.items.get(item.id) !== item || item.realModel?.token !== token) return;
    if (!this.host.realModelsEnabled() || result.status !== "found" || !result.model) {
      item.realModel = { state: "kept", token };
      return;
    }
    const meta = result.model;
    const bytes = await this.fetchModelBytes(meta.sha256);
    if (!bytes) {
      if (item.realModel?.token === token) item.realModel = { state: "kept", token };
      return;
    }
    if (this.items.get(item.id) !== item || item.realModel?.token !== token) return;
    const model = await this.parseDownloadedModel(bytes, meta.format);
    if (!model) {
      if (item.realModel?.token === token) item.realModel = { state: "kept", token };
      return;
    }
    const scene3d = await this.host.ensureScene3d();
    if (!scene3d || this.items.get(item.id) !== item || item.realModel?.token !== token) return;
    if (!this.host.realModelsEnabled()) {
      item.realModel = { state: "kept", token };
      return;
    }
    if (!item.objectGroupId || !scene3d.replaceWithModel(item.objectGroupId, model)) {
      item.realModel = { state: "kept", token };
      return;
    }
    item.realModel = { state: "swapped", token, meta };
    showRealCredit(item, meta);
  }

  private async reapplyRealModel(item: KitItem): Promise<void> {
    const meta = item.realModel?.meta;
    const groupId = item.objectGroupId;
    if (!meta || !groupId || !this.host.realModelsEnabled()) return;
    const bytes = await this.fetchModelBytes(meta.sha256);
    if (!bytes || this.items.get(item.id) !== item || item.realModel?.meta?.sha256 !== meta.sha256) return;
    const model = await this.parseDownloadedModel(bytes, meta.format);
    if (!model || this.items.get(item.id) !== item) return;
    const scene3d = this.host.getScene3d();
    if (!scene3d || !scene3d.replaceWithModel(groupId, model)) return;
    showRealCredit(item, meta);
  }

  private enqueueObject(item: KitItem, now: number, _refreshOrbit = false): void {
    const groupId = item.objectGroupId;
    if (!groupId) return;
    const viewport = this.host.viewport();
    if (viewport.width <= 0 || viewport.height <= 0) return;
    const data = item.data;
    const scene: Scene3d = {
      clear: false,
      parts: Array.isArray(data.parts) ? (data.parts as Part3d[]) : [],
      labels: Array.isArray(data.labels) ? (data.labels as Scene3d["labels"]) : undefined,
      mode: data.mode === "davinci" ? "davinci" : "studio",
      x: (item.rect.x / viewport.width) * 1280,
      y: (item.rect.y / viewport.height) * 720,
      w: (item.rect.w / viewport.width) * 1280,
      h: (item.rect.h / viewport.height) * 720,
      spin_y: typeof data.spin_y === "number" ? data.spin_y : 0.012,
      title: typeof data.title === "string" ? data.title : item.title,
      ttl_ms: 1e15,
    };
    item.lastEnqueueAt = now;
    const payload: Draw3dPayload = { groupId, canvasWidth: 1280, canvasHeight: 720, scene };
    const existing = this.host.getScene3d();
    if (existing) {
      if (item.realModel?.state === "swapped" && existing.setScenePlacement(groupId, { x: scene.x, y: scene.y, w: scene.w, h: scene.h })) return;
      existing.enqueue(payload, now);
      existing.resetOrbit(groupId);
      if (item.orbitYaw !== 0 || item.orbitPitch !== 0 || item.orbitZoom !== 1) existing.setOrbit(groupId, item.orbitYaw, item.orbitPitch, item.orbitZoom);
      if (item.realModel?.state === "swapped") void this.reapplyRealModel(item);
      return;
    }
    void this.host.ensureScene3d().then((scene3d) => {
      if (!scene3d || !this.items.has(item.id)) return;
      if (item.realModel?.state === "swapped" && scene3d.setScenePlacement(groupId, { x: scene.x, y: scene.y, w: scene.w, h: scene.h })) return;
      scene3d.enqueue(payload, performance.now());
      if (item.orbitYaw !== 0 || item.orbitPitch !== 0 || item.orbitZoom !== 1) scene3d.setOrbit(groupId, item.orbitYaw, item.orbitPitch, item.orbitZoom);
      if (item.realModel?.state === "swapped") void this.reapplyRealModel(item);
    });
  }
}

function showRealCredit(item: KitItem, meta: RealModelMeta): void {
  let credit = item.element.querySelector<HTMLElement>(".ui-kit-credit");
  if (!credit) {
    credit = document.createElement("div");
    credit.className = "ui-kit-credit";
    item.element.append(credit);
  }
  credit.textContent = `Model: ${modelCreditLine(meta)}`;
  credit.title = meta.page_url;
}

function defaultTitle(component: UiComponent): string {
  switch (component) {
    case "note":
      return "Note";
    case "card":
      return "Card";
    case "chart":
      return "Chart";
    case "steps":
      return "Steps";
    case "object3d":
      return "3D";
  }
}

function titleOf(component: UiComponent, data: Record<string, unknown>): string {
  if (typeof data.title === "string" && data.title.trim()) return data.title.trim();
  return defaultTitle(component);
}

function topicOf(component: UiComponent, data: Record<string, unknown>): string {
  const parts: string[] = [];
  for (const key of ["title", "text", "units"]) {
    if (typeof data[key] === "string") parts.push(String(data[key]));
  }
  for (const key of ["bullets", "sources"]) {
    if (Array.isArray(data[key])) parts.push((data[key] as unknown[]).map(String).join(" "));
  }
  if (Array.isArray(data.labels)) parts.push((data.labels as unknown[]).map((label) => (typeof label === "string" ? label : String(record(label)?.text ?? ""))).join(" "));
  if (Array.isArray(data.steps)) parts.push((data.steps as unknown[]).map((step) => (typeof step === "string" ? step : String(record(step)?.text ?? ""))).join(" "));
  if (component === "object3d" && Array.isArray(data.labels)) {
    parts.push((data.labels as unknown[]).map((label) => String(record(label)?.text ?? "")).join(" "));
  }
  return parts.join(" ");
}

function mergeData(component: UiComponent, previous: Record<string, unknown>, next: Record<string, unknown>, append: boolean): Record<string, unknown> {
  if (component === "object3d") return { ...next };
  const out: Record<string, unknown> = { ...previous };
  if (component === "note" && append) {
    if (typeof next.text === "string" && next.text) out.text = `${typeof out.text === "string" ? out.text : ""}${out.text ? " " : ""}${next.text}`;
    if (Array.isArray(next.bullets)) out.bullets = [...(Array.isArray(out.bullets) ? (out.bullets as unknown[]) : []), ...next.bullets];
    if (Array.isArray(next.checklist)) out.checklist = [...(Array.isArray(out.checklist) ? (out.checklist as unknown[]) : []), ...next.checklist];
    return out;
  }
  if (component === "chart" && append) {
    const values = [...(Array.isArray(out.values) ? (out.values as number[]) : []), ...(Array.isArray(next.values) ? (next.values as number[]) : [])];
    const labelsNext = Array.isArray(next.labels) ? (next.labels as string[]) : [];
    const labelsPrev = Array.isArray(out.labels) ? (out.labels as string[]) : [];
    const labels = [...labelsPrev, ...labelsNext];
    out.values = values.slice(-MAX_CHART_POINTS);
    out.labels = labels.slice(-MAX_CHART_POINTS);
    return out;
  }
  if (component === "steps" && append) {
    const steps = [...(Array.isArray(out.steps) ? (out.steps as unknown[]) : []), ...(Array.isArray(next.steps) ? (next.steps as unknown[]) : [])];
    out.steps = steps.slice(-20);
    return out;
  }
  if (component === "card" && append) return { ...out, ...next };
  return { ...out, ...next };
}

function renderSteps(item: KitItem, body: HTMLElement): void {
  const steps = Array.isArray(item.data.steps) ? item.data.steps : [];
  const wrap = document.createElement("div");
  wrap.className = "ui-kit-steps";
  let stepIndex = 0;
  for (const raw of steps) {
    const entry = record(raw) ?? { text: String(raw), detail: "" };
    if (stepIndex > 0) {
      const arrow = document.createElement("span");
      arrow.className = "ui-kit-arrow";
      arrow.dataset.arrow = String(stepIndex);
      arrow.textContent = "→";
      wrap.append(arrow);
    }
    const box = document.createElement("div");
    box.className = "ui-kit-step";
    box.dataset.step = String(stepIndex);
    const num = document.createElement("b");
    num.textContent = `${stepIndex + 1}`;
    const text = document.createElement("span");
    text.textContent = String(entry.text ?? "");
    box.append(num, text);
    if (typeof entry.detail === "string" && entry.detail) {
      const detail = document.createElement("small");
      detail.textContent = entry.detail;
      box.append(detail);
    }
    wrap.append(box);
    stepIndex += 1;
  }
  body.append(wrap);
}

function revealSteps(item: KitItem, now: number): void {
  const elapsed = now - item.animStartedAt;
  const reduced = reduceMotion();
  for (const element of item.element.querySelectorAll<HTMLElement>(".ui-kit-step")) {
    const index = Number(element.dataset.step ?? 0);
    element.classList.toggle("shown", reduced || elapsed >= index * 190);
  }
  for (const arrow of item.element.querySelectorAll<HTMLElement>(".ui-kit-arrow")) {
    const index = Number(arrow.dataset.arrow ?? 0);
    arrow.classList.toggle("shown", reduced || elapsed >= index * 190 - 60);
  }
}

function elapsed01(now: number, started: number, duration = 760): number {
  const t = Math.max(0, Math.min(1, (now - started) / duration));
  return 1 - (1 - t) ** 3;
}

const CHART_COLORS = ["#ffd84d", "#f4f1ea", "#8a877f", "#e5484d", "#f5a524", "#d8d4ca", "#b9b5ab", "#e6b93f"];

function chartToken(canvas: HTMLCanvasElement, name: string, fallback: string): string {
  return getComputedStyle(canvas).getPropertyValue(name).trim() || fallback;
}

function drawChart(item: KitItem, now: number): void {
  const canvas = item.element.querySelector<HTMLCanvasElement>("canvas.ui-kit-chart");
  if (!canvas) return;
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const width = Math.max(1, item.rect.w - 24);
  const height = Math.max(1, item.rect.h - 46);
  const pixelW = Math.round(width * dpr);
  const pixelH = Math.round(height * dpr);
  if (canvas.width !== pixelW || canvas.height !== pixelH) {
    canvas.width = pixelW;
    canvas.height = pixelH;
    canvas.style.width = `${width}px`;
    canvas.style.height = `${height}px`;
  }
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, width, height);
  const rawValues = Array.isArray(item.data.values) ? (item.data.values as unknown[]) : [];
  const values = rawValues.map((value) => (typeof value === "number" && Number.isFinite(value) ? value : 0)).slice(0, MAX_CHART_POINTS);
  if (values.length === 0) return;
  const rawLabels = Array.isArray(item.data.labels) ? (item.data.labels as unknown[]) : [];
  const labels = values.map((_, index) => String(rawLabels[index] ?? index + 1));
  const kind = String(item.data.kind ?? "bar");
  const units = typeof item.data.units === "string" ? item.data.units : "";
  const progress = reduceMotion() ? 1 : elapsed01(now, item.animStartedAt, 820);
  const max = Math.max(...values, 0);
  const min = Math.min(...values, 0);
  const range = max - min || 1;
  const font = '11px "Geist", system-ui, sans-serif';
  const textColour = chartToken(canvas, "--ink-pFg", "#f4f1ea");
  const mutedColour = chartToken(canvas, "--ink-pFg2", "#8a877f");
  const lineColour = chartToken(canvas, "--ink-pLine", "rgba(244,241,234,.22)");
  const panelColour = chartToken(canvas, "--ink-cBg", "#202023");
  ctx.font = font;
  ctx.fillStyle = textColour;
  if (kind === "pie" || kind === "donut") {
    const total = values.reduce((sum, value) => sum + Math.max(0, value), 0);
    if (total <= 0) return;
    const cx = width / 2;
    const cy = height / 2;
    const radius = Math.min(width, height) * 0.36;
    let start = -Math.PI / 2;
    values.forEach((value, index) => {
      const slice = (Math.max(0, value) / total) * Math.PI * 2 * progress;
      ctx.beginPath();
      ctx.moveTo(cx, cy);
      ctx.arc(cx, cy, radius, start, start + slice);
      ctx.closePath();
      ctx.fillStyle = CHART_COLORS[index % CHART_COLORS.length];
      ctx.fill();
      start += slice;
    });
    if (kind === "donut") {
      ctx.beginPath();
      ctx.arc(cx, cy, radius * 0.55, 0, Math.PI * 2);
      ctx.fillStyle = panelColour;
      ctx.fill();
    }
    const legendX = Math.max(4, cx - radius - 80);
    let legendY = Math.max(12, cy - values.length * 7);
    values.forEach((value, index) => {
      if (index > 7) return;
      ctx.fillStyle = CHART_COLORS[index % CHART_COLORS.length];
      ctx.fillRect(legendX, legendY - 7, 8, 8);
      ctx.fillStyle = textColour;
      ctx.fillText(`${labels[index].slice(0, 12)} ${value}${units}`, legendX + 12, legendY);
      legendY += 13;
    });
    return;
  }
  const padL = 34;
  const padR = 10;
  const padT = 10;
  const padB = 22;
  const plotW = Math.max(10, width - padL - padR);
  const plotH = Math.max(10, height - padT - padB);
  ctx.strokeStyle = lineColour;
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(padL, padT);
  ctx.lineTo(padL, padT + plotH);
  ctx.lineTo(padL + plotW, padT + plotH);
  ctx.stroke();
  ctx.fillStyle = mutedColour;
  ctx.fillText(`${max}${units}`, 2, padT + 8);
  ctx.fillText(`${min}${units}`, 2, padT + plotH);
  const xAt = (index: number): number => padL + (values.length <= 1 ? plotW / 2 : (index / (values.length - 1)) * plotW);
  const yAt = (value: number): number => padT + plotH - ((value - min) / range) * plotH;
  if (kind === "bar") {
    const slot = plotW / values.length;
    const barW = Math.max(2, slot * 0.62);
    values.forEach((value, index) => {
      const barH = ((value - min) / range) * plotH * progress;
      const x = padL + index * slot + (slot - barW) / 2;
      const y = padT + plotH - barH;
      ctx.fillStyle = CHART_COLORS[index % CHART_COLORS.length];
      ctx.fillRect(x, y, barW, barH);
      if (values.length <= 12) {
        ctx.fillStyle = mutedColour;
        ctx.fillText(labels[index].slice(0, 8), x - 2, height - 6);
      }
    });
    return;
  }
  // line / area
  const points = values.map((value, index) => [xAt(index), yAt(value)] as const);
  const count = Math.max(2, Math.ceil(points.length * progress));
  const shown = points.slice(0, count);
  if (kind === "area") {
    ctx.beginPath();
    ctx.moveTo(shown[0][0], padT + plotH);
    for (const [x, y] of shown) ctx.lineTo(x, y);
    const lastPoint = shown.at(-1);
    if (lastPoint) ctx.lineTo(lastPoint[0], padT + plotH);
    ctx.closePath();
    ctx.fillStyle = "rgba(255,216,77,.16)";
    ctx.fill();
  }
  ctx.beginPath();
  shown.forEach(([x, y], index) => {
    if (index === 0) ctx.moveTo(x, y);
    else ctx.lineTo(x, y);
  });
  ctx.strokeStyle = CHART_COLORS[0];
  ctx.lineWidth = 2;
  ctx.stroke();
  ctx.fillStyle = textColour;
  for (const [x, y] of shown) {
    ctx.beginPath();
    ctx.arc(x, y, 2.5, 0, Math.PI * 2);
    ctx.fill();
  }
  const step = Math.max(1, Math.ceil(values.length / 8));
  for (let index = 0; index < values.length; index += step) {
    ctx.fillStyle = mutedColour;
    ctx.fillText(labels[index].slice(0, 8), Math.min(width - 36, xAt(index) - 10), height - 6);
  }
}

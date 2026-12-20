import type { DrawOp, DrawOpKind, Hole3d, Label3d, Material3d, OutlineStep, Part3d, Scene3d } from "./types";

const MAX_SCRIPT_CHARS = 20_000;
const MAX_CALLS = 200;
const MAX_DEPTH = 8;

const HIGHLIGHT = "#c4b5fd";
const MINT = "#a5f3d0";
const PENCIL = "#e5484d";
const SUPPORT = "#8a877f";
const INK = "#f4f1ea";
const GRAPHITE = "#18181a";
const AMBER = "#f5a524";

const TONES: Record<string, string> = {
  highlight: HIGHLIGHT,
  yellow: AMBER,
  amber: AMBER,
  gold: AMBER,
  orange: AMBER,
  red: PENCIL,
  crimson: PENCIL,
  pink: PENCIL,
  magenta: PENCIL,
  green: SUPPORT,
  emerald: SUPPORT,
  gray: SUPPORT,
  grey: SUPPORT,
  support: SUPPORT,
  white: INK,
  silver: INK,
  ink: INK,
  black: GRAPHITE,
  graphite: GRAPHITE,
  purple: HIGHLIGHT,
  indigo: HIGHLIGHT,
  blue: INK,
  sky: INK,
  aqua: MINT,
  teal: MINT,
};

type ScriptEvent =
  | { type: "step"; n: number }
  | { type: "say"; text: string }
  | { type: "draw"; op: DrawOp }
  | { type: "scene3d"; scene: Scene3d }
  | { type: "askNext"; options: Array<[string, string]> }
  | { type: "seen"; text: string }
  | { type: "waitFor"; target: string; mode: "hover" | "click" };

interface ScriptProgram {
  events: ScriptEvent[];
  maxStep: number;
}

interface StepGroup {
  step: number;
  events: ScriptEvent[];
}

type Value = null | boolean | number | string | Value[] | { [key: string]: Value };
type Args = Value[];

const number = (value: Value | undefined, fallback: number): number =>
  typeof value === "number" && Number.isFinite(value) ? value : fallback;
const text = (value: Value | undefined, fallback = ""): string => (typeof value === "string" ? value : fallback);
const object = (value: Value | undefined): { [key: string]: Value } | null =>
  value !== null && typeof value === "object" && !Array.isArray(value) ? value : null;
const clamp = (value: number, low: number, high: number): number => Math.min(high, Math.max(low, value));

function color(value: Value | undefined, fallback = HIGHLIGHT): string {
  const raw = typeof value === "string" ? value.trim().toLowerCase() : "";
  if (/^#[0-9a-f]{6}$/.test(raw)) return raw;
  return TONES[raw] ?? fallback;
}

function tone(options: { [key: string]: Value } | null | undefined): string | undefined {
  const value = options?.color ?? options?.tone;
  return typeof value === "string" ? value : undefined;
}

function drawOp(kind: DrawOpKind, fields: Partial<DrawOp> & { x: number; y: number }): DrawOp {
  const x = clamp(number(fields.x, 640), 0, 1280);
  const y = clamp(number(fields.y, 360), 0, 720);
  return {
    kind,
    x,
    y,
    w: clamp(number(fields.w ?? 96, 96), 12, 1280),
    h: clamp(number(fields.h ?? 44, 44), 12, 720),
    to_x: clamp(number(fields.to_x, x), 0, 1280),
    to_y: clamp(number(fields.to_y, y), 0, 720),
    text: fields.text?.slice(0, 80),
    color: color(fields.color),
    fill: fields.fill ? color(fields.fill, "#202023") : undefined,
    closed: fields.closed,
    points: fields.points,
    line_width: fields.line_width ? clamp(number(fields.line_width, 3.25), 1, 12) : undefined,
    delay_ms: clamp(number(fields.delay_ms, 0), 0, 5000),
    ttl_ms: clamp(number(fields.ttl_ms, 20_000), 500, 120_000),
  };
}

function points(value: Value | undefined): Array<[number, number]> {
  if (!Array.isArray(value)) return [];
  return value
    .filter((point): point is Value[] => Array.isArray(point) && point.length >= 2)
    .slice(0, 64)
    .map((point) => [clamp(number(point[0], 0), 0, 1280), clamp(number(point[1], 0), 0, 720)]);
}

function pathOp(list: Array<[number, number]>, opts: Value | undefined, kind: DrawOpKind = "path"): DrawOp | null {
  if (list.length < 2) return null;
  const options = object(opts);
  const xs = list.map((point) => point[0]);
  const ys = list.map((point) => point[1]);
  const left = Math.min(...xs);
  const top = Math.min(...ys);
  const right = Math.max(...xs);
  const bottom = Math.max(...ys);
  return drawOp(kind, {
    x: list[0][0],
    y: list[0][1],
    w: Math.max(12, right - left),
    h: Math.max(12, bottom - top),
    points: list,
    color: tone(options),
    fill: options?.fill as string | undefined,
    closed: options?.closed === true,
    line_width: options ? number(options.width ?? options.line_width, 3.25) : 3.25,
  });
}

const SHAPES = ["cylinder", "cone", "box", "sphere", "torus", "lathe", "extrude", "tube", "rounded_box", "capsule", "gear", "shape"] as const;
const MATERIALS: readonly Material3d[] = ["metal", "brushed", "plastic", "gloss", "glass", "rubber", "matte", "glow"];

function looseHoles(value: Value | undefined): Hole3d[] | null {
  if (value === undefined || value === null) return [];
  if (!Array.isArray(value) || value.length > 32) return null;
  const out: Hole3d[] = [];
  for (const item of value) {
    const hole = object(item);
    if (!hole) return null;
    const points = Array.isArray(hole.points) ? hole.points : null;
    if (points) {
      if (points.length < 3 || points.length > 64) return null;
      const clean: Array<[number, number]> = [];
      for (const pair of points) {
        if (!Array.isArray(pair) || pair.length < 2) return null;
        clean.push([clamp(number(pair[0], 0), -12, 12), clamp(number(pair[1], 0), -12, 12)]);
      }
      out.push({ points: clean });
    } else if (hole.x !== undefined && hole.y !== undefined && hole.r !== undefined) {
      const r = number(hole.r, 0);
      if (r <= 0) return null;
      out.push({ x: clamp(number(hole.x, 0), -12, 12), y: clamp(number(hole.y, 0), -12, 12), r: clamp(r, 0.01, 12) });
    } else {
      return null;
    }
  }
  return out;
}

function looseOutline(value: Value | undefined): OutlineStep[] | null {
  if (value === undefined || value === null) return [];
  if (!Array.isArray(value) || value.length > 256) return null;
  const out: OutlineStep[] = [];
  for (const item of value) {
    const step = object(item);
    if (!step) return null;
    const arc = object(step.arc);
    if (arc) {
      const r = number(arc.r, 0);
      if (r <= 0) return null;
      out.push({
        arc: {
          x: clamp(number(arc.x, 0), -12, 12),
          y: clamp(number(arc.y, 0), -12, 12),
          r: clamp(r, 0.01, 12),
          from: clamp(number(arc.from, 0), -Math.PI * 2, Math.PI * 2),
          to: clamp(number(arc.to, 0), -Math.PI * 2, Math.PI * 2),
        },
      });
    } else if (step.x !== undefined && step.y !== undefined) {
      out.push({ x: clamp(number(step.x, 0), -12, 12), y: clamp(number(step.y, 0), -12, 12) });
    } else {
      return null;
    }
  }
  return out;
}

function scenePart(value: Value, index: number): Part3d | null {
  const part = object(value);
  if (!part) return null;
  const shape = SHAPES.find((name) => name === part.shape);
  if (!shape) return null;
  const vec3 = (input: Value | undefined, fallback: [number, number, number], min: number, max: number): [number, number, number] => {
    if (!Array.isArray(input) || input.length < 3) return fallback;
    return [clamp(number(input[0], fallback[0]), min, max), clamp(number(input[1], fallback[1]), min, max), clamp(number(input[2], fallback[2]), min, max)];
  };
  const parentRaw = part.parent;
  let parent: number | undefined;
  if (parentRaw !== undefined && parentRaw !== null) {
    if (typeof parentRaw !== "number" || !Number.isInteger(parentRaw) || parentRaw < 0 || parentRaw >= index) return null;
    parent = parentRaw;
  }
  const profile = Array.isArray(part.profile)
    ? part.profile.filter((pair): pair is Value[] => Array.isArray(pair) && pair.length >= 2).slice(0, 64).map((pair) => [clamp(number(pair[0], 0), -12, 12), clamp(number(pair[1], 0), -12, 12)] as [number, number])
    : undefined;
  const path = Array.isArray(part.path)
    ? part.path.filter((triple): triple is Value[] => Array.isArray(triple) && triple.length >= 3).slice(0, 64).map((triple) => [clamp(number(triple[0], 0), -12, 12), clamp(number(triple[1], 0), -12, 12), clamp(number(triple[2], 0), -12, 12)] as [number, number, number])
    : undefined;
  const holes = looseHoles(part.holes);
  if (!holes) return null;
  if (holes.length > 0 && !["extrude", "lathe", "shape"].includes(shape)) return null;
  const outline2d = looseOutline(part.outline2d);
  if (!outline2d) return null;
  const materialRaw = part.material;
  const material: Material3d = MATERIALS.find((name) => name === materialRaw) ?? "plastic";
  const bevelRaw = object(part.bevel);
  const bevel = bevelRaw
    ? { size: clamp(number(bevelRaw.size, 0.03), 0, 0.25), segments: Math.round(clamp(number(bevelRaw.segments, 2), 1, 6)) }
    : undefined;
  const result: Part3d = {
    shape,
    pos: vec3(part.pos, [0, 0, 0], -12, 12),
    rot: vec3(part.rot, [0, 0, 0], -Math.PI * 2, Math.PI * 2),
    scale: vec3(part.scale, [1, 1, 1], 0.05, 8),
    color: color(part.color, HIGHLIGHT),
    outline: part.outline !== false,
    material,
    profile,
    path,
  };
  if (holes.length > 0) result.holes = holes;
  if (bevel) result.bevel = bevel;
  if (part.depth !== undefined) result.depth = clamp(number(part.depth, 0.45), 0.05, 4);
  if (part.radius !== undefined) result.radius = clamp(number(part.radius, 0.12), 0.01, 0.5);
  if (shape === "rounded_box" && result.radius === undefined) result.radius = 0.12;
  if (shape === "capsule" && result.radius === undefined) result.radius = 0.35;
  if (shape === "gear") {
    const teeth = Math.round(number(part.teeth, 12));
    if (teeth < 4 || teeth > 64) return null;
    result.teeth = teeth;
    const outer = clamp(number(part.outer_radius, 0.9), 0.1, 4);
    const inner = clamp(number(part.inner_radius, outer * 0.78), 0.05, 4);
    if (inner >= outer) return null;
    const holeRadius = clamp(number(part.hole_radius, outer * 0.28), 0.01, 4);
    if (holeRadius >= inner) return null;
    result.outer_radius = outer;
    result.inner_radius = inner;
    result.hole_radius = holeRadius;
  }
  if (shape === "shape") {
    result.lathe = part.lathe === true;
    if (outline2d.length < (result.lathe ? 2 : 3)) return null;
    result.outline2d = outline2d;
  } else if (outline2d.length > 0) {
    result.outline2d = outline2d;
  }
  if (shape === "lathe" && (profile?.length ?? 0) < 2) return null;
  if (shape === "extrude" && (profile?.length ?? 0) < 3) return null;
  if (shape === "tube") {
    if (!path || path.length < 2) return null;
    for (let i = 1; i < path.length; i++) {
      const a = path[i - 1];
      const b = path[i];
      if (Math.abs(a[0] - b[0]) + Math.abs(a[1] - b[1]) + Math.abs(a[2] - b[2]) < 1e-6) return null;
    }
  }
  if (parent !== undefined) result.parent = parent;
  if (part.subtract === true) {
    if (parent === undefined) return null;
    if (!["extrude", "shape", "gear"].includes(shape)) return null;
    result.subtract = true;
  }
  return result;
}

function scene3d(value: Value | undefined): Scene3d | null {
  const recipe = object(value);
  if (!recipe) return null;
  const rawParts = Array.isArray(recipe.parts) ? recipe.parts : [recipe];
  if (rawParts.length > 64) return null;
  const built = rawParts.map((part, index) => scenePart(part, index));
  if (built.some((part) => part === null)) return null;
  const parts = built as Part3d[];
  const depthByIndex = new Map<number, number>();
  for (let index = 0; index < parts.length; index++) {
    const part = parts[index];
    if (part.parent !== undefined) {
      const parent = parts[part.parent];
      if (!parent || parent.subtract) return null;
      const depth = (depthByIndex.get(part.parent) ?? 0) + 1;
      if (depth > 4) return null;
      depthByIndex.set(index, depth);
      if (part.subtract && !["extrude", "lathe", "shape"].includes(parent.shape)) return null;
    } else {
      depthByIndex.set(index, 0);
      if (part.subtract) return null;
    }
  }
  if (parts.length === 0) return null;
  const labels = Array.isArray(recipe.labels)
    ? recipe.labels
        .map((item) => object(item))
        .filter((item): item is { [key: string]: Value } => item !== null)
        .slice(0, 24)
        .map((item) => {
          const pos = Array.isArray(item.pos) && item.pos.length >= 3 ? [clamp(number(item.pos[0], 0), -12, 12), clamp(number(item.pos[1], 0), -12, 12), clamp(number(item.pos[2], 0), -12, 12)] as [number, number, number] : undefined;
          const partRaw = item.part;
          let part: number | undefined;
          if (partRaw !== undefined && partRaw !== null) {
            if (typeof partRaw !== "number" || !Number.isInteger(partRaw) || partRaw < 0 || partRaw >= parts.length) return null;
            part = partRaw;
          }
          const say = text(item.say).trim().slice(0, 120);
          const label: Label3d = { text: text(item.text).slice(0, 80), pos: pos ?? (part !== undefined ? [0, 0, 0] : [0, 1, 0]) };
          if (part !== undefined) label.part = part;
          if (say) label.say = say;
          return label;
        })
        .filter((item): item is Label3d => item !== null && item.text.length > 0)
    : undefined;
  const anchor = recipe.anchor;
  let sceneAnchor: Scene3d["anchor"];
  if (typeof anchor === "number" && Number.isInteger(anchor) && anchor > 0) {
    sceneAnchor = { kind: "item", id: anchor };
  } else {
    const region = object(anchor);
    if (region) {
      if (typeof region.id === "number" && Number.isInteger(region.id) && region.id > 0) {
        sceneAnchor = { kind: "item", id: region.id };
      } else {
        const rx = number(region.x, 0);
        const ry = number(region.y, 0);
        const rw = number(region.w, 0);
        const rh = number(region.h, 0);
        if (rw > 0 && rh > 0) sceneAnchor = { kind: "region", x: clamp(rx, 0, 1279), y: clamp(ry, 0, 719), w: clamp(rw, 1, 1280), h: clamp(rh, 1, 720) };
      }
    }
  }
  return {
    clear: recipe.clear === true,
    parts,
    labels,
    mode: recipe.mode === "davinci" ? "davinci" : "studio",
    x: clamp(number(recipe.x, 640), 0, 1280),
    y: clamp(number(recipe.y, 360), 0, 720),
    w: clamp(number(recipe.w, 420), 120, 1280),
    h: clamp(number(recipe.h, 420), 120, 720),
    spin_y: clamp(number(recipe.spin_y, 0.012), -0.1, 0.1),
    title: text(recipe.title).slice(0, 80) || undefined,
    ttl_ms: clamp(number(recipe.ttl_ms, 30_000), 500, 120_000),
    anchor: sceneAnchor,
  };
}

class Parser {
  private index = 0;
  private calls = 0;
  constructor(private readonly source: string) {}

  private skip(): void {
    for (;;) {
      while (this.index < this.source.length && /\s/.test(this.source[this.index])) this.index += 1;
      if (this.source.startsWith("//", this.index)) {
        const end = this.source.indexOf("\n", this.index);
        this.index = end === -1 ? this.source.length : end + 1;
        continue;
      }
      if (this.source.startsWith("/*", this.index)) {
        const end = this.source.indexOf("*/", this.index + 2);
        if (end === -1) throw new Error("Unclosed comment.");
        this.index = end + 2;
        continue;
      }
      break;
    }
  }

  private peek(): string {
    return this.source[this.index] ?? "";
  }

  private expect(char: string): void {
    if (this.peek() !== char) throw new Error(`Expected "${char}" at ${this.index}.`);
    this.index += 1;
  }

  private string(): string {
    const quote = this.peek();
    this.index += 1;
    let out = "";
    while (this.index < this.source.length) {
      const ch = this.source[this.index++];
      if (ch === quote) return out;
      if (ch === "\n") throw new Error("Unclosed string.");
      if (ch !== "\\") {
        out += ch;
        continue;
      }
      const escaped = this.source[this.index++] ?? "";
      out += escaped === "n" ? "\n" : escaped === "t" ? "\t" : escaped === "r" ? "\r" : escaped;
    }
    throw new Error("Unclosed string.");
  }

  private value(depth: number): Value {
    if (depth > MAX_DEPTH) throw new Error("Script nesting is too deep.");
    this.skip();
    const ch = this.peek();
    if (ch === '"' || ch === "'") return this.string();
    if (ch === "[") {
      this.index += 1;
      const items: Value[] = [];
      this.skip();
      while (this.peek() !== "]") {
        if (this.peek() === "") throw new Error("Unclosed array.");
        items.push(this.value(depth + 1));
        if (items.length > 256) throw new Error("Array is too long.");
        this.skip();
        if (this.peek() === ",") {
          this.index += 1;
          this.skip();
          continue;
        }
        break;
      }
      this.expect("]");
      return items;
    }
    if (ch === "{") {
      this.index += 1;
      const result: { [key: string]: Value } = {};
      this.skip();
      while (this.peek() !== "}") {
        if (this.peek() === "") throw new Error("Unclosed object.");
        let key: string;
        if (this.peek() === '"' || this.peek() === "'") key = this.string();
        else {
          const match = /^[A-Za-z_][A-Za-z0-9_]*/.exec(this.source.slice(this.index));
          if (!match) throw new Error(`Expected a property name at ${this.index}.`);
          key = match[0];
          this.index += key.length;
        }
        this.skip();
        this.expect(":");
        result[key] = this.value(depth + 1);
        this.skip();
        if (this.peek() === ",") {
          this.index += 1;
          this.skip();
          continue;
        }
        break;
      }
      this.expect("}");
      return result;
    }
    if (ch === "-" || ch === "." || /[0-9]/.test(ch)) {
      const match = /^-?(?:\d+\.?\d*|\.\d+)/.exec(this.source.slice(this.index));
      if (!match) throw new Error(`Bad number at ${this.index}.`);
      this.index += match[0].length;
      return Number(match[0]);
    }
    const word = /^[A-Za-z_][A-Za-z0-9_]*/.exec(this.source.slice(this.index));
    if (word) {
      this.index += word[0].length;
      if (word[0] === "true") return true;
      if (word[0] === "false") return false;
      if (word[0] === "null") return null;
      throw new Error(`Unexpected identifier "${word[0]}" at ${this.index}.`);
    }
    throw new Error(`Unexpected character "${ch}" at ${this.index}.`);
  }

  private args(): Args {
    this.expect("(");
    const args: Args = [];
    this.skip();
    while (this.peek() !== ")") {
      if (this.peek() === "") throw new Error("Unclosed call.");
      args.push(this.value(0));
      this.skip();
      if (this.peek() === ",") {
        this.index += 1;
        this.skip();
        continue;
      }
      break;
    }
    this.expect(")");
    return args;
  }

  parse(): ScriptProgram {
    if (this.source.length > MAX_SCRIPT_CHARS) throw new Error("Script is too long.");
    const events: ScriptEvent[] = [];
    let maxStep = 1;
    for (;;) {
      this.skip();
      while (this.peek() === ";") {
        this.index += 1;
        this.skip();
      }
      if (this.peek() === "") break;
      const match = /^[A-Za-z_][A-Za-z0-9_]*/.exec(this.source.slice(this.index));
      if (!match) throw new Error(`Expected a helper call at ${this.index}.`);
      this.calls += 1;
      if (this.calls > MAX_CALLS) throw new Error("Script has too many calls.");
      const name = match[0];
      this.index += name.length;
      this.skip();
      const args = this.args();
      this.skip();
      if (this.peek() === ";") this.index += 1;
      const emitted = this.dispatch(name, args);
      for (const event of emitted) {
        events.push(event);
        if (event.type === "step") maxStep = Math.max(maxStep, event.n);
      }
    }
    return { events, maxStep };
  }

  private dispatch(name: string, args: Args): ScriptEvent[] {
    const first = args.at(0);
    const options = object(args.at(-1));
    switch (name) {
      case "step": {
        const n = Math.max(1, Math.min(999, Math.round(number(first, 1))));
        return [{ type: "step", n }];
      }
      case "say": {
        const said = text(first).trim();
        return said ? [{ type: "say", text: said.slice(0, 600) }] : [];
      }
      case "underline": {
        return [{ type: "draw", op: drawOp("underline", { x: number(first, 640), y: number(args[1], 360), w: number(args[2], 120), h: 14, color: tone(options), line_width: options ? number(options.width, 3.25) : undefined }) }];
      }
      case "curve":
      case "pen":
      case "trace": {
        const op = pathOp(points(first), args[1]);
        return op ? [{ type: "draw", op }] : [];
      }
      case "circle":
      case "ring": {
        const cx = Array.isArray(first) ? number(first[0], 640) : number(first, 640);
        const cy = Array.isArray(first) ? number(first[1], 360) : number(args[1], 360);
        const size = Array.isArray(first) ? number(first[2], 120) : number(args[2], 120);
        return [{ type: "draw", op: drawOp("circle", { x: cx, y: cy, w: size, h: size, color: tone(options) }) }];
      }
      case "target":
      case "point": {
        const cx = Array.isArray(first) ? number(first[0], 640) : number(first, 640);
        const cy = Array.isArray(first) ? number(first[1], 360) : number(args[1], 360);
        const size = Array.isArray(first) ? number(first[2], 96) : number(args[2], 96);
        return [{ type: "draw", op: drawOp("target", { x: cx, y: cy, w: size, h: size, color: tone(options) }) }];
      }
      case "frame":
      case "hover":
      case "highlight": {
        return [{ type: "draw", op: drawOp("frame", { x: number(first, 600), y: number(args[1], 320), w: number(args[2], 140), h: number(args[3], 44), color: tone(options), fill: typeof options?.fill === "string" ? options.fill : undefined, line_width: options ? number(options.width, 3.25) : undefined }) }];
      }
      case "label":
      case "write":
      case "num": {
        let x: number;
        let y: number;
        let value: string;
        if (typeof first === "string") {
          x = number(args[1], 640);
          y = number(args[2], 360);
          value = first;
        } else {
          x = number(first, 640);
          y = number(args[1], 360);
          value = text(args[2]);
        }
        return value.trim() ? [{ type: "draw", op: drawOp("label", { x, y, text: value.slice(0, 80), color: tone(options) }) }] : [];
      }
      case "connect":
      case "arrow": {
        const from = Array.isArray(first) ? points(first).at(0) : null;
        const to = Array.isArray(args[1]) ? points(args[1]).at(0) : null;
        const x = from?.[0] ?? number(first, 600);
        const y = from?.[1] ?? number(args[1], 320);
        const tx = to?.[0] ?? (Array.isArray(first) ? number(args[1], x + 120) : number(args[2], x + 120));
        const ty = to?.[1] ?? (Array.isArray(first) ? number(args[2], y + 60) : number(args[3], y));
        return [{ type: "draw", op: drawOp(name === "connect" ? "connect" : "arrow", { x, y, to_x: tx, to_y: ty, color: tone(options) }) }];
      }
      case "check":
      case "cross":
      case "strike": {
        return [{ type: "draw", op: drawOp(name === "check" ? "check" : "cross", { x: number(first, 640), y: number(args[1], 360), w: number(args[2], 48), h: number(args[2], 48), color: tone(options) }) }];
      }
      case "card": {
        const spec = object(first);
        const x = number(spec?.x ?? first, 480);
        const y = number(spec?.y ?? args[1], 260);
        const w = number(spec?.w ?? args[2], 320);
        const h = number(spec?.h ?? args[3], 180);
        const title = text(spec?.title ?? (typeof args[4] === "string" ? args[4] : ""), "");
        const body = text(spec?.text ?? spec?.body ?? (typeof args[5] === "string" ? args[5] : ""), "");
        const out: ScriptEvent[] = [{ type: "draw", op: drawOp("frame", { x, y, w, h, color: tone(spec) ?? AMBER, fill: typeof spec?.fill === "string" ? spec.fill : GRAPHITE, line_width: 3.25 }) }];
        if (title.trim()) out.push({ type: "draw", op: drawOp("label", { x: x + 16, y: y + 16, text: title.slice(0, 80), color: tone(spec) ?? INK }) });
        if (body.trim()) out.push({ type: "draw", op: drawOp("label", { x: x + 16, y: y + 56, text: body.slice(0, 80), color: SUPPORT }) });
        return out;
      }
      case "shape3d":
      case "scene3d": {
        const recipe = typeof first === "string" ? { ...(object(args[1]) ?? {}), shape: first } : first;
        const scene = scene3d(recipe);
        return scene ? [{ type: "scene3d", scene }] : [];
      }
      case "askNext": {
        const list = Array.isArray(first) ? first : [];
        const optionsOut: Array<[string, string]> = [];
        for (const item of list.slice(0, 4)) {
          if (typeof item === "string") optionsOut.push([item.slice(0, 60), item.slice(0, 300)]);
          else if (Array.isArray(item)) optionsOut.push([text(item[0]).slice(0, 60), text(item[1] ?? item[0]).slice(0, 300)]);
          else {
            const entry = object(item);
            if (entry) optionsOut.push([text(entry.label).slice(0, 60), text(entry.prompt ?? entry.label).slice(0, 300)]);
          }
        }
        const cleaned = optionsOut.filter(([label, prompt]) => label.trim() !== "" && prompt.trim() !== "");
        return cleaned.length ? [{ type: "askNext", options: cleaned }] : [];
      }
      case "seen": {
        const marker = text(first).trim();
        return marker ? [{ type: "seen", text: marker.slice(0, 120) }] : [];
      }
      case "waitFor": {
        const spec = object(first);
        const target = text(spec?.name ?? spec?.target ?? first).trim();
        const mode = text(spec?.mode ?? spec?.action ?? (object(args[1])?.mode ?? args[1])) === "click" ? "click" : "hover";
        return target ? [{ type: "waitFor", target: target.slice(0, 120), mode }] : [];
      }
      case "typeText":
      case "copyText":
      case "openPage":
      case "handOff": {
        return [];
      }
      default:
        throw new Error(`Unknown helper "${name}".`);
    }
  }
}

/** Parses the safe subset of helper-call drawing scripts; no JavaScript is evaluated. */
export function parseScript(source: string): ScriptProgram {
  return new Parser(source).parse();
}

/** Groups events by step markers; events before any step() belong to step 1. */
export function groupSteps(events: ScriptEvent[]): StepGroup[] {
  const groups = new Map<number, ScriptEvent[]>();
  let current = 1;
  const ensure = (step: number): ScriptEvent[] => {
    let list = groups.get(step);
    if (!list) {
      list = [];
      groups.set(step, list);
    }
    return list;
  };
  for (const event of events) {
    if (event.type === "step") {
      current = event.n;
      ensure(current);
      continue;
    }
    ensure(current).push(event);
  }
  return [...groups.entries()].sort(([a], [b]) => a - b).map(([step, list]) => ({ step, events: list }));
}

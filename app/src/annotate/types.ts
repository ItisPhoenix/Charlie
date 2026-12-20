export const DEFAULT_INK = "#7a2cff";

export type DrawOpKind =
  | "circle"
  | "arrow"
  | "underline"
  | "frame"
  | "label"
  | "path"
  | "target"
  | "connect"
  | "check"
  | "cross"
  | "write"
  | "clear"
  | "point";

export interface DrawOp {
  kind: DrawOpKind;
  x: number;
  y: number;
  w: number;
  h: number;
  to_x: number;
  to_y: number;
  text?: string;
  element?: string;
  to_element?: string;
  color: string;
  fill?: string;
  closed?: boolean;
  points?: Array<[number, number]>;
  line_width?: number;
  delay_ms?: number;
  ttl_ms: number;
  /** Optional monitor index for a point mark. */
  monitor?: number;
}

export interface DrawPayload {
  groupId: string;
  canvasWidth: number;
  canvasHeight: number;
  ops: DrawOp[];
  /** Present when the sender awaits an on-screen acknowledgement. */
  drawId?: string;
}

export interface ActiveMark {
  op: DrawOp;
  groupId: string;
  canvasWidth: number;
  canvasHeight: number;
  createdAt: number;
  durationMs: number;
  /** Index of this op inside its original payload, so follow updates match surviving marks after partial expiry. */
  slot: number;
}

export type Part3dShape =
  | "cylinder"
  | "cone"
  | "box"
  | "sphere"
  | "torus"
  | "lathe"
  | "extrude"
  | "tube"
  | "rounded_box"
  | "capsule"
  | "gear"
  | "shape";

export type Material3d = "metal" | "brushed" | "plastic" | "gloss" | "glass" | "rubber" | "matte" | "glow";

export interface Hole3d {
  x?: number;
  y?: number;
  r?: number;
  points?: Array<[number, number]>;
}

export interface Bevel3d {
  size: number;
  segments: number;
}

export interface Arc2d {
  x: number;
  y: number;
  r: number;
  from: number;
  to: number;
}

export interface OutlineStep {
  x?: number;
  y?: number;
  arc?: Arc2d;
}

export interface Part3d {
  shape: Part3dShape;
  pos: [number, number, number];
  rot: [number, number, number];
  scale: [number, number, number];
  color: string;
  outline: boolean;
  material?: Material3d;
  profile?: Array<[number, number]>;
  path?: Array<[number, number, number]>;
  holes?: Hole3d[];
  bevel?: Bevel3d;
  depth?: number;
  radius?: number;
  teeth?: number;
  outer_radius?: number;
  inner_radius?: number;
  hole_radius?: number;
  outline2d?: OutlineStep[];
  lathe?: boolean;
  parent?: number;
  subtract?: boolean;
}

export interface Label3d {
  pos?: [number, number, number];
  text: string;
  part?: number;
  say?: string;
}

export interface ProjectedLabel {
  x: number;
  y: number;
  text: string;
}

export type SceneAnchor =
  | { kind: "item"; id: number }
  | { kind: "region"; x: number; y: number; w: number; h: number };

export interface Scene3d {
  clear: boolean;
  parts: Part3d[];
  labels?: Label3d[];
  mode?: "studio" | "davinci";
  x: number;
  y: number;
  w: number;
  h: number;
  spin_y: number;
  title?: string;
  ttl_ms: number;
  anchor?: SceneAnchor;
}

export interface Draw3dPayload {
  groupId: string;
  canvasWidth: number;
  canvasHeight: number;
  scene: Scene3d;
  /** Present when the sender awaits an on-screen acknowledgement. */
  drawId?: string;
}

/** Live UI kit: the model sends typed ops; local generators render them in one frame. */
export type UiComponent = "note" | "card" | "chart" | "steps" | "object3d";

export type UiOpKind = "create" | "update" | "append" | "remove" | "focus";

export interface UiNoteData {
  title?: string;
  text?: string;
  bullets?: string[];
  checklist?: Array<{ text: string; done?: boolean } | string>;
  pinned?: boolean;
}

export interface UiCardData {
  title?: string;
  text?: string;
  bullets?: string[];
  rows?: Array<{ label?: string; value?: string }>;
  image?: { x: number; y: number; w: number; h: number };
  sources?: string[];
}

export interface UiChartData {
  kind?: "bar" | "line" | "pie" | "donut" | "area";
  title?: string;
  labels?: Array<string | { text: string }>;
  values?: number[];
  units?: string;
  sources?: string[];
}

export interface UiStepsData {
  title?: string;
  steps?: Array<string | { text: string; detail?: string }>;
}

export type UiObject3dData = Partial<Scene3d> & { parts: Part3d[] };

export type UiData = UiNoteData | UiCardData | UiChartData | UiStepsData | UiObject3dData;

export interface UiOp {
  op: UiOpKind;
  id: string;
  component?: UiComponent;
  data?: UiData | null;
}

export interface UiPayload {
  ops: UiOp[];
}

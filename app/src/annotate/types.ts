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
  | "tube";

export interface Part3d {
  shape: Part3dShape;
  pos: [number, number, number];
  rot: [number, number, number];
  scale: [number, number, number];
  color: string;
  outline: boolean;
  profile?: Array<[number, number]>;
  path?: Array<[number, number, number]>;
}

export interface Label3d {
  pos: [number, number, number];
  text: string;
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

export interface DrawShiftEvent {
  groupId?: string;
  dx?: number;
  dy?: number;
  fade?: boolean;
  confidence?: number;
  reason?: string;
}

type DrawOpKind =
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
}

export interface DrawPayload {
  groupId: string;
  canvasWidth: number;
  canvasHeight: number;
  ops: DrawOp[];
}

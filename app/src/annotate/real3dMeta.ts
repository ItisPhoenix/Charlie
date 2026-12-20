import type { Label3d } from "./types";

export const MAX_REAL_MODEL_BYTES = 30 * 1024 * 1024;
const ANCHOR_MAX_DISTANCE = 8;

export interface RealModelMeta {
  sha256: string;
  name: string;
  source: string;
  license: string;
  license_url: string;
  credit: string;
  page_url: string;
  format: "glb" | "gltf";
  bytes: number;
  url: string;
}

export interface RealModelFindResult {
  status: "found" | "none" | "offline";
  model?: RealModelMeta;
}

export interface MeshAnchor {
  name: string;
  position: [number, number, number];
  top: number;
}

export interface AnchoredLabel {
  text: string;
  position: [number, number, number];
  say?: string;
  part?: number;
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : null;
}

function normalizeName(value: string): string {
  return value
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter((token) => token.length > 0)
    .join(" ");
}

function urisSafe(value: unknown): boolean {
  if (Array.isArray(value)) return value.every(urisSafe);
  const record = asRecord(value);
  if (!record) return true;
  for (const [key, child] of Object.entries(record)) {
    if (key === "uri" && typeof child === "string") {
      const trimmed = child.trim();
      const lower = trimmed.toLowerCase();
      if (trimmed && !lower.startsWith("data:")) return false;
      if (lower.includes("javascript:") || lower.includes("image/svg") || lower.includes("svg+xml")) return false;
    }
    if (!urisSafe(child)) return false;
  }
  return true;
}

function parseModelDocument(buffer: ArrayBuffer, format: "glb" | "gltf"): Record<string, unknown> | null {
  if (buffer.byteLength === 0 || buffer.byteLength > MAX_REAL_MODEL_BYTES) return null;
  let jsonText: string;
  if (format === "glb") {
    if (buffer.byteLength < 20) return null;
    const view = new DataView(buffer);
    if (view.getUint32(0, true) !== 0x46546c67) return null;
    if (view.getUint32(4, true) !== 2) return null;
    if (view.getUint32(8, true) !== buffer.byteLength) return null;
    const chunkLength = view.getUint32(12, true);
    if (view.getUint32(16, true) !== 0x4e4f534a) return null;
    if (20 + chunkLength > buffer.byteLength) return null;
    jsonText = new TextDecoder().decode(new Uint8Array(buffer, 20, chunkLength));
  } else {
    jsonText = new TextDecoder().decode(buffer);
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(jsonText);
  } catch {
    return null;
  }
  const document = asRecord(parsed);
  if (!document) return null;
  const asset = asRecord(document.asset);
  if (!asset || typeof asset.version !== "string" || !asset.version.startsWith("2")) return null;
  if (!Array.isArray(document.meshes) || document.meshes.length === 0) return null;
  if (!urisSafe(document)) return null;
  return document;
}

/** Untrusted GLB/glTF pre-check: valid glTF 2 JSON, has meshes, no external or active URIs. */
export function validateModelBuffer(buffer: ArrayBuffer, format: "glb" | "gltf"): boolean {
  return parseModelDocument(buffer, format) !== null;
}

/**
 * Re-anchors labels to meshes by name match or nearest position. Returns null when a label
 * cannot be anchored confidently so the caller keeps the parts-built object.
 */
export function anchorLabels(
  labels: Label3d[],
  meshes: MeshAnchor[],
  partPositions: Array<[number, number, number]> = [],
): AnchoredLabel[] | null {
  if (labels.length === 0) return [];
  if (meshes.length === 0) return null;
  const anchored: AnchoredLabel[] = [];
  for (const label of labels) {
    const wanted = normalizeName(label.text);
    let picked = -1;
    let bestName = 0;
    if (wanted) {
      for (let index = 0; index < meshes.length; index++) {
        const mesh = meshes[index];
        const name = normalizeName(mesh.name);
        if (!name) continue;
        const score = name === wanted ? 2 : name.includes(wanted) || wanted.includes(name) ? 1 : 0;
        if (score > bestName) {
          bestName = score;
          picked = index;
        }
      }
    }
    const reference = label.pos ?? (label.part !== undefined ? partPositions[label.part] : undefined);
    if (picked < 0 && reference) {
      let nearest = Number.POSITIVE_INFINITY;
      for (let index = 0; index < meshes.length; index++) {
        const mesh = meshes[index];
        const distance = Math.hypot(
          mesh.position[0] - reference[0],
          mesh.position[1] - reference[1],
          mesh.position[2] - reference[2],
        );
        if (distance < nearest) {
          nearest = distance;
          picked = index;
        }
      }
      if (nearest > ANCHOR_MAX_DISTANCE) return null;
    }
    if (picked < 0 && meshes.length === 1) picked = 0;
    if (picked < 0) return null;
    const mesh = meshes[picked];
    const offset: [number, number, number] = label.part !== undefined ? (label.pos ?? [0, 0, 0]) : [0, 0, 0];
    anchored.push({
      text: label.text,
      position: [mesh.position[0] + offset[0], mesh.top + 0.18 + offset[1], mesh.position[2] + offset[2]],
      say: label.say,
      part: label.part,
    });
  }
  return anchored;
}

export function realModelQuery(data: Record<string, unknown>, fallbackTitle?: string): string {
  if (typeof data.title === "string" && data.title.trim()) return data.title.trim().slice(0, 80);
  const labels = Array.isArray(data.labels) ? data.labels : [];
  for (const label of labels) {
    if (typeof label === "string" && label.trim()) return label.trim().slice(0, 80);
    const entry = asRecord(label);
    if (entry && typeof entry.text === "string" && entry.text.trim()) return entry.text.trim().slice(0, 80);
  }
  if (fallbackTitle && fallbackTitle.trim() && fallbackTitle.trim() !== "3D") return fallbackTitle.trim().slice(0, 80);
  return "";
}

export function modelCreditLine(meta: Pick<RealModelMeta, "name" | "license" | "credit">): string {
  const line = [meta.name.trim(), meta.license.trim(), meta.credit.trim()].filter((part) => part.length > 0).join(" · ");
  return line.length <= 140 ? line : `${line.slice(0, 139)}…`;
}

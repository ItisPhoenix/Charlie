export type Point = { x: number; y: number };
export type Region = { x: number; y: number; width: number; height: number };

const MIN_POINTS = 6;
const MIN_SIDE = 12;

/** Bounding box of a circle-to-ask stroke, or null when the stroke is too small to mean a region. */
export function lassoRegion(points: readonly Point[]): Region | null {
  if (points.length < MIN_POINTS) return null;
  const xs = points.map((p) => p.x);
  const ys = points.map((p) => p.y);
  const x = Math.min(...xs);
  const y = Math.min(...ys);
  const width = Math.max(...xs) - x;
  const height = Math.max(...ys) - y;
  return width >= MIN_SIDE && height >= MIN_SIDE ? { x, y, width, height } : null;
}

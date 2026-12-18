import type { UiPrefs } from "../notch/model";

export type DebugBoxPrefs = UiPrefs & { debugBoxes?: boolean };

/** An item from the current screen snapshot, in the overlay's CSS pixels. */
export type DebugItem = {
  id: number;
  source: string;
  rect: { x: number; y: number; width: number; height: number };
};

/** Payload of `companion://debug-items`. */
export type DebugItemsPayload = { items: DebugItem[] };

const SOURCE_COLORS: Record<string, string> = {
  uia: "#22d3ee",
  ocr: "#f59e0b",
  icon: "#a78bfa",
  ground: "#34d399",
};

export function debugSourceColor(source: string): string {
  return SOURCE_COLORS[source] ?? "#94a3b8";
}

/** The diagnostics overlay is opt-in; a missing or false pref keeps it off. */
export function debugBoxesEnabled(prefs: DebugBoxPrefs | null | undefined): boolean {
  return prefs?.debugBoxes === true;
}

/** Draws every snapshot item box coloured by source, with its id. */
export function drawDebugBoxes(
  g: CanvasRenderingContext2D,
  items: readonly DebugItem[],
  viewWidth: number,
  viewHeight: number,
): void {
  for (const item of items) {
    const { x, y, width, height } = item.rect;
    if (![x, y, width, height].every(Number.isFinite) || width <= 0 || height <= 0) continue;
    const color = debugSourceColor(item.source);
    g.save();
    g.globalAlpha = 1;
    g.strokeStyle = color;
    g.lineWidth = 1.5;
    g.strokeRect(x, y, width, height);
    const label = `#${item.id} ${item.source}`;
    g.font = '600 10px "Segoe UI", system-ui, sans-serif';
    const labelWidth = Math.min(Math.max(24, g.measureText(label).width + 8), Math.max(24, viewWidth - 4));
    const labelHeight = 14;
    const labelX = Math.max(2, Math.min(x + 2, viewWidth - labelWidth - 2));
    const labelY = Math.max(2, y >= labelHeight + 2 ? y - labelHeight - 2 : Math.min(y + 2, viewHeight - labelHeight - 2));
    g.fillStyle = "rgba(15, 19, 30, 0.88)";
    g.fillRect(labelX, labelY, labelWidth, labelHeight);
    g.fillStyle = color;
    g.fillText(label, labelX + 4, labelY + 10.5);
    g.restore();
  }
}

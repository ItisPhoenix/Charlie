import { invoke } from "@tauri-apps/api/core";

/** One frosted surface in physical window pixels; matches `platform::frost::Shape`. */
export type FrostShape = { x: number; y: number; w: number; h: number; topR: number; bottomR: number; shoulderW: number; shoulderH: number };

const px = (value: string): number => Number.parseFloat(value) || 0;

/** A visible surface's outline: its box, corner radii (from `radiusFrom`) and, when shouldered, its own --sh x --ink-shW/H. */
export function surfaceShape(el: HTMLElement | null, radiusFrom: HTMLElement | null = el, shouldered = false, scale = window.devicePixelRatio || 1): FrostShape | null {
  if (!el || el.hidden) return null;
  const style = getComputedStyle(el);
  if (style.display === "none" || Number(style.opacity) < 0.05) return null;
  const box = el.getBoundingClientRect();
  if (box.width < 1 || box.height < 1) return null;
  const radii = getComputedStyle(radiusFrom ?? el);
  const sh = shouldered ? px(style.getPropertyValue("--sh")) : 0;
  const round = (value: number): number => Math.round(value * scale);
  return {
    x: round(box.x),
    y: round(box.y),
    w: round(box.width),
    h: round(box.height),
    topR: round(px(radii.borderTopLeftRadius)),
    bottomR: round(px(radii.borderBottomLeftRadius)),
    shoulderW: round(sh * px(style.getPropertyValue("--ink-shW"))),
    shoulderH: round(sh * px(style.getPropertyValue("--ink-shH"))),
  };
}

/** Sends the window's frosted shapes whenever they change (each frame while they animate); none turns acrylic off. */
export function startFrost(collect: () => (FrostShape | null)[]): void {
  let last = "";
  const tick = (): void => {
    const shapes = collect().filter((shape): shape is FrostShape => shape !== null);
    const key = JSON.stringify(shapes);
    if (key !== last) {
      last = key;
      void invoke("frost_shape", { shapes }).catch(() => undefined);
    }
    // ponytail: one rect read per surface each frame; switch to ResizeObserver + transitionend if it ever shows in profiles.
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
}

/** Pure motion helpers shared by the 2D painter and 3D scene renderer. */

export function clamp01(value: number): number {
  return Math.min(1, Math.max(0, value));
}

export function easeOutCubic(t: number): number {
  const x = clamp01(t);
  return 1 - (1 - x) ** 3;
}

export function easeOutBack(t: number, overshoot = 1.25): number {
  const x = clamp01(t);
  const c3 = overshoot + 1;
  return 1 + c3 * (x - 1) ** 3 + overshoot * (x - 1) ** 2;
}

export function introProgress(ageMs: number, delayMs: number, durationMs: number): number {
  if (durationMs <= 0) return 1;
  return clamp01((ageMs - delayMs) / durationMs);
}

export function fadeAlpha(remainingMs: number, fadeMs: number): number {
  if (fadeMs <= 0) return remainingMs > 0 ? 1 : 0;
  return clamp01(remainingMs / fadeMs);
}

/** A 3D part grows in with a small overshoot and fades in slightly faster than it scales. */
export function partIntro(ageMs: number, delayMs: number, introMs: number): { scale: number; alpha: number } {
  const t = introProgress(ageMs, delayMs, introMs);
  return { scale: 0.25 + 0.75 * easeOutBack(t, 1.05), alpha: easeOutCubic(Math.min(1, t * 1.6)) };
}

/** Labels appear once their part is in, rising from 85% to full size. */
export function labelIntro(ageMs: number, delayMs: number, introMs: number): { scale: number; alpha: number } {
  const t = introProgress(ageMs, delayMs, introMs);
  return { scale: 0.85 + 0.15 * easeOutCubic(t), alpha: easeOutCubic(t) };
}

export function shouldRenderScene3d(activeCount: number, dirty: boolean): boolean {
  return activeCount > 0 || dirty;
}

export function floatOffset(seconds: number, phase = 0): number {
  return Math.sin(seconds * 1.35 + phase) * 0.045;
}

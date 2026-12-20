import type { MediaWidgetState } from "./bridge";

type Anchor = { title: string | null; positionMs: number; stampMs: number; lastMs: number; backFromMs: number; backStampMs: number };

/** Charlie Buddy's media smoothing: while one title plays the shown position only moves forward; a jump back counts after 3 s of real progress (a seek back). */
export class MediaFeed {
  private anchor: Anchor | null = null;

  smooth(raw: MediaWidgetState, nowMs: number): MediaWidgetState {
    raw = { ...raw };
    if (raw.playing && raw.positionMs !== null && raw.durationMs) {
      const anchor = this.anchor;
      if (anchor && anchor.title === raw.title) {
        const extrapolated = anchor.positionMs + Math.max(0, nowMs - anchor.stampMs);
        if (raw.positionMs < extrapolated - 2000) {
          if (anchor.backStampMs === 0) {
            anchor.backFromMs = raw.positionMs;
            anchor.backStampMs = nowMs;
          }
          const progressedMs = raw.positionMs - anchor.backFromMs;
          const elapsedMs = nowMs - anchor.backStampMs;
          if (elapsedMs >= 3000 && progressedMs >= elapsedMs - 1000) {
            Object.assign(anchor, { positionMs: raw.positionMs, stampMs: nowMs, lastMs: raw.positionMs, backFromMs: raw.positionMs, backStampMs: nowMs });
          } else {
            if (elapsedMs >= 3000) {
              anchor.backFromMs = raw.positionMs;
              anchor.backStampMs = nowMs;
            }
            raw.positionMs = Math.min(Math.max(anchor.lastMs, extrapolated), raw.durationMs);
            anchor.lastMs = raw.positionMs;
          }
        } else {
          anchor.backFromMs = raw.positionMs;
          anchor.backStampMs = 0;
          if (raw.positionMs > extrapolated + 2000) {
            anchor.positionMs = raw.positionMs;
            anchor.stampMs = nowMs;
          }
          raw.positionMs = Math.min(Math.max(anchor.lastMs, Math.max(extrapolated, raw.positionMs)), raw.durationMs);
          anchor.lastMs = raw.positionMs;
        }
      } else {
        this.anchor = { title: raw.title, positionMs: raw.positionMs, stampMs: nowMs, lastMs: raw.positionMs, backFromMs: raw.positionMs, backStampMs: 0 };
      }
    } else if (raw.positionMs !== null && raw.durationMs) {
      // Paused or buffering: refresh the anchor so a status flicker cannot bypass the backward-window test.
      this.anchor = { title: raw.title, positionMs: raw.positionMs, stampMs: nowMs, lastMs: raw.positionMs, backFromMs: raw.positionMs, backStampMs: 0 };
    } else {
      this.anchor = null;
    }
    return { ...raw, fetchedAtMs: nowMs };
  }
}

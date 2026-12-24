import {
  HAND_SIZE,
  PAUSED_CAPTION,
  PILL_HEIGHT,
  REWIND_CARD_HEIGHT,
  REWIND_WIDTH,
  isAlwaysListening,
  isReconnectingStatus,
  micControl,
  outputLabel,
  pillWidth,
  reconnectCaption,
  rewindTime,
  screenControl,
  type NotchState,
  type Place,
  type RewindEntry,
} from "./model";

const esc = (text: string) => text.replaceAll(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c] ?? c);
const attr = (text: string) => text.replaceAll(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c] ?? c);

const monitorFace = (wideEyes: boolean, size = 16, colour = "var(--ink-pFg)") => {
  const r = wideEyes ? 4 : 3.2;
  return `<svg class="pill-face" viewBox="0 0 24 24" width="${size}" height="${size}" aria-hidden="true" style="flex:0 0 auto;color:${colour}"><circle cx="12" cy="12" r="${r}" fill="currentColor"></circle></svg>`;
};

const bars = (count = 4) => `<span class="cb" aria-hidden="true">${"<i></i>".repeat(count)}</span>`;

const spin = () =>
  `<svg class="cspin pill-spinner" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" aria-hidden="true"><path d="M12 3a9 9 0 1 0 9 9"></path></svg>`;

const micIcon = `<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0"></path></svg>`;
const micPausedIcon = `<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M4 4l16 16"></path></svg>`;
const screenIcon = `<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 5h18v12H3zM10 9v4M14 9v4"></path></svg>`;
const screenPausedIcon = `<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 5h18v12H3zM4 4l16 16"></path></svg>`;
const MARK_PATH = "M6.2 3.6c0-.9 1-1.4 1.7-.8l11 9.4c.7.6.3 1.7-.6 1.8l-4.6.4c-.4 0-.7.2-.9.5l-2.6 3.9c-.5.8-1.7.4-1.8-.5z";
const pointerIcon = `<svg class="pointer-mark" viewBox="0 0 24 24" width="16" height="16" aria-hidden="true"><defs><linearGradient id="charlie-aurora" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#c4b5fd"></stop><stop offset="1" stop-color="#a5f3d0"></stop></linearGradient></defs><path d="${MARK_PATH}" fill="url(#charlie-aurora)" stroke="var(--brand-highlightInk)" stroke-width="1.5" stroke-linejoin="round" vector-effect="non-scaling-stroke"></path></svg>`;
const pauseIcon = `<svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor" aria-hidden="true"><path d="M7 5h3v14H7zM14 5h3v14h-3z"></path></svg>`;
const quietPauseIcon = `<svg viewBox="0 0 24 24" width="12" height="12" fill="currentColor" aria-hidden="true"><path d="M7 5h3v14H7zM14 5h3v14h-3z"></path></svg>`;
const quietPlayIcon = `<svg viewBox="0 0 24 24" width="12" height="12" fill="currentColor" aria-hidden="true"><path d="M8 5v14l11-7z"></path></svg>`;
/** Stop: the red square crossed by a red-pencil slash. */
const killIcon = `<span class="stop-mark" aria-hidden="true"><svg viewBox="0 0 24 24" width="12" height="12" aria-hidden="true"><rect x="6.5" y="6.5" width="11" height="11" rx="1.2" fill="currentColor"></rect></svg></span>`;
const handIcon = `<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 11V6a2 2 0 0 0-4 0v5"></path><path d="M14 10V4a2 2 0 0 0-4 0v6"></path><path d="M10 10.5V6a2 2 0 0 0-4 0v8"></path><path d="M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15"></path></svg>`;

/** Whether an output label names earphones or speakers. */
export function outputKind(output?: string): "earphones" | "speakers" {
  const value = (output ?? "").toLowerCase();
  return /ear|head|bud|pods|phone|arctis|hyperx|kraken|wh-|wf-/.test(value) ? "earphones" : "speakers";
}

/** The output icon shown on the speaking pill and audio chip. */
export function speakingOutputIcon(output?: string): { kind: "earphones" | "speakers"; label: string; html: string } {
  if (outputKind(output) === "earphones") {
    return {
      kind: "earphones",
      label: "Playing on earphones",
      html: `<svg class="pill-output-icon earphones" viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" role="img" aria-label="Playing on earphones"><path d="M4 15v-3a8 8 0 0 1 16 0v3M4 15h3v5H4zM17 15h3v5h-3z"></path></svg>`,
    };
  }
  return {
    kind: "speakers",
    label: "Playing on speakers",
    html: `<svg class="pill-output-icon speakers" viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" role="img" aria-label="Playing on speakers"><path d="M4 9v6h4l5 4V5L8 9zM16 9a4 4 0 0 1 0 6M18.5 6.5a7.5 7.5 0 0 1 0 11"></path></svg>`,
  };
}

export interface PillOptions {
  captions?: Place;
  livePaused?: boolean;
  liveScreenPaused?: boolean;
}

export interface PillRender {
  width: number;
  height: number;
  html: string;
}

/** Width and height of the small update-ready notch pill. */
export const UPDATE_PILL_WIDTH = 248;

/** Pure: the update pill shows for a new version, never twice for the same shown version. */
export function shouldShowUpdatePill(version: string, shownVersion?: string | null): boolean {
  const next = version.trim();
  return next !== "" && next !== (shownVersion ?? "").trim();
}

/** The dismissible "Update ready" notch pill; returns null when this version was already shown. */
export function updatePillView(version: string, opts: { shownVersion?: string | null } = {}): PillRender | null {
  if (!shouldShowUpdatePill(version, opts.shownVersion)) return null;
  const label = `Update ready · ${version.trim()}`;
  return {
    width: UPDATE_PILL_WIDTH,
    height: PILL_HEIGHT,
    html:
      `<div class="pill-card pill-update" role="status" aria-label="${attr(`${label}. Open Settings to install.`)}">` +
      `<div class="pill-row"><span class="pill-label" title="${attr(label)}">${esc(label)}</span>` +
      `<button type="button" class="pill-icon-btn cbtn" data-action="update-dismiss" aria-label="Dismiss update" title="Dismiss update">${killIcon}</button></div></div>`,
  };
}

/** The shared mic/screen pause, quiet Pause/Resume and Stop buttons for the floating listening pill. */
export function liveButtonsHtml(state: Extract<NotchState, { kind: "listen" }>, opts: PillOptions = {}): string {
  const paused = Boolean(state.paused ?? opts.livePaused);
  const screenPaused = Boolean(state.screen_paused ?? opts.liveScreenPaused);
  const screen = screenControl(screenPaused);
  const mic = micControl(paused);
  const screenBtn = state.cloud_audio
    ? `<button type="button" class="pill-icon-btn cbtn ${screenPaused ? "is-paused" : "is-on"}" data-action="live-screen" aria-label="${screen.aria}" aria-pressed="${screenPaused}" title="${screen.aria}">${screenPaused ? screenPausedIcon : screenIcon}</button>`
    : "";
  return (
    `<button type="button" class="pill-icon-btn cbtn ${paused ? "is-paused" : "is-on"}" data-action="live-pause" aria-label="${mic.aria}" aria-pressed="${mic.pressed}" title="${mic.aria}">${paused ? micPausedIcon : micIcon}</button>` +
    screenBtn +
    // Quiet Pause toggles to Resume without ending always listening; the x button is the real Stop.
    `<button type="button" class="pill-quiet cbtn" data-action="live-quiet-toggle" aria-label="${paused ? "Resume listening" : "Pause listening"}" title="${paused ? "Resume listening" : "Pause listening"}">${paused ? quietPlayIcon : quietPauseIcon}<span>${paused ? "Resume" : "Pause"}</span></button>` +
    `<button type="button" class="pill-kill cbtn" data-action="listening-stop" aria-label="Stop listening" title="Stop listening">${killIcon}<span>Stop</span></button>`
  );
}

function listenHtml(state: Extract<NotchState, { kind: "listen" }>, opts: PillOptions): string {
  if (isAlwaysListening(state)) {
    const output = outputLabel(state);
    const toGemini = state.cloud_audio ? " · To Gemini" : "";
    const paused = Boolean(state.paused ?? opts.livePaused);
    const screenPaused = Boolean(state.screen_paused ?? opts.liveScreenPaused);
    const label = paused ? "Paused" : "Listening";
    const aria = `${label}${toGemini}${screenPaused ? " · Screen paused" : ""}${output ? ` · Output: ${output}` : ""}`;
    return (
      `<div class="pill-card pill-live${paused ? " is-paused" : ""}${screenPaused ? " is-screen-paused" : ""}" role="status" aria-label="${attr(aria)}">` +
      `<div class="pill-row"><span class="pill-dot" aria-hidden="true"></span><span class="pill-label">${paused ? esc(label) : `<span class="hl">${esc(label)}</span>`}</span><span class="pill-sep" aria-hidden="true"></span>` +
      liveButtonsHtml(state, opts) +
      `</div></div>`
    );
  }
  if (state.style === "wake") {
    return (
      `<div class="pill-card pill-wake" role="status" aria-label="${attr('Say "Hey Charlie"')}">` +
      `<div class="pill-row">${monitorFace(false)}<span class="pill-label">${esc('Say "Hey Charlie"')}</span><span class="pill-tag">This PC</span></div></div>`
    );
  }
  const kbd = state.style === "hold" ? `<kbd class="pill-kbd">Ctrl+Alt</kbd>` : "";
  const output = outputLabel(state);
  return (
    `<div class="pill-card pill-hold" role="status" aria-label="${attr(`Listening${output ? ` · Output: ${output}` : ""}`)}">` +
    `<div class="pill-row">${bars(4)}<span class="pill-label"><span class="hl">Listening</span></span>${kbd}</div></div>`
  );
}

function speakingHtml(state: Extract<NotchState, { kind: "speak" }>, opts: PillOptions): string {
  const output = outputLabel(state);
  const icon = speakingOutputIcon(output);
  const ticker = opts.captions === "notch" && state.caption
    ? `<span class="pill-ticker" aria-label="${attr(state.caption)}"><span class="ctick">${esc(state.caption)}     ${esc(state.caption)}     </span></span>`
    : `<span class="pill-label">Speaking</span>`;
  const aria = state.caption ? `Speaking: ${state.caption}${output ? ` · Output: ${output}` : ""}` : `Speaking${output ? ` · Output: ${output}` : ""}`;
  return (
    `<div class="pill-card pill-speaking" role="status" aria-label="${attr(aria)}">` +
    `<div class="pill-row">${monitorFace(true)}${ticker}${icon.html}</div></div>`
  );
}

function reconnectingHtml(state: Extract<NotchState, { kind: "status" | "reconnecting" }>): string {
  const seconds = state.kind === "reconnecting" ? state.seconds ?? 3 : state.retry_in_s ?? 3;
  const caption = state.kind === "reconnecting" ? state.caption ?? reconnectCaption(seconds) : state.kind === "status" && state.retry_in_s !== undefined && !state.caption ? reconnectCaption(seconds) : state.kind === "status" ? state.caption : reconnectCaption(seconds);
  return (
    `<div class="pill-card pill-reconnecting" role="status" aria-label="${attr(caption)}">` +
    `<div class="pill-row pill-amber">${spin()}<span class="pill-label" title="${attr(caption)}">${esc(caption)}</span></div></div>`
  );
}

/** The pure HTML for a status/hand pill and its exact shape size. */
export function pillView(state: NotchState, opts: PillOptions = {}): PillRender | null {
  if (state.kind === "idle") return null;
  const captions = opts.captions ?? "notch";
  const width = pillWidth(state, captions);
  const height = state.kind === "hand" && !state.collapsed ? HAND_SIZE.height : PILL_HEIGHT;

  if (state.kind === "listen") return { width, height, html: listenHtml(state, { ...opts, captions }) };
  if (state.kind === "speak") return { width, height, html: speakingHtml(state, { ...opts, captions }) };
  if (state.kind === "think") {
    return {
      width,
      height,
      html: `<div class="pill-card pill-think" role="status" aria-label="Looking at your screen"><div class="pill-row">${spin()}<span class="pill-label">Looking at your screen</span></div></div>`,
    };
  }
  if (state.kind === "act") {
    const sub = state.sub ?? state.progress ?? (state.step !== undefined && state.total !== undefined ? `${state.step} of ${state.total}` : "");
    return {
      width,
      height,
      html:
        `<div class="pill-card pill-act" role="status" aria-label="${attr(`${state.caption}${sub ? `, ${sub}` : ""}`)}">` +
        `<div class="pill-row"><span class="pill-act-icon" aria-hidden="true">${pointerIcon}</span><span class="pill-label" title="${attr(state.caption)}">${esc(state.caption)}</span>` +
        `${sub ? `<span class="pill-sub">${esc(sub)}</span>` : ""}` +
        `<button type="button" class="pill-stop cbtn" data-action="act-stop" aria-label="Stop acting">Stop</button></div></div>`,
    };
  }
  if (state.kind === "ask") {
    return {
      width,
      height,
      html:
        `<div class="pill-card pill-ask" role="alertdialog" aria-label="${attr(state.caption)}">` +
        `<span class="pill-label" title="${attr(state.caption)}">${esc(state.caption)}</span>` +
        `<button type="button" class="pill-stop cbtn" data-action="ask-no">No</button><button type="button" class="pill-stop pill-yes cbtn" data-action="ask-yes">Yes</button></div>`,
    };
  }
  if (state.kind === "hand") {
    const title = state.resume ? "Paused" : "Your turn";
    if (state.collapsed) {
      return {
        width,
        height,
        html:
          `<button type="button" class="pill-card pill-hand pill-hand-collapsed" data-action="hand" aria-label="${attr(`${title}: ${state.caption}`)}" title="${attr(state.caption)}">` +
          `${handIcon}<span class="hand-copy"><b>${title}</b></span></button>`,
      };
    }
    return {
      width,
      height,
      html:
        `<button type="button" class="pill-card pill-hand" data-action="hand" aria-label="${attr(`${title}: ${state.caption}`)}" title="${attr(state.caption)}">` +
        `${handIcon}<span class="hand-copy"><b>${title}</b><span>${esc(state.caption)}</span></span></button>`,
    };
  }
  if (state.kind === "paused") {
    const caption = state.caption ?? PAUSED_CAPTION;
    return {
      width,
      height,
      html: `<div class="pill-card pill-paused" role="status" aria-label="${attr(caption)}"><div class="pill-row pill-amber">${pauseIcon}<span class="pill-label" title="${attr(caption)}">${esc(caption)}</span></div></div>`,
    };
  }
  if (state.kind === "reconnecting") return { width, height, html: reconnectingHtml(state) };
  if (isReconnectingStatus(state)) return { width, height, html: reconnectingHtml(state) };
  const output = outputLabel(state);
  const caption = state.kind === "status" ? state.caption : "";
  return {
    width,
    height,
    html:
      `<div class="pill-card pill-status" role="status" aria-label="${attr(caption)}">` +
      `<div class="pill-row"><span class="pill-label" title="${attr(caption)}">${esc(caption)}</span>${output ? `<span class="pill-sub">${esc(output)}</span>` : ""}</div></div>`,
  };
}

/** The Ink Rewind card: time, answer, position and the older/newer buttons. */
export function rewindCardView(entry: RewindEntry | undefined, index: number, total: number): { width: number; height: number; html: string } {
  const time = entry ? rewindTime(entry.at_ms) : "";
  const answer = entry ? entry.reply || entry.ask : "No answers kept yet";
  const position = total > 0 && index >= 0 ? `${index + 1} of ${total}` : "";
  return {
    width: REWIND_WIDTH,
    height: REWIND_CARD_HEIGHT,
    html:
      `<div class="pill-card rewind-card" role="region" aria-label="Rewind">` +
      `<div class="rw-head">` +
      `<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 12a9 9 0 1 0 3-6.7L3 8M3 3v5h5"></path></svg>` +
      `<b>Rewind</b><span class="rw-time">${esc(time)}</span><span class="rw-pos">${esc(position)}</span>` +
      `<button type="button" class="rw-btn cbtn" data-action="rewind-prev" aria-label="Older answer"${index <= 0 ? " disabled" : ""}><svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M15 6l-6 6 6 6"></path></svg></button>` +
      `<button type="button" class="rw-btn cbtn" data-action="rewind-next" aria-label="Newer answer"${index >= total - 1 ? " disabled" : ""}><svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 6l6 6-6 6"></path></svg></button>` +
      `</div>` +
      `<button type="button" class="rw-answer" data-action="rewind-open" aria-label="Reopen this answer as a chat" title="${attr(answer)}">${esc(answer)}</button>` +
      `</div>`,
  };
}

import {
  CONFIRM_SIZE,
  HAND_SIZE,
  PAUSED_CAPTION,
  PILL_HEIGHT,
  PLAN_SIZE,
  REWIND_CARD_HEIGHT,
  REWIND_WIDTH,
  confirmText,
  isLiveGeminiListen,
  isReconnectingStatus,
  micControl,
  outputLabel,
  pillWidth,
  reconnectCaption,
  rewindTime,
  screenControl,
  type NotchState,
  type Place,
  type PlanStep,
  type RewindEntry,
} from "./model";

const esc = (text: string) => text.replaceAll(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c] ?? c);
const attr = (text: string) => text.replaceAll(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c] ?? c);

const monitorFace = (wideEyes: boolean, size = 16, colour = "var(--ink-acc)") => {
  const eyes = wideEyes ? "M8 8h2v2H8zM14 8h2v2h-2z" : "M8 7h2v3H8zM14 7h2v3h-2z";
  return `<svg class="pill-face" viewBox="0 0 24 24" width="${size}" height="${size}" aria-hidden="true" style="flex:0 0 auto;color:${colour}"><path d="M4 6a3 3 0 0 1 3-3h10a3 3 0 0 1 3 3v6a3 3 0 0 1-3 3H7a3 3 0 0 1-3-3z${eyes}" fill="currentColor"></path></svg>`;
};

const bars = (count = 4) => `<span class="cb" aria-hidden="true">${"<i></i>".repeat(count)}</span>`;

const spin = () =>
  `<svg class="cspin pill-spinner" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" aria-hidden="true"><path d="M12 3a9 9 0 1 0 9 9"></path></svg>`;

const confirmRing = (seconds: number) =>
  `<svg class="confirm-ring" viewBox="0 0 28 28" width="22" height="22" aria-hidden="true" style="flex:0 0 auto;transform:rotate(-90deg)"><circle cx="14" cy="14" r="12" fill="none" stroke="var(--ink-pLine)" stroke-width="3"></circle><circle class="cring" cx="14" cy="14" r="12" fill="none" stroke="var(--ink-acc)" stroke-width="3" stroke-dasharray="75.4" stroke-linecap="round" style="animation:cring ${seconds}s linear infinite"></circle></svg>`;

const micIcon = `<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0"></path></svg>`;
const micPausedIcon = `<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M4 4l16 16"></path></svg>`;
const screenIcon = `<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 5h18v12H3zM10 9v4M14 9v4"></path></svg>`;
const screenPausedIcon = `<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 5h18v12H3zM4 4l16 16"></path></svg>`;
const pointerIcon = `<svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor" aria-hidden="true"><path d="M5 3l14 7-6 2-2 6z"></path></svg>`;
const pauseIcon = `<svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor" aria-hidden="true"><path d="M7 5h3v14H7zM14 5h3v14h-3z"></path></svg>`;
const lockIcon = `<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 11V8a6 6 0 0 1 12 0v3M5 11h14v10H5z"></path></svg>`;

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

const stepText = (step: PlanStep): string => step.text ?? step.label ?? "";
const stepNote = (step: PlanStep): string => (step.risky ? "Asks you first" : step.note ?? "");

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

function listenHtml(state: Extract<NotchState, { kind: "listen" }>, opts: PillOptions): string {
  if (isLiveGeminiListen(state)) {
    const output = outputLabel(state);
    const tag = state.cloud_audio ? `<span class="pill-tag amber">${esc("To Gemini")}</span>` : "";
    const paused = Boolean(state.paused ?? opts.livePaused);
    const screenPaused = Boolean(state.screen_paused ?? opts.liveScreenPaused);
    const screen = screenControl(screenPaused);
    const mic = micControl(paused);
    const label = paused ? "Paused" : "Listening";
    const aria = `${label}${screenPaused ? " · Screen paused" : ""}${output ? ` · Output: ${output}` : ""}`;
    return (
      `<div class="pill-card pill-live${paused ? " is-paused" : ""}${screenPaused ? " is-screen-paused" : ""}" role="status" aria-label="${attr(aria)}">` +
      `<div class="pill-row">${bars(4)}<span class="pill-label">${label}</span>${tag}` +
      `<button type="button" class="pill-icon-btn cbtn ${paused ? "is-paused" : "is-on"}" data-action="live-pause" aria-label="${mic.aria}" aria-pressed="${mic.pressed}" title="${mic.aria}">${paused ? micPausedIcon : micIcon}</button>` +
      `<button type="button" class="pill-icon-btn cbtn ${screenPaused ? "is-paused" : "is-on"}" data-action="live-screen" aria-label="${screen.aria}" aria-pressed="${screenPaused}" title="${screen.aria}">${screenPaused ? screenPausedIcon : screenIcon}</button>` +
      `<button type="button" class="pill-stop cbtn" data-action="live-stop" aria-label="Stop speaking and acting">Stop</button>` +
      `</div></div>`
    );
  }
  if (state.style === "wake") {
    return (
      `<div class="pill-card pill-wake" role="status" aria-label="${attr('Say "Hey Charlie"')}">` +
      `<div class="pill-row">${monitorFace(false)}<span class="pill-label">${esc('Say "Hey Charlie"')}</span><span class="pill-tag">This PC</span></div></div>`
    );
  }
  if (state.style === "hold" || state.style === "always" || state.style === undefined) {
    const kbd = state.style === "hold" ? `<kbd class="pill-kbd">Ctrl+Alt</kbd>` : "";
    const label = state.style === "always" ? "Listening" : state.style === "hold" ? "Listening" : "Listening";
    const output = outputLabel(state);
    return (
      `<div class="pill-card pill-hold" role="status" aria-label="${attr(`Listening${output ? ` · Output: ${output}` : ""}`)}">` +
      `<div class="pill-row">${bars(4)}<span class="pill-label">${label}</span>${kbd}</div></div>`
    );
  }
  return (
    `<div class="pill-card pill-hold" role="status"><div class="pill-row">${bars(4)}<span class="pill-label">Listening</span></div></div>`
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
    `<div class="pill-row pill-amber">${spin()}<span class="pill-label">${esc(caption)}</span></div></div>`
  );
}

/** The pure HTML for a status/confirm/plan/hand pill and its exact shape size. */
export function pillView(state: NotchState, opts: PillOptions = {}): PillRender | null {
  if (state.kind === "idle") return null;
  const captions = opts.captions ?? "notch";
  const width = pillWidth(state, captions);
  const height = state.kind === "confirm" ? CONFIRM_SIZE.height : state.kind === "hand" ? HAND_SIZE.height : state.kind === "plan" ? PLAN_SIZE.height : PILL_HEIGHT;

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
        `<div class="pill-row"><span class="pill-act-icon" aria-hidden="true">${pointerIcon}</span><span class="pill-label">${esc(state.caption)}</span>` +
        `${sub ? `<span class="pill-sub">${esc(sub)}</span>` : ""}` +
        `<button type="button" class="pill-stop cbtn" data-action="act-stop" aria-label="Stop acting">Stop</button></div></div>`,
    };
  }
  if (state.kind === "confirm") {
    return {
      width,
      height,
      html:
        `<div class="pill-card pill-confirm" role="status" aria-label="${attr(confirmText(state))}">` +
        `<div class="pill-row">${confirmRing(state.seconds)}<span class="pill-label">${esc(confirmText(state))}</span>` +
        `<button type="button" class="pill-btn2 cbtn" data-action="confirm-cancel">Cancel</button>` +
        `<button type="button" class="pill-btn1 cbtn" data-action="confirm-now">${esc(state.action ?? "Now")}</button>` +
        `</div></div>`,
    };
  }
  if (state.kind === "plan") {
    const title = state.title ?? "Dry run. Nothing is touched yet.";
    const rows = (state.steps ?? state.plan ?? [])
      .map((step, index) => {
        const note = stepNote(step);
        return `<li><span class="plan-n">${index + 1}</span><span class="plan-t">${esc(stepText(step))}</span>${note ? `<span class="plan-note">${esc(note)}</span>` : ""}</li>`;
      })
      .join("");
    return {
      width,
      height,
      html:
        `<div class="pill-card pill-plan" role="status" aria-label="Show the plan first">` +
        `<b class="plan-title">${esc(title)}</b><ol class="plan-list" aria-label="Plan">${rows}</ol>` +
        `<div class="plan-foot"><span class="plan-hint">Say "go" to run it.</span>` +
        `<button type="button" class="pill-btn2 cbtn" data-action="plan-cancel">Cancel</button>` +
        `<button type="button" class="pill-btn1 cbtn" data-action="plan-go">Go</button></div></div>`,
    };
  }
  if (state.kind === "hand") {
    const title = state.resume ? "Paused" : "Your turn";
    return {
      width,
      height,
      html:
        `<div class="pill-card pill-hand" role="button" tabindex="0" data-action="hand" aria-label="${attr(`${title}: ${state.caption}`)}">` +
        `<span class="hand-badge" aria-hidden="true">${lockIcon}</span>` +
        `<span class="hand-copy"><b>${title}</b><span>${esc(state.caption)}</span></span></div>`,
    };
  }
  if (state.kind === "paused") {
    const caption = state.caption ?? PAUSED_CAPTION;
    return {
      width,
      height,
      html: `<div class="pill-card pill-paused" role="status" aria-label="${attr(caption)}"><div class="pill-row pill-amber">${pauseIcon}<span class="pill-label">${esc(caption)}</span></div></div>`,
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
      `<div class="pill-row"><span class="pill-label">${esc(caption)}</span>${output ? `<span class="pill-sub">${esc(output)}</span>` : ""}</div></div>`,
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
      `<button type="button" class="rw-btn cbtn" data-action="rewind-prev" aria-label="Older answer"><svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M15 6l-6 6 6 6"></path></svg></button>` +
      `<button type="button" class="rw-btn cbtn" data-action="rewind-next" aria-label="Newer answer"><svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 6l6 6-6 6"></path></svg></button>` +
      `</div>` +
      `<button type="button" class="rw-answer" data-action="rewind-open" aria-label="Reopen this answer as a chat">${esc(answer)}</button>` +
      `</div>`,
  };
}

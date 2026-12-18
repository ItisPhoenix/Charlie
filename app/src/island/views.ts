import type { MediaWidgetState } from "./bridge";
import type { ClipEntry, TaskSnapshot, TopApp } from "./bridge";
import { TABS, clock, fileName, graphPoints, mmss, playbackPosition, rate, type IdleStyle, type PerfHistory, type PerfScale, type Popup, type Tab } from "./model";
import { listenLine, type ListenStyle } from "../notch/model";

const esc = (text: string) => text.replaceAll(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c] ?? c);
const attr = (text: string) => text.replaceAll(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c] ?? c);

const svg = (body: string, size = 20) =>
  `<svg viewBox="0 0 24 24" width="${size}" height="${size}" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">${body}</svg>`;

const solid = (body: string, size = 22) => `<svg viewBox="0 0 24 24" width="${size}" height="${size}" fill="currentColor">${body}</svg>`;

const NOTE = '<path d="M9 18V5l10-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="16" cy="16" r="3"/>';

const GEAR = '<circle cx="12" cy="12" r="3"/><path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/>';
const FOLDER = '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>';
const COPY = '<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15H4V4h11v1"/>';
const MARK_SMALL = '<svg class="isl-mark" viewBox="0 0 16 16" width="15" height="15" aria-hidden="true"><rect x="2" y="3" width="12" height="10" rx="3" fill="var(--ink-acc)"></rect><rect x="5" y="6" width="2" height="3" fill="var(--ink-pBg)"></rect><rect x="9" y="6" width="2" height="3" fill="var(--ink-pBg)"></rect></svg>';

const MEDIA_ICONS = {
  previous: solid('<path d="M6 5h2v14H6zM20 5v14L9 12z"/>', 16),
  next: solid('<path d="M16 5h2v14h-2zM4 5v14l11-7z"/>', 16),
  play: solid('<path d="M7 4v16l13-8z"/>', 16),
  pause: solid('<path d="M7 5h3v14H7zM14 5h3v14h-3z"/>', 16),
};

const SPEAKER = '<path d="M4 9v6h4l5 4V5L8 9z"/>';
const WAVES = ['<path d="M16 10a3 3 0 0 1 0 4"/>', '<path d="M18.2 8a6 6 0 0 1 0 8"/>', '<path d="M20.4 6a9 9 0 0 1 0 12"/>'];

/** The speaker with as many waves as the level, or crossed out when muted (0..1). */
function volumeIcon(level: number, muted: boolean, size = 18): string {
  if (muted || level <= 0) return svg(SPEAKER + '<path d="m16 9.5 5 5M21 9.5l-5 5"/>', size);
  return svg(SPEAKER + WAVES.slice(0, level < 0.34 ? 1 : level < 0.67 ? 2 : 3).join(""), size);
}

const HEADPHONES = svg('<path d="M4 15v-3a8 8 0 0 1 16 0v3"/><rect x="3" y="14" width="4.5" height="6.5" rx="1.8"/><rect x="16.5" y="14" width="4.5" height="6.5" rx="1.8"/>', 18);
const HEADPHONE_NAME = /head|ear|bud|pods|arctis|hyperx|kraken|wh-|wf-/i;

const capsIcon = (on: boolean) =>
  `<svg class="isl-lock${on ? " on" : ""}" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="5" y="11" width="14" height="10" rx="2.5"/><path class="isl-shackle" d="M8 11V8a4 4 0 0 1 8 0v3"/></svg>`;

const POPUP_ICONS: Record<string, string> = {
  Brightness: svg('<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/>', 18),
  Microphone: svg('<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/>', 18),
};
const OUTPUT_ICON = svg('<rect x="6" y="3" width="12" height="18" rx="2"/><circle cx="12" cy="14" r="3"/><path d="M12 7h.01"/>', 18);

/** A steady colour for a name, so the same app or file always gets the same tile. */
function hue(name: string): number {
  let h = 0;
  for (const c of name) h = (h * 31 + (c.codePointAt(0) ?? 0)) % 360;
  return h;
}

const initial = (name: string) => esc((name.trim()[0] ?? "?").toUpperCase());

/** What the closed island carries beside the time: a running timer, the next meeting, and a mute button while the mic listens. */
export interface IdleExtra {
  timer?: string | null;
  meeting?: string | null;
  mic?: boolean;
}

const MIC_OFF = svg('<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/>', 14);
const MIC_ON = svg('<path d="M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M12 18v3"/>', 14);
const SCREEN_PAUSE = svg('<path d="M3 5h18v12H3zM8 21h8M10 9v4M14 9v4"/>', 17);

/** The closed island in its four Ink forms: clock, small pill, thin line or music. */
export function idleView(now: Date, dot: string, style: IdleStyle, extra: IdleExtra = {}): string {
  if (style === "line") return "";
  if (style === "pill") {
    return `<button type="button" class="isl-idle isl-pill" aria-label="Open the island"><span class="isl-dot" style="background:${attr(dot)}"></span></button>`;
  }
  const { time, date } = clock(now);
  const timer = extra.timer ? `<b class="isl-timer">${esc(extra.timer)}</b>` : `<span class="isl-time">${esc(time)}</span>`;
  const side = extra.meeting ? `<span class="isl-meet">${esc(extra.meeting)}</span>` : "";
  const mark = extra.mic
    ? `<button type="button" class="isl-mic" data-act="mic-mute" title="Mute the mic" aria-label="Mute the mic">${MIC_OFF}</button>`
    : "";
  return `<button type="button" class="isl-idle isl-clock" aria-label="${attr(`Open the island. ${time}, ${date}`)}">${MARK_SMALL}${timer}${side}${mark}</button>`;
}

/** The next meeting as the closed island shows it: soon, now, or nothing (pure). */
export function meetingLine(meeting: { title: string; startMs: number; endMs: number } | null, nowMs: number): string | null {
  if (!meeting || nowMs >= meeting.endMs) return null;
  const mins = Math.ceil((meeting.startMs - nowMs) / 60_000);
  if (mins > 30) return null;
  return `${meeting.title} · ${mins <= 0 ? "now" : `${mins} min`}`;
}

/** Music playing on the closed island: art, title and moving bars. */
export function liveView(media: MediaWidgetState, cover: string | null, _now: Date): string {
  const artHtml = cover
    ? `<span class="isl-live-art has-cover" style="background-image:url('${attr(cover)}')"></span>`
    : `<span class="isl-live-art" aria-hidden="true"></span>`;
  const bars = "<span class=\"cb isl-bars\" aria-hidden=\"true\"><i></i><i></i><i></i><i></i></span>";
  return `<div class="isl-live" role="status" aria-label="${attr(`Playing ${media.title ?? ""}`)}">${artHtml}<b>${esc(media.title ?? "")}</b>${bars}</div>`;
}

/** Cover art: the track's own picture when Windows has one, else a tinted note tile. */
function art(className: string, title: string, cover: string | null, size: number): string {
  return cover
    ? `<span class="${className} has-cover" style="background-image:url('${attr(cover)}')"></span>`
    : `<span class="${className}" style="--h:${hue(title)}">${svg(NOTE, size)}</span>`;
}

/** A battery filled to its level, red when low, with a bolt while charging. */
function batteryIcon(level: number, charging: boolean): string {
  const fill = Math.max(1, Math.round(Math.min(1, level) * 13));
  const colour = charging ? "var(--ink-ok)" : level <= 0.2 ? "var(--ink-colour-danger)" : "currentColor";
  const bolt = charging ? '<path d="M11 8.5l-2 3.5h3l-2 3.5" stroke="var(--ink-pBg)" stroke-width="1.4"/>' : "";
  return `<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="2.5" y="7" width="17" height="10" rx="2.5"/><path d="M21.5 10.5v3"/><rect x="4.5" y="9" width="${fill}" height="6" rx="1" fill="${colour}" stroke="none"/>${bolt}</svg>`;
}

/** Wi-Fi arcs, crossed out when disconnected. */
const wifiIcon = (connected: boolean) =>
  svg(`<path d="M2 8.5a15 15 0 0 1 20 0M5 12a10 10 0 0 1 14 0M8.5 15.5a5 5 0 0 1 7 0"/><path d="M12 19h.01"/>${connected ? "" : '<path d="M3 3l18 18"/>'}`, 18);

function popupIcon(popup: Popup): string {
  if (popup.label === "Battery" || popup.label === "Charging") return batteryIcon(popup.progress ?? 0, popup.label === "Charging");
  if (popup.label === "Wi-Fi") return wifiIcon(popup.value !== "Disconnected");
  if (popup.label === "Volume") return volumeIcon(popup.progress ?? 0, popup.value === "Muted");
  if (popup.label === "Caps Lock") return capsIcon(popup.value === "On");
  return POPUP_ICONS[popup.label] ?? (HEADPHONE_NAME.test(popup.label) ? HEADPHONES : OUTPUT_ICON);
}

export function popupView(popup: Popup): string {
  const icon = popupIcon(popup);
  const bar = popup.progress === null ? "" : `<span class="isl-level"><i style="width:${Math.round(Math.min(1, Math.max(0, popup.progress)) * 100)}%"></i></span>`;
  const level = popup.progress !== null;
  const colour = popup.label === "Charging" ? "var(--ink-ok)" : popup.label === "Volume" || popup.label === "Brightness" ? "var(--ink-pFg)" : popup.label === "Caps Lock" || popup.label === "Wi-Fi" ? "var(--ink-pFg)" : "var(--ink-accFg)";
  return `<div class="isl-popup${level ? " has-level" : " info"}" role="status" aria-label="${attr(`${popup.label} ${popup.value}`)}"><span class="isl-pop-icon" style="color:${colour}">${icon}</span><span class="isl-pop-label">${esc(popup.label)}</span>${level ? bar : `<span class="isl-pop-gap"></span>`}<b>${esc(popup.value)}</b></div>`;
}

function tabStrip(active: Tab, shown: readonly Tab[]): string {
  const list = TABS.filter((tab) => shown.includes(tab.name));
  const index = Math.max(0, list.findIndex((tab) => tab.name === active));
  const n = Math.max(1, list.length);
  const buttons = list
    .map((tab) => `<button type="button" role="tab" aria-selected="${tab.name === active}" class="isl-tab${tab.name === active ? " on" : ""}" data-act="tab:${tab.name}" data-hl title="${tab.label}">${tab.label}</button>`)
    .join("");
  return `<div class="isl-tabs" role="tablist" aria-label="Island"><span class="isl-thumb" aria-hidden="true" style="left:calc(3px + ${index} * (100% - 6px) / ${n});width:calc((100% - 6px) / ${n})"></span>${buttons}</div>`;
}

/** The master volume as the player shows it; null until it has been read. */
export interface VolumeState {
  percent: number;
  muted: boolean;
}

function audioChip(output?: string): string {
  if (!output) return "";
  const earphones = HEADPHONE_NAME.test(output);
  const icon = earphones
    ? `<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M4 15v-3a8 8 0 0 1 16 0v3M4 15h3v5H4zM17 15h3v5h-3z"></path></svg>`
    : `<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M4 9v6h4l5 4V5L8 9zM16 9a4 4 0 0 1 0 6"></path></svg>`;
  return `<span class="isl-audio-chip">${icon}${esc(output)}</span>`;
}

function listeningLine(style?: ListenStyle, output?: string): string {
  return `<div class="isl-now-line"><span class="cb isl-bars" aria-hidden="true" style="color:var(--ink-acc);height:12px"><i></i><i></i><i></i></span><span class="isl-now-text">${esc(listenLine(style))}</span>${audioChip(output)}</div>`;
}

function nowBody(media: MediaWidgetState, cover: string | null, now: Date, volume: VolumeState | null, seek: number | null, input: OpenInput): string {
  const top = listeningLine(input.listeningStyle, input.audioOutput);
  const micPaused = Boolean(input.micPaused);
  const screenPaused = Boolean(input.screenPaused);
  const askRow =
    `<div class="isl-ask-row">` +
    `<button type="button" class="isl-ask-btn cbtn" data-hl data-act="ask" aria-label="Ask Charlie">${MARK_SMALL}<span>Ask Charlie</span></button>` +
    `<button type="button" class="isl-mic-btn cbtn${micPaused ? " on" : ""}" data-act="listen-mute" aria-pressed="${micPaused}" aria-label="${micPaused ? "Resume the microphone" : "Pause the microphone"}" title="${micPaused ? "Resume the microphone" : "Pause the microphone"}">${micPaused ? MIC_OFF : MIC_ON}</button>` +
    `<button type="button" class="isl-screen-btn cbtn" data-act="screen-pause" aria-pressed="${screenPaused}" aria-label="${screenPaused ? "Resume screen sharing" : "Pause screen sharing"}" title="${screenPaused ? "Resume screen sharing" : "Pause screen sharing"}">${SCREEN_PAUSE}</button>` +
    `</div>`;
  if (!media.available || !media.title) {
    const { time, date } = clock(now);
    return (
      `<div class="isl-now">${top}<div class="isl-media-card"><div class="isl-idle-now"><div class="isl-disc"><i></i></div>` +
      `<div class="isl-idle-text"><b>Nothing playing</b><span>${esc(time)} · ${esc(date)}</span></div></div></div>${askRow}</div>`
    );
  }
  const played = playbackPosition(media.positionMs, media.durationMs, media.playing, media.fetchedAtMs, now.getTime());
  const position = seek !== null && media.durationMs ? seek * media.durationMs : played;
  const level = volume ? (volume.muted ? 0 : volume.percent / 100) : null;
  const volumeBar =
    level === null
      ? ""
      : `<div class="isl-vol" data-slider="volume" aria-label="Volume">${volumeIcon(level, volume?.muted ?? false, 15)}<div class="isl-vol-track"><i style="width:${Math.round(level * 100)}%"></i></div></div>`;
  const times = position !== null && media.durationMs ? `<small>${mmss(position)}</small>${volumeBar}<small>-${mmss(media.durationMs - position)}</small>` : `<small></small>${volumeBar}<small></small>`;
  const toggle = media.playing
    ? `<button type="button" class="isl-play cbtn" data-hl data-act="media-pause" aria-label="Pause">${MEDIA_ICONS.pause}</button>`
    : `<button type="button" class="isl-play cbtn" data-hl data-act="media-play" aria-label="Play">${MEDIA_ICONS.play}</button>`;
  const glow = cover ? `<div class="isl-glow" style="background-image:url('${attr(cover)}')"></div>` : "";
  return (
    `<div class="isl-now">${top}` +
    `<div class="isl-media-card">${glow}` +
    `<div class="isl-player${media.playing ? "" : " paused"}">` +
    `<div class="isl-cover-wrap">${art("isl-cover", media.title, cover, 22)}</div>` +
    `<div class="isl-track"><b>${esc(media.title)}</b><span>${esc(media.artist ?? "")}</span></div>` +
    `<div class="isl-controls"><button type="button" class="cbtn" data-hl data-act="media-previous" aria-label="Previous">${MEDIA_ICONS.previous}</button>${toggle}<button type="button" class="cbtn" data-hl data-act="media-next" aria-label="Next">${MEDIA_ICONS.next}</button></div>` +
    `</div>` +
    `<div class="isl-seek${media.playing && seek === null ? " wave" : ""}${seek !== null ? " held" : ""}" data-slider="seek">${seekFill(position, media, seek)}</div><div class="isl-times">${times}</div>` +
    `</div>` +
    `${askRow}</div>`
  );
}

/** While dragged the bar sits where the pointer is; otherwise it runs on its own between refreshes, one linear fill over the track started at the current place, waving while playing. */
function seekFill(position: number | null, media: MediaWidgetState, seek: number | null): string {
  if (position === null || !media.durationMs) return "";
  if (seek !== null) return `<i style="width:${(seek * 100).toFixed(2)}%;animation:none"></i>`;
  return `<i style="animation-duration:${media.durationMs}ms, 1s;animation-delay:-${Math.round(position)}ms, 0ms;animation-play-state:${media.playing ? "running" : "paused"}"></i>`;
}

const empty = (text: string) => `<div class="isl-empty">${esc(text)}</div>`;

const APP_COLOURS: Record<string, string> = { Chrome: "#1a73e8", Discord: "#5865f2", "File Explorer": "#b7791f", Terminal: "#374151", Notepad: "#0f766e" };

/** Pinned apps as Ink dock tiles with each app's own icon. */
function dockBody(apps: readonly string[], icons: Readonly<Record<string, string>>): string {
  if (apps.length === 0) return empty("Pin apps in Settings, Island.");
  const keys = apps
    .map((name) => {
      const icon = icons[name];
      const face = icon
        ? `<img src="${attr(icon)}" alt="" draggable="false">`
        : `<span class="isl-glyph" style="${APP_COLOURS[name] ? `background:${APP_COLOURS[name]}` : `--h:${hue(name)}`}">${initial(name)}</span>`;
      return `<button type="button" class="isl-key cbtn" data-hl data-act="dock-launch:${attr(name)}" title="${attr(name)}" aria-label="${attr(name)}">${face}<small>${esc(name)}</small></button>`;
    })
    .join("");
  return `<div class="isl-deck">${keys}</div>`;
}

function shelfBody(shelf: readonly string[]): string {
  const drop = `<div class="isl-dropzone">Drop files on Charlie or here</div>`;
  if (shelf.length === 0) return `<div class="isl-grid">${drop}</div>`;
  const head = `<div class="isl-head"><b>${shelf.length} on the shelf</b><button type="button" class="isl-pill cbtn" data-hl data-act="shelf-clear">Clear</button></div>`;
  const tiles = shelf
    .map((path, index) => {
      const name = fileName(path);
      const ext = name.includes(".") ? (name.split(".").at(-1) ?? "").slice(0, 4).toUpperCase() : "";
      const parent = path.split(/[\\/]/).filter(Boolean).at(-2);
      const sub = parent ? `From ${parent}` : "From this PC";
      return (
        `<div class="isl-file" data-hl>` +
        `<button type="button" class="isl-file-main" data-act="shelf-open:${index}" title="${attr(name)}" aria-label="Open ${attr(name)}">` +
        `<span class="isl-glyph" style="--h:${hue(ext || name)}">${esc(ext) || svg(FOLDER, 18)}</span>` +
        `<span class="isl-file-copy"><b>${esc(name)}</b><small>${esc(sub)}</small></span></button>` +
        `<span class="isl-file-acts">` +
        `<button type="button" class="cbtn" data-act="shelf-reveal:${index}" aria-label="Show in folder" title="Show in folder">Show in folder</button>` +
        `<button type="button" class="cbtn" data-act="shelf-copy:${index}" aria-label="Copy path" title="Copy path">Copy path</button>` +
        `<button type="button" class="isl-x cbtn" data-act="shelf-remove:${index}" aria-label="Remove ${attr(name)} from the shelf" title="Remove">×</button>` +
        `</span></div>`
      );
    })
    .join("");
  return head + `<div class="isl-grid">${tiles}${drop}</div>`;
}

/** How long ago, in the fewest words (pure). */
export function ago(thenMs: number, nowMs: number): string {
  const s = Math.max(0, Math.round((nowMs - thenMs) / 1000));
  return s < 60 ? "now" : s < 3600 ? `${Math.floor(s / 60)} min` : `${Math.floor(s / 3600)} h`;
}

/** The last copies, newest first; a press puts one back on the clipboard. */
function clipBody(clips: readonly ClipEntry[], now: Date): string {
  if (clips.length === 0) return `<div class="isl-clips">${empty("Copy something and it shows here.")}</div>`;
  const rows = clips
    .map((clip) => {
      const text = (clip.text ?? "").replaceAll(/\s+/g, " ").slice(0, 160);
      const body = clip.kind === "image" && clip.preview ? `<img src="${attr(clip.preview)}" alt="">` : `<span class="${/^(https?:|cargo |npm |pnpm |git )/.test(text) ? "mono" : ""}">${esc(text)}</span>`;
      return `<div class="isl-clip${clip.kind === "image" ? " image" : ""}"><span class="isl-clip-main">${body}<small>${ago(clip.atMs, now.getTime()) === "now" ? "Just now" : ago(clip.atMs, now.getTime())}</small></span><button type="button" class="isl-clip-copy cbtn" data-hl data-act="clip:${clip.id}" aria-label="Copy again" title="Copy again">${svg(COPY, 14)}</button></div>`;
    })
    .join("");
  return `<div class="isl-clips">${rows}</div><p class="isl-clip-hint">Copy something and it shows here.</p>`;
}

/** A filled line graph of the readings on a fixed time scale, newest at the right edge, scaled to `max`; the island slides it smoothly between samples and a glowing dot marks the newest reading. */
export function graph(metric: string, values: readonly number[], max: number): string {
  const { start, points, lastY } = graphPoints(values, max);
  const shape = `<g class="isl-scroll"><polygon points="${values.length < 2 ? "" : `${start.toFixed(2)},40 ${points} 100,40`}"/><polyline points="${values.length < 2 ? "" : points}" vector-effect="non-scaling-stroke"/></g>`;
  const tip = values.length ? `<i class="isl-tip" style="top:${((lastY / 40) * 100).toFixed(1)}%"></i>` : `<i class="isl-tip" hidden></i>`;
  return `<div class="isl-graph" data-graph="${metric}"><svg viewBox="0 0 100 40" preserveAspectRatio="none">${shape}</svg>${tip}</div>`;
}

/** A number that counts from its last reading to the new one; the island runs the count. */
const counter = (from: number | undefined, to: number, format: "pct" | "rate") =>
  `<b data-count="${to}" data-from="${from ?? to}" data-fmt="${format}">${format === "pct" ? `${Math.round(to)}%` : rate(to)}</b>`;

/** Busy at 60 %, very busy at 85 % (pure). */
export const heat = (percent: number) => (percent >= 85 ? " hot" : percent >= 60 ? " warm" : "");

export type PerfMetric = "cpu" | "gpu" | "ram" | "disk" | "net";

/** Card classes shared by the initial render and in-place updates. */
export function perfCardClass(metric: PerfMetric, value: number): string {
  return metric === "disk" || metric === "net" ? `isl-perf ${metric}` : `isl-perf ${metric}${heat(value)}`;
}

function card(metric: PerfMetric, label: string, value: string, detail: string, values: readonly number[], max: number): string {
  const shown = metric === "cpu" ? values.at(-1) ?? 0 : metric === "ram" ? values.at(-1) ?? 0 : values.at(-1) ?? 0;
  return `<div class="${perfCardClass(metric, shown)}" data-metric="${metric}"><div class="isl-perf-head"><span>${label}</span>${value}</div><small>${esc(detail)}</small>${graph(metric, values, max)}</div>`;
}

/** The busiest apps' rows with their own icons, CPU share and memory. */
export function topAppsRows(apps: readonly TopApp[]): string {
  return apps
    .map((app) => {
      const icon = app.icon ? `<img src="${attr(app.icon)}" alt="">` : `<span class="isl-glyph" style="--h:${hue(app.name)}">${esc(app.name.slice(0, 1).toUpperCase())}</span>`;
      const ram = app.ramMb >= 1024 ? `${(app.ramMb / 1024).toFixed(1)} GB` : `${Math.round(app.ramMb)} MB`;
      return `<li>${icon}<span class="isl-top-name"><em>${esc(app.name)}</em><small>${ram}</small></span><b>${Math.round(app.cpu)}%</b></li>`;
    })
    .join("");
}

function topApps(apps: readonly TopApp[]): string {
  return `<div class="isl-perf top" data-metric="top"><div class="isl-perf-head"><span>Top apps</span></div><ul class="isl-top">${topAppsRows(apps)}</ul></div>`;
}

/** Task Manager in small: CPU, GPU, memory, disk and network with their recent history, and the busiest apps. */
function tasksBody(t: TaskSnapshot | null, h: PerfHistory, scale?: PerfScale): string {
  if (!t) return empty("Reading…");
  const busiest = (values: readonly number[]) => Math.max(256 * 1024, ...values) * 1.15;
  const gb = (mb: number) => (mb / 1024).toFixed(1);
  const ram = h.ram.at(-1) ?? 0;
  const gpu = t.gpu === null ? `<b>—</b>` : counter(h.gpu.at(-2), t.gpu, "pct");
  return (
    `<div class="isl-perfs">` +
    card("cpu", "CPU", counter(h.cpu.at(-2), t.cpu, "pct"), `${t.processes} processes`, h.cpu, 100) +
    card("gpu", "GPU", gpu, t.gpu === null ? "No reading yet" : "Busiest engine", h.gpu, 100) +
    card("ram", "Memory", counter(h.ram.at(-2), ram, "pct"), `${gb(t.ramUsedMb)} of ${gb(t.ramTotalMb)} GB`, h.ram, 100) +
    card("disk", "Disk", counter(h.disk.at(-2), t.diskBps, "rate"), "Read and write", h.disk, scale?.disk ?? busiest(h.disk)) +
    card("net", "Network", counter(h.net.at(-2), t.netDownBps + t.netUpBps, "rate"), `↓ ${rate(t.netDownBps)}  ↑ ${rate(t.netUpBps)}`, h.net, scale?.net ?? busiest(h.net)) +
    topApps(t.top) +
    `</div>`
  );
}

export interface OpenInput {
  tab: Tab;
  tabs: readonly Tab[];
  media: MediaWidgetState;
  cover: string | null;
  dock: string[];
  icons: Readonly<Record<string, string>>;
  shelf: string[];
  clips: ClipEntry[];
  tasks: TaskSnapshot | null;
  history: PerfHistory;
  /** Held auto-scale ceilings for the disk and network graphs. */
  perfScale?: PerfScale;
  volume: VolumeState | null;
  /** The seek bar while it is dragged (0..1), else null. */
  seek: number | null;
  now: Date;
  /** Roomier view with a larger player for media. */
  expanded?: boolean;
  listeningStyle?: ListenStyle;
  audioOutput?: string;
  micPaused?: boolean;
  screenPaused?: boolean;
}

/** The open island's header: the Ink segmented tabs, the Settings gear and the close cross. */
function topBar(active: Tab, shown: readonly Tab[]): string {
  return (
    `<div class="isl-header">${tabStrip(active, shown)}` +
    `<span class="isl-head-actions">` +
    `<button type="button" data-hl class="isl-gear cbtn" data-act="settings" title="Settings" aria-label="Open Settings">${svg(GEAR, 16)}</button>` +
    `<button type="button" data-hl class="isl-gear isl-close cbtn" data-act="close" title="Close" aria-label="Close the island">${svg('<path d="M6 6l12 12M18 6L6 18"/>', 14)}</button>` +
    `</span></div>`
  );
}

/** The open island: Ink header, segmented tabs and the active tab's body. */
export function openView(input: OpenInput): string {
  const body =
    input.tab === "now"
      ? nowBody(input.media, input.cover, input.now, input.volume, input.seek, input)
      : input.tab === "dock"
        ? dockBody(input.dock, input.icons)
        : input.tab === "shelf"
          ? shelfBody(input.shelf)
          : input.tab === "clip"
            ? clipBody(input.clips, input.now)
            : tasksBody(input.tasks, input.history, input.perfScale);
  const expanded = Boolean(input.expanded);
  return `<div class="isl-panel${expanded ? " expanded" : ""}">${topBar(input.tab, input.tabs)}<div class="isl-body">${body}</div></div>`;
}

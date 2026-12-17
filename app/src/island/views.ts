import type { MediaWidgetState } from "./bridge";
import type { ClipEntry, TaskSnapshot, TopApp } from "./bridge";
import { TABS, clock, fileName, graphPoints, mmss, playbackPosition, rate, type IdleStyle, type PerfHistory, type PerfScale, type Popup, type Tab } from "./model";

const esc = (text: string) => text.replaceAll(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c] ?? c);

const svg = (body: string, size = 20) =>
  `<svg viewBox="0 0 24 24" width="${size}" height="${size}" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">${body}</svg>`;

const solid = (body: string, size = 22) => `<svg viewBox="0 0 24 24" width="${size}" height="${size}" fill="currentColor">${body}</svg>`;

const NOTE = '<path d="M9 18V5l10-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="16" cy="16" r="3"/>';

const TAB_ICONS: Record<Tab, string> = {
  now: svg(NOTE),
  dock: svg('<rect x="3" y="3" width="7" height="7" rx="2"/><rect x="14" y="3" width="7" height="7" rx="2"/><rect x="3" y="14" width="7" height="7" rx="2"/><rect x="14" y="14" width="7" height="7" rx="2"/>'),
  shelf: svg('<rect x="3" y="4" width="18" height="5" rx="1.5"/><path d="M5 9v9a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V9M10 13h4"/>'),
  clip: svg('<rect x="6" y="4" width="12" height="17" rx="2"/><path d="M9 4V3h6v1M9 10h6M9 14h6M9 18h3"/>'),
  tasks: svg('<rect x="3" y="3" width="18" height="18" rx="4"/><path d="M7 12h2.5l1.5-3 2 6 1.5-3H17"/>'),
};

const GEAR = '<circle cx="12" cy="12" r="3"/><path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/>';
const FOLDER = '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>';
const COPY = '<rect x="8" y="8" width="12" height="12" rx="2"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/>';
const BRAND = solid('<path d="M6.2 3.6c0-.9 1-1.4 1.7-.8l11 9.4c.7.6.3 1.7-.6 1.8l-4.6.4c-.4 0-.7.2-.9.5l-2.6 3.9c-.5.8-1.7.4-1.8-.5z"/>', 13);
const ASK = svg('<path d="M12 3l1.7 4.8L18.5 9.5l-4.8 1.7L12 16l-1.7-4.8L5.5 9.5l4.8-1.7z"/><path d="M18.5 15.5l.8 2.2 2.2.8-2.2.8-.8 2.2-.8-2.2-2.2-.8 2.2-.8z"/>', 16);

const MEDIA_ICONS = {
  previous: solid('<path d="M11 6v12L2.5 12zM21 6v12l-8.5-6z"/>', 26),
  next: solid('<path d="M13 6v12l8.5-6zM3 6v12l8.5-6z"/>', 26),
  play: solid('<path d="M7 4.5v15a1 1 0 0 0 1.5.9l12-7.5a1 1 0 0 0 0-1.8l-12-7.5A1 1 0 0 0 7 4.5z"/>', 30),
  pause: solid('<rect x="5.5" y="4" width="4.5" height="16" rx="1.5"/><rect x="14" y="4" width="4.5" height="16" rx="1.5"/>', 30),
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

/** A padlock whose shackle snaps shut for On and lifts open for Off. */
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

/** The closed island: time and date (or a timer or meeting) with a status dot; only the dot as a pill; nothing as a line. */
export function idleView(now: Date, dot: string, style: IdleStyle, extra: IdleExtra = {}): string {
  if (style === "line") return "";
  const mark = extra.mic
    ? `<button type="button" class="isl-mic" data-act="mic-mute" title="Mute the mic" aria-label="Mute the mic">${MIC_OFF}</button>`
    : `<i style="background:${dot}"></i>`;
  const timer = extra.timer ? `<b class="isl-timer">${esc(extra.timer)}</b>` : "";
  if (style !== "clock") return `<div class="isl-idle">${timer}${mark}</div>`;
  const { time, date } = clock(now);
  const side = extra.meeting ? `<span class="isl-meet">${esc(extra.meeting)}</span>` : `<span>${esc(date)}</span>`;
  return `<div class="isl-idle"><b>${esc(time)}</b>${timer || side}${mark}</div>`;
}

/** The next meeting as the closed island shows it: soon, now, or nothing (pure). */
export function meetingLine(meeting: { title: string; startMs: number; endMs: number } | null, nowMs: number): string | null {
  if (!meeting || nowMs >= meeting.endMs) return null;
  const mins = Math.ceil((meeting.startMs - nowMs) / 60_000);
  if (mins > 30) return null;
  return `${meeting.title} · ${mins <= 0 ? "now" : `${mins} min`}`;
}

/** Music playing on the closed island: art, title, the time and date, and moving bars. */
export function liveView(media: MediaWidgetState, cover: string | null, now: Date): string {
  const bars = "<i></i><i></i><i></i><i></i>";
  const { time, date } = clock(now);
  return (
    `<div class="isl-live">${art("isl-art", media.title ?? "", cover, 13)}<b>${esc(media.title ?? "")}</b>` +
    `<span class="isl-live-clock"><strong>${esc(time)}</strong><small>${esc(date)}</small></span><span class="isl-bars">${bars}</span></div>`
  );
}

/** Cover art: the track's own picture when Windows has one, else a tinted note tile. */
function art(className: string, title: string, cover: string | null, size: number): string {
  return cover
    ? `<span class="${className} has-cover" style="background-image:url('${esc(cover)}')"></span>`
    : `<span class="${className}" style="--h:${hue(title)}">${svg(NOTE, size)}</span>`;
}

/** A battery filled to its level, red when low, with a bolt while charging. */
function batteryIcon(level: number, charging: boolean): string {
  const fill = Math.max(1, Math.round(Math.min(1, level) * 13));
  const colour = charging ? "#4ade80" : level <= 0.2 ? "#ff5a5f" : "currentColor";
  const bolt = charging ? '<path d="M11 8.5l-2 3.5h3l-2 3.5" stroke="#0b0b10" stroke-width="1.4"/>' : "";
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
  const bar = popup.progress === null ? "" : `<div class="isl-level"><i style="width:${Math.round(Math.min(1, Math.max(0, popup.progress)) * 100)}%"></i></div>`;
  return `<div class="isl-popup${bar ? " has-level" : ""}"><span class="isl-pop-icon">${icon}</span><span class="isl-pop-label">${esc(popup.label)}</span>${bar}<b>${esc(popup.value)}</b></div>`;
}

function tabStrip(active: Tab, shown: readonly Tab[]): string {
  const buttons = TABS.filter((tab) => shown.includes(tab.name)).map(
    (tab) => `<button type="button" data-hl class="isl-tab${tab.name === active ? " on" : ""}" data-act="tab:${tab.name}" title="${tab.label}" aria-label="${tab.label}" role="tab" aria-selected="${tab.name === active}">${TAB_ICONS[tab.name]}<span>${tab.label}</span></button>`,
  ).join("");
  return `<div class="isl-tabs" role="tablist" aria-label="Island views">${buttons}</div>`;
}

/** The master volume as the player shows it; null until it has been read. */
export interface VolumeState {
  percent: number;
  muted: boolean;
}

function nowBody(media: MediaWidgetState, cover: string | null, now: Date, volume: VolumeState | null, seek: number | null): string {
  if (!media.available || !media.title) {
    const { time, date } = clock(now);
    return (
      `<div class="isl-idle-now"><div class="isl-disc"><i></i></div>` +
      `<div class="isl-idle-text"><b>Nothing playing</b><span>${esc(time)} · ${esc(date)}</span></div></div>`
    );
  }
  const played = playbackPosition(media.positionMs, media.durationMs, media.playing, media.fetchedAtMs, now.getTime());
  const position = seek !== null && media.durationMs ? seek * media.durationMs : played;
  const level = volume ? (volume.muted ? 0 : volume.percent / 100) : null;
  const volumeBar =
    level === null
      ? "<span></span>"
      : `<div class="isl-vol" data-slider="volume" aria-label="Volume">${volumeIcon(level, volume?.muted ?? false, 15)}<div class="isl-vol-track"><i style="width:${Math.round(level * 100)}%"></i></div></div>`;
  const times = position !== null && media.durationMs ? `<small>${mmss(position)}</small>${volumeBar}<small>-${mmss(media.durationMs - position)}</small>` : `<small></small>${volumeBar}<small></small>`;
  const toggle = media.playing
    ? `<button type="button" class="isl-play" data-hl data-act="media-pause" aria-label="Pause">${MEDIA_ICONS.pause}</button>`
    : `<button type="button" class="isl-play" data-hl data-act="media-play" aria-label="Play">${MEDIA_ICONS.play}</button>`;
  const glow = cover ? `<div class="isl-glow" style="background-image:url('${esc(cover)}')"></div>` : "";
  return (
    glow +
    `<div class="isl-player${media.playing ? "" : " paused"}">` +
    `<div class="isl-cover-wrap">${art("isl-cover", media.title, cover, 34)}${media.playing ? '<span class="isl-cover-bars"><i></i><i></i><i></i><i></i></span>' : ""}</div>` +
    `<div class="isl-track"><b>${esc(media.title)}</b><span>${esc(media.artist ?? "")}</span></div>` +
    `<div class="isl-controls"><button type="button" data-hl data-act="media-previous" aria-label="Previous">${MEDIA_ICONS.previous}</button>${toggle}<button type="button" data-hl data-act="media-next" aria-label="Next">${MEDIA_ICONS.next}</button></div>` +
    `</div>` +
    `<div class="isl-seek${media.playing && seek === null ? " wave" : ""}${seek !== null ? " held" : ""}" data-slider="seek">${seekFill(position, media, seek)}</div><div class="isl-times">${times}</div>`
  );
}

/** While dragged the bar sits where the pointer is; otherwise it runs on its own between refreshes, one linear fill over the track started at the current place, waving while playing. */
function seekFill(position: number | null, media: MediaWidgetState, seek: number | null): string {
  if (position === null || !media.durationMs) return "";
  if (seek !== null) return `<i style="width:${(seek * 100).toFixed(2)}%;animation:none"></i>`;
  return `<i style="animation-duration:${media.durationMs}ms, 1s;animation-delay:-${Math.round(position)}ms, 0ms;animation-play-state:${media.playing ? "running" : "paused"}"></i>`;
}

const empty = (text: string) => `<div class="isl-empty">${esc(text)}</div>`;

/** Pinned apps as a deck of small square keys with each app's own icon. */
function dockBody(apps: readonly string[], icons: Readonly<Record<string, string>>): string {
  if (apps.length === 0) return empty("Pin apps in Settings → Island");
  const keys = apps
    .map((name) => {
      const icon = icons[name];
      const face = icon ? `<img src="${esc(icon)}" alt="" draggable="false">` : `<span class="isl-glyph" style="--h:${hue(name)}">${initial(name)}</span>`;
      return `<button type="button" class="isl-key" data-hl data-act="dock-launch:${esc(name)}" title="${esc(name)}" aria-label="${esc(name)}">${face}<small>${esc(name)}</small></button>`;
    })
    .join("");
  return `<div class="isl-deck">${keys}</div>`;
}

function shelfBody(shelf: readonly string[]): string {
  if (shelf.length === 0) return empty("Drop files on Charlie or here");
  const head = `<div class="isl-head"><b>${shelf.length} on the shelf</b><button type="button" class="isl-pill" data-hl data-act="shelf-clear">Clear</button></div>`;
  const tiles = shelf
    .map((path, index) => {
      const name = fileName(path);
      const ext = name.includes(".") ? (name.split(".").at(-1) ?? "").slice(0, 4).toUpperCase() : "";
      return (
        `<div class="isl-file" data-hl data-act="shelf-open:${index}" title="${esc(name)}"><button type="button" class="isl-x" data-act="shelf-remove:${index}" aria-label="Remove">×</button>` +
        `<span class="isl-glyph" style="--h:${hue(ext || name)}">${esc(ext) || svg(FOLDER, 20)}</span><small>${esc(name)}</small>` +
        `<span class="isl-file-acts"><button type="button" data-act="shelf-reveal:${index}" title="Show in folder" aria-label="Show in folder">${svg(FOLDER, 13)}</button><button type="button" data-act="shelf-copy:${index}" title="Copy path" aria-label="Copy path">${svg(COPY, 13)}</button></span></div>`
      );
    })
    .join("");
  return head + `<div class="isl-grid">${tiles}</div>`;
}

/** How long ago, in the fewest words (pure). */
export function ago(thenMs: number, nowMs: number): string {
  const s = Math.max(0, Math.round((nowMs - thenMs) / 1000));
  return s < 60 ? "now" : s < 3600 ? `${Math.floor(s / 60)} min` : `${Math.floor(s / 3600)} h`;
}

/** The last copies, newest first; a press puts one back on the clipboard. */
function clipBody(clips: readonly ClipEntry[], now: Date): string {
  if (clips.length === 0) return empty("Copy something and it shows here");
  const rows = clips
    .map((clip) => {
      const body = clip.kind === "image" && clip.preview ? `<img src="${esc(clip.preview)}" alt="">` : `<span>${esc((clip.text ?? "").replaceAll(/\s+/g, " ").slice(0, 160))}</span>`;
      return `<button type="button" class="isl-clip${clip.kind === "image" ? " image" : ""}" data-hl data-act="clip:${clip.id}">${body}<small>${ago(clip.atMs, now.getTime())}</small></button>`;
    })
    .join("");
  return `<div class="isl-clips">${rows}</div>`;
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
      const icon = app.icon ? `<img src="${esc(app.icon)}" alt="">` : `<span class="isl-glyph" style="--h:${hue(app.name)}">${esc(app.name.slice(0, 1).toUpperCase())}</span>`;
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
}

/** The open island's header: the Charlie mark, the Settings gear and the close cross on the top right. */
function topBar(): string {
  return (
    `<div class="isl-header"><span class="isl-brand"><span class="isl-brand-mark">${BRAND}</span><b>Charlie</b></span>` +
    `<span class="isl-head-actions">` +
    `<button type="button" data-hl class="isl-gear" data-act="settings" title="Settings" aria-label="Settings">${svg(GEAR, 17)}</button>` +
    `<button type="button" data-hl class="isl-gear isl-close" data-act="close" title="Close" aria-label="Close">${svg('<path d="M6 6l12 12M18 6L6 18"/>', 17)}</button>` +
    `</span></div>`
  );
}

/** A compact launcher under the tabs that opens the existing cursor chat. */
function askRow(): string {
  return (
    `<button type="button" class="isl-ask" data-hl data-act="ask" aria-label="Ask Charlie">` +
    `<span class="isl-ask-icon">${ASK}</span><span class="isl-ask-label">Ask Charlie</span>` +
    `<span class="isl-ask-hint"><kbd>Ctrl Alt Space</kbd></span></button>`
  );
}

/** The open island: header, labelled tab strip, the active tab's body and the Ask launcher. */
export function openView(input: OpenInput): string {
  const body =
    input.tab === "now"
      ? `<div class="isl-now">${nowBody(input.media, input.cover, input.now, input.volume, input.seek)}</div>`
      : input.tab === "dock"
        ? dockBody(input.dock, input.icons)
        : input.tab === "shelf"
          ? shelfBody(input.shelf)
          : input.tab === "clip"
            ? clipBody(input.clips, input.now)
            : tasksBody(input.tasks, input.history, input.perfScale);
  const expanded = Boolean(input.expanded);
  return `<div class="isl-panel${expanded ? " expanded" : ""}">${topBar()}${tabStrip(input.tab, input.tabs)}<div class="isl-body">${body}</div>${askRow()}</div>`;
}

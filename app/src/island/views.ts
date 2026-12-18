import type { ClipEntry, MediaWidgetState, TaskSnapshot, TopApp } from "./bridge";
import { TABS, clock, fileName, mmss, playbackPosition, rate, type IdleStyle, type PerfHistory, type PerfScale, type Popup, type Tab } from "./model";
import { listenLine, type ListenStyle } from "../notch/model";
import { APP_COLOURS, appInitial } from "./apps";

const esc = (text: string) => text.replaceAll(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c] ?? c);
const attr = (text: string) => text.replaceAll(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c] ?? c);

const svg = (body: string, size = 20, stroke = 1.7) =>
  `<svg viewBox="0 0 24 24" width="${size}" height="${size}" fill="none" stroke="currentColor" stroke-width="${stroke}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;

const solid = (body: string, size = 16) => `<svg viewBox="0 0 24 24" width="${size}" height="${size}" fill="currentColor" aria-hidden="true">${body}</svg>`;

const MARK_SMALL = '<svg class="isl-mark" viewBox="0 0 16 16" width="15" height="15" aria-hidden="true"><rect x="2" y="3" width="12" height="10" rx="3" fill="var(--ink-acc)"></rect><rect x="5" y="6" width="2" height="3" fill="var(--ink-pBg)"></rect><rect x="9" y="6" width="2" height="3" fill="var(--ink-pBg)"></rect></svg>';
const MARK_ASK = '<svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><rect x="2" y="3" width="12" height="10" rx="3" fill="var(--ink-acc)"></rect><rect x="5" y="6" width="2" height="3" fill="var(--ink-pBg)"></rect><rect x="9" y="6" width="2" height="3" fill="var(--ink-pBg)"></rect></svg>';

const MEDIA_ICONS = {
  previous: solid('<path d="M6 5h2v14H6zM20 5v14L9 12z"></path>', 16),
  next: solid('<path d="M16 5h2v14h-2zM4 5v14l11-7z"></path>', 16),
  play: solid('<path d="M7 4v16l13-8z"></path>', 16),
  pause: solid('<path d="M7 5h3v14H7zM14 5h3v14h-3z"></path>', 16),
};

const GEAR = '<circle cx="12" cy="12" r="3"></circle><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"></path>';
const COPY = '<rect x="9" y="9" width="11" height="11" rx="2"></rect><path d="M5 15H4V4h11v1"></path>';

const MIC_ON = '<path d="M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M12 18v3"></path>';
const MIC_OFF = '<path d="M4 4l16 16M9 9v3a3 3 0 0 0 5 2.2M15 9.3V6a3 3 0 0 0-5.8-1M5 11a7 7 0 0 0 11.6 5.3M19 11a7 7 0 0 1-.5 2.6M12 18v3"></path>';
const SCREEN = '<path d="M3 5h18v12H3zM8 21h8M10 9v4M14 9v4"></path>';

/** What the closed island carries beside the time: a running timer, the next meeting, and a mute button while the mic listens. */
export interface IdleExtra {
  timer?: string | null;
  meeting?: string | null;
  mic?: boolean;
}

const MIC_SMALL_OFF = svg(MIC_OFF, 14, 1.7);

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
    ? `<button type="button" class="isl-mic" data-act="mic-mute" title="Mute the mic" aria-label="Mute the mic">${MIC_SMALL_OFF}</button>`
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
  return `<div class="isl-live" role="status" aria-label="${attr(`Playing ${media.title ?? ""}`)}">${artHtml}<b>${esc(media.title ?? "")}</b><span class="cb isl-bars" aria-hidden="true"><i></i><i></i><i></i><i></i></span></div>`;
}

const POPUP_ICONS: Record<string, string> = {
  volume: '<path d="M4 9v6h4l5 4V5L8 9zM16.5 8.5a5 5 0 0 1 0 7"></path>',
  muted: '<path d="M4 9v6h4l5 4V5L8 9zM16 9.5l5 5M21 9.5l-5 5"></path>',
  brightness: '<path d="M12 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"></path>',
  battery: '<path d="M3 8h15v8H3zM21 11v2M10 9l-2 3h4l-2 3"></path>',
  headphones: '<path d="M4 15v-3a8 8 0 0 1 16 0v3M4 15h3v5H4zM17 15h3v5h-3z"></path>',
  microphone: '<path d="M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 1 14 0M12 18v3"></path>',
  caps: '<path d="M12 4l7 8h-4v6H9v-6H5z"></path>',
  wifi: '<path d="M2 9a15 15 0 0 1 20 0M5 12.5a10 10 0 0 1 14 0M8.5 16a5 5 0 0 1 7 0M12 19.5h.01"></path>',
};

function popupKind(popup: Popup): keyof typeof POPUP_ICONS {
  const label = popup.label.toLowerCase();
  if (label === "volume" || popup.value === "Muted") return popup.value === "Muted" ? "muted" : "volume";
  if (label === "brightness") return "brightness";
  if (label === "charging" || label === "battery") return "battery";
  if (label === "microphone") return "microphone";
  if (label === "caps lock") return "caps";
  if (label === "wi-fi" || popup.value === "Connected" || popup.value === "Disconnected") return "wifi";
  return "headphones";
}

export function popupView(popup: Popup): string {
  const kind = popupKind(popup);
  const bar = popup.progress === null ? `<span class="isl-pop-gap"></span>` : `<span class="isl-level"><i style="width:${Math.round(Math.min(1, Math.max(0, popup.progress)) * 100)}%"></i></span>`;
  const colour =
    kind === "battery"
      ? "var(--ink-ok)"
      : kind === "headphones" || kind === "microphone"
        ? "var(--ink-accFg)"
        : "var(--ink-pFg)";
  const icon = `<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style="flex:0 0 auto;color:${colour}">${POPUP_ICONS[kind]}</svg>`;
  const level = popup.progress !== null ? " has-level" : " info";
  return `<div class="isl-popup${level}" role="status" aria-label="${attr(`${popup.label} ${popup.value}`)}">${icon}<span class="isl-pop-label">${esc(popup.label)}</span>${bar}<span class="isl-pop-value">${esc(popup.value)}</span></div>`;
}

function tabStrip(active: Tab, shown: readonly Tab[]): string {
  const list = TABS.filter((tab) => shown.includes(tab.name));
  const index = Math.max(0, list.findIndex((tab) => tab.name === active));
  const n = Math.max(1, list.length);
  const buttons = list
    .map((tab) => `<button type="button" role="tab" aria-selected="${tab.name === active}" class="isl-tab${tab.name === active ? " on" : ""}" data-act="tab:${tab.name}" data-hl title="${tab.label}">${tab.label}</button>`)
    .join("");
  return `<div class="isl-tabs" role="tablist" aria-label="Island" style="grid-template-columns:repeat(${n},minmax(0,1fr))"><span class="isl-thumb" aria-hidden="true" style="left:calc(3px + ${index} * (100% - 6px) / ${n});width:calc((100% - 6px) / ${n})"></span>${buttons}</div>`;
}

/** The master volume as the player shows it; kept for callers that still pass it. */
export interface VolumeState {
  percent: number;
  muted: boolean;
}

function audioChip(output?: string): string {
  if (!output) return "";
  const earphones = /ear|head|bud|pods|arctis|hyperx|kraken|wh-|wf-/i.test(output);
  const icon = earphones
    ? '<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M4 15v-3a8 8 0 0 1 16 0v3M4 15h3v5H4zM17 15h3v5h-3z"></path></svg>'
    : '<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M4 9v6h4l5 4V5L8 9zM16 9a4 4 0 0 1 0 6"></path></svg>';
  return `<span class="isl-audio-chip">${icon}${esc(output)}</span>`;
}

function listeningLine(style?: ListenStyle, output?: string): string {
  return `<div class="isl-now-line"><span class="cb isl-bars" aria-hidden="true" style="color:var(--ink-acc);height:12px"><i></i><i></i><i></i></span><span class="isl-now-text">${esc(listenLine(style))}</span>${audioChip(output)}</div>`;
}

function nowBody(media: MediaWidgetState, cover: string | null, now: Date, _volume: VolumeState | null, seek: number | null, input: OpenInput): string {
  const top = listeningLine(input.listeningStyle, input.audioOutput);
  const micPaused = Boolean(input.micPaused);
  const stopIcon = svg('<rect x="6" y="6" width="12" height="12" rx="2" fill="currentColor" stroke="none"></rect>', 15, 1.9);
  const askRow =
    `<div class="isl-ask-row">` +
    `<button type="button" class="isl-ask-btn cbtn" data-hl data-act="ask" aria-label="Ask Charlie">${MARK_ASK}<span>Ask Charlie</span></button>` +
    `<button type="button" class="isl-mic-btn cbtn${micPaused ? " on" : ""}" data-act="listen-mute" aria-pressed="${micPaused}" aria-label="${micPaused ? "Resume the microphone" : "Pause the microphone"}" title="${micPaused ? "Resume the microphone" : "Pause the microphone"}">${svg(micPaused ? MIC_OFF : MIC_ON, 17, 1.9)}</button>` +
    `<button type="button" class="isl-screen-btn cbtn" data-act="screen-pause" aria-label="Pause screen sharing" title="Pause screen sharing">${svg(SCREEN, 17, 1.9)}</button>` +
    `<button type="button" class="isl-stop-btn cbtn" data-act="live-stop" aria-label="Stop Charlie" title="Stop Charlie">${stopIcon}</button>` +
    `</div>`;
  if (!media.available || !media.title) {
    const { time, date } = clock(now);
    return (
      top +
      `<div class="isl-media-card isl-nothing"><span class="isl-cover isl-disc" aria-hidden="true"><i></i></span><span class="isl-track"><b>Nothing playing</b><span>${esc(time)} · ${esc(date)}</span></span></div>` +
      askRow
    );
  }
  const played = playbackPosition(media.positionMs, media.durationMs, media.playing, media.fetchedAtMs, now.getTime());
  const fraction = seek !== null ? seek : played !== null && media.durationMs ? played / media.durationMs : 0;
  const percent = Math.min(100, Math.max(0, fraction * 100));
  const coverStyle = cover ? `style="background-image:url('${attr(cover)}')"` : "";
  const toggle = media.playing
    ? `<button type="button" class="isl-play cbtn" data-hl data-act="media-pause" aria-label="Pause">${MEDIA_ICONS.pause}</button>`
    : `<button type="button" class="isl-play cbtn" data-hl data-act="media-play" aria-label="Play">${MEDIA_ICONS.play}</button>`;
  const times = media.durationMs
    ? `<span class="isl-times"><span>${mmss(played ?? 0)}</span><span class="isl-progress" data-slider="seek" aria-label="Position"><span style="width:${percent.toFixed(2)}%"></span></span><span>${mmss(media.durationMs)}</span></span>`
    : "";
  return (
    top +
    `<div class="isl-media-card">` +
    `<span class="isl-cover${cover ? " has-cover" : ""}" ${coverStyle} aria-hidden="true"></span>` +
    `<span class="isl-track"><b>${esc(media.title ?? "")}</b><span class="isl-artist">${esc(media.artist ?? "")}</span>${times}</span>` +
    `<span class="isl-controls">` +
    `<button type="button" class="cbtn" data-hl data-act="media-previous" aria-label="Previous track">${MEDIA_ICONS.previous}</button>` +
    toggle +
    `<button type="button" class="cbtn" data-hl data-act="media-next" aria-label="Next track">${MEDIA_ICONS.next}</button>` +
    `</span></div>` +
    askRow
  );
}

const empty = (text: string) => `<div class="isl-empty">${esc(text)}</div>`;

function appColour(name: string): string {
  if (APP_COLOURS[name]) return APP_COLOURS[name];
  let h = 0;
  for (const c of name) h = (h * 31 + (c.codePointAt(0) ?? 0)) % 360;
  return `hsl(${h} 58% 46%)`;
}

/** Pinned apps as Ink dock tiles with each app's own icon. */
function dockBody(apps: readonly string[], icons: Readonly<Record<string, string>>): string {
  if (apps.length === 0) return empty("Pin apps in Settings, Island.");
  const keys = apps
    .map((name) => {
      const icon = icons[name];
      const face = icon
        ? `<img src="${attr(icon)}" alt="" draggable="false">`
        : `<span class="isl-glyph" aria-hidden="true" style="background:${appColour(name)}">${esc(appInitial(name))}</span>`;
      return `<button type="button" class="isl-key cbtn" data-hl data-act="dock-launch:${attr(name)}" title="${attr(name)}" aria-label="${attr(name)}">${face}<small>${esc(name)}</small></button>`;
    })
    .join("");
  return `<div class="isl-deck">${keys}</div>`;
}

function shelfBody(shelf: readonly string[]): string {
  const drop = `<div class="isl-dropzone">Drop files on Charlie or here</div>`;
  const tiles = shelf
    .map((path, index) => {
      const name = fileName(path);
      const ext = name.includes(".") ? (name.split(".").at(-1) ?? "").slice(0, 4).toUpperCase() : "";
      const parent = path.split(/[\\/]/).filter(Boolean).at(-2);
      const sub = parent ? `from ${parent}` : "from this PC";
      return (
        `<div class="isl-file" data-hl data-act="shelf-open:${index}" title="${attr(name)}">` +
        `<span class="isl-glyph" aria-hidden="true">${esc(ext) || "FILE"}</span>` +
        `<span class="isl-file-copy"><b>${esc(name)}</b><span>${esc(sub)}</span></span>` +
        `<span class="isl-file-acts">` +
        `<button type="button" class="cbtn" data-act="shelf-reveal:${index}" aria-label="Show in folder" title="Show in folder">Show in folder</button>` +
        `<button type="button" class="cbtn" data-act="shelf-copy:${index}" aria-label="Copy path" title="Copy path">Copy path</button>` +
        `<button type="button" class="isl-x cbtn" data-act="shelf-remove:${index}" aria-label="Remove ${attr(name)} from the shelf" title="Remove">${svg('<path d="M6 6l12 12M18 6L6 18"></path>', 13, 2.2)}</button>` +
        `</span></div>`
      );
    })
    .join("");
  return `<div class="isl-grid">${tiles}${drop}</div>`;
}

/** How long ago, in the mockup's short words. */
export function ago(thenMs: number, nowMs: number): string {
  const s = Math.max(0, Math.round((nowMs - thenMs) / 1000));
  if (s < 60) return "Just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86_400) {
    const hours = Math.floor(s / 3600);
    return `${hours} hour${hours === 1 ? "" : "s"} ago`;
  }
  return `${Math.floor(s / 86_400)} d ago`;
}

/** The last copies, newest first; a press puts one back on the clipboard. */
function clipBody(clips: readonly ClipEntry[], now: Date): string {
  const rows = clips
    .map((clip) => {
      const text = (clip.text ?? "").replaceAll(/\s+/g, " ").slice(0, 160);
      const body = clip.kind === "image" && clip.preview ? `<img src="${attr(clip.preview)}" alt="">` : `<span class="${/^(https?:|cargo |npm |pnpm |git )/.test(text) ? "mono" : ""}">${esc(text)}</span>`;
      return `<div class="isl-clip${clip.kind === "image" ? " image" : ""}"><span class="isl-clip-main">${body}<small>${ago(clip.atMs, now.getTime())}</small></span><button type="button" class="isl-clip-copy cbtn" data-hl data-act="clip:${clip.id}" aria-label="Copy again" title="Copy again">${svg(COPY, 14, 1.9)}</button></div>`;
    })
    .join("");
  return `<div class="isl-clips">${rows}<p class="isl-clip-hint">Copy something and it shows here.</p></div>`;
}

/** A filled line graph of the readings on a fixed time scale, newest at the right edge; kept for older callers. */
export function graph(metric: string, values: readonly number[], max: number): string {
  void metric;
  void values;
  void max;
  return "";
}

const percentOf = (value: number, total: number) => (total > 0 ? Math.min(100, Math.max(0, (value / total) * 100)) : 0);

const gb = (mb: number) => (mb / 1024).toFixed(1);
const clampPercent = (value: number | undefined, fallback: number) => Math.min(100, Math.max(0, value ?? fallback));

/** Task Manager in small: value, bar and detail for CPU, GPU, memory, disk and network. */
function tasksBody(t: TaskSnapshot | null, history: PerfHistory, _scale?: PerfScale): string {
  if (!t) return empty("Reading…");
  const ram = history.ram.at(-1);
  const ramPercent = ram !== undefined && ram > 0 && ram <= 100 ? ram : percentOf(t.ramUsedMb, t.ramTotalMb);
  const netTotal = t.netDownBps + t.netUpBps;
  const diskPercent = clampPercent(t.diskPercent, percentOf(t.diskBps, 4 * 1024 * 1024));
  const netPercent = clampPercent(t.netPercent, percentOf(netTotal, 1.9 * 1024 * 1024));
  const card = (name: string, value: string, width: number, detail: string, span = false) =>
    `<div class="isl-perf${span ? " span" : ""}"><div class="isl-perf-head"><b>${name}</b><span>${esc(value)}</span></div>` +
    `<span class="isl-perf-bar"><span style="width:${Math.round(Math.min(100, Math.max(0, width)))}%"></span></span>` +
    `<span class="isl-perf-detail">${esc(detail)}</span></div>`;
  const gpuDetail = t.gpu === null ? "No reading yet" : `Busiest engine${t.gpuEngine ? `: ${t.gpuEngine}` : ""}`;
  return (
    `<div class="isl-perfs">` +
    card("CPU", `${Math.round(t.cpu)}%`, t.cpu, `${t.processes} processes`) +
    card("GPU", t.gpu === null ? "—" : `${Math.round(t.gpu)}%`, t.gpu ?? 0, gpuDetail) +
    card("Memory", `${Math.round(ramPercent)}%`, ramPercent, `${gb(t.ramUsedMb)} of ${gb(t.ramTotalMb)} GB`) +
    card("Disk", rate(t.diskBps), diskPercent, "Read and write") +
    card("Network", rate(netTotal), netPercent, `↓ ${rate(t.netDownBps)}  ↑ ${rate(t.netUpBps)}`, true) +
    `</div>`
  );
}

/** The busiest apps' rows, kept for older callers. */
export function topAppsRows(apps: readonly TopApp[]): string {
  return apps
    .map((app) => {
      const ram = app.ramMb >= 1024 ? `${(app.ramMb / 1024).toFixed(1)} GB` : `${Math.round(app.ramMb)} MB`;
      return `<li><span class="isl-top-name"><em>${esc(app.name)}</em><small>${ram}</small></span><b>${Math.round(app.cpu)}%</b></li>`;
    })
    .join("");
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
  /** Held auto-scale ceilings; kept for older callers. */
  perfScale?: PerfScale;
  volume: VolumeState | null;
  /** The seek bar while it is dragged (0..1), else null. */
  seek: number | null;
  now: Date;
  expanded?: boolean;
  listeningStyle?: ListenStyle;
  audioOutput?: string;
  micPaused?: boolean;
  screenPaused?: boolean;
}

function topBar(active: Tab, shown: readonly Tab[]): string {
  return (
    `<div class="isl-header">${tabStrip(active, shown)}` +
    `<span class="isl-head-actions">` +
    `<button type="button" data-hl class="isl-gear cbtn" data-act="settings" title="Settings" aria-label="Open Settings">${svg(GEAR, 16, 1.8)}</button>` +
    `<button type="button" data-hl class="isl-gear isl-close cbtn" data-act="close" title="Close" aria-label="Close the island">${svg('<path d="M6 6l12 12M18 6L6 18"></path>', 14, 2)}</button>` +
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

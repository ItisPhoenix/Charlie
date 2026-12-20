import type { ClipEntry, MediaWidgetState, TaskSnapshot, TopApp } from "./bridge";
import { TABS, clock, graphPoints, fileName, mmss, playbackPosition, rate, showStartListening, sourceName, type IdleStyle, type PerfHistory, type PerfScale, type Popup, type Tab } from "./model";
import { listenLine, type ListenStyle } from "../notch/model";
import { APP_COLOURS, appInitial } from "./apps";

const esc = (text: string) => text.replaceAll(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c] ?? c);
const attr = (text: string) => text.replaceAll(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c] ?? c);

const svg = (body: string, size = 20, stroke = 1.7) =>
  `<svg viewBox="0 0 24 24" width="${size}" height="${size}" fill="none" stroke="currentColor" stroke-width="${stroke}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;

const solid = (body: string, size = 16) => `<svg viewBox="0 0 24 24" width="${size}" height="${size}" fill="currentColor" aria-hidden="true">${body}</svg>`;


const MEDIA_ICONS = {
  previous: solid('<path d="M6 5h2v14H6zM20 5v14L9 12z"></path>', 18),
  next: solid('<path d="M16 5h2v14h-2zM4 5v14l11-7z"></path>', 18),
  play: solid('<path d="M7 4v16l13-8z"></path>', 20),
  pause: solid('<path d="M7 5h3v14H7zM14 5h3v14h-3z"></path>', 20),
};

const NOTE = '<path d="M9 18V5l10-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="16" cy="16" r="3"/>';
const SPEAKER = '<path d="M4 9v6h4l5 4V5L8 9z"/>';
const WAVES = ['<path d="M16 10a3 3 0 0 1 0 4"/>', '<path d="M18.2 8a6 6 0 0 1 0 8"/>', '<path d="M20.4 6a9 9 0 0 1 0 12"/>'];

const GEAR = '<circle cx="12" cy="12" r="3"></circle><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"></path>';
const COPY = '<rect x="9" y="9" width="11" height="11" rx="2"></rect><path d="M5 15H4V4h11v1"></path>';

const MIC_ON = '<path d="M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M12 18v3"></path>';
const MIC_OFF = '<path d="M4 4l16 16M9 9v3a3 3 0 0 0 5 2.2M15 9.3V6a3 3 0 0 0-5.8-1M5 11a7 7 0 0 0 11.6 5.3M19 11a7 7 0 0 1-.5 2.6M12 18v3"></path>';
const SCREEN = '<path d="M3 5h18v12H3zM8 21h8M10 9v4M14 9v4"></path>';

const ambienceArt = (slot: 0 | 1, cover: string | null, on: boolean): string =>
  `<span class="isl-amb-art${on ? " on" : ""}" data-art="${slot}"${cover ? ` style="background-image:url('${attr(cover)}')"` : ""}></span>`;

/** The ambient cover copies at island level: body plus both shoulders, sharing one full-frame coordinate space so the blurred art and scrim meet without a seam. */
export function ambienceLayers(cover: string | null, previous: string | null = null): string {
  const art = ambienceArt(0, cover, Boolean(cover)) + ambienceArt(1, previous, Boolean(previous));
  const scrim = `<span class="isl-amb-scrim"></span>`;
  return (
    `<div class="isl-amb-body"><div class="isl-amb-frame">${art}${scrim}</div></div>` +
    `<div class="isl-amb-sh isl-amb-l">${art}${scrim}</div>` +
    `<div class="isl-amb-sh isl-amb-r">${art}${scrim}</div>`
  );
}

/** What the closed island carries beside the time: a running timer, the next meeting, and a mute button while the mic listens. */
interface IdleExtra {
  timer?: string | null;
  meeting?: string | null;
  mic?: boolean;
}

/** The closed island: the classic centered clock line (time · short date), or the minimized line with no content. */
export function idleView(now: Date, _dot: string, style: IdleStyle, _extra: IdleExtra = {}): string {
  if (style === "line") return "";
  const { time, date } = clock(now);
  return `<button type="button" class="isl-idle isl-clock" aria-label="${attr(`Open the island. ${time}, ${date}`)}"><span class="isl-time">${esc(time)}</span><span class="isl-sep" aria-hidden="true"> · </span><span class="isl-date">${esc(date)}</span></button>`;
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
  const title = media.title ?? "";
  const label = media.artist ? `${title} · ${media.artist}` : title;
  return `<div class="isl-live" role="status" aria-label="${attr(`Playing ${title}`)}" title="${attr(label)}">${artHtml}<b><span class="hl">${esc(title)}</span></b><span class="cb isl-bars" aria-hidden="true"><i></i><i></i><i></i><i></i></span></div>`;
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
  const colour = kind === "battery" ? "var(--ink-ok)" : "var(--ink-pFg)";
  const icon = `<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style="flex:0 0 auto;color:${colour}">${POPUP_ICONS[kind]}</svg>`;
  const level = popup.progress !== null ? " has-level" : " info";
  return `<div class="isl-popup${level}" role="status" aria-label="${attr(`${popup.label} ${popup.value}`)}">${icon}<span class="isl-pop-label" title="${attr(popup.label)}">${esc(popup.label)}</span>${bar}<span class="isl-pop-value">${esc(popup.value)}</span></div>`;
}

function tabStrip(active: Tab, shown: readonly Tab[]): string {
  const list = TABS.filter((tab) => shown.includes(tab.name));
  const index = Math.max(0, list.findIndex((tab) => tab.name === active));
  const n = Math.max(1, list.length);
  const buttons = list
    .map((tab) => `<button type="button" role="tab" aria-selected="${tab.name === active}" class="isl-tab${tab.name === active ? " on" : ""}" data-act="tab:${tab.name}" data-hl title="${tab.label}">${tab.name === active ? `<span class="hl">${tab.label}</span>` : tab.label}</button>`)
    .join("");
  return `<div class="isl-tabs" role="tablist" aria-label="Island" style="grid-template-columns:repeat(${n},minmax(0,1fr))"><span class="isl-thumb" aria-hidden="true" style="left:calc(3px + ${index} * (100% - 6px) / ${n});width:calc((100% - 6px) / ${n})"></span>${buttons}</div>`;
}

/** The master volume as the player shows it; null until it has been read. */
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
  return `<span class="isl-audio-chip" title="${attr(output)}">${icon}<span class="isl-audio-text">${esc(output)}</span></span>`;
}

function listeningLine(style?: ListenStyle, output?: string): string {
  const line = listenLine(style);
  const word = style === "always" ? "listening" : "Listening";
  const at = style === "hold" ? -1 : line.indexOf(word);
  const text = at < 0 ? esc(line) : `${esc(line.slice(0, at))}<span class="hl">${esc(word)}</span>${esc(line.slice(at + word.length))}`;
  return `<div class="isl-now-line"><span class="cb isl-bars" aria-hidden="true" style="height:12px"><i></i><i></i><i></i></span><span class="isl-now-text">${text}</span>${audioChip(output)}</div>`;
}

/** A steady hue per track title for the fallback note tile. */
function hue(name: string): number {
  let h = 0;
  for (const c of name) h = (h * 31 + (c.codePointAt(0) ?? 0)) % 360;
  return h;
}

/** The speaker with as many waves as the level, or crossed out when muted (0..1). */
function volumeIcon(level: number, muted: boolean, size = 15): string {
  if (muted || level <= 0) return svg(`${SPEAKER}<path d="m16 9.5 5 5M21 9.5l-5 5"/>`, size, 1.8);
  return svg(`${SPEAKER}${WAVES.slice(0, level < 0.34 ? 1 : level < 0.67 ? 2 : 3).join("")}`, size, 1.8);
}

function volumeBar(volume: VolumeState | null): string {
  if (!volume) return "";
  const level = volume.muted ? 0 : Math.min(1, Math.max(0, volume.percent / 100));
  const percent = Math.round(level * 100);
  const label = volume.muted ? "Muted" : `${percent}%`;
  return (
    `<span class="isl-vol" data-slider="volume" role="slider" aria-label="Volume" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${percent}" aria-valuetext="${attr(label)}" title="Volume ${attr(label)}">` +
    `${volumeIcon(level, volume.muted)}<span class="isl-vol-track"><i style="width:${percent}%"></i></span></span>`
  );
}

/** Cover art: the track's own picture when Windows has one, else a tinted note tile. */
function trackArt(cover: string | null, title: string): string {
  if (cover) return `<span class="isl-cover-glow" style="background-image:url('${attr(cover)}')" aria-hidden="true"></span><span class="isl-cover has-cover" style="background-image:url('${attr(cover)}')" aria-hidden="true"></span>`;
  return `<span class="isl-cover" style="--h:${hue(title)}" aria-hidden="true">${svg(NOTE, 28, 1.8)}</span>`;
}

/** While dragged the bar sits where the pointer is; otherwise it runs on its own between refreshes from the current place. */
function seekFill(percent: number, position: number | null, media: MediaWidgetState, seek: number | null, nowMs: number): string {
  if (seek !== null || position === null) return `<i style="width:${percent.toFixed(2)}%"></i>`;
  const state = `width:${percent.toFixed(2)}%;--isl-seek-ms:${Math.max(0, Math.round(media.durationMs ?? 0))}ms;--isl-seek-at:-${Math.round(Math.max(0, position))}ms;--isl-seek-run:${media.playing ? "running" : "paused"};--isl-wave-at:-${Math.round(nowMs % 1000)}ms`;
  return `<i style="${state}"></i>`;
}

function nowBody(media: MediaWidgetState, cover: string | null, now: Date, volume: VolumeState | null, seek: number | null, input: OpenInput): string {
  const configuredListen = input.configuredListen ?? input.listeningStyle;
  const startListening = showStartListening(configuredListen, Boolean(input.listeningStopped));
  const top = startListening
    ? `<div class="isl-now-line"><span class="isl-now-text">Listening stopped</span></div>`
    : listeningLine(input.listeningStyle, input.audioOutput);
  const micPaused = Boolean(input.micPaused);
  const pauseBarsIcon = svg('<path d="M7 5h3v14H7zM14 5h3v14h-3z" fill="currentColor" stroke="none"></path>', 15, 1.9);
  const playIcon = svg('<path d="M8 5v14l11-7z" fill="currentColor" stroke="none"></path>', 15, 1.9);
  const stopListeningIcon = svg('<path d="M6 6l12 12M18 6L6 18"></path>', 15, 2.2);
  const askRow = startListening
    ? `<div class="isl-ask-row">` +
      `<button type="button" class="isl-ask-btn cbtn" data-hl data-act="ask" aria-label="Ask Charlie"><span>Ask Charlie</span><svg class="isl-ask-arrow" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12h13M13 7l5 5-5 5"/></svg></button>` +
      `<button type="button" class="isl-start-btn cbtn" data-act="listening-start" aria-label="Start Charlie listening" title="Start Charlie listening"><span>Start listening</span></button>` +
      `</div>`
    : `<div class="isl-ask-row">` +
      `<button type="button" class="isl-ask-btn cbtn" data-hl data-act="ask" aria-label="Ask Charlie"><span>Ask Charlie</span><svg class="isl-ask-arrow" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12h13M13 7l5 5-5 5"/></svg></button>` +
      `<button type="button" class="isl-mic-btn cbtn${micPaused ? " on" : ""}" data-act="listen-mute" aria-pressed="${micPaused}" aria-label="${micPaused ? "Resume the microphone" : "Pause the microphone"}" title="${micPaused ? "Resume the microphone" : "Pause the microphone"}">${svg(micPaused ? MIC_OFF : MIC_ON, 17, 1.9)}</button>` +
      `<button type="button" class="isl-screen-btn cbtn" data-act="screen-pause" aria-label="Pause screen sharing" title="Pause screen sharing">${svg(SCREEN, 17, 1.9)}</button>` +
      `<button type="button" class="isl-stop-btn cbtn" data-act="live-quiet-toggle" aria-label="${micPaused ? "Resume listening" : "Pause listening"}" title="${micPaused ? "Resume listening" : "Pause listening"}">${micPaused ? playIcon : pauseBarsIcon}</button>` +
      `<button type="button" class="isl-kill-btn cbtn" data-act="listening-stop" aria-label="Stop listening" title="Stop listening">${stopListeningIcon}</button>` +
      `</div>`;
  if (!media.available || !media.title) {
    const { time, date } = clock(now);
    return (
      top +
      `<div class="isl-media-card isl-nothing"><div class="isl-idle-now"><span class="isl-disc" aria-hidden="true"><i></i></span><span class="isl-track isl-idle-text"><b>Nothing playing</b><span>${esc(time)} · ${esc(date)}</span></span></div></div>` +
      askRow
    );
  }
  const title = media.title;
  const artist = media.artist?.trim() ?? "";
  const source = sourceName(media.sourceApp);
  const played = playbackPosition(media.positionMs, media.durationMs, media.playing, media.fetchedAtMs, now.getTime());
  const duration = media.durationMs && media.durationMs > 0 ? media.durationMs : 0;
  const position = seek !== null && duration ? seek * duration : played;
  const hasTimeline = duration > 0 && position !== null;
  const percent = hasTimeline ? Math.min(100, Math.max(0, ((position ?? 0) / duration) * 100)) : 0;
  const playing = Boolean(media.playing);
  const meta =
    artist || source
      ? `<span class="isl-meta">` +
        (artist ? `<span class="isl-artist" title="${attr(artist)}">${esc(artist)}</span>` : "") +
        (artist && source ? `<span class="isl-dot" aria-hidden="true">·</span>` : "") +
        (source ? `<span class="isl-source" title="${attr(media.sourceApp ?? source)}">${esc(source)}</span>` : "") +
        `</span>`
      : `<span class="isl-meta" aria-hidden="true"></span>`;
  const coverWrap =
    `<span class="isl-cover-wrap">${trackArt(cover, title)}` +
    (playing ? `<span class="isl-cover-bars" aria-hidden="true"><i></i><i></i><i></i><i></i></span>` : "") +
    `</span>`;
  const toggle = playing
    ? `<button type="button" class="isl-play cbtn" data-hl data-act="media-pause" aria-label="Pause" title="Pause">${MEDIA_ICONS.pause}</button>`
    : `<button type="button" class="isl-play cbtn" data-hl data-act="media-play" aria-label="Play" title="Play">${MEDIA_ICONS.play}</button>`;
  const controls =
    `<span class="isl-controls" role="group" aria-label="Playback controls">` +
    `<button type="button" class="isl-skip cbtn" data-hl data-act="media-previous" aria-label="Previous track" title="Previous track">${MEDIA_ICONS.previous}</button>` +
    toggle +
    `<button type="button" class="isl-skip cbtn" data-hl data-act="media-next" aria-label="Next track" title="Next track">${MEDIA_ICONS.next}</button>` +
    `</span>`;
  const seekHtml =
    duration > 0
      ? `<div class="isl-seek${playing && seek === null && hasTimeline ? " wave" : ""}${seek !== null ? " held" : ""}" data-slider="seek" role="slider" aria-label="Playback position" aria-orientation="horizontal" aria-valuemin="0" aria-valuemax="${Math.round(duration / 1000)}" aria-valuenow="${Math.round((position ?? 0) / 1000)}" aria-valuetext="${attr(`${mmss(position ?? 0)} of ${mmss(duration)}`)}" title="Drag to seek">${seekFill(percent, position, media, seek, now.getTime())}</div>`
      : "";
  const footer =
    hasTimeline || volume
      ? `<div class="isl-times"><small>${hasTimeline ? esc(mmss(position ?? 0)) : ""}</small>${volumeBar(volume)}<small class="isl-remaining">${hasTimeline ? esc(`-${mmss(Math.max(0, duration - (position ?? 0)))}`) : ""}</small></div>`
      : "";
  return (
    top +
    `<div class="isl-media-card isl-player-card">` +
    `<div class="isl-player${playing ? "" : " paused"}">` +
    coverWrap +
    `<span class="isl-track"><span class="isl-title" title="${attr(title)}"><b>${esc(title)}</b></span>${meta}</span>` +
    controls +
    `</div>` +
    seekHtml +
    footer +
    `</div>` +
    askRow
  );
}

const empty = (text: string) => `<div class="isl-empty">${esc(text)}</div>`;

function appColour(name: string): string {
  if (APP_COLOURS[name]) return APP_COLOURS[name];
  let h = 0;
  for (const c of name) h = (h * 31 + (c.codePointAt(0) ?? 0)) % 360;
  return `hsl(${h} 58% 32%)`;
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
function ago(thenMs: number, nowMs: number): string {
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
      const body = clip.kind === "image" && clip.preview ? `<img src="${attr(clip.preview)}" alt="">` : `<span class="${/^(https?:|cargo |npm |pnpm |git )/.test(text) ? "mono" : ""}" title="${attr(text)}">${esc(text)}</span>`;
      return `<div class="isl-clip${clip.kind === "image" ? " image" : ""}"><span class="isl-clip-main">${body}<small>${ago(clip.atMs, now.getTime())}</small></span><button type="button" class="isl-clip-copy cbtn" data-hl data-act="clip:${clip.id}" aria-label="Copy again" title="Copy again">${svg(COPY, 14, 1.9)}</button></div>`;
    })
    .join("");
  return `<div class="isl-clips">${rows}<p class="isl-clip-hint">Copy something and it shows here.</p></div>`;
}

const percentOf = (value: number, total: number) => (total > 0 ? Math.min(100, Math.max(0, (value / total) * 100)) : 0);

const gb = (mb: number) => (mb / 1024).toFixed(1);

/** A filled line graph of the readings, newest at the right edge, scaled to `max`. */
function graph(metric: string, values: readonly number[], max: number): string {
  const { start, points } = graphPoints(values, max);
  const shape = values.length < 2 ? "" : `<polygon points="${start.toFixed(2)},40 ${points} 100,40"/><polyline points="${points}" vector-effect="non-scaling-stroke"/>`;
  return `<div class="isl-graph" data-graph="${metric}"><svg viewBox="0 0 100 40" preserveAspectRatio="none">${shape}</svg></div>`;
}

/** Busy at 60 %, very busy at 85 % (pure). */
const heat = (percent: number) => (percent >= 85 ? " hot" : percent >= 60 ? " warm" : "");

/** The busiest apps' rows: name, memory and CPU share. */
function topAppsRows(apps: readonly TopApp[]): string {
  return apps
    .map((app) => {
      const ram = app.ramMb >= 1024 ? `${(app.ramMb / 1024).toFixed(1)} GB` : `${Math.round(app.ramMb)} MB`;
      return `<li><span class="isl-top-name"><em title="${attr(app.name)}">${esc(app.name)}</em><small>${ram}</small></span><b>${Math.round(app.cpu)}%</b></li>`;
    })
    .join("");
}

/** Task Manager in small: CPU, GPU, memory, disk and network with their recent history, and the busiest apps. */
function tasksBody(t: TaskSnapshot | null, h: PerfHistory, scale?: PerfScale): string {
  if (!t) return empty("Reading…");
  const ram = h.ram.at(-1) ?? percentOf(t.ramUsedMb, t.ramTotalMb);
  const netTotal = t.netDownBps + t.netUpBps;
  const card = (metric: string, name: string, value: string, detail: string, values: readonly number[], max: number, hot = "") =>
    `<div class="isl-perf ${metric}${hot}"><div class="isl-perf-head"><b>${name}</b><span>${esc(value)}</span></div>` +
    `<span class="isl-perf-detail">${esc(detail)}</span>${graph(metric, values, max)}</div>`;
  const top = t.top.length ? `<div class="isl-perf top"><div class="isl-perf-head"><b>Top apps</b></div><ul class="isl-top">${topAppsRows(t.top.slice(0, 3))}</ul></div>` : "";
  return (
    `<div class="isl-perfs">` +
    card("cpu", "CPU", `${Math.round(t.cpu)}%`, `${t.processes} processes`, h.cpu, 100, heat(t.cpu)) +
    card("gpu", "GPU", t.gpu === null ? "—" : `${Math.round(t.gpu)}%`, t.gpu === null ? "No reading yet" : `Busiest engine${t.gpuEngine ? `: ${t.gpuEngine}` : ""}`, h.gpu, 100, heat(t.gpu ?? 0)) +
    card("ram", "Memory", `${Math.round(ram)}%`, `${gb(t.ramUsedMb)} of ${gb(t.ramTotalMb)} GB`, h.ram, 100, heat(ram)) +
    card("disk", "Disk", rate(t.diskBps), "Read and write", h.disk, scale?.disk ?? Math.max(256 * 1024, ...h.disk) * 1.15) +
    card("net", "Network", rate(netTotal), `↓ ${rate(t.netDownBps)}  ↑ ${rate(t.netUpBps)}`, h.net, scale?.net ?? Math.max(256 * 1024, ...h.net) * 1.15) +
    top +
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
  /** Held auto-scale ceilings; kept for older callers. */
  perfScale?: PerfScale;
  volume: VolumeState | null;
  /** The seek bar while it is dragged (0..1), else null. */
  seek: number | null;
  now: Date;
  expanded?: boolean;
  listeningStyle?: ListenStyle;
  /** Configured listening style in Settings; the Start button uses this. */
  configuredListen?: ListenStyle;
  listeningStopped?: boolean;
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

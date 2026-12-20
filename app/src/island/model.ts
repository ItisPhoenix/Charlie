import type { ForegroundState, TaskSnapshot } from "./bridge";
import type { ClosedStyle, ListenStyle } from "../notch/model";

/** The island's tabs, in strip order. */
export const TABS = [
  { name: "now", label: "Now" },
  { name: "dock", label: "Dock" },
  { name: "shelf", label: "Shelf" },
  { name: "clip", label: "Clipboard" },
  { name: "tasks", label: "Tasks" },
] as const;

export type Tab = (typeof TABS)[number]["name"];

/** Tabs the owner can switch off; Now is always there. */
export const OPTIONAL_TABS = ["dock", "shelf", "clip", "tasks"] as const;

/** The tabs shown, in strip order (pure). */
export function enabledTabs(optional: readonly string[]): Tab[] {
  return TABS.flatMap(({ name }) => (name === "now" || optional.includes(name) ? [name] : []));
}

/** System changes that can drop a popup from the island, in Settings order. */
export const POPUP_KINDS = ["volume", "brightness", "audio-device", "caps-lock", "mic", "battery", "wifi"] as const;
export type PopupKind = (typeof POPUP_KINDS)[number];

/** Each side of the window reserved for the curved shoulders that blend the hanging notch into the top edge. */
export const SHOULDER = 20;

/** What the closed island shows while nothing else owns it. */
export type IdleStyle = ClosedStyle;

/** What the island is showing, most important first. */
export type Mode = "hidden" | "scene" | "popup" | "open" | "live" | "idle";

/** Each side of a thin closed form reserves a smaller shoulder (matches --sh in island.css). */
const THIN_SHOULDER = 10;

/** Shoulder width per side for an island mode and idle style; mirrors the --sh selectors in island.css. */
export function shoulderFor(mode: Mode, idle: IdleStyle): number {
  return mode === "idle" && idle === "line" ? THIN_SHOULDER : SHOULDER;
}

/** Whether the open Now tab shows Start listening (configured always/wake and the user stopped it). */
export function showStartListening(listen: ListenStyle | undefined, stopped: boolean): boolean {
  return Boolean(stopped) && (listen === "always" || listen === "wake");
}

export interface Size {
  width: number;
  height: number;
}

const IDLE_SIZES: Record<IdleStyle, Size> = { clock: { width: 176, height: 36 }, line: { width: 112, height: 6 } };
/** Music playing while closed: art, title and bars. */
const LIVE_SIZE: Size = { width: 300, height: 36 };
/** A popup with a level bar (volume, brightness, charging) and one without. */
const LEVEL_SIZE: Size = { width: 236, height: 40 };
const POPUP_SIZE: Size = { width: 316, height: 48 };
/** The closed island is at least this tall for hover, even as a line. */
export const MIN_HIT_HEIGHT = 12;
export const OPEN_WIDTH = 480;
export const OPEN_WIDTH_EXPANDED = 560;
/** Open island heights per tab, from the Ink layout tokens. */
export const OPEN_HEIGHT: Record<Tab, number> = { now: 240, dock: 248, shelf: 308, clip: 308, tasks: 416 };
export const OPEN_HEIGHT_EXPANDED: Record<Tab, number> = { now: 332, dock: 332, shelf: 392, clip: 392, tasks: 488 };

/** How long a shelf drop keeps the island open. */
export const TASK_POLL_MS = 2000;
const SHELF_MAX = 10;

interface ModeInput {
  foreground: ForegroundState;
  decisionPending: boolean;
  /** An assistant scene (captions, a decision, a timer…) owns the island. */
  scene: boolean;
  popup: boolean;
  hover: boolean;
  visible: boolean;
  /** Music is playing. */
  live: boolean;
}

/** Fullscreen apps hide the island unless a decision waits. */
export function pickMode(input: ModeInput): Mode {
  if (!input.visible && !input.scene) return "hidden";
  if (input.foreground === "fullscreen" && !input.decisionPending) return "hidden";
  if (input.scene) return "scene";
  if (input.hover) return "open";
  if (input.popup) return "popup";
  if (input.live) return "live";
  return "idle";
}

export interface SizeInput {
  tab: Tab;
  viewportWidth: number;
  scene: Size | null;
  idle: IdleStyle;
  /** The popup has a level bar. */
  level: boolean;
  /** The open panel is expanded to a little wider, roomier view (showing the player larger when media plays). */
  expanded?: boolean;
}

/** The open island's height from its measured content, rounded up and capped to the room; the tab height stays as a fallback when no layout is available (pure). */
export function fitOpenHeight(measured: number, fallback: number, max = Number.POSITIVE_INFINITY): number {
  if (!Number.isFinite(measured) || measured <= 0) return fallback;
  const ceiling = Number.isFinite(max) && max > 0 ? Math.max(1, Math.floor(max)) : Number.POSITIVE_INFINITY;
  return Math.min(Math.max(1, Math.ceil(measured)), ceiling);
}

/** Width and height of the island in a mode (pure). */
export function sizeFor(mode: Mode, { tab, viewportWidth, scene, idle, level, expanded = false }: SizeInput): Size {
  const room = Math.max(160, viewportWidth - 16);
  switch (mode) {
    case "open": {
      const width = expanded ? OPEN_WIDTH_EXPANDED : OPEN_WIDTH;
      return { width: Math.min(width, room), height: expanded ? OPEN_HEIGHT_EXPANDED[tab] : OPEN_HEIGHT[tab] };
    }
    case "scene":
      return scene ? { width: Math.min(scene.width, room), height: scene.height } : IDLE_SIZES[idle];
    case "popup": {
      const popup = level ? LEVEL_SIZE : POPUP_SIZE;
      return { width: Math.min(popup.width, room), height: popup.height };
    }
    case "live":
      return LIVE_SIZE;
    default:
      return IDLE_SIZES[idle];
  }
}

/** How many readings each performance graph keeps (two seconds apart). */
const PERF_SAMPLES = 40;

export interface PerfHistory {
  cpu: number[];
  gpu: number[];
  ram: number[];
  disk: number[];
  net: number[];
}

export const emptyHistory = (): PerfHistory => ({ cpu: [], gpu: [], ram: [], disk: [], net: [] });

/** Horizontal distance between readings on the 0..100 graph scale. */
const GRAPH_STEP = 100 / (PERF_SAMPLES - 1);

/** Points on the 0..100 by 0..40 graph canvas, newest at the right edge (pure). */
export function graphPoints(values: readonly number[], max: number): { start: number; points: string; lastY: number } {
  const safeMax = Math.max(1e-9, max);
  const y = (v: number) => 40 - Math.min(1, Math.max(0, v) / safeMax) * 36;
  const start = 100 - (values.length - 1) * GRAPH_STEP;
  const points = values.map((v, i) => `${(start + i * GRAPH_STEP).toFixed(2)},${y(v).toFixed(2)}`).join(" ");
  return { start, points, lastY: y(values.at(-1) ?? 0) };
}

/** Auto-scaled graphs (disk/network) hold their ceiling instead of re-scaling on every sample, so old points do not bounce. */
export interface PerfScale {
  disk: number;
  net: number;
}

const PERF_BASELINE = 256 * 1024 * 1.15;

export const emptyPerfScale = (): PerfScale => ({ disk: PERF_BASELINE, net: PERF_BASELINE });

/** Grows at once to fit a spike, then decays slowly once traffic falls (pure). */
export function nextPerfScale(scale: PerfScale, h: PerfHistory): PerfScale {
  const grow = (current: number, values: readonly number[]) => {
    const target = Math.max(PERF_BASELINE, ...values.map((v) => (Number.isFinite(v) ? Math.max(0, v) : 0))) * 1.15;
    return target > current ? target : Math.max(PERF_BASELINE, current * 0.98);
  };
  return { disk: grow(scale.disk, h.disk), net: grow(scale.net, h.net) };
}

/** The graphs after one more reading, oldest dropped past PERF_SAMPLES (pure). */
export function addSample(history: PerfHistory, t: TaskSnapshot): PerfHistory {
  const push = (list: number[], value: number) => [...list, Number.isFinite(value) ? Math.max(0, value) : 0].slice(-PERF_SAMPLES);
  return {
    cpu: push(history.cpu, t.cpu),
    gpu: push(history.gpu, t.gpu ?? 0),
    ram: push(history.ram, t.ramTotalMb ? (t.ramUsedMb / t.ramTotalMb) * 100 : 0),
    disk: push(history.disk, t.diskBps),
    net: push(history.net, t.netDownBps + t.netUpBps),
  };
}

/** Bytes per second as Task Manager writes it: KB/s up to 1000, then MB/s (pure). */
export function rate(bps: number): string {
  const kb = bps / 1024;
  return kb < 1000 ? `${Math.round(kb)} KB/s` : `${(kb / 1024).toFixed(1)} MB/s`;
}

/** The shelf after files are dropped: newest first, repeats move to the front, at most ten (pure). */
export function addToShelf(shelf: readonly string[], paths: readonly string[]): string[] {
  const added = paths.filter((path, index) => path && paths.indexOf(path) === index);
  return [...added, ...shelf.filter((path) => !added.includes(path))].slice(0, SHELF_MAX);
}

export function fileName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
}

/** A short, human name from Windows' source app id for the playing session (`…!Spotify`, `…ZuneMusic…`), or null (pure). */
export function sourceName(raw?: string | null): string | null {
  const value = raw?.trim();
  if (!value) return null;
  const [packageId = value, appId = ""] = value.split("!");
  const tail = appId.trim().toLowerCase() === "app" ? packageId : appId || packageId;
  const file = tail.split(/[\\/]/).filter(Boolean).at(-1) ?? tail;
  const app = file.replace(/\.exe$/i, "").replace(/_[a-z0-9]{6,}$/i, "").replace(/^Microsoft\./i, "");
  const last = app.split(".").filter(Boolean).at(-1) ?? app;
  if (!last) return null;
  let label = last;
  if (!/^i[A-Z]/.test(label)) label = label.replaceAll(/([A-Z]+)([A-Z][a-z])/g, "$1 $2").replaceAll(/([a-z0-9])([A-Z])/g, "$1 $2");
  if (/^[a-z]/.test(label) && !/^i[A-Z]/.test(label)) label = `${label[0]?.toUpperCase() ?? ""}${label.slice(1)}`;
  return label.trim() || null;
}

/** The line Charlie hears for a drop: file names only, never paths (pure). */
export function dropAnnouncement(paths: readonly string[]): string {
  const names = paths.slice(0, 3).map((path) => fileName(path).slice(0, 24));
  const more = paths.length > 3 ? ` and ${paths.length - 3} more` : "";
  return `[Owner dropped files on Charlie: ${names.join(", ")}${more}] Ask the owner, in one short line, what to do with them.`;
}

export interface Popup {
  label: string;
  value: string;
  /** 0..1 for a level bar; null when the popup has none. */
  progress: number | null;
}

const MIC_LABELS: Record<string, string> = { muted: "Muted", ptt: "Push to talk", wake: "Wake word", continuous: "Always listening" };

/** The popup a system change shows, or null when the value is not usable (pure). */
export function popupFor(kind: string, value: unknown): Popup | null {
  switch (kind) {
    case "volume": {
      const v = value as { percent?: number; muted?: boolean } | null;
      if (typeof v?.percent !== "number") return null;
      return v.muted ? { label: "Volume", value: "Muted", progress: 0 } : { label: "Volume", value: `${v.percent}%`, progress: v.percent / 100 };
    }
    case "brightness":
      return typeof value === "number" ? { label: "Brightness", value: `${value}%`, progress: value / 100 } : null;
    case "audio-device":
      return typeof value === "string" ? { label: value, value: "Output", progress: null } : null;
    case "caps-lock":
      return typeof value === "boolean" ? { label: "Caps Lock", value: value ? "On" : "Off", progress: null } : null;
    case "mic":
      return typeof value === "string" && MIC_LABELS[value] ? { label: "Microphone", value: MIC_LABELS[value], progress: null } : null;
    case "battery": {
      const v = value as { percent?: number; charging?: boolean } | null;
      if (typeof v?.percent !== "number") return null;
      return { label: v.charging ? "Charging" : "Battery", value: `${Math.round(v.percent)}%`, progress: v.percent / 100 };
    }
    case "wifi": {
      const v = value as { connected?: boolean; name?: string | null } | null;
      if (typeof v?.connected !== "boolean") return null;
      return { label: "Wi-Fi", value: v.connected ? v.name || "Connected" : "Disconnected", progress: null };
    }
    default:
      return null;
  }
}

/** Where playback is now: the last reading plus the time since, capped at the end (pure). */
export function playbackPosition(positionMs: number | null, durationMs: number | null, playing: boolean | null, fetchedAtMs: number | undefined, nowMs: number): number | null {
  if (positionMs === null || !durationMs) return null;
  const since = playing && fetchedAtMs !== undefined ? Math.max(0, nowMs - fetchedAtMs) : 0;
  return Math.min(durationMs, positionMs + since);
}

export function clock(now: Date): { time: string; date: string } {
  return {
    time: new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" }).format(now),
    date: new Intl.DateTimeFormat(undefined, { weekday: "short", day: "numeric", month: "short" }).format(now),
  };
}

/** The closed island's centered clock line, e.g. "10:24 · Sat 20 Dec" (12/24 hour follows the OS/Intl). */
export function clockText(now: Date): string {
  const { time, date } = clock(now);
  return `${time} · ${date}`;
}

export function mmss(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
}

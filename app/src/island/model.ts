import type { ForegroundState, TaskSnapshot } from "./bridge";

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

/** The closed island joins the top edge like a laptop notch; the open cards float this far below it. */
export const FLOAT_GAP = 8;

/** What the closed island shows while nothing else owns it. */
export type IdleStyle = "clock" | "pill" | "line";

/** What the island is showing, most important first. */
export type Mode = "hidden" | "scene" | "popup" | "open" | "live" | "idle";

export interface Size {
  width: number;
  height: number;
}

const IDLE_SIZES: Record<IdleStyle, Size> = { clock: { width: 168, height: 32 }, pill: { width: 84, height: 20 }, line: { width: 110, height: 6 } };
/** Music playing while closed: art, title and bars. */
export const LIVE_SIZE: Size = { width: 196, height: 32 };
/** A popup with a level bar (volume, brightness) and one without. */
export const LEVEL_SIZE: Size = { width: 220, height: 36 };
export const POPUP_SIZE: Size = { width: 300, height: 48 };
/** The closed island is at least this tall for hover, even as a line. */
export const MIN_HIT_HEIGHT = 12;
export const OPEN_WIDTH = 460;
const OPEN_HEIGHT: Record<Tab, number> = { now: 196, dock: 206, shelf: 260, clip: 260, tasks: 300 };

/** How long a shelf drop keeps the island open. */
export const ANNOUNCE_MS = 4000;
export const TASK_POLL_MS = 2000;
export const SHELF_MAX = 10;

export interface ModeInput {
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
}

/** Width and height of the island in a mode (pure). */
export function sizeFor(mode: Mode, { tab, viewportWidth, scene, idle, level }: SizeInput): Size {
  const room = Math.max(160, viewportWidth - 16);
  switch (mode) {
    case "open":
      return { width: Math.min(OPEN_WIDTH, room), height: OPEN_HEIGHT[tab] };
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
export const PERF_SAMPLES = 40;

export interface PerfHistory {
  cpu: number[];
  gpu: number[];
  ram: number[];
  disk: number[];
  net: number[];
}

export const emptyHistory = (): PerfHistory => ({ cpu: [], gpu: [], ram: [], disk: [], net: [] });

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

export function mmss(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
}

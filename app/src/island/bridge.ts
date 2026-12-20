import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface TaskSnapshot {
  cpu: number;
  ramUsedMb: number;
  ramTotalMb: number;
  /** Bytes per second since the last snapshot. */
  diskBps: number;
  netDownBps: number;
  netUpBps: number;
  processes: number;
  uptimeS: number;
  /** Busiest GPU engine type, 0-100; null when Windows has no GPU counters (or on the first reading). */
  gpu: number | null;
  /** Optional plain labels supplied by previews; Windows reports the percentage only. */
  gpuEngine?: string;
  diskPercent?: number;
  netPercent?: number;
  /** The three apps using the most CPU, then memory. */
  top: TopApp[];
}

export interface TopApp {
  name: string;
  /** Share of the whole CPU, 0-100. */
  cpu: number;
  ramMb: number;
  /** The app's own icon as a data URL. */
  icon: string | null;
}

export interface SystemChange {
  kind: "volume" | "audio-device" | "caps-lock" | "brightness" | "mic" | "battery" | "wifi";
  value: unknown;
}

export interface ClipEntry {
  id: number;
  kind: "text" | "image";
  text: string | null;
  /** A small PNG data URL for an image copy. */
  preview: string | null;
  atMs: number;
}

interface Meeting {
  title: string;
  startMs: number;
  endMs: number;
  location: string | null;
}

export type ForegroundState = "normal" | "maximized" | "fullscreen";

export interface MediaWidgetState {
  available: boolean;
  title: string | null;
  artist: string | null;
  playing: boolean | null;
  positionMs: number | null;
  durationMs: number | null;
  /** Windows' source app user-model id for the session (`…!Spotify`), when the OS reports one. */
  sourceApp?: string | null;
  fetchedAtMs?: number;
}

/** The island's native calls, ported from Charlie Buddy's bridge; each is gated to the island window in Rust. */
export const islandBridge = {
  dockGet: () => invoke<string[]>("dock_get"),
  dockIcons: () => invoke<Array<string | null>>("dock_icons"),
  dockLaunch: (name: string) => invoke<void>("dock_launch", { name }),
  taskSnapshot: () => invoke<TaskSnapshot>("task_snapshot"),
  mediaState: () => invoke<MediaWidgetState>("media_state"),
  mediaControl: (action: string) => invoke<MediaWidgetState>("media_control", { action }),
  mediaThumbnail: () => invoke<string | null>("media_thumbnail"),
  mediaSeek: (positionMs: number) => invoke<void>("media_seek", { positionMs }),
  volumeLevel: (percent: number | null) => invoke<{ percent: number; muted: boolean } | null>("volume_level", { percent }),
  clipboardHistory: () => invoke<ClipEntry[]>("clipboard_history"),
  clipboardRestore: (id: number) => invoke<void>("clipboard_restore", { id }),
  onClipboardChange(handler: () => void): () => void {
    const stop = listen("island://clipboard-change", handler);
    return () => void stop.then((unlisten) => unlisten());
  },
  shelfOpen: (path: string) => invoke<void>("shelf_open", { path }),
  shelfReveal: (path: string) => invoke<void>("shelf_reveal", { path }),
  shelfCopyPath: (path: string) => invoke<void>("shelf_copy_path", { path }),
  shelfDragOut: (paths: string[]) => invoke<void>("shelf_drag_out", { paths }),
  // ponytail: Charlie has no calendar or Live mic yet; the island shows no meeting line and no mute button until they arrive.
  calendarNext: (): Promise<Meeting | null> => Promise.resolve(null),
  micMute: (): Promise<void> => Promise.resolve(),
};

export type IslandBridge = typeof islandBridge;

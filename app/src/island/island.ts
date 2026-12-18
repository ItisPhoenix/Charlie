import type { ClipEntry, ForegroundState, IslandBridge, Meeting, MediaWidgetState, SystemChange, TaskSnapshot } from "./bridge";
import {
  GRAPH_STEP,
  MIN_HIT_HEIGHT,
  SHOULDER,
  TASK_POLL_MS,
  addSample,
  addToShelf,
  graphPoints,
  mmss,
  rate,
  emptyHistory,
  emptyPerfScale,
  nextPerfScale,
  pickMode,
  popupFor,
  sizeFor,
  type IdleStyle,
  type Mode,
  type PerfHistory,
  type PerfScale,
  type PopupKind,
  type Popup,
  type Size,
  type Tab,
} from "./model";
import { idleView, liveView, meetingLine, openView, perfCardClass, popupView, topAppsRows, type PerfMetric, type VolumeState } from "./views";

/** An assistant scene (captions, a decision, a timer…) the island hosts when one owns it. */
export interface IslandScene {
  key: string;
  html: string;
  width: number;
  height: number;
}

export interface IslandInput {
  /** Width the island centres in; the screen, not this, limits how wide it may grow (Charlie's notch window follows the island). */
  viewportWidth: number;
  foreground: ForegroundState;
  decisionPending: boolean;
  /** A decision, a voice scene, or Charlie thinking or speaking owns the island; popups and the media announcement stay out. */
  busy: boolean;
  /** The configured notch behaviour allows the island on screen right now. */
  visible: boolean;
  dotColor: string;
  media: MediaWidgetState;
  scene: IslandScene | null;
  idle: IdleStyle;
  /** Tabs shown, Now first. */
  tabs: readonly Tab[];
  surface: "solid" | "glass";
  /** Fullscreen apps hide the island. */
  hideInFullscreen: boolean;
  openDelayMs: number;
  closeDelayMs: number;
  popupMs: number;
  /** System changes that show a popup. */
  popups: readonly PopupKind[];
  /** A running timer or focus session, shown on the closed island. */
  timer?: { remainingMs: number; paused: boolean } | null;
  /** The mic is listening, so the closed island offers a mute button. */
  micLive?: boolean;
  /** Settings → Island: keep the quiet, minimal pill while closed. Pointing at it still opens the island. */
  minimized?: boolean;
  /** Settings → Island: show the roomier player while media is active on the Now tab. */
  expandPlayer?: boolean;
  /** The listening line and audio output shown on the Now tab. */
  listeningStyle?: "hold" | "wake" | "always";
  audioOutput?: string;
  micPaused?: boolean;
  screenPaused?: boolean;
}

/** How often the next meeting is read from Windows Calendar. */
const MEETING_POLL_MS = 5 * 60_000;

/** Content fades: out fast as the shape changes, in once it has mostly grown. */
const FADE_OUT_MS = 90;
const FADE_IN_MS = 160;
const FADE_IN_DELAY_MS = 80;
const SLIDE_MS = 200;
/** Text that rises into place, one after another, when new content shows. */
const RISE = ".isl-idle b, .isl-live b, .isl-pop-label, .isl-popup b, .isl-header, .isl-tab, .isl-track b, .isl-track span, .isl-idle-text b, .isl-idle-text span, .isl-perf, .isl-key, .isl-file, .isl-head, .isl-ask";
const RISE_STEP_MS = 24;

/** Volume change per wheel notch, in percent. */
const WHEEL_VOLUME_STEP = 2;
const COUNT_MS = 600;
const COVER_RETRY_MS = [700, 1500, 3000, 6000];
const canAnimate = typeof Element !== "undefined" && typeof Element.prototype.animate === "function";
const prefersReducedMotion = (): boolean => typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

export interface IslandHost {
  bridge: Omit<IslandBridge, "mediaState" | "mediaControl">;
  /** Actions the island does not own: media buttons and the assistant scenes' own buttons. */
  onAction(action: string): void;
  /** A frame is needed (the island changed). */
  onChange(): void;
}

export interface IslandRect {
  x: number;
  width: number;
  height: number;
}

type Timer = ReturnType<typeof setTimeout>;

/**
 * The flat island at the top of the screen. It owns its look, size, hover,
 * popups, tabs (Now, Dock, Shelf, Tasks), the playing-music state and their data; the runtime feeds it
 * state each frame and routes the actions it does not own.
 */
export class Island {
  private readonly el: HTMLElement;
  /** One highlight that springs from the hovered item to the next. */
  private readonly hl: HTMLElement;
  private readonly box: HTMLElement;
  private shownTab: Tab | null = null;
  private hlTarget: Element | null = null;
  private input: IslandInput | null = null;
  private mode: Mode = "idle";
  private tab: Tab = "now";
  /** Opened by a click and stays open until the close cross is pressed. */
  private hover = false;
  private popup: Popup | null = null;
  private popupTimer: Timer | null = null;
  private announced = false;
  private dock: string[] = [];
  private shelf: string[] = [];
  private clips: ClipEntry[] = [];
  private meeting: Meeting | null = null;
  private meetingPoll: ReturnType<typeof setInterval> | null = null;
  private stopClips: (() => void) | null = null;
  /** A shelf file under a press: a release opens it, a drag carries it out. */
  private pressedFile: { path: string; x: number; y: number } | null = null;
  private tasks: TaskSnapshot | null = null;
  private history: PerfHistory = emptyHistory();
  private perfScale: PerfScale = emptyPerfScale();
  /** When the newest task sample arrived, and the cadence to slide the graphs over until the next one. */
  private perfUpdatedAt = 0;
  private perfInterval = TASK_POLL_MS;
  private taskRaf = 0;
  private taskShown: Record<PerfMetric, number | null> = { cpu: null, gpu: null, ram: null, disk: null, net: null };
  private dragging = false;
  private volume: VolumeState | null = null;
  /** A volume write is on its way; a newer level waits for it. */
  private volumeBusy = false;
  private volumeWanted: number | null = null;
  /** The seek or volume bar being dragged, with its place on screen. */
  private sliding: { kind: "seek" | "volume"; left: number; width: number } | null = null;
  private seek: number | null = null;
  /** Where a seek was sent and when, shown until the player reports the new place. */
  private seekTo: { ms: number; at: number } | null = null;
  private shownLevel: number | null = null;
  /** Pinned app name to its icon (a PNG data URL). */
  private icons: Record<string, string> = {};
  /** The playing track's cover art or video thumbnail, and the title it belongs to. */
  private cover: string | null = null;
  private coverFor: string | null = null;
  private taskPoll: Timer | null = null;
  private lastKey = "";
  private shownMode: Mode | null = null;
  private shownTitle: string | null = null;
  private lastSize: Size = { width: 0, height: 0 };

  constructor(parent: HTMLElement, private readonly host: IslandHost) {
    this.el = document.createElement("div");
    this.el.className = "island";
    this.hl = Object.assign(document.createElement("div"), { className: "isl-hl" });
    this.box = Object.assign(document.createElement("div"), { className: "isl-content" });
    this.el.append(this.hl, this.box);
    parent.append(this.el);
    this.stopClips = host.bridge.onClipboardChange(() => void this.loadClips());
    void this.loadMeeting();
    this.meetingPoll = setInterval(() => void this.loadMeeting(), MEETING_POLL_MS);
    // Sample tasks from launch so the Tasks tab opens with live numbers and history instead of "Reading…".
    void this.refreshTasks();
  }

  /** Collapses an open island: the close cross, or the Ask row handing off to the cursor chat. */
  close(): void {
    this.hover = false;
    this.announced = false;
    this.dragging = false;
    this.lastKey = "";
    this.host.onChange();
  }

  private async loadMeeting(): Promise<void> {
    this.meeting = await this.host.bridge.calendarNext().catch(() => null);
    this.lastKey = "";
  }

  /** Called every frame with the world's state; only touches the DOM when something changed. */
  update(input: IslandInput): void {
    this.input = input;
    this.noteMedia(input.media);
    if (!input.tabs.includes(this.tab)) this.tab = "now";
    const picked = pickMode({
      foreground: input.hideInFullscreen ? input.foreground : "normal",
      decisionPending: input.decisionPending,
      scene: input.scene !== null,
      popup: this.popup !== null,
      hover: this.hover || this.announced || this.dragging,
      visible: input.visible,
      live: Boolean(input.media.available && input.media.playing && input.media.title) && !input.busy,
    });
    const quiet = picked === "idle" || picked === "live";
    const next: Mode = input.minimized && quiet ? "mini" : picked;
    if (next !== this.mode) this.setMode(next);
    this.render();
  }

  /** Settings → Island can expand the player for media; it never changes the other tabs. */
  private expandsPlayer(input: IslandInput): boolean {
    return Boolean(input.expandPlayer) && this.tab === "now" && Boolean(input.media.available && input.media.title);
  }

  /** Where the island catches the pointer, or null while it is hidden; a thin line is still 12 px tall. */
  rect(): IslandRect | null {
    if (!this.input || this.mode === "hidden") return null;
    const { width, height } = this.lastSize;
    const frame = width + SHOULDER * 2;
    return { x: Math.round((this.input.viewportWidth - frame) / 2), width: Math.round(frame), height: Math.round(Math.max(MIN_HIT_HEIGHT, height)) };
  }

  private contains(x: number, y: number): boolean {
    const rect = this.rect();
    return rect !== null && x >= rect.x && x <= rect.x + rect.width && y >= 0 && y <= rect.height;
  }

  /**
   * Cursor position from the native stream. Hover opens after the pointer enters
   * and closes after it leaves (both delays are settings); an island that grows or
   * closes under a resting pointer does not open until the pointer leaves and comes back.
   */
  pointer(x: number, y: number): void {
    if (this.sliding) this.slide(x);
    const pressed = this.pressedFile;
    if (pressed && Math.hypot(x - pressed.x, y - pressed.y) > 6) {
      this.pressedFile = null;
      void this.host.bridge.shelfDragOut([pressed.path]).catch(() => undefined);
    }
    const inside = this.sliding !== null || this.contains(x, y);
    this.highlight(inside ? x : Number.NaN, y);
  }

  /** A press at a point: opens the closed island, or runs the button under it when already open. False when nothing was hit. */
  click(x: number, y: number): boolean {
    if (this.mode !== "open") {
      if (!(this.mode === "idle" || this.mode === "live" || this.mode === "popup" || this.mode === "mini")) return false;
      if (!this.contains(x, y)) return false;
      this.hover = true;
      this.announced = false;
      this.lastKey = "";
      this.host.onChange();
      return true;
    }
    const under = document.elementsFromPoint(x, y);
    const slider = under.map((element) => element.closest<HTMLElement>("[data-slider]")).find((element) => element && this.el.contains(element));
    if (slider) {
      const box = slider.getBoundingClientRect();
      const track = slider.querySelector<HTMLElement>(".isl-vol-track")?.getBoundingClientRect() ?? box;
      this.sliding = { kind: slider.dataset.slider === "volume" ? "volume" : "seek", left: track.left, width: Math.max(1, track.width) };
      this.slide(x);
      return true;
    }
    const button = under
      .map((element) => element.closest<HTMLElement>("[data-act],[data-ap-action]"))
      .find((element) => element && this.el.contains(element) && !element.hasAttribute("disabled"));
    const action = button?.dataset.act ?? button?.dataset.apAction;
    if (!action || !button) return false;
    if (action.startsWith("shelf-open:")) {
      const path = this.shelf[Number(action.slice(11))];
      if (path) this.pressedFile = { path, x, y };
      return true;
    }
    this.act(action);
    return true;
  }

  /** The press ends: a dragged seek bar jumps the track there. */
  release(): void {
    const pressed = this.pressedFile;
    this.pressedFile = null;
    if (pressed) void this.host.bridge.shelfOpen(pressed.path).catch(() => undefined);
    const sliding = this.sliding;
    this.sliding = null;
    if (sliding?.kind !== "seek" || this.seek === null) return;
    const duration = this.input?.media.durationMs;
    if (duration) {
      const ms = Math.round(this.seek * duration);
      this.seekTo = { ms, at: Date.now() };
      void this.host.bridge.mediaSeek(ms).catch(() => (this.seekTo = null));
    }
    this.seek = null;
    this.lastKey = "";
    this.host.onChange();
  }

  /** The wheel over the island: scrolls the dock and shelf lists, and otherwise steps the volume on the closed island and the Now tab. False when it is not over the island. */
  wheel(deltaY: number, x: number, y: number): boolean {
    if (!this.contains(x, y) || deltaY === 0) return false;
    if (this.mode === "open") {
      const list = document
        .elementsFromPoint(x, y)
        .map((element) => element.closest<HTMLElement>(".isl-deck,.isl-grid,.isl-clips"))
        .find((element) => element && this.el.contains(element));
      if (list) {
        list.scrollTop += deltaY;
        return true;
      }
      if (this.tab !== "now") return true;
    } else if (this.mode !== "idle" && this.mode !== "live" && this.mode !== "popup") {
      return false;
    }
    const current = this.volume ? (this.volume.muted ? 0 : this.volume.percent) : null;
    if (current === null) {
      void this.loadVolume();
      return true;
    }
    this.setVolume(current - Math.sign(deltaY) * WHEEL_VOLUME_STEP);
    return true;
  }

  private slide(x: number): void {
    if (!this.sliding) return;
    const fraction = Math.min(1, Math.max(0, (x - this.sliding.left) / this.sliding.width));
    if (this.sliding.kind === "volume") this.setVolume(Math.round(fraction * 100));
    else this.seek = fraction;
    this.lastKey = "";
    this.host.onChange();
  }

  /** Shows the new level at once (a popup on the closed island) and writes it, one write at a time. */
  private setVolume(percent: number): void {
    const level = Math.min(100, Math.max(0, Math.round(percent)));
    this.volume = { percent: level, muted: false };
    this.volumeWanted = level;
    this.lastKey = "";
    if (this.mode !== "open") this.notify({ kind: "volume", value: { percent: level, muted: level === 0 } });
    this.host.onChange();
    void this.flushVolume();
  }

  private async flushVolume(): Promise<void> {
    if (this.volumeBusy || this.volumeWanted === null) return;
    const wanted = this.volumeWanted;
    this.volumeWanted = null;
    this.volumeBusy = true;
    try {
      const read = await this.host.bridge.volumeLevel(wanted);
      if (read && this.volumeWanted === null) this.volume = read;
    } catch {
      // The bar keeps what was asked for.
    } finally {
      this.volumeBusy = false;
    }
    void this.flushVolume();
  }

  private async loadVolume(): Promise<void> {
    try {
      const read = await this.host.bridge.volumeLevel(null);
      if (!read || this.volumeWanted !== null || this.volumeBusy) return;
      this.volume = read;
      this.lastKey = "";
      this.host.onChange();
    } catch {
      // The player shows no volume bar.
    }
  }

  /** A short system popup; busy scenes and open panels keep the island. */
  notify(change: SystemChange): void {
    if (change.kind === "volume" && !this.volumeBusy && this.volumeWanted === null) {
      const value = change.value as { percent?: number; muted?: boolean } | null;
      if (typeof value?.percent === "number") this.volume = { percent: value.percent, muted: Boolean(value.muted) };
    }
    if (!this.input || this.input.busy || this.mode === "scene" || this.mode === "open" || this.mode === "hidden") return;
    if (!this.input.popups.includes(change.kind)) return;
    const popup = popupFor(change.kind, change.value);
    if (!popup) return;
    this.popup = popup;
    this.lastKey = "";
    if (this.popupTimer) clearTimeout(this.popupTimer);
    this.popupTimer = setTimeout(() => {
      this.popupTimer = null;
      this.popup = null;
      this.host.onChange();
    }, this.input.popupMs);
    this.host.onChange();
  }

  /** Files dropped on Charlie or the island go on the shelf. */
  /** Files dragged over the island open it on the shelf, so the whole panel takes the drop. */
  dragOver(over: boolean): void {
    if (over === this.dragging) return;
    this.dragging = over;
    if (over && this.input?.tabs.includes("shelf")) this.tab = "shelf";
    this.host.onChange();
  }

  drop(paths: readonly string[]): void {
    this.dragging = false;
    this.shelf = addToShelf(this.shelf, paths);
    if (this.input?.tabs.includes("shelf")) this.announce("shelf");
    this.lastKey = "";
    this.host.onChange();
  }

  dispose(): void {
    if (this.popupTimer) clearTimeout(this.popupTimer);
    if (this.taskPoll) clearTimeout(this.taskPoll);
    if (this.meetingPoll) clearInterval(this.meetingPoll);
    if (this.taskRaf && typeof cancelAnimationFrame === "function") cancelAnimationFrame(this.taskRaf);
    this.taskRaf = 0;
    this.stopClips?.();
    this.el.remove();
  }

  /** Springs the highlight to the hoverable item under the pointer, or fades it out. */
  private highlight(x: number, y: number): void {
    const target = this.mode === "open" && !Number.isNaN(x)
      ? (document.elementsFromPoint?.(x, y) ?? []).map((element) => element.closest("[data-hl]")).find((element) => element && this.box.contains(element)) ?? null
      : null;
    if (target === this.hlTarget) return;
    const jump = this.hlTarget === null;
    this.hlTarget?.classList.remove("hot");
    target?.classList.add("hot");
    this.hlTarget = target;
    if (!target) {
      this.hl.classList.remove("on");
      return;
    }
    const island = this.el.getBoundingClientRect();
    const rect = target.getBoundingClientRect();
    this.hl.classList.toggle("jump", jump);
    this.hl.style.transform = `translate(${rect.left - island.left}px, ${rect.top - island.top}px)`;
    this.hl.style.width = `${rect.width}px`;
    this.hl.style.height = `${rect.height}px`;
    this.hl.style.borderRadius = getComputedStyle(target).borderRadius;
    void this.hl.offsetWidth;
    this.hl.classList.remove("jump");
    this.hl.classList.add("on");
  }

  private setMode(mode: Mode): void {
    this.mode = mode;
    if (mode !== "open") this.highlight(Number.NaN, 0);
    this.lastKey = "";
    if (mode === "open" && this.tab === "dock") void this.loadDock();
    if (mode === "open") void this.loadVolume();
  }

  /** Keeps the music pill's cover in step with the track; the pill itself updates its title. */
  private noteMedia(media: MediaWidgetState): void {
    if (media.fetchedAtMs !== undefined) this.noteCover(media);
  }

  /** Opens the island pinned on a tab without the pointer; it stays open until closed with the cross. */
  private announce(tab: Tab): void {
    this.tab = tab;
    this.hover = true;
    this.announced = false;
    this.lastKey = "";
    this.host.onChange();
  }

  /** A new track (or video) brings its own cover; until it arrives the old one is cleared. */
  private noteCover(media: MediaWidgetState): void {
    const key = media.available && media.title ? `${media.title}\u0000${media.artist ?? ""}` : null;
    if (key === this.coverFor) return;
    this.coverFor = key;
    const previous = this.cover;
    this.cover = null;
    this.lastKey = "";
    if (key) void this.fetchCover(key, previous, 0);
  }

  /** Players often publish the title before its picture (and briefly keep the old one), so a missing or unchanged cover is asked for again a few times. */
  private async fetchCover(key: string, previous: string | null, attempt: number): Promise<void> {
    const cover = await this.host.bridge.mediaThumbnail().catch(() => null);
    if (this.coverFor !== key) return;
    if (cover?.startsWith("data:image/") && cover !== previous) {
      this.cover = cover;
      this.lastKey = "";
      this.host.onChange();
      return;
    }
    const wait = COVER_RETRY_MS[attempt];
    if (wait !== undefined) setTimeout(() => void this.fetchCover(key, previous, attempt + 1), wait);
  }

  private act(action: string): void {
    const [name, ...rest] = action.split(":");
    const argument = rest.join(":");
    if (name === "tab" && this.input?.tabs.includes(argument as Tab)) {
      this.tab = argument as Tab;
      this.announced = false;
      if (this.tab === "dock") void this.loadDock();
      if (this.tab === "clip") void this.loadClips();
    } else if (name === "dock-launch") {
      void this.host.bridge.dockLaunch(argument).catch(() => undefined);
    } else if (name === "shelf-remove") {
      this.shelf = this.shelf.filter((_, index) => index !== Number(argument));
    } else if (name === "shelf-clear") {
      this.shelf = [];
    } else if (name === "shelf-reveal" || name === "shelf-copy") {
      const path = this.shelf[Number(argument)];
      if (path) void (name === "shelf-reveal" ? this.host.bridge.shelfReveal(path) : this.host.bridge.shelfCopyPath(path)).catch(() => undefined);
    } else if (name === "close") {
      this.close();
      return;
    } else if (name === "mic-mute") {
      void this.host.bridge.micMute().catch(() => undefined);
    } else if (name === "clip") {
      void this.host.bridge.clipboardRestore(Number(argument)).catch(() => undefined);
    } else {
      this.host.onAction(action);
      return;
    }
    this.lastKey = "";
    this.host.onChange();
  }

  private async loadClips(): Promise<void> {
    this.clips = await this.host.bridge.clipboardHistory().catch(() => this.clips);
    this.lastKey = "";
    this.host.onChange();
  }

  private async loadDock(): Promise<void> {
    try {
      const [dock, icons] = await Promise.all([this.host.bridge.dockGet(), this.host.bridge.dockIcons().catch(() => [])]);
      this.dock = dock;
      this.icons = Object.fromEntries(dock.flatMap((name, index) => (icons[index]?.startsWith("data:image/") ? [[name, icons[index]]] : [])));
      this.lastKey = "";
      this.host.onChange();
    } catch {
      // The tab keeps its last list.
    }
  }

  private async refreshTasks(): Promise<void> {
    const started = performance.now();
    try {
      this.tasks = await this.host.bridge.taskSnapshot();
      this.history = addSample(this.history, this.tasks);
      this.perfScale = nextPerfScale(this.perfScale, this.history);
      const now = performance.now();
      this.perfInterval = this.perfUpdatedAt > 0 ? Math.min(5000, Math.max(400, now - this.perfUpdatedAt)) : TASK_POLL_MS;
      this.perfUpdatedAt = now;
      if (this.mode === "open" && this.tab === "tasks") this.host.onChange();
    } catch {
      // The tab keeps its last numbers.
    } finally {
      if (this.taskPoll) clearTimeout(this.taskPoll);
      const wait = Math.max(200, TASK_POLL_MS - (performance.now() - started));
      this.taskPoll = setTimeout(() => void this.refreshTasks(), wait);
    }
  }

  /** Shift (in graph user units) that slides the newest sample smoothly from the right edge to its place before the next sample lands. */
  private graphShift(now: number): number {
    const elapsed = Math.max(0, now - this.perfUpdatedAt);
    const progress = this.perfUpdatedAt > 0 ? Math.min(1, elapsed / this.perfInterval) : 1;
    return (1 - progress) * GRAPH_STEP;
  }

  private applyGraphShift(now: number): void {
    const shift = this.graphShift(now);
    const transform = shift > 0.0005 ? `translateX(${shift.toFixed(3)}px)` : "";
    for (const plot of this.box.querySelectorAll<SVGGElement>(".isl-graph .isl-scroll")) plot.style.transform = transform;
  }

  /** Updates numbers, details, top apps and graph geometry in place so a poll never restarts CSS animations or rebuilds the cards. */
  private patchTasks(): void {
    const t = this.tasks;
    if (!t) return;
    const h = this.history;
    const gb = (mb: number) => (mb / 1024).toFixed(1);

    const patchGraph = (card: HTMLElement, values: readonly number[], max: number) => {
      const plot = card.querySelector<SVGGElement>(".isl-graph .isl-scroll");
      if (!plot) return;
      const { start, points, lastY } = graphPoints(values, max);
      plot.querySelector("polygon")?.setAttribute("points", values.length < 2 ? "" : `${start.toFixed(2)},40 ${points} 100,40`);
      plot.querySelector("polyline")?.setAttribute("points", values.length < 2 ? "" : points);
      const tip = card.querySelector<HTMLElement>(".isl-tip");
      if (tip) {
        tip.hidden = values.length === 0;
        if (values.length > 0) tip.style.top = `${((lastY / 40) * 100).toFixed(1)}%`;
      }
    };

    const patchCard = (
      metric: PerfMetric,
      shown: number,
      count: { from: number | undefined; to: number; fmt: "pct" | "rate" } | null,
      detail: string,
      values: readonly number[],
      max: number,
    ) => {
      const card = this.box.querySelector<HTMLElement>(`[data-metric="${metric}"]`);
      if (!card) return;
      card.className = perfCardClass(metric, shown);
      const detailEl = card.querySelector<HTMLElement>("small");
      if (detailEl) detailEl.textContent = detail;
      const target = count ? count.to : null;
      const previous = this.taskShown[metric];
      const changed = previous !== target;
      this.taskShown[metric] = target;
      const valueEl = card.querySelector<HTMLElement>(".isl-perf-head b");
      if (valueEl) {
        if (count) {
          valueEl.dataset.from = String(changed ? (previous ?? count.from ?? count.to) : count.to);
          valueEl.dataset.count = String(count.to);
          valueEl.dataset.fmt = count.fmt;
        } else {
          delete valueEl.dataset.from;
          delete valueEl.dataset.count;
          delete valueEl.dataset.fmt;
          if (changed) valueEl.textContent = "—";
        }
      }
      patchGraph(card, values, max);
    };

    const ram = h.ram.at(-1) ?? 0;
    const total = t.netDownBps + t.netUpBps;
    patchCard("cpu", t.cpu, { from: h.cpu.at(-2), to: t.cpu, fmt: "pct" }, `${t.processes} processes`, h.cpu, 100);
    patchCard("gpu", t.gpu ?? 0, t.gpu === null ? null : { from: h.gpu.at(-2), to: t.gpu, fmt: "pct" }, t.gpu === null ? "No reading yet" : "Busiest engine", h.gpu, 100);
    patchCard("ram", ram, { from: h.ram.at(-2), to: ram, fmt: "pct" }, `${gb(t.ramUsedMb)} of ${gb(t.ramTotalMb)} GB`, h.ram, 100);
    patchCard("disk", 0, { from: h.disk.at(-2), to: t.diskBps, fmt: "rate" }, "Read and write", h.disk, this.perfScale.disk);
    patchCard("net", 0, { from: h.net.at(-2), to: total, fmt: "rate" }, `↓ ${rate(t.netDownBps)}  ↑ ${rate(t.netUpBps)}`, h.net, this.perfScale.net);
    const top = this.box.querySelector<HTMLElement>('[data-metric="top"] .isl-top');
    if (top) top.innerHTML = topAppsRows(t.top);
    this.applyGraphShift(performance.now());
  }

  private startTaskGraphs(): void {
    if (typeof requestAnimationFrame !== "function") return;
    if (this.taskRaf && typeof cancelAnimationFrame === "function") cancelAnimationFrame(this.taskRaf);
    const tick = (now: number) => {
      if (this.mode !== "open" || this.tab !== "tasks") {
        this.taskRaf = 0;
        return;
      }
      this.applyGraphShift(now);
      this.taskRaf = requestAnimationFrame(tick);
    };
    this.taskRaf = requestAnimationFrame(tick);
  }

  private stopTaskGraphs(): void {
    if (this.taskRaf && typeof cancelAnimationFrame === "function") cancelAnimationFrame(this.taskRaf);
    this.taskRaf = 0;
  }

  /** After a seek the bar starts from the new place until the player reports it. */
  private seekedMedia(media: MediaWidgetState): MediaWidgetState {
    if (!this.seekTo) return media;
    if ((media.fetchedAtMs ?? 0) > this.seekTo.at + 300) {
      this.seekTo = null;
      return media;
    }
    return { ...media, positionMs: this.seekTo.ms, fetchedAtMs: this.seekTo.at };
  }

  private content(input: IslandInput, now: Date): { key: string; html: string } {
    switch (this.mode) {
      case "scene":
        return { key: `scene:${input.scene?.key ?? ""}`, html: input.scene?.html ?? "" };
      case "popup":
        return { key: `popup:${JSON.stringify(this.popup)}`, html: this.popup ? popupView(this.popup) : "" };
      case "open": {
        const expanded = this.expandsPlayer(input);
        const state = { tab: this.tab, tabs: input.tabs, media: this.seekedMedia(input.media), cover: this.cover, dock: this.dock, icons: this.icons, shelf: this.shelf, clips: this.clips, tasks: this.tasks, history: this.history, perfScale: this.perfScale, volume: this.volume, seek: this.seek, now, expanded, listeningStyle: input.listeningStyle, audioOutput: input.audioOutput, micPaused: input.micPaused, screenPaused: input.screenPaused };
        if (this.tab === "tasks") {
          // Task samples update the DOM in place (patchTasks) so graphs, numbers and icons never rebuild or restart.
          return { key: `open:${JSON.stringify({ tab: this.tab, tabs: input.tabs, expanded })}`, html: openView(state) };
        }
        const clockSecond = Math.floor(now.getTime() / 1000);
        // Images stand in by size in the key: they are large and fixed for their track or app.
        const key = JSON.stringify({ ...state, cover: this.cover?.length ?? 0, icons: Object.keys(this.icons).length, now: clockSecond });
        return { key: `open:${key}`, html: openView(state) };
      }
      case "mini":
        return { key: "mini", html: "" };
      case "live":
        return { key: `live:${input.media.title}:${this.cover?.length ?? 0}:${Math.floor(now.getTime() / 60000)}`, html: liveView(input.media, this.cover, now) };
      case "idle":
      {
        const timer = input.timer ? `${input.timer.paused ? "❚❚ " : ""}${mmss(input.timer.remainingMs)}` : null;
        const extra = { timer, meeting: meetingLine(this.meeting, now.getTime()), mic: Boolean(input.micLive) };
        return { key: `idle:${input.idle}:${now.getMinutes()}:${input.dotColor}:${now.getDate()}:${JSON.stringify(extra)}`, html: idleView(now, input.dotColor, input.idle, extra) };
      }
      default:
        return { key: this.mode, html: "" };
    }
  }

  private render(): void {
    const input = this.input;
    if (!input) return;
    const expanded = this.mode === "open" && this.expandsPlayer(input);
    const roomWidth = Math.max(160, Math.max(input.viewportWidth, screen.width) - SHOULDER * 2);
    const size = sizeFor(this.mode, { tab: this.tab, viewportWidth: roomWidth, scene: input.scene, idle: input.idle, level: this.popup !== null && this.popup.progress !== null, expanded });
    this.lastSize = size;
    this.el.dataset.mode = this.mode;
    this.el.dataset.idle = input.idle;
    this.el.dataset.surface = input.surface;
    this.el.dataset.shape = "hanging";
    this.el.dataset.expanded = String(expanded);
    this.el.dataset.minimized = String(this.mode === "mini");
    this.el.style.width = `${size.width}px`;
    this.el.style.height = `${size.height}px`;
    const { key, html } = this.content(input, new Date());
    if (key === this.lastKey) {
      if (this.mode === "open" && this.tab === "tasks") {
        this.patchTasks();
        this.countUp();
      }
      return;
    }
    this.lastKey = key;
    const modeChanged = this.shownMode !== this.mode;
    const tabChanged = !modeChanged && this.mode === "open" && this.shownTab !== this.tab;
    const titleChanged = this.shownTitle !== (input.media.title ?? null);
    this.shownTitle = input.media.title ?? null;
    const reduced = prefersReducedMotion();
    const motion = canAnimate && !reduced;
    if (modeChanged && motion && this.box.childElementCount > 0) {
      // The old content fades out on top while the island springs to its new size.
      const old = this.box.cloneNode(true) as HTMLElement;
      old.classList.add("isl-out");
      this.el.append(old);
      void old.animate([{ opacity: 1 }, { opacity: 0 }], { duration: FADE_OUT_MS, fill: "forwards" }).finished.then(() => old.remove(), () => old.remove());
    }
    this.box.innerHTML = html;
    if (motion && modeChanged) {
      // Content fades inside the same surface as it grows/shrinks; no separate-window slide or pop.
      const open = this.mode === "open";
      this.box.animate(
        [{ opacity: 0 }, { opacity: 1 }],
        { duration: open ? FADE_IN_MS + 40 : FADE_IN_MS, delay: open ? FADE_IN_DELAY_MS + 30 : FADE_IN_DELAY_MS, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)", fill: "backwards" },
      );
    } else if (motion && tabChanged && this.shownTab) {
      const order = input.tabs;
      const step = Math.sign(order.indexOf(this.tab) - order.indexOf(this.shownTab)) || 1;
      this.box.querySelector(".isl-body")?.animate(
        [{ opacity: 0, transform: `translateX(${step * 18}px)` }, { opacity: 1, transform: "none" }],
        { duration: SLIDE_MS, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)" },
      );
    } else if (reduced && canAnimate && (modeChanged || tabChanged)) {
      this.box.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 150, easing: "linear" });
    }
    if (motion && (modeChanged || tabChanged || titleChanged)) this.rise(modeChanged ? FADE_IN_DELAY_MS : 0);
    if (this.mode === "open" && this.tab === "tasks") {
      this.patchTasks();
      this.startTaskGraphs();
    } else {
      this.stopTaskGraphs();
    }
    this.countUp();
    this.slideLevel();
    this.shownMode = this.mode;
    this.shownTab = this.mode === "open" ? this.tab : null;
  }

  /** Numbers marked `data-count` run from their last reading to the new one. */
  private countUp(): void {
    if (typeof requestAnimationFrame !== "function" || prefersReducedMotion()) return;
    for (const el of this.box.querySelectorAll<HTMLElement>("[data-count]")) {
      const from = Number(el.dataset.from);
      const to = Number(el.dataset.count);
      if (!Number.isFinite(from) || !Number.isFinite(to) || from === to) continue;
      const format = (v: number) => (el.dataset.fmt === "pct" ? `${Math.round(v)}%` : rate(v));
      const start = performance.now();
      const step = (time: number) => {
        const t = Math.min(1, (time - start) / COUNT_MS);
        el.textContent = format(from + (to - from) * (1 - (1 - t) ** 3));
        if (t < 1 && el.isConnected) requestAnimationFrame(step);
      };
      el.textContent = format(from);
      requestAnimationFrame(step);
    }
  }

  /** A popup level bar glides from the level it showed before instead of jumping. */
  private slideLevel(): void {
    const bar = this.mode === "popup" ? this.box.querySelector<HTMLElement>(".isl-level i") : null;
    const level = bar ? this.popup?.progress ?? null : null;
    if (bar && level !== null && this.shownLevel !== null && canAnimate && !prefersReducedMotion()) {
      bar.animate([{ width: `${Math.round(this.shownLevel * 100)}%` }, { width: `${Math.round(level * 100)}%` }], { duration: 220, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)" });
    }
    this.shownLevel = level;
  }

  /** Text and tiles fade up a few milliseconds apart. */
  private rise(delay: number): void {
    this.box.querySelectorAll<HTMLElement>(RISE).forEach((el, index) =>
      el.animate(
        [{ opacity: 0, transform: "translateY(4px)" }, { opacity: 1, transform: "none" }],
        { duration: 260, delay: delay + Math.min(index, 8) * RISE_STEP_MS, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)", fill: "backwards" },
      ),
    );
  }
}

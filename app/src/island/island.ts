import type { ClipEntry, ForegroundState, IslandBridge, MediaWidgetState, SystemChange, TaskSnapshot } from "./bridge";
import { MIN_HIT_HEIGHT, SHOULDER, TASK_POLL_MS, addSample, addToShelf, emptyHistory, emptyPerfScale, fitOpenHeight, nextPerfScale, pickMode, popupFor, shoulderFor, sizeFor, type IdleStyle, type Mode, type Popup, type PopupKind, type Size, type Tab } from "./model";
import { ambienceLayers, idleView, liveView, meetingLine, openView, popupView, type VolumeState } from "./views";
import { openContentHeight } from "./layout";

/** An assistant scene (captions, a decision, a timer…) the island hosts when one owns it. */
interface IslandScene {
  key: string;
  html: string;
  width: number;
  height: number;
}

export interface IslandInput {
  viewportWidth: number;
  foreground: ForegroundState;
  decisionPending: boolean;
  busy: boolean;
  visible: boolean;
  dotColor: string;
  media: MediaWidgetState;
  scene: IslandScene | null;
  idle: IdleStyle;
  tabs: readonly Tab[];
  surface: "solid" | "glass";
  hideInFullscreen: boolean;
  openDelayMs: number;
  closeDelayMs: number;
  popupMs: number;
  popups: readonly PopupKind[];
  timer?: { remainingMs: number; paused: boolean } | null;
  micLive?: boolean;
  expandPlayer?: boolean;
  ambientArt?: boolean;
  listeningStyle?: "hold" | "wake" | "always";
  configuredListen?: "hold" | "wake" | "always";
  listeningStopped?: boolean;
  audioOutput?: string;
  micPaused?: boolean;
  screenPaused?: boolean;
}

const MEETING_POLL_MS = 5 * 60_000;
const RISE = ".isl-idle b, .isl-header, .isl-tab, .isl-track b, .isl-file, .isl-ask";
const WHEEL_VOLUME_STEP = 2;
const COVER_RETRY_MS = [700, 1500, 3000, 6000];
const AMBIENCE_HOLD_MS = 2000;

/** Height the open island may grow to before its body scrolls. */
function openRoomHeight(): number {
  const screenHeight = typeof screen !== "undefined" && Number.isFinite(screen.availHeight) && screen.availHeight > 0 ? screen.availHeight : 0;
  const inner = typeof window !== "undefined" && Number.isFinite(window.innerHeight) && window.innerHeight > 0 ? window.innerHeight : 0;
  const height = screenHeight || inner;
  return height > 0 ? Math.max(160, height - 40) : Number.POSITIVE_INFINITY;
}
const canAnimate = typeof Element !== "undefined" && typeof Element.prototype.animate === "function";
const prefersReducedMotion = (): boolean => typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

interface IslandHost {
  bridge: Omit<IslandBridge, "mediaState" | "mediaControl">;
  onAction(action: string): void;
  onChange(): void;
  onCoverChange?(cover: string | null): void;
}

interface IslandRect {
  x: number;
  width: number;
  height: number;
}

type Timer = ReturnType<typeof setTimeout>;

/** The Ink island at the top of the screen: closed forms, popups, tabs and their data. */
export class Island {
  private readonly el: HTMLElement;
  private readonly amb: HTMLElement;
  private readonly ambSlots: [HTMLElement[], HTMLElement[]];
  private readonly hl: HTMLElement;
  private readonly box: HTMLElement;
  private ambSlot = 0;
  private ambCover: string | null = null;
  private ambReset: Timer | null = null;
  private fitKey = "";
  private fitHeight = 0;
  private shownTab: Tab | null = null;
  private hlTarget: Element | null = null;
  private input: IslandInput | null = null;
  private mode: Mode = "idle";
  private tab: Tab = "now";
  private hover = false;
  private popup: Popup | null = null;
  private popupTimer: Timer | null = null;
  private announced = false;
  private dock: string[] = [];
  private shelf: string[] = [];
  private clips: ClipEntry[] = [];
  private meeting: { title: string; startMs: number; endMs: number } | null = null;
  private meetingPoll: ReturnType<typeof setInterval> | null = null;
  private stopClips: (() => void) | null = null;
  private pressedFile: { path: string; x: number; y: number } | null = null;
  private tasks: TaskSnapshot | null = null;
  private history = emptyHistory();
  private perfScale = emptyPerfScale();
  private taskPoll: Timer | null = null;
  private dragging = false;
  private volume: VolumeState | null = null;
  private volumeBusy = false;
  private volumeWanted: number | null = null;
  private sliding: { kind: "seek" | "volume"; left: number; width: number } | null = null;
  private seek: number | null = null;
  private seekTo: { ms: number; at: number } | null = null;
  private icons: Record<string, string> = {};
  private cover: string | null = null;
  private coverFor: string | null = null;
  private lastKey = "";
  private shownMode: Mode | null = null;
  private shownTitle: string | null = null;
  private lastSize: Size = { width: 0, height: 0 };
  private titleScroll: { key: string; startedAt: number } | null = null;

  constructor(parent: HTMLElement, private readonly host: IslandHost) {
    this.el = document.createElement("div");
    this.el.className = "island";
    this.amb = Object.assign(document.createElement("div"), { className: "isl-amb" });
    this.amb.setAttribute("aria-hidden", "true");
    this.amb.innerHTML = ambienceLayers(null, null);
    this.ambSlots = [
      Array.from(this.amb.querySelectorAll<HTMLElement>('[data-art="0"]')),
      Array.from(this.amb.querySelectorAll<HTMLElement>('[data-art="1"]')),
    ];
    this.hl = Object.assign(document.createElement("div"), { className: "isl-hl" });
    this.box = Object.assign(document.createElement("div"), { className: "isl-content" });
    this.el.append(this.amb, this.hl, this.box);
    parent.append(this.el);
    this.stopClips = host.bridge.onClipboardChange(() => void this.loadClips());
    void this.loadMeeting();
    this.meetingPoll = setInterval(() => void this.loadMeeting(), MEETING_POLL_MS);
    void this.refreshTasks();
  }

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
    // The closed island line style is the merged minimized form; there is no separate mini mode.
    if (picked !== this.mode) this.setMode(picked);
    this.render();
  }

  private expandsPlayer(input: IslandInput): boolean {
    return Boolean(input.expandPlayer) && this.tab === "now" && Boolean(input.media.available && input.media.title);
  }

  rect(): IslandRect | null {
    if (!this.input || this.mode === "hidden") return null;
    const { width, height } = this.lastSize;
    const frame = width + shoulderFor(this.mode, this.input.idle) * 2;
    return { x: Math.round((this.input.viewportWidth - frame) / 2), width: Math.round(frame), height: Math.round(Math.max(MIN_HIT_HEIGHT, height)) };
  }

  private contains(x: number, y: number): boolean {
    const rect = this.rect();
    return rect !== null && x >= rect.x && x <= rect.x + rect.width && y >= 0 && y <= rect.height;
  }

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

  click(x: number, y: number): boolean {
    if (this.mode !== "open") {
      if (!(this.mode === "idle" || this.mode === "live" || this.mode === "popup")) return false;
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
      const track = slider.querySelector<HTMLElement>(".isl-vol-track")?.getBoundingClientRect();
      const rect = track && track.width > 0 ? track : box;
      this.sliding = { kind: slider.dataset.slider === "volume" ? "volume" : "seek", left: rect.left, width: Math.max(1, rect.width) };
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

  wheel(deltaY: number, x: number, y: number): boolean {
    if (!this.contains(x, y) || deltaY === 0) return false;
    if (this.mode === "open") {
      const list = document
        .elementsFromPoint(x, y)
        .map((element) => element.closest<HTMLElement>(".isl-deck,.isl-grid,.isl-clips,.isl-body"))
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
    if (this.ambReset) clearTimeout(this.ambReset);
    this.stopClips?.();
    this.el.remove();
  }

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
    if (mode === "hidden") {
      // Hiding the island (e.g. when Settings opens) drops any pending hover/open state so it stays closed afterwards.
      this.hover = false;
      this.announced = false;
      this.dragging = false;
    }
    this.lastKey = "";
    if (mode === "open" && this.tab === "dock") void this.loadDock();
    if (mode === "open") void this.loadVolume();
  }

  private noteMedia(media: MediaWidgetState): void {
    if (media.fetchedAtMs !== undefined) this.noteCover(media);
  }

  private announce(tab: Tab): void {
    this.tab = tab;
    this.hover = true;
    this.announced = false;
    this.lastKey = "";
    this.host.onChange();
  }

  private noteCover(media: MediaWidgetState): void {
    const key = media.available && media.title ? `${media.title}\u0000${media.artist ?? ""}` : null;
    if (key === this.coverFor) return;
    this.coverFor = key;
    const previous = this.cover;
    this.cover = null;
    this.lastKey = "";
    if (this.ambReset) {
      clearTimeout(this.ambReset);
      this.ambReset = null;
    }
    if (!key) {
      this.clearAmbience();
      return;
    }
    const nextKey = key;
    this.ambReset = setTimeout(() => {
      this.ambReset = null;
      if (this.coverFor === nextKey && !this.cover) {
        this.clearAmbience();
        this.host.onChange();
      }
    }, AMBIENCE_HOLD_MS);
    void this.fetchCover(key, previous, 0);
  }

  private async fetchCover(key: string, previous: string | null, attempt: number): Promise<void> {
    const cover = await this.host.bridge.mediaThumbnail().catch(() => null);
    if (this.coverFor !== key) return;
    if (cover?.startsWith("data:image/") && cover !== previous) {
      this.cover = cover;
      this.host.onCoverChange?.(cover);
      if (this.ambReset) {
        clearTimeout(this.ambReset);
        this.ambReset = null;
      }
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
      if (this.mode === "open" && this.tab === "tasks") this.host.onChange();
    } catch {
      // The tab keeps its last numbers.
    } finally {
      if (this.taskPoll) clearTimeout(this.taskPoll);
      const wait = Math.max(200, TASK_POLL_MS - (performance.now() - started));
      this.taskPoll = setTimeout(() => void this.refreshTasks(), wait);
    }
  }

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
        const state = {
          tab: this.tab,
          tabs: input.tabs,
          media: this.seekedMedia(input.media),
          cover: this.cover,
          dock: this.dock,
          icons: this.icons,
          shelf: this.shelf,
          clips: this.clips,
          tasks: this.tasks,
          history: this.history,
          perfScale: this.perfScale,
          volume: this.volume,
          seek: this.seek,
          now,
          expanded,
          listeningStyle: input.listeningStyle,
          configuredListen: input.configuredListen,
          listeningStopped: input.listeningStopped,
          audioOutput: input.audioOutput,
          micPaused: input.micPaused,
          screenPaused: input.screenPaused,
        };
        const clockSecond = Math.floor(now.getTime() / 1000);
        const key = JSON.stringify({
          ...state,
          cover: this.cover?.length ?? 0,
          icons: Object.keys(this.icons).length,
          now: clockSecond,
          tasks: this.tab === "tasks" ? this.tasks : null,
        });
        return { key: `open:${key}`, html: openView(state) };
      }
      case "live":
        return { key: `live:${input.media.title}:${this.cover?.length ?? 0}:${Math.floor(now.getTime() / 60_000)}`, html: liveView(input.media, this.cover, now) };
      case "idle": {
        const timer = input.timer ? `${input.timer.paused ? "❚❚ " : ""}${Math.round(input.timer.remainingMs / 1000)}s` : null;
        const extra = { timer, meeting: meetingLine(this.meeting, now.getTime()), mic: Boolean(input.micLive) };
        return { key: `idle:${input.idle}:${now.getMinutes()}:${input.dotColor}:${now.getDate()}:${JSON.stringify(extra)}`, html: idleView(now, input.dotColor, input.idle, extra) };
      }
      default:
        return { key: this.mode, html: "" };
    }
  }

  private renderAmbience(input: IslandInput): void {
    const surface = this.mode === "open" || this.mode === "live";
    const playing = Boolean(input.media.available && input.media.title && input.media.playing);
    const enabled = input.ambientArt !== false;
    if (!enabled || !surface || !playing) {
      this.amb.classList.remove("on");
      this.el.dataset.ambient = "off";
      return;
    }
    const cover = this.cover;
    if (cover && cover !== this.ambCover) this.swapAmbience(cover);
    const on = Boolean(this.ambCover);
    this.amb.classList.toggle("on", on);
    this.el.dataset.ambient = on ? "on" : "off";
  }

  private swapAmbience(cover: string): void {
    const visible = this.amb.classList.contains("on");
    const next = visible ? 1 - this.ambSlot : this.ambSlot;
    const image = `url("${cover.replaceAll("\\", String.raw`\\`).replaceAll('"', String.raw`\"`)}")`;
    for (const art of this.ambSlots[next]) art.style.backgroundImage = image;
    for (const art of this.ambSlots[1 - next]) art.classList.remove("on");
    for (const art of this.ambSlots[next]) art.classList.add("on");
    this.ambSlot = next;
    this.ambCover = cover;
  }

  private clearAmbience(): void {
    for (const slots of this.ambSlots) for (const art of slots) art.classList.remove("on");
    this.amb.classList.remove("on");
    this.ambCover = null;
    this.el.dataset.ambient = "off";
    this.host.onCoverChange?.(null);
  }

  private render(): void {
    const input = this.input;
    if (!input) return;
    const expanded = this.mode === "open" && this.expandsPlayer(input);
    const roomWidth = Math.max(160, Math.max(input.viewportWidth, screen.width) - SHOULDER * 2);
    const size = sizeFor(this.mode, { tab: this.tab, viewportWidth: roomWidth, scene: input.scene, idle: input.idle, level: this.popup !== null && this.popup.progress !== null, expanded });
    this.el.dataset.mode = this.mode;
    this.el.dataset.idle = input.idle;
    this.el.dataset.surface = input.surface;
    this.el.dataset.shape = "hanging";
    this.el.dataset.expanded = String(expanded);
    this.el.style.width = `${size.width}px`;
    this.renderAmbience(input);
    const { key, html } = this.content(input, new Date());
    let height = size.height;
    if (this.mode === "open") {
      const fitKey = `${key}\u0000${size.width}`;
      if (fitKey !== this.fitKey || this.fitHeight <= 0) {
        this.fitKey = fitKey;
        this.fitHeight = fitOpenHeight(openContentHeight(html, size.width), size.height, openRoomHeight());
      }
      height = this.fitHeight;
    } else {
      this.fitKey = "";
      this.fitHeight = 0;
    }
    this.lastSize = { width: size.width, height };
    this.el.style.height = `${height}px`;
    if (key === this.lastKey) return;
    this.lastKey = key;
    const modeChanged = this.shownMode !== this.mode;
    const tabChanged = !modeChanged && this.mode === "open" && this.shownTab !== this.tab;
    const titleChanged = this.shownTitle !== (input.media.title ?? null);
    this.shownTitle = input.media.title ?? null;
    const reduced = prefersReducedMotion();
    const motion = canAnimate && !reduced;
    if (modeChanged && motion && this.box.childElementCount > 0) {
      const old = this.box.cloneNode(true) as HTMLElement;
      old.classList.add("isl-out");
      this.el.append(old);
      void old.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 90, fill: "forwards" }).finished.then(() => old.remove(), () => old.remove());
    }
    this.box.innerHTML = html;
    this.decorateTitle();
    if (reduced && canAnimate && (modeChanged || tabChanged)) {
      this.box.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 150, easing: "linear" });
    }
    if (motion && (modeChanged || tabChanged || titleChanged)) this.rise();
    this.shownMode = this.mode;
    this.shownTab = this.mode === "open" ? this.tab : null;
  }

  /** A title wider than the track scrolls gently back and forth, keeping its phase across re-renders. */
  private decorateTitle(): void {
    const title = this.box.querySelector<HTMLElement>(".isl-title");
    const text = title?.querySelector<HTMLElement>("b");
    if (!title || !text) return;
    const reduced = typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const overflow = title.scrollWidth - title.clientWidth;
    if (reduced || overflow <= 2) {
      title.classList.remove("scroll");
      return;
    }
    const key = `${text.textContent ?? ""}\u0000${Math.round(overflow)}`;
    if (!this.titleScroll || this.titleScroll.key !== key) this.titleScroll = { key, startedAt: Date.now() };
    const seconds = Math.max(6, (overflow + 64) / 28);
    title.classList.add("scroll");
    text.style.setProperty("--isl-shift", `${-Math.round(overflow)}px`);
    text.style.animationDuration = `${seconds}s`;
    text.style.animationDelay = `-${((Date.now() - this.titleScroll.startedAt) / 1000) % seconds}s`;
  }

  private rise(): void {
    this.box.querySelectorAll<HTMLElement>(RISE).forEach((element, index) =>
      element.animate(
        [{ opacity: 0, transform: "translateY(4px)" }, { opacity: 1, transform: "none" }],
        { duration: 260, delay: Math.min(index, 8) * 24, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)", fill: "backwards" },
      ),
    );
  }

}

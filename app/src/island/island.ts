import type { ClipEntry, ForegroundState, IslandBridge, Meeting, MediaWidgetState, SystemChange, TaskSnapshot } from "./bridge";
import {
  ANNOUNCE_MS,
  FLOAT_GAP,
  MIN_HIT_HEIGHT,
  TASK_POLL_MS,
  addSample,
  addToShelf,
  mmss,
  rate,
  emptyHistory,
  pickMode,
  popupFor,
  sizeFor,
  type IdleStyle,
  type Mode,
  type PerfHistory,
  type PopupKind,
  type Popup,
  type Size,
  type Tab,
} from "./model";
import { idleView, liveView, meetingLine, openView, popupView, type VolumeState } from "./views";
import { centre, dash, react, type Reaction } from "./fx";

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
}

/** How often the next meeting is read from Windows Calendar. */
const MEETING_POLL_MS = 5 * 60_000;

/** Content fades: out fast as the shape changes, in once it has mostly grown. */
const FADE_OUT_MS = 90;
const FADE_IN_MS = 160;
const FADE_IN_DELAY_MS = 90;
const SLIDE_MS = 220;
/** Text that rises into place, one after another, when new content shows. */
const RISE = ".isl-idle b, .isl-live b, .isl-pop-label, .isl-popup b, .isl-track b, .isl-track span, .isl-idle-text b, .isl-idle-text span, .isl-perf, .isl-key, .isl-file, .isl-head";
const RISE_STEP_MS = 30;
/** The Sakuga reaction each island action earns; the rest flash. */
const FEEL: Partial<Record<string, Reaction>> = {
  "dock-launch": "launch",
  "shelf-open": "launch",
  "shelf-clear": "clear",
  "shelf-remove": "remove",
  "shelf-copy": "copy",
  clip: "copy",
  "mic-mute": "mute",
  "media-play": "play",
  "media-pause": "pause",
  "media-next": "next",
  "media-previous": "previous",
};

/** At most one volume spark per this many ms while the level moves. */
const VOLUME_FX_MS = 90;

/** Volume change per wheel notch, in percent. */
const WHEEL_VOLUME_STEP = 2;
const COUNT_MS = 600;
const COVER_RETRY_MS = [700, 1500, 3000, 6000];
const canAnimate = typeof Element !== "undefined" && typeof Element.prototype.animate === "function";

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
  /** The active tab's dot, sliding between tabs. */
  private readonly dot: HTMLElement;
  private readonly box: HTMLElement;
  private shownTab: Tab | null = null;
  private hlTarget: Element | null = null;
  private input: IslandInput | null = null;
  private mode: Mode = "idle";
  private tab: Tab = "now";
  private hover = false;
  /** The pointer was over the island at the last reading; hover opens only on entry. */
  private inside = false;
  private lastPointer = { x: Number.NaN, y: Number.NaN };
  private hoverOpen: Timer | null = null;
  private hoverClose: Timer | null = null;
  private popup: Popup | null = null;
  private popupTimer: Timer | null = null;
  private announceTimer: Timer | null = null;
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
  private dragging = false;
  private volume: VolumeState | null = null;
  /** A volume write is on its way; a newer level waits for it. */
  private volumeBusy = false;
  private volumeWanted: number | null = null;
  private volumeFxAt = 0;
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
  private taskPoll: ReturnType<typeof setInterval> | null = null;
  private lastKey = "";
  private shownMode: Mode | null = null;
  private shownTitle: string | null = null;
  private lastSize: Size = { width: 0, height: 0 };

  constructor(parent: HTMLElement, private readonly host: IslandHost) {
    this.el = document.createElement("div");
    this.el.className = "island";
    this.hl = Object.assign(document.createElement("div"), { className: "isl-hl" });
    this.dot = Object.assign(document.createElement("div"), { className: "isl-dot" });
    this.box = Object.assign(document.createElement("div"), { className: "isl-content" });
    const petals = Object.assign(document.createElement("div"), { className: "isl-petals", innerHTML: "<i></i><i></i><i></i><i></i>" });
    this.el.append(petals, this.hl, this.box, this.dot);
    parent.append(this.el);
    this.stopClips = host.bridge.onClipboardChange(() => void this.loadClips());
    void this.loadMeeting();
    this.meetingPoll = setInterval(() => void this.loadMeeting(), MEETING_POLL_MS);
  }

  /** A Chief task finished: a star burst over the island and a short glow. */
  celebrate(): void {
    react("done", centre(this.box), this.el);
    this.el.classList.remove("done");
    void this.el.offsetWidth;
    this.el.classList.add("done");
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
    const next = pickMode({
      foreground: input.hideInFullscreen ? input.foreground : "normal",
      decisionPending: input.decisionPending,
      scene: input.scene !== null,
      popup: this.popup !== null,
      hover: this.hover || this.announced || this.dragging,
      visible: input.visible,
      live: Boolean(input.media.available && input.media.playing && input.media.title) && !input.busy,
    });
    if (next !== this.mode) this.setMode(next);
    this.syncPolls();
    this.render();
  }

  /** Where the island catches the pointer, or null while it is hidden; a thin line is still 12 px tall. */
  rect(): IslandRect | null {
    if (!this.input || this.mode === "hidden") return null;
    const { width, height } = this.lastSize;
    const top = this.mode === "open" ? FLOAT_GAP : 0;
    return { x: Math.round((this.input.viewportWidth - width) / 2), width: Math.round(width), height: Math.round(Math.max(MIN_HIT_HEIGHT, top + height)) };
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
    const moved = x !== this.lastPointer.x || y !== this.lastPointer.y;
    const entered = inside && !this.inside && moved;
    this.inside = inside;
    this.lastPointer = { x, y };
    if (inside) {
      if (this.hoverClose) this.hoverClose = this.clear(this.hoverClose);
      if (entered && !this.hover && !this.hoverOpen && (this.mode === "idle" || this.mode === "live" || this.mode === "popup")) {
        this.hoverOpen = setTimeout(() => {
          this.hoverOpen = null;
          this.hover = true;
          this.announced = false;
          this.host.onChange();
        }, this.input?.openDelayMs ?? 0);
      }
      return;
    }
    if (this.hoverOpen) this.hoverOpen = this.clear(this.hoverOpen);
    if (this.hover && !this.hoverClose) {
      this.hoverClose = setTimeout(() => {
        this.hoverClose = null;
        this.hover = false;
        this.host.onChange();
      }, this.input?.closeDelayMs ?? 0);
    }
  }

  /** A press at a point: runs the island button under it. False when the press missed every button. */
  click(x: number, y: number): boolean {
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
    this.feel(action, button);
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
      react("seek", { x: sliding.left + this.seek * sliding.width, y: this.lastPointer.y }, this.el);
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
    this.sparkVolume(level);
    this.volume = { percent: level, muted: false };
    this.volumeWanted = level;
    this.lastKey = "";
    if (this.mode !== "open") this.notify({ kind: "volume", value: { percent: level, muted: level === 0 } });
    this.host.onChange();
    void this.flushVolume();
  }

  /** A spark at the new level on the volume bar (or the island's centre when closed); full and silent get their own beat. */
  private sparkVolume(level: number): void {
    const before = this.volume?.percent;
    const now = Date.now();
    const edge = level !== before && (level === 100 || level === 0);
    if (!edge && now - this.volumeFxAt < VOLUME_FX_MS) return;
    this.volumeFxAt = now;
    const track = this.box.querySelector(".isl-vol-track")?.getBoundingClientRect();
    const spot = track ? { x: track.left + (level / 100) * track.width, y: track.top + track.height / 2 } : centre(this.box);
    react(level === 100 && edge ? "loud" : level === 0 && edge ? "silent" : "volume", spot, this.el);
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
    if (this.popup?.label !== popup.label) react("pop", centre(this.box), this.el);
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
    if (over) react("pull", centre(this.box), this.el);
    if (over && this.input?.tabs.includes("shelf")) this.tab = "shelf";
    this.host.onChange();
  }

  drop(paths: readonly string[]): void {
    this.dragging = false;
    this.shelf = addToShelf(this.shelf, paths);
    react("drop", centre(this.box), this.el);
    if (this.input?.tabs.includes("shelf")) this.announce("shelf");
    this.lastKey = "";
    this.host.onChange();
  }

  dispose(): void {
    for (const timer of [this.hoverOpen, this.hoverClose, this.popupTimer, this.announceTimer]) if (timer) clearTimeout(timer);
    if (this.taskPoll) clearInterval(this.taskPoll);
    if (this.meetingPoll) clearInterval(this.meetingPoll);
    this.stopClips?.();
    this.el.remove();
  }

  private clear(timer: Timer): null {
    clearTimeout(timer);
    return null;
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
    if (mode === "open" && this.mode !== "open") requestAnimationFrame(() => react("open", { x: centre(this.box).x, y: this.box.getBoundingClientRect().bottom }, this.el));
    this.mode = mode;
    if (mode !== "open") this.highlight(Number.NaN, 0);
    this.lastKey = "";
    if (mode === "hidden") this.inside = false;
    if (mode === "open" && this.tab === "dock") void this.loadDock();
    if (mode === "open") void this.loadVolume();
  }

  /** Keeps the music pill's cover in step with the track; the pill itself updates its title. */
  private noteMedia(media: MediaWidgetState): void {
    if (media.fetchedAtMs !== undefined) this.noteCover(media);
  }

  /** Opens the island on a tab for a few seconds without the pointer. */
  private announce(tab: Tab): void {
    this.tab = tab;
    this.announced = true;
    if (this.announceTimer) clearTimeout(this.announceTimer);
    this.announceTimer = setTimeout(() => {
      this.announceTimer = null;
      this.announced = false;
      this.host.onChange();
    }, ANNOUNCE_MS);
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

  /** The Sakuga reaction a press earns: tabs dash, launches burst, the rest flash. */
  private feel(action: string, button: HTMLElement): void {
    const [name] = action.split(":");
    if (name === "tab") {
      const from = this.box.querySelector(".isl-tab.on");
      if (from && from !== button) dash(centre(from), centre(button), this.el);
      return;
    }
    react(FEEL[name] ?? "press", centre(button), this.el);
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
    const before = this.clips[0]?.id;
    this.clips = await this.host.bridge.clipboardHistory().catch(() => this.clips);
    if (before !== undefined && this.clips[0]?.id !== before && this.mode !== "hidden") react("clip", centre(this.box), this.el);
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
    try {
      this.tasks = await this.host.bridge.taskSnapshot();
      this.history = addSample(this.history, this.tasks);
      this.lastKey = "";
      this.host.onChange();
    } catch {
      // The tab keeps its last numbers.
    }
  }

  /** Task numbers refresh every 2 s, only while the Tasks tab is open. */
  private syncPolls(): void {
    const wanted = this.mode === "open" && this.tab === "tasks";
    if (wanted && !this.taskPoll) {
      void this.refreshTasks();
      this.taskPoll = setInterval(() => void this.refreshTasks(), TASK_POLL_MS);
    } else if (!wanted && this.taskPoll) {
      clearInterval(this.taskPoll);
      this.taskPoll = null;
    }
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
        const state = { tab: this.tab, tabs: input.tabs, media: this.seekedMedia(input.media), cover: this.cover, dock: this.dock, icons: this.icons, shelf: this.shelf, clips: this.clips, tasks: this.tasks, history: this.history, volume: this.volume, seek: this.seek, now };
        const clockSecond = this.tab === "now" ? Math.floor(now.getTime() / 1000) : 0;
        // Images stand in by size in the key: they are large and fixed for their track or app.
        const key = JSON.stringify({ ...state, cover: this.cover?.length ?? 0, icons: Object.keys(this.icons).length, now: clockSecond });
        return { key: `open:${key}`, html: openView(state) };
      }
      case "live":
        return { key: `live:${input.media.title}:${this.cover?.length ?? 0}`, html: liveView(input.media, this.cover) };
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
    const size = sizeFor(this.mode, { tab: this.tab, viewportWidth: Math.max(input.viewportWidth, screen.width), scene: input.scene, idle: input.idle, level: this.popup !== null && this.popup.progress !== null });
    this.lastSize = size;
    this.el.dataset.mode = this.mode;
    this.el.dataset.idle = input.idle;
    this.el.dataset.surface = input.surface;
    this.el.dataset.shape = this.mode === "open" ? "floating" : "hanging";
    this.el.style.width = `${size.width}px`;
    this.el.style.height = `${size.height}px`;
    this.el.style.left = `${Math.round((input.viewportWidth - size.width) / 2)}px`;
    this.el.style.setProperty("--ap-content-x", "40px");
    this.el.style.setProperty("--ap-content-w", `${Math.max(0, size.width - 80)}px`);
    this.el.style.setProperty("--ap-content-h", `${size.height}px`);
    const { key, html } = this.content(input, new Date());
    if (key === this.lastKey) return;
    this.lastKey = key;
    const modeChanged = this.shownMode !== this.mode;
    const tabChanged = !modeChanged && this.mode === "open" && this.shownTab !== this.tab;
    const titleChanged = this.shownTitle !== (input.media.title ?? null);
    this.shownTitle = input.media.title ?? null;
    if (modeChanged && canAnimate && this.box.childElementCount > 0) {
      // The old content fades out on top while the island springs to its new size.
      const old = this.box.cloneNode(true) as HTMLElement;
      old.classList.add("isl-out");
      this.el.append(old);
      void old.animate([{ opacity: 1 }, { opacity: 0 }], { duration: FADE_OUT_MS, fill: "forwards" }).finished.then(() => old.remove(), () => old.remove());
    }
    this.box.innerHTML = html;
    if (canAnimate && modeChanged) {
      const open = this.mode === "open";
      this.box.animate(
        open
          ? [{ opacity: 0, transform: "translateY(-6px) scale(0.98)" }, { opacity: 1, transform: "none" }]
          : [{ opacity: 0 }, { opacity: 1 }],
        { duration: open ? FADE_IN_MS + 60 : FADE_IN_MS, delay: FADE_IN_DELAY_MS, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)", fill: "backwards" },
      );
    } else if (canAnimate && tabChanged && this.shownTab) {
      const order = input.tabs;
      const step = Math.sign(order.indexOf(this.tab) - order.indexOf(this.shownTab)) || 1;
      this.box.querySelector(".isl-body")?.animate(
        [{ opacity: 0, transform: `translateX(${step * 18}px)` }, { opacity: 1, transform: "none" }],
        { duration: SLIDE_MS, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)" },
      );
    }
    if (canAnimate && (modeChanged || tabChanged || titleChanged)) this.rise(modeChanged ? FADE_IN_DELAY_MS : 0);
    this.countUp();
    this.slideLevel();
    this.placeDot(modeChanged);
    this.shownMode = this.mode;
    this.shownTab = this.mode === "open" ? this.tab : null;
  }

  /** Numbers marked `data-count` run from their last reading to the new one. */
  private countUp(): void {
    if (typeof requestAnimationFrame !== "function") return;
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
    if (bar && level !== null && this.shownLevel !== null && canAnimate) {
      bar.animate([{ width: `${Math.round(this.shownLevel * 100)}%` }, { width: `${Math.round(level * 100)}%` }], { duration: 220, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)" });
    }
    this.shownLevel = level;
  }

  /** Text and tiles fade up from a soft blur, a few milliseconds apart. */
  private rise(delay: number): void {
    this.box.querySelectorAll<HTMLElement>(RISE).forEach((el, index) =>
      el.animate(
        [{ opacity: 0, transform: "translateY(5px)", filter: "blur(3px)" }, { opacity: 1, transform: "none", filter: "none" }],
        { duration: 300, delay: delay + Math.min(index, 8) * RISE_STEP_MS, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)", fill: "backwards" },
      ),
    );
  }

  /** Puts the dot under the active tab: sliding between tabs, at once when the island opens. */
  private placeDot(jump: boolean): void {
    const tab = this.mode === "open" ? this.box.querySelector<HTMLElement>(".isl-tab.on") : null;
    this.dot.classList.toggle("on", tab !== null);
    if (!tab) return;
    this.dot.classList.toggle("jump", jump);
    // Measured from the centre: the tabs stay centred while the island springs wider, so this holds mid-animation.
    const strip = tab.parentElement as HTMLElement;
    const fromCentre = tab.offsetLeft + tab.offsetWidth / 2 - (strip.offsetLeft + strip.offsetWidth / 2);
    this.dot.style.transform = `translate(${fromCentre - 2}px, ${tab.offsetTop + tab.offsetHeight + 1}px)`;
    void this.dot.offsetWidth;
    this.dot.classList.remove("jump");
  }
}

import { createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { Onboarding } from "../onboarding/Onboarding";
import { Settings } from "../settings/Settings";
import { Island, type IslandInput } from "../island/island";
import { islandBridge, type MediaWidgetState, type SystemChange } from "../island/bridge";
import { MediaFeed } from "../island/media";
import { OPTIONAL_TABS, POPUP_KINDS, enabledTabs } from "../island/model";
import { applyAmbient, applyGlass, applyTheme, ambientTintHtml } from "../ui/themeMode";
import "../ui/theme.css";
import "../island/island.css";
import { DEFAULT_PREFS, PILL_HEIGHT, SETTINGS_PANEL, SETTINGS_SIZE, WELCOME_PANEL, acceptMessage, afterHandTimeout, isAlwaysListening, isListeningStatus, islandVisible, handClick, handLifetime, islandWindowSize, normalizeClosedStyle, notchPillShown, notchWindowSize, pillOpensSettings, questionStays, rewindStep, settingsClosesOn, stateTarget, windowDuring, type ListenStyle, type NotchMessage, type NotchState, type RewindEntry, type Size, type UiPrefs } from "./model";
import { pillView, rewindCardView } from "./pills";
import { createLiveControls } from "./liveControls";
import "./notch.css";

/** Matches the CSS size transition, so the window shrinks only after the shape has. */
const SHRINK_AFTER_MS = 480;
const MEDIA_POLL_MS = 1000;
const NO_MEDIA: MediaWidgetState = { available: false, title: null, artist: null, playing: null, positionMs: null, durationMs: null };
/** Rewind folds away after this long without a step. */
const REWIND_IDLE_MS = 8000;

export function startNotch(): void {
  const self = getCurrentWebviewWindow();
  const shape = Object.assign(document.createElement("div"), { className: "notch" });
  const surface = Object.assign(document.createElement("div"), { className: "notch-surface" });
  const ambientLayer = document.createElement("div");
  ambientLayer.innerHTML = ambientTintHtml(false);
  const ambientTint = ambientLayer.firstElementChild as HTMLElement;
  const content = Object.assign(document.createElement("div"), { className: "notch-pill" });
  const panel = Object.assign(document.createElement("div"), { className: "panel" });
  panel.innerHTML = `<div class="panel-shell"><div class="settings-host"></div></div>`;
  const settingsHost = panel.querySelector<HTMLElement>(".settings-host");
  if (!settingsHost) return;
  surface.append(content, panel);
  shape.append(ambientTint, surface);
  document.body.append(shape);

  let state: NotchState = { kind: "idle" };
  let prefs: UiPrefs = DEFAULT_PREFS;
  /** Settings or the welcome: the panel hanging from the notch; null when it is folded. */
  let panelKind: "settings" | "welcome" | null = null;
  let panelRoot: Root | null = null;
  let windowSize: Size = { width: 176, height: PILL_HEIGHT };
  let owner: string | null = null;
  let windowTarget: Size = windowSize;
  let shrinkTimer = 0;
  let media = NO_MEDIA;
  let mediaBusy = false;
  let frameQueued = false;
  const feed = new MediaFeed();
  /** The answers Rewind is stepping through and the one shown; null when Rewind is closed. */
  let rewind: { entries: RewindEntry[]; index: number } | null = null;
  let rewindTimer = 0;
  /** Presses that arrived while Rewind's list was loading; null when it is not loading. */
  let pressesWhileLoading: number | null = null;
  /** While a hand-back shows, a later idle waits for it instead of hiding it. */
  let handUntil = 0;
  let handTimer = 0;
  let livePaused = false;
  let liveScreenPaused = false;
  let listeningStyle: ListenStyle = "wake";
  let configuredListen: ListenStyle = "wake";
  let listeningPillVisible = false;
  let isQuiet = false;
  let audioOutput: string | undefined;
  let shownKey = "";
  let ambientCover: string | null = null;
  let lastAmbientBroadcast = "";
  let tickTimer = 0;

  const syncAmbient = (): void => {
    const playing = Boolean(media.available && media.title && media.playing);
    const active = prefs.ambientArt !== false && playing && Boolean(ambientCover);
    shape.dataset.ambient = active ? "on" : "off";
    ambientTint.classList.toggle("on", active);
    applyAmbient(active, ambientCover);
    const key = `${playing ? "1" : "0"}\u0000${ambientCover?.length ?? 0}`;
    if (key !== lastAmbientBroadcast) {
      lastAmbientBroadcast = key;
      void emit("ui://ambient", { playing, cover: ambientCover }).catch(() => undefined);
    }
  };
  /** A verified step with no question gets a quiet non-speech tick and a short visual pulse. */
  const pulseTick = (): void => {
    shape.classList.remove("tick");
    void shape.offsetWidth;
    shape.classList.add("tick");
    window.clearTimeout(tickTimer);
    tickTimer = window.setTimeout(() => shape.classList.remove("tick"), 240);
    try {
      const audio = new window.AudioContext();
      const oscillator = audio.createOscillator();
      const gain = audio.createGain();
      oscillator.type = "sine";
      oscillator.frequency.setValueAtTime(1100, audio.currentTime);
      gain.gain.setValueAtTime(0.02, audio.currentTime);
      gain.gain.exponentialRampToValueAtTime(0.0001, audio.currentTime + 0.045);
      oscillator.connect(gain).connect(audio.destination);
      oscillator.start();
      oscillator.stop(audio.currentTime + 0.05);
      oscillator.onended = () => void audio.close().catch(() => undefined);
    } catch {
      // Audio can be unavailable when no output device is ready; the pulse still shows success.
    }
  };

  const sizeWindow = (next: Size): void => {
    windowSize = next;
    // A refused size leaves the last good one in place; the next state change tries again.
    invoke("notch_resize", next).catch(() => {
      windowSize = { width: 0, height: 0 };
      windowTarget = windowSize;
    });
  };

  /** The window grows at once and shrinks only after the shape has, so the animation is never clipped. */
  const fitWindow = (next: Size): void => {
    if (next.width === windowTarget.width && next.height === windowTarget.height) return;
    clearTimeout(shrinkTimer);
    windowTarget = next;
    const during = windowDuring(windowSize, next);
    if (during.width !== windowSize.width || during.height !== windowSize.height) sizeWindow(during);
    if (during.width !== next.width || during.height !== next.height) shrinkTimer = window.setTimeout(() => sizeWindow(next), SHRINK_AFTER_MS);
  };

  /** Settings, Rewind and active states take the notch; Gemini Live listening leaves the island at the top. */
  const pillShown = (): boolean => notchPillShown(state, panelKind !== null, rewind !== null, listeningPillVisible);

  const resize = (width: number, height: number, windowNext?: Size): void => {
    shape.style.width = `${width}px`;
    shape.style.height = `${height}px`;
    if (pillShown()) fitWindow(windowNext ?? notchWindowSize({ width, height }));
  };

  const islandInput = (): IslandInput => ({
    viewportWidth: innerWidth,
    foreground: isQuiet ? "fullscreen" : "normal",
    decisionPending: false,
    busy: false,
    visible: islandVisible(state, panelKind !== null, rewind !== null, listeningPillVisible),
    dotColor: "var(--ink-pFg)",
    media,
    scene: null,
    idle: normalizeClosedStyle(prefs.closedStyle),
    expandPlayer: prefs.expandPlayer,
    ambientArt: prefs.ambientArt,
    tabs: enabledTabs(OPTIONAL_TABS),
    surface: prefs.glassNotch ? "glass" : "solid",
    hideInFullscreen: true,
    openDelayMs: 250,
    closeDelayMs: 350,
    popupMs: 1800,
    popups: POPUP_KINDS,
    listeningStyle,
    configuredListen,
    listeningStopped: prefs.listeningStopped,
    audioOutput,
    micPaused: livePaused,
    screenPaused: liveScreenPaused,
  });

  const frame = (): void => {
    frameQueued = false;
    island.update(islandInput());
    if (!pillShown()) fitWindow(islandWindowSize(island.rect()));
  };
  const schedule = (): void => {
    if (frameQueued) return;
    frameQueued = true;
    requestAnimationFrame(frame);
  };

  const refreshMedia = async (): Promise<void> => {
    if (mediaBusy) return;
    mediaBusy = true;
    try {
      media = feed.smooth(await islandBridge.mediaState(), Date.now());
    } catch {
      media = NO_MEDIA;
    } finally {
      mediaBusy = false;
    }
    syncAmbient();
    schedule();
  };

  const island = new Island(document.body, {
    bridge: islandBridge,
    onChange: schedule,
    onCoverChange: (cover) => {
      ambientCover = cover;
      syncAmbient();
    },
    onAction: (action) => {
      if (action === "settings") {
        island.close();
        return openSettings();
      }
      if (action === "ask") {
        island.close();
        void invoke("companion_open_chat").catch(() => undefined);
        return;
      }
      if (liveControls.handle(action)) return;
      const control = /^media-(play|pause|next|previous)$/.exec(action)?.[1];
      if (control) void islandBridge.mediaControl(control).then(refreshMedia, () => undefined);
    },
  });

  const renderPill = (): void => {
    // The welcome wears the Settings look: the same paper, corners and drop.
    const kind = panelKind ? "settings" : rewind ? "rewind" : state.kind;
    shape.dataset.kind = kind;
    // Always listening floats below the top edge in the separate livepill window; every other state is the notch.
    shape.dataset.float = String(!panelKind && !rewind && isAlwaysListening(state));
    shape.classList.toggle("open", panelKind !== null);

    let view: { width: number; height: number; html: string } | null;
    if (rewind) {
      const entry = rewind.entries[rewind.index];
      view = rewindCardView(entry, rewind.index, rewind.entries.length);
    } else {
      view = pillView(state, { captions: prefs.captions, livePaused, liveScreenPaused });
    }
    const html = view?.html ?? "";
    if (html !== shownKey) {
      shownKey = html;
      content.innerHTML = html;
    }

    if (panelKind === "welcome") {
      shape.hidden = false;
      renderPanel();
      resize(WELCOME_PANEL.width, WELCOME_PANEL.height, WELCOME_PANEL);
      schedule();
      return;
    }
    if (panelKind) {
      shape.hidden = false;
      resize(SETTINGS_PANEL.width, SETTINGS_PANEL.height, SETTINGS_SIZE);
      schedule();
      return;
    }
    if (!pillShown() || !view) {
      shape.hidden = true;
      schedule();
      return;
    }
    shape.hidden = false;
    resize(view.width, view.height);
    schedule();
  };

  const liveControls = createLiveControls({
    state: () => state,
    setState: (next) => {
      state = next;
    },
    view: () => ({ paused: livePaused, screenPaused: liveScreenPaused }),
    setView: (next) => {
      livePaused = next.paused;
      liveScreenPaused = next.screenPaused;
    },
    render: renderPill,
  });

  const armRewindTimer = (): void => {
    clearTimeout(rewindTimer);
    rewindTimer = window.setTimeout(() => endRewind(true), REWIND_IDLE_MS);
  };

  /** Closes Rewind; `clearMarks` also takes its redrawn marks off the screen. */
  const endRewind = (clearMarks: boolean): void => {
    if (!rewind) return;
    clearTimeout(rewindTimer);
    if (clearMarks && rewind.index >= 0) void invoke("rewind_show", { atMs: null });
    rewind = null;
    renderPill();
  };

  const stepRewind = (delta: number): void => {
    if (!rewind || rewind.entries.length === 0) return;
    const index = rewind.index < 0 ? 0 : rewindStep(rewind.index, delta, rewind.entries.length);
    armRewindTimer();
    if (index === rewind.index) return;
    rewind.index = index;
    void invoke("rewind_show", { atMs: rewind.entries[index].at_ms });
    renderPill();
  };

  const startRewind = async (): Promise<void> => {
    if (rewind) return stepRewind(1);
    // Presses while the list loads step once it has arrived instead of opening Rewind again.
    if (pressesWhileLoading !== null) return void (pressesWhileLoading += 1);
    if (panelKind || state.kind !== "idle") return;
    pressesWhileLoading = 0;
    const entries = await invoke<RewindEntry[]>("rewind_list").catch((): RewindEntry[] => []);
    const extra = pressesWhileLoading;
    pressesWhileLoading = null;
    rewind = { entries, index: -1 };
    for (let step = 0; step <= extra; step += 1) stepRewind(1);
    armRewindTimer();
    renderPill();
  };

  const renderPanel = (): void => {
    if (panelKind === "welcome") panelRoot?.render(createElement(Onboarding, { state, onClose: () => closePanel(true) }));
    else if (panelKind) panelRoot?.render(createElement(Settings, { onClose: () => closePanel(true) }));
  };

  const showPanel = (kind: "settings" | "welcome"): void => {
    if (panelKind === kind) return;
    island.close();
    panelRoot ??= createRoot(settingsHost);
    panelKind = kind;
    renderPanel();
    renderPill();
    // Settings without the keyboard could never close on Esc, so a refused focus folds it straight back; the welcome waits for a click.
    void invoke<boolean>("notch_focus", { open: true, giveBack: false }).then((focused) => {
      if (!focused && kind === "settings" && panelKind === "settings") closePanel(false);
    });
  };

  const openWelcome = (): void => {
    endRewind(true);
    showPanel("welcome");
  };

  const openSettings = (): void => {
    if (panelKind) return;
    if (state.kind === "hand") {
      handUntil = 0;
      clearTimeout(handTimer);
      if (handClick(state) === "resume") {
        state = { kind: "act", caption: "Resuming" };
        renderPill();
        void invoke<boolean>("companion_resume").then(
          (ran) => {
            if (!ran && state.kind === "act") {
              state = { kind: "idle" };
              renderPill();
            }
          },
          () => {
            if (state.kind === "act") {
              state = { kind: "idle" };
              renderPill();
            }
          },
        );
        return;
      }
      // A click on a hard-stop hand-back dismisses it.
      state = { kind: "idle" };
      renderPill();
      return;
    }
    if (rewind) {
      // A click on a rewound answer reopens it as a chat at the cursor, with its marks left in place.
      const entry = rewind.entries[rewind.index];
      endRewind(false);
      if (entry) void invoke("rewind_reopen", { atMs: entry.at_ms });
      return;
    }
    showPanel("settings");
  };

  const closePanel = (giveBack: boolean): void => {
    if (!panelKind) return;
    void invoke("notch_focus", { open: false, giveBack });
    panelRoot?.unmount();
    panelRoot = null;
    panelKind = null;
    renderPill();
  };

  surface.addEventListener("click", (event) => {
    const target = event.target as Element | null;
    const shell = target?.closest<HTMLElement>("[data-shell]");
    if (shell) {
      if (!panelKind) return;
      if (shell.dataset.shell === "fold" || shell.dataset.shell === "close") closePanel(true);
      return;
    }
    const control = target?.closest<HTMLElement>("[data-action]");
    const action = control?.dataset.action;
    if (!action) {
      if (!panelKind && pillOpensSettings(state.kind)) openSettings();
      return;
    }
    event.stopPropagation();
    if (action === "hand" || action === "rewind-open") return openSettings();
    if (action === "ask-yes" || action === "ask-no") return void invoke("companion_answer", { yes: action === "ask-yes" });
    if (action === "rewind-prev") return stepRewind(-1);
    if (action === "rewind-next") return stepRewind(1);
    if (liveControls.handle(action)) return;
  });

  const applyPrefs = (next: UiPrefs): void => {
    prefs = { ...next, closedStyle: normalizeClosedStyle(next.closedStyle) };
    shape.dataset.surface = next.glassNotch ? "glass" : "solid";
    applyGlass(next.glassNotch);
    applyTheme(next.theme);
    syncAmbient();
    renderPill();
  };
  const refreshConfiguredListen = (): void => {
    void invoke<{ listen?: ListenStyle }>("brain_settings").then(
      (view) => {
        configuredListen = view.listen ?? "hold";
        if (state.kind === "idle") listeningStyle = configuredListen;
        schedule();
      },
      () => undefined,
    );
  };
  void invoke<UiPrefs>("ui_prefs").then(applyPrefs);
  void listen<UiPrefs>("ui://prefs", ({ payload }) => applyPrefs(payload));
  void listen<unknown>("capabilities://changed", () => refreshConfiguredListen());
  refreshConfiguredListen();
  void self.listen<NotchMessage>("notch://state", ({ payload }) => {
    if ((payload as { kind?: string }).kind === "tick") {
      pulseTick();
      return;
    }
    if ((payload as { kind?: string }).kind === "asked") {
      if (state.kind === "ask") {
        state = { kind: "idle" };
        renderPill();
      }
      return;
    }
    // The floating pill owns listening-session status/errors while it is visible; never duplicate them on the notch.
    if (stateTarget(payload, listeningPillVisible) === "pill" && isListeningStatus(payload)) {
      if (!isAlwaysListening(state)) {
        const style = payload.kind === "status" && payload.style ? payload.style : listeningStyle;
        state = {
          kind: "listen",
          continuous: true,
          style: style === "hold" ? "always" : style,
          cloud_audio: payload.kind === "status" ? Boolean(payload.cloud_audio) : true,
          paused: livePaused,
          screen_paused: payload.kind === "status" ? Boolean(payload.screen_paused) : liveScreenPaused,
          output: payload.kind === "status" ? payload.output ?? payload.audio_output ?? audioOutput : audioOutput,
        };
        renderPill();
      }
      return;
    }
    const next = acceptMessage(owner, payload);
    owner = next.owner;
    if (!next.accept) return;
    const { from: _from, ...rest } = payload;
    if (questionStays(state, rest.kind)) return;
    if ((payload.from === "live" || payload.from === "listen") && rest.kind === "idle") {
      livePaused = false;
      liveScreenPaused = false;
      listeningPillVisible = false;
    }
    if (rest.kind === "listen") {
      if (rest.style) listeningStyle = rest.style;
      const output = rest.output ?? rest.audio_output;
      if (output) audioOutput = output;
      if (typeof rest.paused === "boolean") livePaused = rest.paused;
      if (typeof rest.screen_paused === "boolean") liveScreenPaused = rest.screen_paused;
      if (payload.from === "live" || payload.from === "listen") listeningPillVisible = isAlwaysListening(rest);
    }
    if (rest.kind === "speak" || rest.kind === "status") {
      const output = rest.output ?? rest.audio_output;
      if (output) audioOutput = output;
    }
    if (rest.kind === "hand" || rest.kind === "paused") {
      const lifetime = handLifetime(rest);
      handUntil = lifetime === null ? 0 : Date.now() + lifetime;
      clearTimeout(handTimer);
      if (lifetime !== null) {
        handTimer = window.setTimeout(() => {
          handUntil = 0;
          const timedOut = afterHandTimeout(state);
          if (timedOut) {
            state = timedOut;
            renderPill();
          }
        }, lifetime);
      }
    } else if ((rest.kind === "idle" || rest.kind === "speak") && Date.now() < handUntil) return;
    else {
      handUntil = 0;
      clearTimeout(handTimer);
    }
    state = rest;
    // A new question ends Rewind; the asking overlay clears its own marks and the rest are cleared here.
    if (state.kind !== "idle") endRewind(true);
    renderPill();
  });
  void self.listen<boolean>("notch://quiet", ({ payload }) => {
    isQuiet = payload;
    renderPill();
  });
  void self.listen("notch://settings", () => {
    endRewind(true);
    if (!panelKind && state.kind === "hand") {
      handUntil = 0;
      clearTimeout(handTimer);
      state = { kind: "idle" };
    }
    openSettings();
  });
  void self.listen("notch://settings-closed", () => closePanel(true));
  void listen("notch://welcome", openWelcome);
  void self.listen("notch://rewind", () => void startRewind());
  void self.listen("notch://rewind-end", () => endRewind(true));
  addEventListener("keydown", (e) => {
    if (e.key === "Escape" && panelKind === "settings" && settingsClosesOn("esc")) closePanel(true);
  });
  setInterval(() => void refreshMedia(), MEDIA_POLL_MS);
  void listen<SystemChange>("island://system-change", ({ payload }) => island.notify(payload));
  void self.onDragDropEvent(({ payload }) => {
    if (panelKind) return;
    if (payload.type === "drop") island.drop(payload.paths);
    else island.dragOver(payload.type !== "leave");
  });
  // The island reads the pointer as Charlie Buddy's overlay did; capture keeps a dragged seek or volume bar following outside the window.
  addEventListener("pointermove", (e) => island.pointer(e.clientX, e.clientY));
  document.documentElement.addEventListener("pointerleave", () => island.pointer(-1, -1));
  addEventListener("pointerdown", (e) => {
    if (panelKind || e.button !== 0 || !island.click(e.clientX, e.clientY)) return;
    document.documentElement.setPointerCapture(e.pointerId);
  });
  for (const end of ["pointerup", "pointercancel", "lostpointercapture"]) addEventListener(end, () => island.release());
  // While Rewind is open the wheel steps through answers (down goes back); otherwise it is the island's, as in Charlie Buddy.
  addEventListener("wheel", (e) => (rewind ? stepRewind(e.deltaY) : island.wheel(e.deltaY, e.clientX, e.clientY)), { passive: true });
  addEventListener("resize", schedule);
  renderPill();
  // The page asks, so a first run cannot be missed while it is still loading.
  void invoke<boolean>("onboarding_due").then((due) => {
    if (due) openWelcome();
  }, () => undefined);
}

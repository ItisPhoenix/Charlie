import { createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { Settings } from "../settings/Settings";
import { Island, type IslandInput } from "../island/island";
import { islandBridge, type MediaWidgetState, type SystemChange } from "../island/bridge";
import { MediaFeed } from "../island/media";
import { OPTIONAL_TABS, POPUP_KINDS, enabledTabs } from "../island/model";
import "../island/island.css";
import { DEFAULT_PREFS, HAND_MS, HAND_SIZE, PILL_HEIGHT, REWIND_WIDTH, SETTINGS_SIZE, acceptMessage, pillWidth, rewindStep, tickerMs, windowDuring, type NotchMessage, type NotchState, type RewindEntry, type Size, type UiPrefs } from "./model";
import "./notch.css";

/** Matches the CSS size transition, so the window shrinks only after the shape has. */
const SHRINK_AFTER_MS = 480;
const MEDIA_POLL_MS = 1000;
const NO_MEDIA: MediaWidgetState = { available: false, title: null, artist: null, playing: null, positionMs: null, durationMs: null };
/** A dropdown's popup briefly takes focus from the page; only a lasting loss of focus closes Settings. */
const BLUR_GRACE_MS = 200;
/** Rewind folds away after this long without a step. */
const REWIND_IDLE_MS = 8000;

const BARS = "<span class='bars'><i></i><i></i><i></i><i></i><i></i></span>";

export function startNotch(): void {
  const self = getCurrentWebviewWindow();
  const shape = Object.assign(document.createElement("div"), { className: "notch" });
  const pill = Object.assign(document.createElement("button"), { type: "button", className: "pill" });
  pill.setAttribute("aria-label", "Open Charlie settings");
  const panel = Object.assign(document.createElement("div"), { className: "panel" });
  shape.append(pill, panel);
  document.body.append(shape);

  let state: NotchState = { kind: "idle" };
  let prefs: UiPrefs = DEFAULT_PREFS;
  let settings: Root | null = null;
  let size: Size = { width: 200, height: PILL_HEIGHT };
  let windowSize: Size = size;
  let owner: string | null = null;
  let windowTarget: Size = size;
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

  /** Charlie's own pill holds the notch while it listens, looks or speaks and while Settings is open; otherwise the island does. */
  const pillShown = (): boolean => state.kind !== "idle" || settings !== null || rewind !== null;

  const resize = (width: number, height: number): void => {
    shape.style.width = `${width}px`;
    shape.style.height = `${height}px`;
    size = { width, height };
    if (pillShown()) fitWindow(size);
  };

  const islandInput = (): IslandInput => ({
    viewportWidth: innerWidth,
    foreground: "normal",
    decisionPending: false,
    busy: false,
    visible: !pillShown(),
    dotColor: "#8b93a1",
    media,
    scene: null,
    idle: "clock",
    tabs: enabledTabs(OPTIONAL_TABS),
    surface: "solid",
    hideInFullscreen: false,
    openDelayMs: 250,
    closeDelayMs: 350,
    popupMs: 1800,
    popups: POPUP_KINDS,
  });

  const frame = (): void => {
    frameQueued = false;
    island.update(islandInput());
    const rect = island.rect();
    if (!pillShown() && rect) fitWindow({ width: rect.width, height: rect.height });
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
    schedule();
  };

  const island = new Island(document.body, {
    bridge: islandBridge,
    onChange: schedule,
    onAction: (action) => {
      if (action === "settings") return openSettings();
      const control = /^media-(play|pause|next|previous)$/.exec(action)?.[1];
      if (control) void islandBridge.mediaControl(control).then(refreshMedia, () => undefined);
    },
  });

  const renderPill = (): void => {
    pill.dataset.kind = rewind ? "rewind" : state.kind;
    pill.setAttribute("aria-label", rewind ? "Reopen this answer as a chat" : "Open Charlie settings");
    if (rewind && state.kind === "idle") {
      const entry = rewind.entries[rewind.index];
      const count = Object.assign(document.createElement("b"), { textContent: entry ? `${rewind.index + 1}/${rewind.entries.length}` : "" });
      const ask = Object.assign(document.createElement("span"), { className: "grow ask", textContent: entry ? entry.ask : "No answers kept yet" });
      pill.replaceChildren(Object.assign(document.createElement("span"), { className: "rw", textContent: "↶" }), count, ask);
      if (!settings) resize(REWIND_WIDTH, PILL_HEIGHT);
      shape.hidden = false;
      schedule();
      return;
    }
    if (state.kind === "idle") pill.innerHTML = "";
    else if (state.kind === "listen") pill.innerHTML = `<span class="grow">Listening</span>${BARS}`;
    else if (state.kind === "think") pill.innerHTML = `<span class="grow">Looking</span><span class="shimmer"></span>`;
    else if (state.kind === "act") {
      const doing = Object.assign(document.createElement("span"), { className: "grow ask", textContent: state.caption });
      pill.replaceChildren(Object.assign(document.createElement("i"), { className: "dot busy" }), doing);
    } else if (state.kind === "hand") {
      const eyebrow = Object.assign(document.createElement("span"), { className: "eyebrow", textContent: "Your turn" });
      const text = Object.assign(document.createElement("span"), { className: "text", textContent: state.caption });
      pill.replaceChildren(Object.assign(document.createElement("span"), { className: "handback" }));
      pill.firstElementChild?.append(eyebrow, text);
    }
    else if (prefs.captions === "notch" && state.caption) {
      const ticker = Object.assign(document.createElement("span"), { className: "ticker" });
      const line = Object.assign(document.createElement("span"), { textContent: state.caption });
      line.style.animationDuration = `${tickerMs(state.caption)}ms`;
      ticker.append(line);
      pill.innerHTML = BARS;
      pill.append(ticker);
    } else pill.innerHTML = `<span class="grow">Speaking</span>${BARS}`;
    shape.classList.toggle("hand", state.kind === "hand");
    const hand = state.kind === "hand";
    if (!settings) resize(hand ? HAND_SIZE.width : pillWidth(state, prefs.captions), hand ? HAND_SIZE.height : PILL_HEIGHT);
    shape.hidden = !pillShown();
    schedule();
  };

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
    if (settings || state.kind !== "idle") return;
    pressesWhileLoading = 0;
    const entries = await invoke<RewindEntry[]>("rewind_list").catch((): RewindEntry[] => []);
    const extra = pressesWhileLoading;
    pressesWhileLoading = null;
    rewind = { entries, index: -1 };
    for (let step = 0; step <= extra; step += 1) stepRewind(1);
    armRewindTimer();
    renderPill();
  };

  const openSettings = (): void => {
    if (state.kind === "hand") {
      // A click on the hand-back dismisses it.
      handUntil = 0;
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
    if (settings) return;
    settings = createRoot(panel);
    settings.render(createElement(Settings));
    shape.classList.add("open");
    shape.hidden = false;
    resize(SETTINGS_SIZE.width, SETTINGS_SIZE.height);
    // Settings without the keyboard could never close on Esc or blur, so a refused focus folds it straight back.
    void invoke<boolean>("notch_focus", { open: true, giveBack: false }).then((focused) => focused || closeSettings(false));
  };

  const closeSettings = (giveBack: boolean): void => {
    if (!settings) return;
    void invoke("notch_focus", { open: false, giveBack });
    settings.unmount();
    settings = null;
    shape.classList.remove("open");
    renderPill();
  };

  void invoke<UiPrefs>("ui_prefs").then((p) => {
    prefs = p;
    renderPill();
  });
  void listen<UiPrefs>("ui://prefs", ({ payload }) => {
    prefs = payload;
    renderPill();
  });
  void self.listen<NotchMessage>("notch://state", ({ payload }) => {
    const next = acceptMessage(owner, payload);
    owner = next.owner;
    if (!next.accept) return;
    const { from: _from, ...rest } = payload;
    if (rest.kind === "hand") {
      handUntil = Date.now() + HAND_MS;
      clearTimeout(handTimer);
      handTimer = window.setTimeout(() => {
        handUntil = 0;
        if (state.kind === "hand") {
          state = { kind: "idle" };
          renderPill();
        }
      }, HAND_MS);
    } else if ((rest.kind === "idle" || rest.kind === "speak") && Date.now() < handUntil) return;
    else handUntil = 0;
    state = rest;
    // A new question ends Rewind; the asking overlay clears its own marks and the rest are cleared here.
    if (state.kind !== "idle") endRewind(true);
    renderPill();
  });
  void self.listen("notch://settings", () => {
    endRewind(true);
    openSettings();
  });
  void self.listen("notch://rewind", () => void startRewind());
  void self.listen("notch://rewind-end", () => endRewind(true));
  void self.onFocusChanged(({ payload: focused }) => {
    if (!focused) setTimeout(() => !document.hasFocus() && closeSettings(false), BLUR_GRACE_MS);
  });
  addEventListener("keydown", (e) => e.key === "Escape" && closeSettings(true));
  pill.addEventListener("click", openSettings);
  setInterval(() => void refreshMedia(), MEDIA_POLL_MS);
  void listen<SystemChange>("island://system-change", ({ payload }) => island.notify(payload));
  void self.onDragDropEvent(({ payload }) => {
    if (settings) return;
    if (payload.type === "drop") island.drop(payload.paths);
    else island.dragOver(payload.type !== "leave");
  });
  // The island reads the pointer as Charlie Buddy's overlay did; capture keeps a dragged seek or volume bar following outside the window.
  addEventListener("pointermove", (e) => island.pointer(e.clientX, e.clientY));
  document.documentElement.addEventListener("pointerleave", () => island.pointer(-1, -1));
  addEventListener("pointerdown", (e) => {
    if (settings || e.button !== 0 || !island.click(e.clientX, e.clientY)) return;
    document.documentElement.setPointerCapture(e.pointerId);
  });
  for (const end of ["pointerup", "pointercancel", "lostpointercapture"]) addEventListener(end, () => island.release());
  // While Rewind is open the wheel steps through answers (down goes back); otherwise it is the island's, as in Charlie Buddy.
  addEventListener("wheel", (e) => (rewind ? stepRewind(e.deltaY) : island.wheel(e.deltaY, e.clientX, e.clientY)), { passive: true });
  addEventListener("resize", schedule);
  renderPill();
}

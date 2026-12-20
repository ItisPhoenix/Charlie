import { invoke } from "@tauri-apps/api/core";
import { emitTo, listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { CharlieCursor, type ActorEvent } from "./actor";
import { Comet } from "./comet";
import { lassoRegion, type Point } from "./lasso";
import { hush, speak } from "./speech";
import { AnnotationPainter, scalePoint } from "../annotate/painter";
import type { Scene3dPainter } from "../annotate/scene3d";
import { shouldRenderScene3d } from "../annotate/motion";
import { groupSteps, parseScript } from "../annotate/script";
import type { Draw3dPayload, DrawOp, DrawPayload, Scene3d, UiPayload } from "../annotate/types";
import { UiKit } from "../annotate/uiKit";
import { DEFAULT_PREFS, type NotchState, type UiPrefs } from "../notch/model";
import { applyGlass, applyTheme } from "../ui/themeMode";
import { plainError } from "../ui/plainError";
import "../ui/theme.css";
import { CHAT_WIDTH, chatHistory, chatPosition, type Exchange } from "./chat";
import { debugBoxesEnabled, drawDebugBoxes, type DebugItem, type DebugItemsPayload } from "./debugBoxes";
import { acceptsSay, showsImmediately } from "./sayDispatch";

type Gesture = "talk-start" | "talk-end" | "text-open" | "cancel";
type Cursor = { x: number; y: number; inside: boolean };
/** One sentence and its marks; `voiced` lines were already heard in Gemini Live's own voice. Live sends marks alone with an empty `say`. */
type Say = { turn: number; say: string; draw: DrawPayload | null; scene?: Draw3dPayload[]; next?: string[]; voiced: boolean; hands_free?: boolean };
type LessonMessage = { id: string; name: string; script: string; completedStep: number; log: string[] };
type LessonStepResult = { ok: boolean; target: string };

const PERF_EVERY_MS = 10_000;
const CAPTION_MS = 2600;
const NEXT_MS = 3000;
/** An error stays long enough to read. */
const ERROR_MS = 7000;
/** Focus that comes back this quickly (a menu key, a focus hop inside WebView2) does not close the chat. */
const BLUR_GRACE_MS = 150;
const DONE_MS = 900;

const CHAT_MARK = `<svg class="mark" viewBox="0 0 24 24" width="18" height="18" aria-hidden="true"><defs><linearGradient id="charlie-aurora" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#c4b5fd"></stop><stop offset="1" stop-color="#a5f3d0"></stop></linearGradient></defs><path d="M6.2 3.6c0-.9 1-1.4 1.7-.8l11 9.4c.7.6.3 1.7-.6 1.8l-4.6.4c-.4 0-.7.2-.9.5l-2.6 3.9c-.5.8-1.7.4-1.8-.5z" fill="url(#charlie-aurora)" stroke="var(--brand-highlightInk)" stroke-width="1.5" stroke-linejoin="round" vector-effect="non-scaling-stroke"></path></svg>`;

export const OVERLAY_STYLE = `
html, body { margin: 0; height: 100%; background: transparent; overflow: hidden; font: 13px/1.4 var(--ink-font); }
canvas { position: fixed; inset: 0; }
button, input { font: inherit; }
button { transition: transform .18s ease, filter .18s ease; }
button:not(:disabled):hover { filter: brightness(1.07); }
button:not(:disabled):active { transform: scale(.96); }
.bubble { position: fixed; max-width: min(300px, calc(100vw - 16px)); box-sizing: border-box; padding: 9px 13px; border-radius: var(--ink-bubR); color: var(--ink-pFg); background: var(--ink-pBg); border: var(--ink-pBd); box-shadow: var(--ink-nSh); opacity: 0; transform: translateY(4px); transition: opacity .18s ease, transform .18s ease; pointer-events: none; font-size: 12.5px; line-height: 1.45; overflow-wrap: anywhere; }
.bubble.show { opacity: 1; transform: none; }
.bubble.heard { opacity: .72; font-style: italic; }
.chat { position: fixed; width: min(${CHAT_WIDTH}px, calc(100vw - 24px)); box-sizing: border-box; padding: 12px; border-radius: var(--ink-chatR); color: var(--ink-pFg); background: var(--ink-chatBg); border: 1px solid var(--ink-hair); box-shadow: var(--ink-pSh); display: none; flex-direction: column; gap: 10px; animation: cpop .45s var(--ink-ease) both; }
.chat.show { display: flex; }
.chat .msgs { display: flex; flex-direction: column; gap: 10px; margin: 0; max-height: 260px; overflow-y: auto; padding: 0; scrollbar-width: thin; scrollbar-color: var(--ink-pLine) transparent; }
.chat .msgs:empty { display: none; }
.me, .them { font-size: 13.5px; line-height: 1.45; white-space: pre-wrap; overflow-wrap: anywhere; }
.me { align-self: flex-end; max-width: 80%; padding: 9px 12px; border-radius: 16px 16px 4px 16px; background: var(--ink-meBg); color: var(--ink-meFg); font-weight: 500; }
.them { align-self: flex-start; max-width: 88%; box-sizing: border-box; display: flex; gap: 7px; align-items: flex-start; padding: 9px 12px; border-radius: 16px 16px 16px 4px; border: 1px solid var(--ink-hair); background: var(--ink-islandBg); color: var(--ink-pFg); }
.them .mark { flex: 0 0 auto; margin-top: 2px; width: 15px; height: 15px; }
.them .text { flex: 1 1 auto; min-width: 0; }
.them.wait .text { color: var(--ink-pFg2); animation: waitpulse 1.2s ease-in-out infinite; }
@keyframes waitpulse { 50% { opacity: .55; } }
.ask { display: flex; align-items: center; gap: 8px; }
.ask input { flex: 1 1 auto; min-width: 0; height: 38px; box-sizing: border-box; padding: 0 12px; border: var(--ink-fBd); border-radius: var(--ink-fR); background: var(--ink-fBg); color: var(--ink-pFg); box-shadow: var(--ink-fSh); font-size: 13.5px; }
.ask input::placeholder { color: var(--ink-pFg2); }
.ask input:focus-visible { outline: 2px solid var(--ink-focus); outline-offset: 2px; }
.ask .send { display: grid; place-items: center; width: 38px; height: 38px; flex: none; cursor: pointer; border: var(--ink-bBd); border-radius: var(--ink-sendR); background: var(--ink-bBg); color: var(--ink-bFg); box-shadow: var(--ink-bSh); }
.ask .send:focus-visible { outline: 2px solid var(--ink-focus); outline-offset: 2px; }
.ask .send svg { width: 16px; height: 16px; }
.chat-hint { font-size: 11.5px; color: var(--ink-pFg2); }
.next { position: fixed; display: none; align-items: center; flex-wrap: wrap; gap: 6px; max-width: 420px; pointer-events: auto; }
.next.show { display: flex; }
.next::before { content: "Next"; margin-right: 1px; color: var(--ink-pFg2); font: 600 11px/1 var(--ink-font); }
.next button { border: var(--ink-b2Bd); border-radius: var(--ink-bR); padding: 7px 12px; background: var(--ink-b2Bg); color: var(--ink-b2Fg); font: 500 12px/1.2 var(--ink-font); cursor: pointer; box-shadow: var(--ink-b2Sh); transition: transform .18s ease, filter .18s ease; max-width: 100%; overflow-wrap: anywhere; }
.next button:hover { filter: brightness(1.07); }
.next button:focus-visible { outline: 2px solid var(--ink-focus); outline-offset: 2px; }
@media (prefers-reduced-motion: reduce) {
  *, *::before, *::after { animation: none !important; transition: opacity .15s ease !important; }
  .chat.show, .next button { animation: ink-reduced-fade .15s ease both !important; }
  .them.wait .text { animation: none !important; }
}
`;

/** Coalesces input-activity and scroll triggers into follow refreshes; an idle overlay never invokes it. */
export class FollowScheduler {
  private running = false;
  private rerun = false;
  constructor(
    private readonly refresh: () => Promise<void>,
    private readonly hasMarks: () => boolean,
  ) {}

  notify(): void {
    if (!this.hasMarks()) return;
    if (this.running) {
      this.rerun = true;
      return;
    }
    this.running = true;
    void this.refresh()
      .catch(() => undefined)
      .finally(() => {
        this.running = false;
        if (this.rerun) {
          this.rerun = false;
          this.notify();
        }
      });
  }
}

export function startOverlay(): void {
  const style = document.createElement("style");
  style.textContent = OVERLAY_STYLE;
  const canvas = document.createElement("canvas");
  const bubble = Object.assign(document.createElement("div"), { className: "bubble" });
  const card = Object.assign(document.createElement("div"), { className: "chat" });
  card.innerHTML = `<div class="msgs"></div><div class="ask"><input type="text" placeholder="Ask about your screen" aria-label="Ask Charlie" autocomplete="off" /><button type="button" class="send cbtn" aria-label="Send"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 19V5M6 11l6-6 6 6"/></svg></button></div><span class="chat-hint">Ctrl+Alt+Space opens this. Esc closes it.</span>`;
  const nextBar = Object.assign(document.createElement("div"), { className: "next" });
  const msgs = card.querySelector<HTMLElement>(".msgs");
  const input = card.querySelector("input");
  const send = card.querySelector<HTMLButtonElement>(".send");
  if (!msgs || !input || !send) return;
  document.head.append(style);
  document.body.append(canvas, bubble, card, nextBar);
  const g = canvas.getContext("2d");
  if (!g) return;

  const comet = new Comet();
  const actor = new CharlieCursor();
  const painter = new AnnotationPainter();
  let scene3d: Scene3dPainter | null = null;
  let scene3dLoad: Promise<Scene3dPainter | null> | null = null;
  const pendingScenes: Draw3dPayload[] = [];
  let debugItems: DebugItem[] = [];
  let turn = 0;
  let scriptRun = 0;
  let speaking: Promise<void>[] = [];
  let replyEnded: (() => void) | null = null;
  let lasso: Point[] = [];
  let drawingLasso = false;
  let talking = false;
  let handsFree = false;
  let inside = false;
  let cursor: Point = { x: innerWidth / 2, y: innerHeight / 2 };
  let explainedRect: { x: number; y: number; w: number; h: number } | null = null;
  let lastHeard = "";
  let messageTimer = 0;
  let nextTimer = 0;
  let dirty = true;
  let pointerHeld = false;
  /** Margin around the chat card and pills that still takes the pointer, in CSS pixels. */
  const POINTER_PAD = 8;
  const POINTER_EVERY_MS = 200;
  let frameTimes: number[] = [];
  let prefs: UiPrefs = DEFAULT_PREFS;
  /** The open chat's exchanges; empty when the card is closed. */
  let chat: Exchange[] = [];
  // The window's own listen: the global one would also receive events emitted to the other monitors' overlays.
  const self = getCurrentWebviewWindow();

  const motionQuery = typeof window.matchMedia === "function" ? window.matchMedia("(prefers-reduced-motion: reduce)") : null;
  let reducedMotion = motionQuery?.matches ?? false;
  const applyReducedMotion = (reduced: boolean): void => {
    reducedMotion = reduced;
    painter.setReducedMotion(reduced);
    comet.setReducedMotion(reduced);
    scene3d?.setReducedMotion(reduced);
  };
  applyReducedMotion(reducedMotion);
  motionQuery?.addEventListener("change", (event) => applyReducedMotion(event.matches));

  const ensureScene3d = (): Promise<Scene3dPainter | null> => {
    if (scene3d) return Promise.resolve(scene3d);
    if (!scene3dLoad) {
      scene3dLoad = import("../annotate/scene3d")
        .then((module) => {
          const loaded = new module.Scene3dPainter();
          loaded.setReducedMotion(reducedMotion);
          scene3d = loaded;
          for (const payload of pendingScenes.splice(0)) loaded.enqueue(payload);
          return loaded;
        })
        .catch(() => {
          scene3dLoad = null;
          return null;
        });
    }
    return scene3dLoad;
  };
  const enqueueScene = (payload: Draw3dPayload): void => {
    if (scene3d) scene3d.enqueue(payload);
    else {
      pendingScenes.push(payload);
      void ensureScene3d();
    }
    dirty = true;
  };
  const clearScene3d = (): void => {
    pendingScenes.length = 0;
    scene3d?.clear();
  };

  const kit = new UiKit({
    ensureScene3d,
    getScene3d: () => scene3d,
    removeScene3d: (groupId) => scene3d?.remove(groupId),
    saveNote: (title, text) => invoke<string>("ui_note_save", { title, text }),
    captureImage: (rect) => invoke<string>("ui_card_image", { x: rect.x, y: rect.y, w: rect.w, h: rect.h }),
    realModelsEnabled: () => prefs.real3d,
    onRegionsChanged: () => sendRegions(),
    viewport: () => ({ width: innerWidth, height: innerHeight }),
    cursor: () => cursor,
  });

  const followRefresh = new FollowScheduler(
    () =>
      invoke<{ updates: DrawPayload[]; removed: string[] }>("companion_follow_marks").then((result) => {
        for (const payload of result.updates) painter.replaceGroup(payload);
        for (const group of result.removed) painter.removeGroup(group);
        if (result.updates.length > 0 || result.removed.length > 0) dirty = true;
      }),
    () => painter.activeCount() > 0,
  );

  const showDraw = (payload: DrawPayload): void => {
    painter.enqueue(payload);
    const width = payload.canvasWidth > 0 ? payload.canvasWidth : 1280;
    const height = payload.canvasHeight > 0 ? payload.canvasHeight : 720;
    const now = performance.now();
    for (const op of payload.ops) {
      if (op.kind === "frame" || op.kind === "target" || op.kind === "circle" || op.kind === "point") {
        const size = scalePoint(Math.max(12, op.w), Math.max(12, op.h), width, height, innerWidth, innerHeight);
        if (op.kind === "frame") {
          const at = scalePoint(op.x, op.y, width, height, innerWidth, innerHeight);
          explainedRect = { x: at.x, y: at.y, w: size.x, h: size.y };
          comet.flyTo(at.x + size.x / 2, at.y + size.y / 2, now);
        } else {
          const at = scalePoint(op.x, op.y, width, height, innerWidth, innerHeight);
          explainedRect = { x: at.x - size.x / 2, y: at.y - size.y / 2, w: size.x, h: size.y };
          comet.flyTo(at.x, at.y, now);
        }
      }
    }
    followRefresh.notify();
    dirty = true;
  };

  const notch = (state: NotchState): void => void emitTo("island", "notch://state", { ...state, from: self.label });
  const applyPrefs = (next: UiPrefs): void => {
    prefs = next;
    comet.showTrail = next.trail;
    applyTheme(next.theme);
    applyGlass(next.glassNotch);
    if (!debugBoxesEnabled(next)) debugItems = [];
    kit.realModelsChanged();
    dirty = true;
  };
  void invoke<UiPrefs>("ui_prefs").then(applyPrefs);
  void listen<UiPrefs>("ui://prefs", ({ payload }) => applyPrefs(payload));
  void invoke<boolean>("live_continuous_active").then((active) => {
    handsFree = active;
    if (active) {
      comet.setState("listen", performance.now());
      dirty = true;
    }
  }, () => undefined);

  const resize = (): void => {
    const dpr = window.devicePixelRatio || 1;
    canvas.width = innerWidth * dpr;
    canvas.height = innerHeight * dpr;
    canvas.style.width = `${innerWidth}px`;
    canvas.style.height = `${innerHeight}px`;
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    dirty = true;
  };
  resize();
  addEventListener("resize", resize);

  const say = (text: string, ms = CAPTION_MS, heard = false, detail = ""): void => {
    bubble.classList.toggle("heard", heard);
    bubble.textContent = text;
    bubble.title = detail;
    bubble.classList.toggle("show", Boolean(text));
    clearTimeout(messageTimer);
    if (text && ms) messageTimer = window.setTimeout(() => say(""), ms);
  };

  /** Overlay click-through stays one owner: only its own open chat card, pills and kit item rects take the pointer. */
  const pointerRegions = (): { x: number; y: number; width: number; height: number }[] => [
    ...(pointerHeld
      ? [card, nextBar].flatMap((element) => {
          if (!element.classList.contains("show")) return [];
          const rect = element.getBoundingClientRect();
          if (rect.width <= 0 || rect.height <= 0) return [];
          return [{ x: rect.left - POINTER_PAD, y: rect.top - POINTER_PAD, width: rect.width + POINTER_PAD * 2, height: rect.height + POINTER_PAD * 2 }];
        })
      : []),
    ...kit.regions().map((rect) => ({ x: rect.x, y: rect.y, width: rect.w, height: rect.h })),
  ];
  let sentRegions = "";
  const sendRegions = (): void => {
    const regions = pointerRegions();
    const key = JSON.stringify(regions);
    if (key === sentRegions) return;
    sentRegions = key;
    void invoke("overlay_pointer", { regions }).catch(() => undefined);
  };
  // The card grows while a reply streams and moves when reopened, and kit items move/resize, so boxes are re-sent while held.
  window.setInterval(() => {
    if (pointerHeld || kit.visibleCount() > 0) sendRegions();
  }, POINTER_EVERY_MS);
  const holdPointer = (wanted: boolean): void => {
    pointerHeld = wanted;
    // Wait one frame so a card just shown or moved reports its final box.
    requestAnimationFrame(sendRegions);
  };

  const clearNext = (): void => {
    clearTimeout(nextTimer);
    nextTimer = 0;
    nextBar.classList.remove("show");
    nextBar.replaceChildren();
    holdPointer(chatOpen());
  };

  /** Suggestion pills sit under the open chat when there is one, otherwise just below the comet. */
  const placeNext = (): void => {
    if (!nextBar.classList.contains("show")) return;
    if (chatOpen()) {
      const rect = card.getBoundingClientRect();
      const width = Math.max(240, nextBar.offsetWidth);
      nextBar.style.left = `${Math.max(8, Math.min(rect.left, innerWidth - width - 8))}px`;
      nextBar.style.top = `${Math.max(8, Math.min(rect.bottom + 8, innerHeight - 56))}px`;
      return;
    }
    nextBar.style.left = `${Math.max(8, Math.min(comet.x + 18, innerWidth - 320))}px`;
    nextBar.style.top = `${Math.min(comet.y + 54, innerHeight - 80)}px`;
  };

  const showNext = (suggestions: string[]): void => {
    clearNext();
    if (suggestions.length === 0) return;
    for (const suggestion of suggestions) {
      const button = Object.assign(document.createElement("button"), { type: "button", textContent: suggestion });
      button.addEventListener("click", () => {
        clearNext();
        input.value = "";
        chat.push({ ask: suggestion, reply: "" });
        renderChat();
        void ask("text", suggestion, chatHistory(chat));
      });
      nextBar.append(button);
    }
    nextBar.classList.add("show");
    holdPointer(true);
    placeNext();
    nextTimer = window.setTimeout(() => clearNext(), NEXT_MS);
  };

  // A new turn or a cancel bumps `turn`, so lines still streaming for an older one are dropped.
  const stopTurn = (keepMarks = false): void => {
    turn += 1;
    scriptRun += 1;
    void invoke("companion_follow_clear");
    clearNext();
    // The superseded ask stops waiting for an end that will now never come.
    replyEnded?.();
    replyEnded = null;
    speaking = [];
    hush();
    if (!keepMarks) {
      painter.clear();
      clearScene3d();
      kit.refreshScenes();
    }
  };

  const chatOpen = (): boolean => card.classList.contains("show");

  const renderChat = (): void => {
    msgs.replaceChildren(
      ...chat.flatMap((exchange, index) => {
        const me = Object.assign(document.createElement("div"), { className: "me", textContent: exchange.ask });
        const waiting = !exchange.reply && index === chat.length - 1;
        const them = Object.assign(document.createElement("div"), { className: waiting ? "them wait" : "them" });
        them.innerHTML = CHAT_MARK;
        const label = Object.assign(document.createElement("span"), { className: "text", textContent: exchange.reply || "…" });
        if (exchange.detail) label.title = exchange.detail;
        them.append(label);
        return [me, them];
      }),
    );
    msgs.scrollTop = msgs.scrollHeight;
    placeNext();
  };

  /** Opens the chat card where it belongs and holds it there; Rewind reopens one with an earlier answer in it. */
  const openChat = (start: Exchange[]): void => {
    chat = start;
    renderChat();
    card.classList.add("show");
    holdPointer(true);
    const at = chatPosition(prefs.chat, comet, { width: innerWidth, height: innerHeight }, card.offsetHeight);
    card.style.left = `${at.left}px`;
    card.style.top = `${at.top}px`;
    placeNext();
    input.focus();
  };

  const ask = async (source: string, text?: string, history: Exchange[] = []): Promise<void> => {
    const region = source === "voice" ? lassoRegion(lasso) : null;
    stopTurn();
    const id = turn;
    comet.setState("think", performance.now());
    notch({ kind: "think" });
    lasso = [];
    dirty = true;
    // Lines and the command's answer travel separately, so settling waits for the explicit end-of-reply event.
    const ended = new Promise<void>((resolve) => {
      replyEnded = resolve;
    });
    try {
      await invoke("companion_ask", { turn: id, source, text: text ?? null, region, history });
      await ended;
      await Promise.all(speaking);
      if (id !== turn) return;
      say("");
      if (handsFree) {
        comet.setState("listen", performance.now());
        notch({ kind: "listen" });
      } else {
        notch({ kind: "idle" });
        comet.setState("done", performance.now());
        setTimeout(() => id === turn && !handsFree && comet.setState("idle", performance.now()), DONE_MS);
      }
    } catch (error) {
      if (id !== turn) return;
      comet.setState(handsFree ? "listen" : "idle", performance.now());
      notch({ kind: handsFree ? "listen" : "idle" });
      const info = plainError(error, "Something went wrong. Try again.");
      const last = chat.at(-1);
      if (chatOpen() && last) {
        last.reply = last.reply ? `${last.reply} (${info.text})` : info.text;
        last.detail = info.detail;
        renderChat();
      } else say(info.text, ERROR_MS, false, info.detail);
    }
  };

  const closeText = (): void => {
    card.classList.remove("show");
    input.value = "";
    chat = [];
    holdPointer(nextBar.classList.contains("show"));
    placeNext();
    void invoke("companion_text_closed");
  };

  /** Runs a saved interactive lesson: spoken beats, marks and 3D figures, waits for hover or click, and remembers finished steps. */
  const runLesson = async (lesson: LessonMessage): Promise<void> => {
    stopTurn();
    const run = scriptRun;
    let program: ReturnType<typeof parseScript>;
    try {
      program = parseScript(lesson.script);
    } catch (error) {
      const info = plainError(error, "Could not start the lesson. Try again.");
      say(info.text, ERROR_MS, false, info.detail);
      return;
    }
    const groups = groupSteps(program.events);
    const skipThrough = lesson.completedStep >= program.maxStep ? 0 : lesson.completedStep;
    let markIndex = 0;
    const applyBeat = (ops: DrawOp[], scenes: Scene3d[]): void => {
      markIndex += 1;
      if (ops.length > 0) {
        showDraw({ groupId: `lesson-${lesson.id}-${markIndex}`, canvasWidth: 1280, canvasHeight: 720, ops });
      }
      for (const scene of scenes) {
        enqueueScene({ groupId: `lesson-${lesson.id}-${markIndex}-3d`, canvasWidth: 1280, canvasHeight: 720, scene });
      }
      dirty = true;
    };
    for (const group of groups) {
      if (group.step <= skipThrough) continue;
      let beat: { say: string; ops: DrawOp[]; scenes: Scene3d[] } = { say: "", ops: [], scenes: [] };
      const flush = async (): Promise<void> => {
        if (!beat.say && beat.ops.length === 0 && beat.scenes.length === 0) return;
        const current = beat;
        beat = { say: "", ops: [], scenes: [] };
        if (!current.say) {
          applyBeat(current.ops, current.scenes);
          return;
        }
        if (run !== scriptRun) return;
        notch({ kind: "speak", caption: current.say });
        say(current.say);
        await speak(current.say, () => {
          if (run !== scriptRun) return;
          applyBeat(current.ops, current.scenes);
          dirty = true;
        });
      };
      try {
        for (const event of group.events) {
          if (run !== scriptRun) return;
          if (event.type === "say") {
            await flush();
            beat.say = event.text;
          } else if (event.type === "draw") {
            beat.ops.push(event.op);
          } else if (event.type === "scene3d") {
            beat.scenes.push(event.scene);
          } else if (event.type === "waitFor") {
            await flush();
            if (run !== scriptRun) return;
            notch({ kind: "act", caption: `Waiting for ${event.mode === "click" ? "a click on" : ""} ${event.target}`.trim() });
            const result = await invoke<LessonStepResult>("lesson_wait", { target: event.target, mode: event.mode });
            if (run !== scriptRun) return;
            if (!result.ok) throw new Error(`Could not finish waiting for ${event.target}.`);
            await new Promise<void>((resolve) => {
              setTimeout(resolve, 300);
            });
            await invoke("lessons_progress", { id: lesson.id, completedStep: null, log: `${event.mode === "click" ? "Clicked" : "Hovered"} ${event.target}` }).catch(() => undefined);
          } else if (event.type === "seen") {
            await flush();
            await invoke("lessons_progress", { id: lesson.id, completedStep: null, log: event.text }).catch(() => undefined);
          } else if (event.type === "askNext") {
            await flush();
            showNext(event.options.map(([label]) => label));
          }
        }
        await flush();
        if (run !== scriptRun) return;
        await invoke("lessons_progress", { id: lesson.id, completedStep: group.step, log: `Finished ${group.step}` }).catch(() => undefined);
      } catch (error) {
        if (run !== scriptRun) return;
        await invoke("lessons_progress", { id: lesson.id, completedStep: null, log: String(error) }).catch(() => undefined);
        const info = plainError(error, "Could not finish the lesson. Check what is on screen and try again.");
        say(info.text, ERROR_MS, false, info.detail);
        return;
      }
    }
    if (run === scriptRun) {
      await invoke("lessons_progress", { id: lesson.id, completedStep: program.maxStep, log: "Lesson complete" }).catch(() => undefined);
      say("Lesson finished.", 3500);
    }
  };

  const publishHint = (text: string, draw: DrawPayload | null): void => {
    if (draw) showDraw(draw);
    say(text, 5000);
    dirty = true;
  };

  void self.listen<Cursor>("companion://cursor", ({ payload }) => {
    if (payload.inside) cursor = { x: payload.x, y: payload.y };
    if (!payload.inside && !inside) return;
    inside = payload.inside;
    comet.follow(payload.x, payload.y, payload.inside);
    dirty = true;
  });

  // Background mode draws Charlie's own cursor to the control it is activating; the user's pointer is untouched.
  void self.listen<ActorEvent>("companion://actor", ({ payload }) => {
    actor.handle(payload, performance.now(), { width: innerWidth, height: innerHeight });
    dirty = true;
  });

  // The user's own words, live, on the monitor where the pointer is; Charlie's reply replaces them.
  void self.listen<string>("companion://heard", ({ payload }) => {
    lastHeard = payload;
    if (inside && prefs.captions === "cursor" && !chatOpen()) {
      say(payload, CAPTION_MS, true);
      dirty = true;
    }
  });

  void self.listen<UiPayload>("companion://ui", ({ payload }) => {
    if (kit.applyOps(payload, cursor, explainedRect) > 0) dirty = true;
  });
  void self.listen<null>("companion://ui-escape", () => {
    if (!chatOpen() && kit.closeTop()) dirty = true;
  });

  void self.listen<Say>("companion://say", ({ payload }) => {
    if (!acceptsSay(payload, turn)) return;
    if (payload.hands_free && payload.say && lastHeard) {
      kit.newTopic(lastHeard);
      lastHeard = "";
    }
    const show = (): void => {
      if (!acceptsSay(payload, turn)) return;
      comet.setState(payload.hands_free ? "listen" : "idle", performance.now());
      if (payload.draw) showDraw(payload.draw);
      if (payload.say) kit.saySpoken(payload.say);
      for (const scene of payload.scene ?? []) enqueueScene(scene);
      if (payload.next && payload.next.length > 0) showNext(payload.next);
      dirty = true;
      if (!payload.say) return;
      if (!payload.hands_free) notch({ kind: "speak", caption: payload.say });
      const last = chat.at(-1);
      if (chatOpen() && last) {
        last.reply = last.reply ? `${last.reply} ${payload.say}` : payload.say;
        renderChat();
      } else if (prefs.captions === "cursor") say(payload.say);
    };
    if (showsImmediately(payload)) show();
    else speaking.push(speak(payload.say, show));
  });
  // Hands-free Realtime keeps one session listening while it speaks and acts; the worker owns the notch during it.
  void self.listen<{ active: boolean }>("companion://live", ({ payload }) => {
    handsFree = payload.active;
    comet.setState(handsFree ? "listen" : "idle", performance.now());
    if (!handsFree) notch({ kind: "idle" });
    dirty = true;
  });
  void self.listen<null>("companion://clear", () => {
    painter.clear();
    clearScene3d();
    kit.refreshScenes();
    dirty = true;
  });

  void self.listen<LessonMessage>("companion://lesson", ({ payload }) => void runLesson(payload));
  void self.listen<{ text: string; draw: DrawPayload | null }>("companion://hint", ({ payload }) => publishHint(payload.text, payload.draw));

  // Marks placed by Charlie itself, such as a frame around the field that stopped it.
  void self.listen<DrawPayload>("companion://point", ({ payload }) => showDraw(payload));
  // Rewind's marks: an answer's marks redrawn where they were, or none to clear them.
  void self.listen<DrawPayload[]>("companion://replay", ({ payload }) => {
    painter.clear();
    for (const draw of payload) showDraw(draw);
    dirty = true;
  });
  void self.listen<DebugItemsPayload>("companion://debug-items", ({ payload }) => {
    if (!debugBoxesEnabled(prefs)) return;
    debugItems = payload.items;
    dirty = true;
  });
  // Input activity and wheel scrolling ask for one mark-follow refresh; there is no idle polling.
  void listen<null>("companion://input-activity", () => {
    followRefresh.notify();
    dirty = true;
  });
  addEventListener("wheel", () => followRefresh.notify(), { passive: true });
  addEventListener("scroll", () => followRefresh.notify(), { passive: true });
  void self.listen<Exchange>("companion://reopen", ({ payload }) => {
    stopTurn(true);
    say("");
    comet.setState("idle", performance.now());
    openChat([payload]);
    dirty = true;
  });

  void self.listen<number>("companion://say-end", ({ payload }) => {
    if (payload === turn) replyEnded?.();
  });

  void self.listen<Gesture>("companion://gesture", ({ payload }) => {
    const now = performance.now();
    if (payload === "talk-start") {
      stopTurn();
      talking = true;
      lasso = [];
      comet.setState("listen", now);
      notch({ kind: "listen" });
    } else if (payload === "talk-end") {
      talking = false;
      drawingLasso = false;
      say("");
      const heard = lastHeard;
      lastHeard = "";
      if (heard) kit.newTopic(heard);
      if (handsFree) {
        const region = lassoRegion(lasso);
        if (region) void invoke("live_circle", { region });
        lasso = [];
      } else void ask("voice");
    } else if (payload === "cancel") {
      stopTurn();
      talking = false;
      drawingLasso = false;
      lasso = [];
      card.classList.remove("show");
      input.value = "";
      chat = [];
      holdPointer(false);
      comet.setState(handsFree ? "listen" : "idle", now);
      notch({ kind: handsFree ? "listen" : "idle" });
      say("");
    } else {
      talking = false;
      say("");
      comet.setState("idle", now);
      openChat([]);
    }
    dirty = true;
  });

  addEventListener("pointerdown", (e) => {
    const target = e.target as HTMLElement | null;
    if (target && typeof target.closest === "function" && target.closest(".ui-kit-item")) return;
    // While the overlay holds pointer events for its card or pills, a click outside closes them and returns click-through.
    if (card.classList.contains("show") || nextBar.classList.contains("show")) {
      if (target && typeof target.nodeType === "number" && (card.contains(target) || nextBar.contains(target))) return;
      clearNext();
      if (card.classList.contains("show")) closeText();
      return;
    }
    if (!talking) return;
    drawingLasso = true;
    lasso = [{ x: e.clientX, y: e.clientY }];
  });
  addEventListener("pointermove", (e) => {
    if (!drawingLasso) return;
    lasso.push({ x: e.clientX, y: e.clientY });
    dirty = true;
  });
  addEventListener("pointerup", () => {
    drawingLasso = false;
  });

  const submit = (): void => {
    const text = input.value.trim();
    if (!text) return;
    kit.newTopic(text);
    // The card stays open: each answer lands in it and the next question follows on with the chat so far.
    const history = chatHistory(chat);
    input.value = "";
    chat.push({ ask: text, reply: "" });
    renderChat();
    void ask("text", text, history);
  };
  send.addEventListener("click", submit);
  input.addEventListener("keydown", (e) => {
    if (e.key === "Escape") closeText();
    if (e.key === "Enter") submit();
  });
  // A released Alt would open the window's system menu and pull the keyboard out of the chat; the chat keeps it.
  for (const type of ["keydown", "keyup"] as const) {
    input.addEventListener(type, (e) => {
      if (e.key === "Alt" || e.key === "F10") e.preventDefault();
    });
  }
  input.addEventListener("blur", () => {
    setTimeout(() => {
      if (!chatOpen()) return;
      if (document.hasFocus()) input.focus();
      else closeText();
    }, BLUR_GRACE_MS);
  });

  let lastPerf = performance.now();
  let raf = 0;
  const frame = (now: number): void => {
    raf = requestAnimationFrame(frame);
    if (kit.visibleCount() > 0) kit.render(now);
    const sceneActive = shouldRenderScene3d(scene3d?.activeCount() ?? 0, false);
    if (sceneActive) scene3d?.render(now, innerWidth, innerHeight);
    if (!dirty && !comet.animating(now) && !actor.animating(now) && painter.activeCount() === 0 && !sceneActive && !kit.animating(now)) return;
    const start = performance.now();
    dirty = false;
    comet.update(now);
    actor.update(now);
    placeNext();
    g.clearRect(0, 0, innerWidth, innerHeight);
    painter.render(g, innerWidth, innerHeight, now);
    if (debugBoxesEnabled(prefs) && debugItems.length > 0) drawDebugBoxes(g, debugItems, innerWidth, innerHeight);
    drawLasso(g, lasso);
    comet.draw(g, now);
    actor.draw(g, now);
    if (bubble.classList.contains("show")) {
      bubble.style.left = `${Math.max(8, Math.min(comet.x + 14, innerWidth - bubble.offsetWidth - 8))}px`;
      bubble.style.top = `${Math.max(8, Math.min(comet.y + 22, innerHeight - bubble.offsetHeight - 8))}px`;
    }
    frameTimes.push(performance.now() - start);
    if (now - lastPerf >= PERF_EVERY_MS) {
      lastPerf = now;
      reportPerf(frameTimes);
      frameTimes = [];
    }
  };
  raf = requestAnimationFrame(frame);
  window.addEventListener(
    "pagehide",
    () => {
      cancelAnimationFrame(raf);
      scene3d?.dispose();
    },
    { once: true },
  );
}

function drawLasso(g: CanvasRenderingContext2D, points: readonly Point[]): void {
  if (points.length < 2) return;
  g.lineCap = "round";
  g.lineJoin = "round";
  g.beginPath();
  g.moveTo(points[0].x, points[0].y);
  for (const p of points.slice(1)) g.lineTo(p.x, p.y);
  g.strokeStyle = "#1a1a1a";
  g.lineWidth = 5;
  g.stroke();
  g.strokeStyle = "#c4b5fd";
  g.lineWidth = 3.2;
  g.stroke();
}

function reportPerf(times: number[]): void {
  if (!times.length) return;
  const sorted = [...times].sort((a, b) => a - b);
  const at = (q: number): number => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))];
  void invoke("companion_perf", { frames: sorted.length, p50Ms: at(0.5), p95Ms: at(0.95), maxMs: sorted.at(-1) ?? 0 });
}

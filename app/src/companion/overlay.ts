import { invoke } from "@tauri-apps/api/core";
import { emitTo, listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { CharlieCursor, type ActorEvent } from "./actor";
import { Comet } from "./comet";
import { lassoRegion, type Point } from "./lasso";
import { hush, speak } from "./speech";
import { AnnotationPainter, scalePoint } from "../annotate/painter";
import type { Scene3dPainter } from "../annotate/scene3d";
import { groupSteps, parseScript } from "../annotate/script";
import type { Draw3dPayload, DrawOp, DrawPayload, Scene3d } from "../annotate/types";
import { DEFAULT_PREFS, type NotchState, type UiPrefs } from "../notch/model";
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

const STYLE = `
html, body { margin: 0; height: 100%; background: transparent; overflow: hidden; font: 13px/1.4 var(--c-font); }
canvas { position: fixed; inset: 0; }
.bubble { position: fixed; max-width: 300px; box-sizing: border-box; padding: 9px 13px; border-radius: 14px; color: var(--c-text); background: var(--c-glass); border: 1px solid var(--c-line); box-shadow: var(--c-shadow-sm); backdrop-filter: blur(18px); opacity: 0; transform: translateY(4px); transition: opacity .18s, transform .18s; pointer-events: none; font-size: 12.5px; line-height: 1.45; }
.bubble.show { opacity: 1; transform: none; }
.chat { position: fixed; width: ${CHAT_WIDTH}px; box-sizing: border-box; padding: 11px 12px 12px; border-radius: 18px; color: var(--c-text); background: var(--c-glass); backdrop-filter: blur(24px); border: 1px solid var(--c-line); box-shadow: var(--c-shadow); display: none; }
.chat.show { display: block; }
.chat-head { display: flex; align-items: center; justify-content: space-between; gap: 10px; padding: 1px 3px 9px; }
.chat-title { display: inline-flex; align-items: center; gap: 7px; color: var(--c-text); font: 650 12px/1 var(--c-display); letter-spacing: .01em; }
.chat-dot { width: 7px; height: 7px; border-radius: 50%; background: linear-gradient(135deg, var(--c-accent), var(--c-accent-2)); box-shadow: 0 0 0 3px color-mix(in srgb, var(--c-accent) 16%, transparent); }
.chat .pin { display: inline-flex; align-items: center; color: var(--c-text-3); }
.chat .pin kbd { padding: 2px 6px; border: 1px solid var(--c-line); border-radius: 5px; background: var(--c-surface-2); color: var(--c-text-2); font: 500 10px/1.2 var(--c-font); }
.chat .msgs { display: flex; flex-direction: column; gap: 8px; margin: 0 0 10px; max-height: 260px; overflow-y: auto; padding: 1px 2px 1px 1px; scrollbar-width: thin; scrollbar-color: var(--c-line-strong) transparent; }
.chat .msgs::-webkit-scrollbar { width: 6px; }
.chat .msgs::-webkit-scrollbar-thumb { background: var(--c-line-strong); border-radius: 999px; }
.chat .msgs:empty { display: none; }
.me, .them { max-width: 86%; padding: 8px 11px; border-radius: 14px; font-size: 12.5px; line-height: 1.45; white-space: pre-wrap; overflow-wrap: anywhere; }
.me { align-self: flex-end; background: color-mix(in srgb, var(--c-accent) 20%, var(--c-surface)); border: 1px solid color-mix(in srgb, var(--c-accent) 26%, transparent); color: var(--c-text); border-bottom-right-radius: 5px; }
.them { align-self: flex-start; background: var(--c-surface-2); border: 1px solid var(--c-line); color: var(--c-text); border-bottom-left-radius: 5px; }
.them.wait { color: var(--c-text-3); animation: waitpulse 1.2s ease-in-out infinite; }
@keyframes waitpulse { 50% { opacity: .55; } }
.ask { display: flex; align-items: center; gap: 8px; height: 38px; padding: 0 4px 0 12px; box-sizing: border-box; border-radius: 11px; background: var(--c-surface-2); border: 1px solid var(--c-line); transition: border-color .14s ease, box-shadow .14s ease; }
.ask:focus-within { border-color: color-mix(in srgb, var(--c-accent) 52%, var(--c-line)); box-shadow: 0 0 0 3px color-mix(in srgb, var(--c-accent) 16%, transparent); }
.ask input { flex: 1; min-width: 0; background: none; border: 0; color: var(--c-text); font: 12.5px/1.4 var(--c-font); outline: none; }
.ask input::placeholder { color: var(--c-text-3); }
.ask .send { display: grid; place-items: center; width: 28px; height: 28px; border-radius: 8px; flex: none; cursor: pointer; background: var(--c-surface); border: 1px solid var(--c-line); color: var(--c-text-2); transition: background .14s ease, color .14s ease, border-color .14s ease; }
.ask .send:hover { background: color-mix(in srgb, var(--c-accent) 16%, var(--c-surface)); border-color: color-mix(in srgb, var(--c-accent) 32%, var(--c-line)); color: var(--c-text); }
.ask .send:focus-visible { outline: 2px solid var(--c-accent); outline-offset: 1px; }
.ask .send svg { width: 13px; height: 13px; }
.next { position: fixed; display: none; align-items: center; flex-wrap: wrap; gap: 6px; max-width: 420px; pointer-events: auto; }
.next.show { display: flex; }
.next::before { content: "Next"; margin-right: 1px; color: var(--c-text-3); font: 600 10px/1 var(--c-font); letter-spacing: .08em; text-transform: uppercase; text-shadow: 0 1px 6px rgba(0,0,0,.4); }
.next button { border: 1px solid var(--c-line); border-radius: 999px; padding: 7px 12px; background: var(--c-glass); color: var(--c-text); font: 500 12px/1.2 var(--c-font); cursor: pointer; box-shadow: var(--c-shadow-sm); backdrop-filter: blur(14px); transition: background .14s ease, border-color .14s ease, transform 120ms ease; }
.next button:hover { background: color-mix(in srgb, var(--c-accent) 16%, var(--c-glass)); border-color: color-mix(in srgb, var(--c-accent) 42%, var(--c-line)); }
.next button:active { transform: scale(.97); }
@media (prefers-reduced-motion: reduce) { .them.wait { animation: none; } .bubble { transition: none; } }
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
  style.textContent = STYLE;
  const canvas = document.createElement("canvas");
  const bubble = Object.assign(document.createElement("div"), { className: "bubble" });
  const card = Object.assign(document.createElement("div"), { className: "chat" });
  card.innerHTML = `<div class="chat-head"><span class="chat-title"><i class="chat-dot"></i>Charlie</span><span class="pin"><kbd>Esc</kbd></span></div><div class="msgs"></div><div class="ask"><input placeholder="Ask Charlie" aria-label="Ask Charlie" /><button type="button" class="send" aria-label="Send"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 19V5M6 11l6-6 6 6"/></svg></button></div>`;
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
  let messageTimer = 0;
  let nextTimer = 0;
  let dirty = true;
  let pointerHeld = false;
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
      if (op.kind !== "point") continue;
      const at = scalePoint(op.x, op.y, width, height, innerWidth, innerHeight);
      comet.flyTo(at.x, at.y, now);
    }
    followRefresh.notify();
    dirty = true;
  };

  const notch = (state: NotchState): void => void emitTo("island", "notch://state", { ...state, from: self.label });
  const applyPrefs = (next: UiPrefs): void => {
    prefs = next;
    comet.showTrail = next.trail;
    document.documentElement.dataset.theme = next.theme;
    if (!debugBoxesEnabled(next)) debugItems = [];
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

  const say = (text: string, ms = CAPTION_MS): void => {
    bubble.textContent = text;
    bubble.classList.toggle("show", Boolean(text));
    clearTimeout(messageTimer);
    if (text && ms) messageTimer = window.setTimeout(() => say(""), ms);
  };

  /** The overlay is click-through except while talking or while its own buttons need pointer events. */
  const holdPointer = (wanted: boolean): void => {
    if (wanted === pointerHeld) return;
    pointerHeld = wanted;
    void invoke("overlay_pointer", { capture: wanted }).catch(() => undefined);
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
    }
  };

  const chatOpen = (): boolean => card.classList.contains("show");

  const renderChat = (): void => {
    msgs.replaceChildren(
      ...chat.flatMap((exchange, index) => {
        const me = Object.assign(document.createElement("div"), { className: "me", textContent: exchange.ask });
        const waiting = !exchange.reply && index === chat.length - 1;
        const them = Object.assign(document.createElement("div"), { className: waiting ? "them wait" : "them", textContent: exchange.reply || "…" });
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
      const last = chat.at(-1);
      if (chatOpen() && last) {
        last.reply = last.reply ? `${last.reply} (${String(error)})` : String(error);
        renderChat();
      } else say(String(error), ERROR_MS);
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
      say(String(error), ERROR_MS);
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
        say(String(error), ERROR_MS);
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

  void self.listen<Say>("companion://say", ({ payload }) => {
    if (!acceptsSay(payload, turn)) return;
    const show = (): void => {
      if (!acceptsSay(payload, turn)) return;
      comet.setState(payload.hands_free ? "listen" : "idle", performance.now());
      if (payload.draw) showDraw(payload.draw);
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
    // While the overlay holds pointer events for its card or pills, a click outside closes them and returns click-through.
    if (card.classList.contains("show") || nextBar.classList.contains("show")) {
      const target = e.target as Node | null;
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
  const frame = (now: number): void => {
    requestAnimationFrame(frame);
    scene3d?.render(now, innerWidth, innerHeight);
    if (!dirty && !comet.animating(now) && !actor.animating(now) && painter.activeCount() === 0 && (scene3d?.activeCount() ?? 0) === 0) return;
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
      bubble.style.left = `${Math.min(comet.x + 14, innerWidth - 300)}px`;
      bubble.style.top = `${comet.y + 22}px`;
    }
    frameTimes.push(performance.now() - start);
    if (now - lastPerf >= PERF_EVERY_MS) {
      lastPerf = now;
      reportPerf(frameTimes);
      frameTimes = [];
    }
  };
  requestAnimationFrame(frame);
}

function drawLasso(g: CanvasRenderingContext2D, points: readonly Point[]): void {
  if (points.length < 2) return;
  g.strokeStyle = "#8b5cf6";
  g.lineWidth = 3.2;
  g.lineCap = "round";
  g.lineJoin = "round";
  g.shadowColor = "rgba(139,92,246,.55)";
  g.shadowBlur = 10;
  g.beginPath();
  g.moveTo(points[0].x, points[0].y);
  for (const p of points.slice(1)) g.lineTo(p.x, p.y);
  g.stroke();
  g.shadowBlur = 0;
}

function reportPerf(times: number[]): void {
  if (!times.length) return;
  const sorted = [...times].sort((a, b) => a - b);
  const at = (q: number): number => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))];
  void invoke("companion_perf", { frames: sorted.length, p50Ms: at(0.5), p95Ms: at(0.95), maxMs: sorted.at(-1) ?? 0 });
}

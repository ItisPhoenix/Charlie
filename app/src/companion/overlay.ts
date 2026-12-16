import { invoke } from "@tauri-apps/api/core";
import { emitTo, listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { Comet } from "./comet";
import { lassoRegion, type Point } from "./lasso";
import { hush, speak } from "./speech";
import { AnnotationPainter } from "../annotate/painter";
import type { DrawPayload } from "../annotate/types";
import { DEFAULT_PREFS, type NotchState, type UiPrefs } from "../notch/model";

type Gesture = "talk-start" | "talk-end" | "text-open" | "cancel";
type Cursor = { x: number; y: number; inside: boolean };
type Say = { turn: number; say: string; draw: DrawPayload | null };

const PERF_EVERY_MS = 10_000;
const MESSAGE_MS = 2600;
const DONE_MS = 900;

const STYLE = `
html, body { margin: 0; height: 100%; background: transparent; overflow: hidden; font: 13px/1.4 "Segoe UI Variable", "Segoe UI", system-ui, sans-serif; }
canvas { position: fixed; inset: 0; }
.bubble { position: fixed; max-width: 280px; padding: 8px 12px; border-radius: 12px; color: #f4f4fb; background: rgba(22,24,38,.82); border: 1px solid rgba(255,255,255,.1); backdrop-filter: blur(16px); opacity: 0; transform: translateY(4px); transition: opacity .18s, transform .18s; pointer-events: none; }
.bubble.show { opacity: 1; transform: none; }
.ask { position: fixed; width: 320px; padding: 9px 12px; border-radius: 12px; color: #f4f4fb; background: rgba(22,24,38,.9); border: 1px solid rgba(255,255,255,.16); outline: none; font: inherit; display: none; }
.ask.show { display: block; }
`;

export function startOverlay(): void {
  const style = document.createElement("style");
  style.textContent = STYLE;
  const canvas = document.createElement("canvas");
  const bubble = Object.assign(document.createElement("div"), { className: "bubble" });
  const input = Object.assign(document.createElement("input"), { className: "ask", placeholder: "Ask Charlie" });
  document.head.append(style);
  document.body.append(canvas, bubble, input);
  const g = canvas.getContext("2d");
  if (!g) return;

  const comet = new Comet();
  const painter = new AnnotationPainter();
  let turn = 0;
  let speaking: Promise<void>[] = [];
  let replyEnded: (() => void) | null = null;
  let lasso: Point[] = [];
  let drawingLasso = false;
  let talking = false;
  let inside = false;
  let messageTimer = 0;
  let dirty = true;
  let frameTimes: number[] = [];
  let prefs: UiPrefs = DEFAULT_PREFS;
  // The window's own listen: the global one would also receive events emitted to the other monitors' overlays.
  const self = getCurrentWebviewWindow();

  const notch = (state: NotchState): void => void emitTo("island", "notch://state", { ...state, from: self.label });
  const applyPrefs = (next: UiPrefs): void => {
    prefs = next;
    comet.showTrail = next.trail;
  };
  void invoke<UiPrefs>("ui_prefs").then(applyPrefs);
  void listen<UiPrefs>("ui://prefs", ({ payload }) => applyPrefs(payload));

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

  const say = (text: string, ms = 0): void => {
    bubble.textContent = text;
    bubble.classList.toggle("show", Boolean(text));
    clearTimeout(messageTimer);
    if (ms) messageTimer = window.setTimeout(() => say(""), ms);
  };

  // A new turn or a cancel bumps `turn`, so lines still streaming for an older one are dropped.
  const stopTurn = (): void => {
    turn += 1;
    speaking = [];
    hush();
    painter.clear();
  };

  const ask = async (source: string, text?: string): Promise<void> => {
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
      await invoke("companion_ask", { turn: id, source, text: text ?? null, region });
      await ended;
      await Promise.all(speaking);
      if (id !== turn) return;
      say("");
      notch({ kind: "idle" });
      comet.setState("done", performance.now());
      setTimeout(() => id === turn && comet.setState("idle", performance.now()), DONE_MS);
    } catch (error) {
      if (id !== turn) return;
      comet.setState("idle", performance.now());
      notch({ kind: "idle" });
      say(String(error), MESSAGE_MS);
    }
  };

  const closeText = (): void => {
    input.classList.remove("show");
    input.value = "";
    void invoke("companion_text_closed");
  };

  void self.listen<Cursor>("companion://cursor", ({ payload }) => {
    if (!payload.inside && !inside) return;
    inside = payload.inside;
    comet.follow(payload.x, payload.y, payload.inside);
    dirty = true;
  });

  void self.listen<Say>("companion://say", ({ payload }) => {
    if (payload.turn !== turn) return;
    const started = speak(payload.say, () => {
      if (payload.turn !== turn) return;
      comet.setState("idle", performance.now());
      notch({ kind: "speak", caption: payload.say });
      if (prefs.captions === "cursor") say(payload.say);
      if (payload.draw) painter.enqueue(payload.draw);
      dirty = true;
    });
    speaking.push(started);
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
      void ask("voice");
    } else if (payload === "cancel") {
      stopTurn();
      talking = false;
      drawingLasso = false;
      lasso = [];
      input.classList.remove("show");
      input.value = "";
      comet.setState("idle", now);
      notch({ kind: "idle" });
      say("");
    } else {
      talking = false;
      say("");
      comet.setState("idle", now);
      input.style.left = `${Math.min(comet.x + 14, innerWidth - 340)}px`;
      input.style.top = `${Math.min(comet.y + 22, innerHeight - 60)}px`;
      input.classList.add("show");
      input.focus();
    }
    dirty = true;
  });

  addEventListener("pointerdown", (e) => {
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

  input.addEventListener("keydown", (e) => {
    if (e.key === "Escape") closeText();
    if (e.key === "Enter" && input.value.trim()) {
      const text = input.value.trim();
      closeText();
      void ask("text", text);
    }
  });
  input.addEventListener("blur", () => {
    if (input.classList.contains("show")) closeText();
  });

  let lastPerf = performance.now();
  const frame = (now: number): void => {
    requestAnimationFrame(frame);
    if (!dirty && !comet.animating(now) && painter.activeCount() === 0) return;
    const start = performance.now();
    dirty = false;
    comet.update(now);
    g.clearRect(0, 0, innerWidth, innerHeight);
    painter.render(g, innerWidth, innerHeight, now);
    drawLasso(g, lasso);
    comet.draw(g, now);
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

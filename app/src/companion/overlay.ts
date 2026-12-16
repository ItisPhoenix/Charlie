import { invoke } from "@tauri-apps/api/core";
import { emitTo, listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { Comet } from "./comet";
import { lassoRegion, type Point } from "./lasso";
import { hush, speak } from "./speech";
import { AnnotationPainter } from "../annotate/painter";
import type { DrawPayload } from "../annotate/types";
import { DEFAULT_PREFS, type NotchState, type UiPrefs } from "../notch/model";
import { CHAT_WIDTH, chatHistory, chatPosition, type Exchange } from "./chat";

type Gesture = "talk-start" | "talk-end" | "text-open" | "cancel";
type Cursor = { x: number; y: number; inside: boolean };
/** One sentence and its marks; `voiced` lines were already heard in Gemini Live's own voice. Live sends marks alone with an empty `say`. */
type Say = { turn: number; say: string; draw: DrawPayload | null; voiced: boolean };

const PERF_EVERY_MS = 10_000;
/** An error stays long enough to read. */
const ERROR_MS = 7000;
/** Focus that comes back this quickly (a menu key, a focus hop inside WebView2) does not close the chat. */
const BLUR_GRACE_MS = 150;
const DONE_MS = 900;

const STYLE = `
html, body { margin: 0; height: 100%; background: transparent; overflow: hidden; font: 13px/1.4 "Segoe UI Variable", "Segoe UI", system-ui, sans-serif; }
canvas { position: fixed; inset: 0; }
.bubble { position: fixed; max-width: 280px; padding: 8px 12px; border-radius: 12px; color: #f4f4fb; background: rgba(22,24,38,.82); border: 1px solid rgba(255,255,255,.1); backdrop-filter: blur(16px); opacity: 0; transform: translateY(4px); transition: opacity .18s, transform .18s; pointer-events: none; }
.bubble.show { opacity: 1; transform: none; }
.chat { position: fixed; width: ${CHAT_WIDTH}px; box-sizing: border-box; padding: 12px; border-radius: 18px; color: #f4f4fb; background: rgba(14,14,16,.92); backdrop-filter: blur(20px); border: 1px solid rgba(255,255,255,.1); box-shadow: 0 18px 50px rgba(0,0,0,.4); display: none; }
.chat.show { display: block; }
.chat .pin { position: absolute; right: 12px; top: 8px; font-size: 11px; color: rgba(244,244,251,.42); }
.chat .msgs { display: flex; flex-direction: column; gap: 6px; margin: 14px 0 10px; max-height: 260px; overflow-y: auto; }
.chat .msgs:empty { display: none; }
.me, .them { max-width: 85%; padding: 6px 11px; border-radius: 14px; white-space: pre-wrap; overflow-wrap: anywhere; }
.me { align-self: flex-end; background: #a5b4fc; color: #0b1020; border-bottom-right-radius: 5px; }
.them { align-self: flex-start; background: #1f1f22; border-bottom-left-radius: 5px; }
.them.wait { color: rgba(244,244,251,.5); }
.ask { display: flex; align-items: center; gap: 8px; height: 36px; padding: 0 4px 0 14px; border-radius: 999px; background: #1a1a1d; border: 1px solid rgba(255,255,255,.1); }
.ask input { flex: 1; min-width: 0; background: none; border: 0; color: #f4f4fb; font: inherit; outline: none; }
.ask input::placeholder { color: rgba(244,244,251,.42); }
.ask .send { display: grid; place-items: center; width: 28px; height: 28px; border-radius: 50%; flex: none; background: rgba(255,255,255,.08); color: rgba(244,244,251,.7); }
.ask .send svg { width: 14px; height: 14px; }
`;

export function startOverlay(): void {
  const style = document.createElement("style");
  style.textContent = STYLE;
  const canvas = document.createElement("canvas");
  const bubble = Object.assign(document.createElement("div"), { className: "bubble" });
  const card = Object.assign(document.createElement("div"), { className: "chat" });
  card.innerHTML = `<span class="pin">Esc to close</span><div class="msgs"></div><div class="ask"><input placeholder="Ask Charlie" aria-label="Ask Charlie" /><span class="send"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 19V5M6 11l6-6 6 6"/></svg></span></div>`;
  const msgs = card.querySelector<HTMLElement>(".msgs");
  const input = card.querySelector("input");
  if (!msgs || !input) return;
  document.head.append(style);
  document.body.append(canvas, bubble, card);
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
  /** The open chat's exchanges; empty when the card is closed. */
  let chat: Exchange[] = [];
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
  const stopTurn = (keepMarks = false): void => {
    turn += 1;
    // The superseded ask stops waiting for an end that will now never come.
    replyEnded?.();
    replyEnded = null;
    speaking = [];
    hush();
    if (!keepMarks) painter.clear();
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
  };

  /** Opens the chat card where it belongs and holds it there; Rewind reopens one with an earlier answer in it. */
  const openChat = (start: Exchange[]): void => {
    chat = start;
    renderChat();
    card.classList.add("show");
    const at = chatPosition(prefs.chat, comet, { width: innerWidth, height: innerHeight }, card.offsetHeight);
    card.style.left = `${at.left}px`;
    card.style.top = `${at.top}px`;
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
      notch({ kind: "idle" });
      comet.setState("done", performance.now());
      setTimeout(() => id === turn && comet.setState("idle", performance.now()), DONE_MS);
    } catch (error) {
      if (id !== turn) return;
      comet.setState("idle", performance.now());
      notch({ kind: "idle" });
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
    const show = (): void => {
      if (payload.turn !== turn) return;
      comet.setState("idle", performance.now());
      if (payload.draw) painter.enqueue(payload.draw);
      dirty = true;
      if (!payload.say) return;
      notch({ kind: "speak", caption: payload.say });
      const last = chat.at(-1);
      if (chatOpen() && last) {
        last.reply = last.reply ? `${last.reply} ${payload.say}` : payload.say;
        renderChat();
      } else if (prefs.captions === "cursor") say(payload.say);
    };
    if (payload.voiced || !payload.say) show();
    else speaking.push(speak(payload.say, show));
  });

  // Rewind's marks: an answer's marks redrawn where they were, or none to clear them.
  void self.listen<DrawPayload[]>("companion://replay", ({ payload }) => {
    painter.clear();
    for (const draw of payload) painter.enqueue(draw);
    dirty = true;
  });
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
      void ask("voice");
    } else if (payload === "cancel") {
      stopTurn();
      talking = false;
      drawingLasso = false;
      lasso = [];
      card.classList.remove("show");
      input.value = "";
      chat = [];
      comet.setState("idle", now);
      notch({ kind: "idle" });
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
      // The card stays open: each answer lands in it and the next question follows on with the chat so far.
      const text = input.value.trim();
      const history = chatHistory(chat);
      input.value = "";
      chat.push({ ask: text, reply: "" });
      renderChat();
      void ask("text", text, history);
    }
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

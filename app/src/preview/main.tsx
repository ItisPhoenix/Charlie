import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import "../ui/theme.css";
import "../island/island.css";
import "../notch/notch.css";
import "../livepill/livepill.css";
import "../preview/preview.css";
import { emptyHistory, fitOpenHeight, OPEN_HEIGHT, OPEN_HEIGHT_EXPANDED, OPEN_WIDTH, OPEN_WIDTH_EXPANDED, TABS, type Tab } from "../island/model";
import { ambienceLayers, idleView, liveView, openView, popupView, type OpenInput } from "../island/views";
import { openContentHeight } from "../island/layout";
import { rewindCardView, pillView, type PillRender } from "../notch/pills";
import type { NotchState, RewindEntry } from "../notch/model";
import { livePillHtml, type Job, type LiveListenState, type LivePillStatus } from "../livepill/model";
import { Onboarding } from "../onboarding/Onboarding";
import { Comet } from "../companion/comet";
import { ControlLight } from "../companion/control";
import { OVERLAY_STYLE } from "../companion/overlay";
import { Settings } from "../settings/Settings";
import type { PageId } from "../settings/settingsModel";
import { applyAmbient, applyGlass, applyTheme, ambientTintHtml } from "../ui/themeMode";
import { installMock } from "./mock";

const params = new URLSearchParams(window.location.search);
installMock(params);

const MARK_PATH = "M6.2 3.6c0-.9 1-1.4 1.7-.8l11 9.4c.7.6.3 1.7-.6 1.8l-4.6.4c-.4 0-.7.2-.9.5l-2.6 3.9c-.5.8-1.7.4-1.8-.5z";
const scr = params.get("scr") ?? "settings";
const glass = params.get("glass") === "true";
const surface = glass ? "glass" : "solid";
const theme = params.get("theme");
applyTheme(theme === "light" || theme === "system" ? theme : "dark");
applyGlass(glass);
const page = (params.get("page") ?? "brain") as PageId;
const step = Number(params.get("step") ?? 0);
const itab = (params.get("itab") ?? "now") as Tab;
const open = params.get("open") !== "false";
const SAMPLE_COVER_SVG = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256">
  <rect width="256" height="256" fill="#18181a"/>
  <circle cx="196" cy="68" r="46" fill="#c4b5fd"/>
  <path d="M0 156 L48 115 L94 144 L144 102 L200 148 L256 122 L256 256 L0 256Z" fill="#8a877f" opacity=".65"/>
  <path d="M0 178 L64 148 L120 168 L184 136 L256 170 L256 256 L0 256Z" fill="#202023"/>
  <rect x="36" y="164" width="92" height="54" rx="5" fill="#f4f1ea"/>
  <path d="M82 164v54" stroke="#8a877f" stroke-width="3"/>
  <path d="M48 178h24M48 190h24M48 202h18M94 178h24M94 190h24M94 202h18" stroke="#1a1a1a" stroke-width="3" stroke-linecap="round"/>
  <rect x="176" y="154" width="48" height="62" rx="8" fill="#e5484d"/>
  <rect x="182" y="160" width="36" height="50" rx="4" fill="#18181a" opacity=".35"/>
  <circle cx="58" cy="70" r="2" fill="#f4f1ea" opacity=".8"/>
  <circle cx="84" cy="44" r="1.6" fill="#f4f1ea" opacity=".7"/>
  <circle cx="122" cy="76" r="1.8" fill="#f4f1ea" opacity=".7"/>
  <circle cx="150" cy="38" r="1.4" fill="#f4f1ea" opacity=".6"/>
</svg>`;
const SAMPLE_COVER = `data:image/svg+xml,${encodeURIComponent(SAMPLE_COVER_SVG)}`;
const previewCover = (): string | null => (params.get("cover") === "none" ? null : SAMPLE_COVER);
const ambientEnabled = params.get("ambient") === "true";
applyAmbient(ambientEnabled, previewCover());

function ReplayChrome() {
  return (
    <div className="pv-replay">
      <button type="button" className="pv-play">
        <svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor" aria-hidden="true">
          <path d="M7 4v16l13-8z" />
        </svg>
        Play the drop down
      </button>
      <button type="button" className="pv-slow" aria-pressed="false">
        <i aria-hidden="true" />
        Slow motion
      </button>
    </div>
  );
}

function Stage({ minHeight, light = false, children }: { minHeight: number; light?: boolean; children: ReactNode }) {
  return (
    <div className="pv-wrap">
      <div className={`pv-stage ${light ? "pv-light" : "pv-desk"}`} style={{ minHeight }}>
        {children}
      </div>
    </div>
  );
}

function SettingsScene() {
  if (!open) {
    const date = new Date(2026, 11, 18, 10, 24);
    return (
      <Stage minHeight={700}>
        <div className="pv-notch-closed">
          <div className="island" data-mode="idle" data-idle="clock" data-surface={surface} style={{ position: "relative", left: "auto", transform: "none", width: 176, height: 36 }}>
            <div className="isl-content" dangerouslySetInnerHTML={{ __html: idleView(date, "var(--ink-pFg)", "clock") }} />
          </div>
          <p>Click the notch to drop Settings down.</p>
        </div>
        <ReplayChrome />
      </Stage>
    );
  }
  return (
    <Stage minHeight={700}>
      <div className="pv-panel-hang">
        <span className="pv-shoulder left" aria-hidden="true" />
        <span className="pv-shoulder right" aria-hidden="true" />
        <div className="pv-settings-shell" data-ambient={ambientEnabled ? "on" : "off"}>
          {ambientEnabled && <div dangerouslySetInnerHTML={{ __html: ambientTintHtml(true) }} />}
          <Settings initialPage={page} />
        </div>
      </div>
      <ReplayChrome />
    </Stage>
  );
}

function WelcomeScene() {
  return (
    <Stage minHeight={700}>
      <div className="pv-panel-hang pv-welcome-hang">
        <span className="pv-shoulder left" aria-hidden="true" />
        <span className="pv-shoulder right" aria-hidden="true" />
        <div className="pv-settings-shell">
          <Onboarding initialStep={step} state={{ kind: "listen", continuous: true, style: "wake" }} />
        </div>
      </div>
    </Stage>
  );
}

const ISLAND_TABS: readonly Tab[] = TABS.map((item) => item.name);

function islandInputs(): OpenInput {
  const now = new Date();
  const long = params.get("long") === "true";
  const stopped = params.get("stopped") === "true";
  const expanded = params.get("expanded") === "true";
  const cover = previewCover();
  const configuredListen = (params.get("listen") ?? "always") as "hold" | "wake" | "always";
  const pausedQuery = params.get("paused") === "true";
  const emptyQuery = params.get("empty") === "true";
  const media = emptyQuery
    ? { available: false, title: null, artist: null, playing: null, positionMs: null, durationMs: null }
    : long
      ? { available: true, title: "A Very Long Song Title That Keeps Going Until It Finally Stops", artist: "The Extremely Long Artist Name Featuring Several Collaborators", sourceApp: "Spotify", playing: !pausedQuery, positionMs: 72_000, durationMs: 188_000 }
      : { available: true, title: "Midnight Study", artist: "Lofi Radio", sourceApp: "Spotify", playing: !pausedQuery, positionMs: 72_000, durationMs: 188_000 };
  const clips = [
    { id: 7, kind: "text" as const, text: "cargo build --release", preview: null, atMs: now.getTime() - 10_000 },
    { id: 8, kind: "text" as const, text: "https://example.com/charlie-notes", preview: null, atMs: now.getTime() - 4 * 60_000 },
    { id: 9, kind: "text" as const, text: "Meeting moved to 4 PM", preview: null, atMs: now.getTime() - 60 * 60_000 },
  ];
  const tasks = {
    cpu: 23,
    ramUsedMb: 9.7 * 1024,
    ramTotalMb: 16 * 1024,
    diskBps: 1.2 * MB,
    netDownBps: 310 * 1024,
    netUpBps: 30 * 1024,
    processes: 214,
    uptimeS: 120,
    gpu: 8,
    gpuEngine: "3D",
    diskPercent: 30,
    netPercent: 18,
    top: (long
      ? [{ name: "Windows Security Health Service", cpu: 9, ramMb: 1840 }, { name: "Microsoft Visual Studio Code", cpu: 6, ramMb: 1210 }, { name: "Charlie Cursor Companion", cpu: 3, ramMb: 410 }]
      : [{ name: "Brave", cpu: 9, ramMb: 1840 }, { name: "Code", cpu: 6, ramMb: 1210 }, { name: "Charlie", cpu: 3, ramMb: 410 }]) as never,
  };
  return {
    tab: itab,
    tabs: ISLAND_TABS,
    media,
    cover,
    dock: long ? ["Windows Security Health Service", "Microsoft Edge", "File Explorer", "Terminal"] : ["Chrome", "Discord", "File Explorer", "Terminal"],
    icons: {},
    shelf: long ? ["Downloads/Resume_Example_2026_Final_Approved_Version.pdf", "Desktop/notch-ideas-with-a-very-long-file-name.png"] : ["Downloads/Resume_Example.pdf", "Desktop/notch-ideas.png"],
    clips,
    tasks,
    history: Array.from({ length: 40 }, (_, i) => i).reduce((h, i) => ({ cpu: [...h.cpu, 20 + 12 * Math.sin(i / 3)], gpu: [...h.gpu, 8 + 6 * Math.sin(i / 5)], ram: [...h.ram, 58 + 3 * Math.sin(i / 7)], disk: [...h.disk, 600_000 + 500_000 * Math.sin(i / 2)], net: [...h.net, 300_000 + 200_000 * Math.cos(i / 4)] }), emptyHistory()),
    volume: { percent: 64, muted: false },
    seek: null,
    now,
    expanded,
    listeningStyle: "wake",
    configuredListen,
    listeningStopped: stopped,
    audioOutput: long ? "Headphones (WH-1000XM4 Bluetooth)" : "Earphones",
    micPaused: false,
    screenPaused: false,
  };
}

const MB = 1024 * 1024;

function IdleForms() {
  const date = new Date(2026, 11, 18, 10, 24);
  const cover = previewCover();
  const ambientOn = params.get("ambient") !== "false";
  const media = { available: true, title: "Midnight Study", artist: "Lofi Radio, Spotify", playing: true, positionMs: 0, durationMs: 0 };
  const ambient = Boolean(ambientOn && media.playing && cover);
  const islandStyle = (width: number, height: number): CSSProperties => ({ position: "relative", left: "auto", transform: "none", width, height });
  return (
    <div className="pv-idle-section">
      <h3>When closed</h3>
      <div className="pv-idle-grid">
        <figure className="pv-idle-figure">
          <div className="pv-idle-wrap" style={{ width: 176 }}>
            <div className="island" data-mode="idle" data-idle="clock" data-surface={surface} style={islandStyle(176, 36)}>
              <div className="isl-content" dangerouslySetInnerHTML={{ __html: idleView(date, "var(--ink-pFg)", "clock") }} />
            </div>
          </div>
          <figcaption>Clock, the default</figcaption>
        </figure>
        <figure className="pv-idle-figure">
          <div className="pv-idle-wrap" style={{ width: 112 }}>
            <div className="island" data-mode="idle" data-idle="line" data-surface={surface} style={islandStyle(112, 6)} />
          </div>
          <figcaption>Minimized line</figcaption>
        </figure>
        <figure className="pv-idle-figure">
          <div className="pv-idle-wrap" style={{ width: 300 }}>
            <div className="island" data-mode="live" data-surface={surface} data-ambient={ambient ? "on" : "off"} style={islandStyle(300, 36)}>
              <div className={`isl-amb${ambient ? " on" : ""}`} aria-hidden="true" dangerouslySetInnerHTML={{ __html: ambienceLayers(cover, null) }} />
              <div className="isl-content" dangerouslySetInnerHTML={{ __html: liveView(media, cover, date) }} />
            </div>
          </div>
          <figcaption>Music playing</figcaption>
        </figure>
      </div>
    </div>
  );
}

function IslandScene() {
  const input = islandInputs();
  const expanded = Boolean(input.expanded);
  const width = expanded ? OPEN_WIDTH_EXPANDED : OPEN_WIDTH;
  const fallback = expanded ? (OPEN_HEIGHT_EXPANDED[itab] ?? 332) : (OPEN_HEIGHT[itab] ?? 272);
  const html = openView({ ...input, tab: itab });
  const cover = input.cover;
  const ambientOn = params.get("ambient") !== "false";
  const ambient = Boolean(ambientOn && input.media.playing && cover);
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    let alive = true;
    const fit = () => {
      if (!ref.current) return;
      const measured = openContentHeight(html, width);
      const max = window.innerHeight > 40 ? window.innerHeight - 40 : Number.POSITIVE_INFINITY;
      ref.current.style.height = `${fitOpenHeight(measured, fallback, max)}px`;
    };
    fit();
    void document.fonts.ready.then(() => {
      if (alive) fit();
    });
    return () => {
      alive = false;
    };
  }, [html, width, fallback]);
  return (
    <Stage minHeight={760}>
      <div className="pv-island-content">
        <div ref={ref} className="island pv-island-panel" data-mode="open" data-surface={surface} data-expanded={String(expanded)} data-ambient={ambient ? "on" : "off"} style={{ width, height: fallback }}>
          <div className={`isl-amb${ambient ? " on" : ""}`} aria-hidden="true" dangerouslySetInnerHTML={{ __html: ambienceLayers(cover, null) }} />
          <div className="isl-content" dangerouslySetInnerHTML={{ __html: html }} />
        </div>
        <IdleForms />
      </div>
      <ReplayChrome />
    </Stage>
  );
}

const POPUPS: Array<{ w: number; h: number; popup: { label: string; value: string; progress: number | null }; cap: string }> = [
  { w: 236, h: 40, popup: { label: "Volume", value: "64%", progress: 0.64 }, cap: "Volume keys" },
  { w: 236, h: 40, popup: { label: "Brightness", value: "80%", progress: 0.8 }, cap: "Brightness keys" },
  { w: 236, h: 40, popup: { label: "Charging", value: "76%", progress: 0.76 }, cap: "Plugged in or unplugged" },
  { w: 316, h: 48, popup: { label: "Headphones (WH-1000XM4)", value: "Output", progress: null }, cap: "Audio device changed" },
  { w: 316, h: 48, popup: { label: "Microphone", value: "Wake word", progress: null }, cap: "Mic state: Muted, Push to talk, Wake word or Always listening" },
  { w: 316, h: 48, popup: { label: "Caps Lock", value: "On", progress: null }, cap: "Caps Lock key" },
  { w: 316, h: 48, popup: { label: "Home-5G", value: "Connected", progress: null }, cap: "Wi-Fi joined or lost" },
];

function PopupsScene() {
  return (
    <Stage minHeight={420} light>
      <div className="pv-gallery-popups">
        {POPUPS.map((item) => (
          <figure className="pv-popup-figure" key={item.cap}>
            <div className="pv-popup-wrap" style={{ width: item.w }}>
              <div className="island" data-mode="popup" data-surface={surface} style={{ position: "relative", left: "auto", transform: "none", width: item.w, height: item.h }}>
                <div className="isl-content" dangerouslySetInnerHTML={{ __html: popupView(item.popup) }} />
              </div>
            </div>
            <figcaption>{item.cap}</figcaption>
          </figure>
        ))}
      </div>
    </Stage>
  );
}

interface PillItem {
  w: number;
  h: number;
  kind: NotchState["kind"];
  render: PillRender;
  cap: string;
  password?: boolean;
}

function renderPill(state: NotchState): PillRender {
  const view = pillView(state);
  if (!view) throw new Error("pill did not render");
  return view;
}

function pillItems(): PillItem[] {
  const live: NotchState = { kind: "listen", style: "always", continuous: true, cloud_audio: true, paused: false, screen_paused: false, output: "Earphones" };
  return [
    { w: 208, h: 36, kind: "listen", render: renderPill({ kind: "listen", style: "wake", cloud_audio: false }), cap: "Wake word, waiting. The tag says audio stays on this PC." },
    { w: 208, h: 36, kind: "listen", render: renderPill({ kind: "listen", style: "hold" }), cap: "Holding Ctrl+Alt. Works in every listening style." },
    { w: 300, h: 36, kind: "listen", render: renderPill(live), cap: "Always listening with Gemini Live. Pause is a quiet pause; x is Stop listening." },
    { w: 220, h: 36, kind: "think", render: renderPill({ kind: "think" }), cap: "Thinking. Only changed parts of your screen are read again." },
    {
      w: 380,
      h: 36,
      kind: "speak",
      render: renderPill({ kind: "speak", caption: "Your next meeting is at 4 PM with the design team, and the deck is already open.", output: "Earphones" }),
      cap: "Speaking, captions in the notch. The icon shows Earphones were picked.",
    },
    { w: 320, h: 36, kind: "act", render: renderPill({ kind: "act", caption: "Opening Settings", sub: "2 of 3" }), cap: "Acting with Hands on. Touch the mouse to pause, Esc stops." },
    {
      w: 420,
      h: 86,
      kind: "hand",
      render: renderPill({ kind: "hand", caption: 'Type your password, then say "continue".' }),
      cap: "Hand back. Amber frame around the field, Charlie never types it.",
      password: true,
    },
    { w: 420, h: 36, kind: "ask", render: renderPill({ kind: "ask", caption: "Pay now? (Place order)" }), cap: "Before paying, deleting for good, or its own idea." },
    { w: 240, h: 36, kind: "paused", render: renderPill({ kind: "paused" }), cap: "You touched the mouse while Charlie was working." },
    {
      w: 290,
      h: 36,
      kind: "reconnecting",
      render: renderPill({ kind: "reconnecting", seconds: 3 }),
      cap: "If it keeps failing, the backup brain (LFM3 on LM Studio) takes over.",
    },
  ];
}

function PillsScene() {
  const items = pillItems();
  return (
    <Stage minHeight={600} light>
      <div className="pv-gallery-pills">
        {items.map((item) => (
          <figure className="pv-pill-figure" key={item.cap}>
            <div className="pv-pill-wrap" style={{ width: item.w }}>
              <div className="notch pv-pill-notch" data-kind={item.kind} data-surface={surface} data-ambient={ambientEnabled && item.kind !== "hand" ? "on" : "off"} style={{ width: item.w, height: item.h }}>
                {ambientEnabled && <div style={{ display: "contents" }} dangerouslySetInnerHTML={{ __html: ambientTintHtml(true) }} />}
                <div className="notch-surface">
                  <div className="notch-pill" dangerouslySetInnerHTML={{ __html: item.render.html }} />
                </div>
              </div>
            </div>
            {item.password && (
              <span className="pv-hand-password">
                <span>Password</span>
                <span>••••••</span>
              </span>
            )}
            <figcaption>{item.cap}</figcaption>
          </figure>
        ))}
      </div>
    </Stage>
  );
}

function ChatScene() {
  const at = (hour: number, minute: number) => new Date(2026, 11, 18, hour, minute).getTime();
  const entries: RewindEntry[] = [
    { ask: "", reply: "Your Downloads folder has 1,204 files. The 6 biggest are installers you can delete.", at_ms: at(9, 58) },
    { ask: "", reply: "The build failed because a semicolon is missing on line 42 of main.rs. I opened the file at that line.", at_ms: at(10, 12) },
    { ask: "", reply: "You have one meeting left today, at 4 PM with the design team.", at_ms: at(10, 20) },
  ];
  const card = rewindCardView(entries[1], 1, 3);
  return (
    <Stage minHeight={560}>
      <div className="pv-chat-scene">
        <div className="pv-rewind-wrap">
          <div className="notch pv-rewind-notch" data-kind="rewind" data-surface={surface} style={{ width: card.width, height: card.height }}>
            <div className="notch-surface">
              <div className="notch-pill" dangerouslySetInnerHTML={{ __html: card.html }} />
            </div>
          </div>
        </div>
        <div className="pv-chat-row">
          <span className="pv-comet" aria-hidden="true">
            <span className="pv-comet-tail" />
            <svg viewBox="0 0 24 24" width="26" height="26">
              <path d={MARK_PATH} fill="#c4b5fd" stroke="#1a1a1a" strokeWidth="1.5" strokeLinejoin="round" vectorEffect="non-scaling-stroke" />
            </svg>
          </span>
          <div className="pv-chat-card">
            <div className="me">How much free space is on D drive?</div>
            <div className="them">
              <svg className="mark" viewBox="0 0 24 24" width="18" height="18" aria-hidden="true"><defs><linearGradient id="charlie-aurora" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stopColor="#c4b5fd" /><stop offset="1" stopColor="#a5f3d0" /></linearGradient></defs>
                <path d={MARK_PATH} fill="url(#charlie-aurora)" stroke="var(--brand-highlightInk)" strokeWidth="1.5" strokeLinejoin="round" vectorEffect="non-scaling-stroke" />
              </svg>
              <span>About 212 GB free out of 931 GB. The Charlie models folder uses 2.4 GB of it.</span>
            </div>
            <div className="ask">
              <input type="text" aria-label="Ask Charlie" placeholder="Ask about your screen" />
              <button type="button" className="send" aria-label="Send">
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                  <path d="M12 19V5M6 11l6-6 6 6" />
                </svg>
              </button>
            </div>
            <span className="chat-hint">Ctrl+Alt+Space opens this. Esc closes it.</span>
          </div>
        </div>
      </div>
    </Stage>
  );
}

function LivepillScene() {
  const listen: LiveListenState = { kind: "listen", continuous: true, style: "always", cloud_audio: true, paused: false, screen_paused: false, output: "Earphones" };
  const now = new Date(2026, 11, 18, 14, 5).getTime();
  const job: Job = { id: "job-1", task: "Summarize the open browser tabs and draft a reply to the design thread", status: "running", created_at: now - 95_000, runner: "brain" };
  const rows: Array<{ cap: string; listen: LiveListenState | null; job: Job | null; height: number; width?: number; status?: LivePillStatus | null; expanded?: boolean }> = [
    { cap: "Listening controls", listen, job: null, height: 52 },
    { cap: "Listening controls and a running task", listen, job, height: 88 },
    { cap: "Running task only (Live off)", listen: null, job, height: 46 },
  ];
  if (params.get("status") === "true") {
    const reconnecting: LivePillStatus = { kind: "status", caption: "Gemini Live: reconnecting in 3 s", retry_in_s: 3, style: "always", cloud_audio: true, output: "Earphones", from: "live" } as LivePillStatus;
    const failed: LivePillStatus = { kind: "status", caption: "Gemini Live: Gemini Live refused (1008): Requested entity was not found.", error: true, from: "live" } as LivePillStatus;
    const localMic: LivePillStatus = { kind: "status", caption: "Listening unavailable: The microphone is unavailable: no device", error: true, from: "listen" } as LivePillStatus;
    rows.push(
      { cap: "Reconnecting status row", listen, job: null, height: 36, width: 380, status: reconnecting },
      { cap: "Failed status row", listen, job: null, height: 36, width: 380, status: failed },
      { cap: "Failed status with the reason open", listen, job: null, height: 96, width: 380, status: failed, expanded: true },
      { cap: "Local microphone failure with Pause and Stop", listen: { ...listen, cloud_audio: false }, job: null, height: 36, width: 380, status: localMic },
      { cap: "Paused listening controls", listen: { ...listen, paused: true, screen_paused: true }, job: null, height: 36 },
      { cap: "Status row and a running task", listen, job, height: 72, width: 380, status: reconnecting },
    );
  }
  return (
    <Stage minHeight={520} light>
      <div style={{ display: "flex", flexWrap: "wrap", gap: 24, padding: 24, justifyContent: "center", alignItems: "flex-start" }}>
        {rows.map((row) => (
          <figure key={row.cap} style={{ margin: 0, display: "flex", flexDirection: "column", alignItems: "center", gap: 10 }}>
            <div style={{ width: row.width ?? 300, height: row.height }}>
              <div
                className="livepill"
                data-surface={surface}
                data-ambient={ambientEnabled ? "on" : "off"}
                data-tauri-drag-region="deep"
                style={{ width: row.width ?? 300, height: row.height }}
                dangerouslySetInnerHTML={{ __html: livePillHtml(row.listen, row.job, now, row.status ?? null, row.expanded ?? false, ambientEnabled) }}
              />
            </div>
            <figcaption style={{ fontSize: 12.5, color: "var(--ink-pFg)" }}>{row.cap}</figcaption>
          </figure>
        ))}
      </div>
    </Stage>
  );
}

function OverlayScene() {
  const mark = (
    <svg className="mark" viewBox="0 0 24 24" width="18" height="18" aria-hidden="true"><defs><linearGradient id="charlie-aurora" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stopColor="#c4b5fd" /><stop offset="1" stopColor="#a5f3d0" /></linearGradient></defs>
      <path d={MARK_PATH} fill="url(#charlie-aurora)" stroke="var(--brand-highlightInk)" strokeWidth="1.5" strokeLinejoin="round" vectorEffect="non-scaling-stroke" />
    </svg>
  );
  return (
    <Stage minHeight={700}>
      <style>{OVERLAY_STYLE}</style>
      <div className="pv-overlay-scene">
        <div className="pv-overlay-col">
          <div className="bubble show">The Charlie models folder uses 2.4 GB of D drive.</div>
          <div className="bubble show heard">What is on my screen?</div>
          <div className="chat show">
            <div className="msgs">
              <div className="me">How much free space is on D drive?</div>
              <div className="them">
                {mark}
                <span className="text">About 212 GB free out of 931 GB. The Charlie models folder uses 2.4 GB of it.</span>
              </div>
              <div className="them wait">
                {mark}
                <span className="text">…</span>
              </div>
            </div>
            <div className="ask">
              <input type="text" placeholder="Ask about your screen" aria-label="Ask Charlie" />
              <button type="button" className="send cbtn" aria-label="Send">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                  <path d="M12 19V5M6 11l6-6 6 6" />
                </svg>
              </button>
            </div>
            <span className="chat-hint">Ctrl+Alt+Space opens this. Esc closes it.</span>
          </div>
          <div className="next show">
            <button type="button">Open the folder</button>
            <button type="button">Copy the path for this very long suggestion that wraps onto two lines</button>
          </div>
        </div>
      </div>
    </Stage>
  );
}

const CONTROL_ACTIONS = ["click", "type", "scroll", "drag", "open", "wait", "hand", "end"] as const;
type ControlAction = (typeof CONTROL_ACTIONS)[number];

function ControlPane({ dark, action, frozen }: { dark: boolean; action: ControlAction; frozen: boolean }) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const edgeRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    const edge = edgeRef.current;
    if (!canvas || !edge) return;
    const g = canvas.getContext("2d");
    if (!g) return;

    const width = 520;
    const height = 380;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.round(width * dpr);
    canvas.height = Math.round(height * dpr);
    canvas.style.width = `${width}px`;
    canvas.style.height = `${height}px`;
    g.setTransform(dpr, 0, 0, dpr, 0, 0);

    const comet = new Comet();
    const control = new ControlLight();
    const pointer = { x: 260, y: 185 };
    const rest = { x: pointer.x + 22, y: pointer.y + 18 };
    comet.follow(rest.x, rest.y, true);
    comet.setWorking(true, -1000);
    control.setPointer(pointer.x, pointer.y);
    control.setRest(rest.x, rest.y);

    const t0 = performance.now();
    const applyAction = (now: number): void => {
      if (action === "end") {
        control.handle({ kind: "start", action: "click" }, now - 1000);
        control.handle({ kind: "end" }, now - (frozen ? 500 : 0));
        comet.setState("idle", now);
      } else if (action === "hand") {
        control.handle({ kind: "hand" }, now - 600);
        comet.setState("hand", now);
      } else if (action === "drag") {
        control.handle({ kind: "start", action: "drag" }, now - 600);
        control.setPointer(150, 140);
        control.handle({ kind: "hold" }, now - 500);
        control.setPointer(pointer.x, pointer.y, now);
        comet.setState("act", now);
      } else if (action === "click") {
        control.handle({ kind: "start", action: "click" }, now - 600);
        control.handle({ kind: "press" }, now - 140);
        comet.setState("act", now);
      } else {
        control.handle({ kind: "start", action }, now - 600);
        comet.setState("act", now);
      }
    };

    applyAction(t0);

    const renderFrame = (now: number): void => {
      control.update(now);
      comet.opacity = control.cometOpacity(now);
      comet.update(now);
      const showEdge = control.active;
      edge.classList.toggle("on", showEdge);
      if (showEdge) {
        const [a, b] = control.colors(now);
        edge.style.setProperty("--edge-a", a.replace(/^rgb\((.+)\)$/, "rgba($1,0.35)"));
        edge.style.setProperty("--edge-b", b.replace(/^rgb\((.+)\)$/, "rgba($1,0.35)"));
      }
      g.clearRect(0, 0, width, height);
      control.draw(g, now);
      comet.draw(g, now);
    };

    if (frozen) {
      renderFrame(t0 + 60);
      return;
    }

    let raf = 0;
    const loop = (now: number): void => {
      raf = requestAnimationFrame(loop);
      renderFrame(now);
    };
    raf = requestAnimationFrame(loop);
    return () => cancelAnimationFrame(raf);
  }, [action, frozen]);

  const bg = dark ? "#18181a" : "#f6f3ec";
  const fg = dark ? "#f4f1ea" : "#1a1a1a";
  const muted = dark ? "#8a877f" : "#67635b";
  const cardBg = dark ? "#222226" : "#ece8de";

  return (
    <div style={{ position: "relative", width: 520, height: 380, borderRadius: 14, overflow: "hidden", background: bg, color: fg, border: `1px solid ${dark ? "#303036" : "#dad4c7"}` }}>
      <div style={{ padding: 28, display: "flex", flexDirection: "column", gap: 14 }}>
        <div style={{ fontSize: 18, fontWeight: 600 }}>{dark ? "Dark sample page" : "Light sample page"}</div>
        <div style={{ fontSize: 13, color: muted, maxWidth: 340 }}>Charlie shows control state with colour and soft radial light instead of boxes or outlines.</div>
        <div style={{ display: "flex", gap: 10, marginTop: 8 }}>
          <span style={{ padding: "8px 14px", borderRadius: 8, background: cardBg, fontSize: 13 }}>Save changes</span>
          <span style={{ padding: "8px 14px", borderRadius: 8, background: cardBg, fontSize: 13 }}>Cancel</span>
        </div>
        <div style={{ marginTop: 64, padding: 14, borderRadius: 10, background: cardBg, fontSize: 12.5, color: muted }}>
          Pointer target stays legible through the transparent centre of the light.
        </div>
      </div>
      <div ref={edgeRef} className="edge-light" style={{ position: "absolute", inset: 0 }} aria-hidden="true" />
      <canvas ref={canvasRef} style={{ position: "absolute", inset: 0, pointerEvents: "none" }} />
    </div>
  );
}

function ControlScene() {
  const auto = params.get("auto");
  const validAuto = auto && CONTROL_ACTIONS.includes(auto as ControlAction) ? (auto as ControlAction) : null;
  const [action, setAction] = useState<ControlAction>(validAuto ?? "click");
  const frozen = validAuto !== null;

  return (
    <Stage minHeight={520}>
      <style>{OVERLAY_STYLE}</style>
      <div style={{ display: "flex", flexDirection: "column", gap: 18, padding: 24, alignItems: "center" }}>
        <div style={{ display: "flex", flexWrap: "wrap", gap: 8, justifyContent: "center" }}>
          {CONTROL_ACTIONS.map((item) => (
            <button
              key={item}
              type="button"
              onClick={() => setAction(item)}
              style={{
                padding: "6px 12px",
                borderRadius: 8,
                border: "1px solid var(--ink-hair)",
                background: action === item ? "var(--ink-bBg)" : "var(--ink-islandBg)",
                color: action === item ? "var(--ink-bFg)" : "var(--ink-pFg)",
                font: "500 12.5px/1.2 var(--ink-font)",
                cursor: "pointer",
              }}
            >
              {item}
            </button>
          ))}
        </div>
        <div style={{ display: "flex", flexWrap: "wrap", gap: 20, justifyContent: "center" }}>
          <ControlPane dark action={action} frozen={frozen} />
          <ControlPane dark={false} action={action} frozen={frozen} />
        </div>
      </div>
    </Stage>
  );
}

function Scene() {
  if (scr === "settings") return <SettingsScene />;
  if (scr === "welcome") return <WelcomeScene />;
  if (scr === "island") return <IslandScene />;
  if (scr === "pop") return <PopupsScene />;
  if (scr === "pill") return <PillsScene />;
  if (scr === "livepill") return <LivepillScene />;
  if (scr === "overlay") return <OverlayScene />;
  if (scr === "control") return <ControlScene />;
  return <ChatScene />;
}

function App() {
  useEffect(() => {
    let alive = true;
    void document.fonts.ready.then(
      () =>
        new Promise<void>((resolve) => {
          window.setTimeout(resolve, 220);
        }),
    ).then(() => {
      if (!alive) return;
      const stage = document.querySelector(".pv-stage");
      stage?.setAttribute("data-preview-ready", "true");
    });
    return () => {
      alive = false;
    };
  }, []);
  return <Scene />;
}

const root = document.getElementById("root");
if (!root) throw new Error("missing #root");
createRoot(root).render(<App />);

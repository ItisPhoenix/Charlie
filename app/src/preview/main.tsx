import { useEffect, type CSSProperties, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import "../ui/theme.css";
import "../island/island.css";
import "../notch/notch.css";
import "../preview/preview.css";
import { emptyHistory, OPEN_HEIGHT, TABS, type Tab } from "../island/model";
import { idleView, liveView, openView, popupView, type OpenInput } from "../island/views";
import { rewindCardView, pillView, type PillRender } from "../notch/pills";
import type { NotchState, RewindEntry } from "../notch/model";
import { Onboarding } from "../onboarding/Onboarding";
import { Settings } from "../settings/Settings";
import type { PageId } from "../settings/settingsModel";
import { installMock } from "./mock";

const params = new URLSearchParams(window.location.search);
installMock(params);

const scr = params.get("scr") ?? "settings";
const page = (params.get("page") ?? "brain") as PageId;
const step = Number(params.get("step") ?? 0);
const itab = (params.get("itab") ?? "now") as Tab;
const open = params.get("open") !== "false";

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
          <div className="island" data-mode="idle" data-idle="clock" style={{ position: "relative", left: "auto", transform: "none", width: 176, height: 36 }}>
            <div className="isl-content" dangerouslySetInnerHTML={{ __html: idleView(date, "#5ee6f5", "clock") }} />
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
        <div className="pv-settings-shell">
          <Settings initialPage={page} />
        </div>
      </div>
      <ReplayChrome />
    </Stage>
  );
}

function WelcomeScene() {
  return (
    <Stage minHeight={790}>
      <div className="pv-welcome-hang">
        <div className="pv-welcome-shell">
          <Onboarding initialStep={step} />
        </div>
      </div>
    </Stage>
  );
}

const ISLAND_TABS: readonly Tab[] = TABS.map((item) => item.name);

function islandInputs(): OpenInput {
  const now = new Date();
  const media = { available: true, title: "Midnight Study", artist: "Lofi Radio, Spotify", playing: true, positionMs: 72_000, durationMs: 188_000 };
  const clips = [
    { id: 7, kind: "text" as const, text: "cargo build --release", preview: null, atMs: now.getTime() - 10_000 },
    { id: 8, kind: "text" as const, text: "https://github.com/ItisPhoenix", preview: null, atMs: now.getTime() - 4 * 60_000 },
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
    top: [],
  };
  return {
    tab: itab,
    tabs: ISLAND_TABS,
    media,
    cover: null,
    dock: ["Chrome", "Discord", "File Explorer", "Terminal"],
    icons: {},
    shelf: ["Downloads/Resume_Abhishek.pdf", "Desktop/notch-ideas.png"],
    clips,
    tasks,
    history: emptyHistory(),
    volume: null,
    seek: null,
    now,
    expanded: false,
    listeningStyle: "wake",
    audioOutput: "Earphones",
    micPaused: false,
    screenPaused: false,
  };
}

const MB = 1024 * 1024;

function IdleForms() {
  const date = new Date(2026, 11, 18, 10, 24);
  const media = { available: true, title: "Midnight Study", artist: "Lofi Radio, Spotify", playing: true, positionMs: 0, durationMs: 0 };
  const islandStyle = (width: number, height: number): CSSProperties => ({ position: "relative", left: "auto", transform: "none", width, height });
  return (
    <div className="pv-idle-section">
      <h3>When closed</h3>
      <div className="pv-idle-grid">
        <figure className="pv-idle-figure">
          <div className="pv-idle-wrap" style={{ width: 176 }}>
            <div className="island" data-mode="idle" data-idle="clock" style={islandStyle(176, 36)}>
              <div className="isl-content" dangerouslySetInnerHTML={{ __html: idleView(date, "#5ee6f5", "clock") }} />
            </div>
          </div>
          <figcaption>Clock, the default</figcaption>
        </figure>
        <figure className="pv-idle-figure">
          <div className="pv-idle-wrap" style={{ width: 92 }}>
            <div className="island" data-mode="idle" data-idle="pill" style={islandStyle(92, 24)}>
              <div className="isl-content" dangerouslySetInnerHTML={{ __html: idleView(date, "#5ee6f5", "pill") }} />
            </div>
          </div>
          <figcaption>Small pill</figcaption>
        </figure>
        <figure className="pv-idle-figure">
          <div className="pv-idle-wrap" style={{ width: 112 }}>
            <div className="island" data-mode="mini" style={islandStyle(112, 6)} />
          </div>
          <figcaption>Minimized line</figcaption>
        </figure>
        <figure className="pv-idle-figure">
          <div className="pv-idle-wrap" style={{ width: 300 }}>
            <div className="island" data-mode="live" style={islandStyle(300, 36)}>
              <div className="isl-content" dangerouslySetInnerHTML={{ __html: liveView(media, null, date) }} />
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
  const height = OPEN_HEIGHT[itab] ?? 272;
  return (
    <Stage minHeight={760}>
      <div className="pv-island-content">
        <div className="island pv-island-panel" data-mode="open" style={{ width: 480, height }}>
          <div className="isl-content" dangerouslySetInnerHTML={{ __html: openView({ ...input, tab: itab }) }} />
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
              <div className="island" data-mode="popup" style={{ position: "relative", left: "auto", transform: "none", width: item.w, height: item.h }}>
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
  r: number;
  bd: string;
  sh: string;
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
  const base = { r: 18, bd: "1px solid transparent", sh: "0 8px 22px rgba(0,0,0,.35)" };
  const live: NotchState = { kind: "listen", style: "always", continuous: true, cloud_audio: true, paused: false, screen_paused: false, output: "Earphones" };
  return [
    { ...base, w: 208, h: 36, render: renderPill({ kind: "listen", style: "wake", cloud_audio: false }), cap: "Wake word, waiting. The tag says audio stays on this PC." },
    { ...base, w: 208, h: 36, render: renderPill({ kind: "listen", style: "hold" }), cap: "Holding Ctrl+Alt. Works in every listening style." },
    { ...base, w: 330, h: 36, render: renderPill(live), cap: "Always listening with Gemini Live. Mic pause, screen pause and Stop sit together." },
    { ...base, w: 220, h: 36, render: renderPill({ kind: "think" }), cap: "Thinking. Only changed parts of your screen are read again." },
    {
      ...base,
      w: 380,
      h: 36,
      render: renderPill({ kind: "speak", caption: "Your next meeting is at 4 PM with the design team, and the deck is already open.", output: "Earphones" }),
      cap: "Speaking, captions in the notch. The icon shows Earphones were picked.",
    },
    { ...base, w: 320, h: 36, render: renderPill({ kind: "act", caption: "Opening Settings", sub: "2 of 3" }), cap: "Acting with Hands on. Touch the mouse to pause, Esc stops." },
    {
      ...base,
      w: 468,
      h: 44,
      render: renderPill({ kind: "confirm", id: 1, prompt: 'Send "See you at 5" to Sam in WhatsApp?', label: "", seconds: 30 }),
      cap: "Confirm. It names exactly what you approve, and sends by itself after 30 seconds.",
    },
    {
      ...base,
      w: 420,
      h: 0,
      r: 28,
      render: renderPill({
        kind: "plan",
        steps: [{ text: "Open WhatsApp" }, { text: "Search for Sam" }, { text: 'Type "See you at 5"' }, { text: "Press Send", risky: true }],
      }),
      cap: "Dry run. A numbered plan, with a pointer on each target on screen.",
    },
    {
      ...base,
      w: 420,
      h: 86,
      r: 28,
      bd: "2px solid #f5a524",
      sh: "0 0 24px rgba(245,165,36,.35)",
      render: renderPill({ kind: "hand", caption: 'Type your password, then say "continue".' }),
      cap: "Hand back. Amber frame around the field, Charlie never types it.",
      password: true,
    },
    { ...base, w: 240, h: 36, render: renderPill({ kind: "paused" }), cap: "You touched the mouse while Charlie was working." },
    {
      ...base,
      w: 290,
      h: 36,
      render: renderPill({ kind: "reconnecting", seconds: 3 }),
      cap: "If it keeps failing, the backup brain (LFM3 on LM Studio) takes over.",
    },
  ];
}

function PillsScene() {
  const items = pillItems();
  const shoulder = "radial-gradient(circle at 0 100%, transparent 13.5px, #000 14px)";
  const shoulderRight = "radial-gradient(circle at 100% 100%, transparent 13.5px, #000 14px)";
  return (
    <Stage minHeight={600} light>
      <div className="pv-gallery-pills">
        {items.map((item) => (
          <figure className="pv-pill-figure" key={item.cap}>
            <div className="pv-pill-wrap" style={{ width: item.w }}>
              <span className="pv-pill-shoulder left" style={{ background: shoulder }} aria-hidden="true" />
              <span className="pv-pill-shoulder right" style={{ background: shoulderRight }} aria-hidden="true" />
              <div
                style={{
                  width: item.w,
                  minHeight: item.h,
                  background: "#000",
                  color: "#f5f5f7",
                  border: item.bd,
                  borderTop: 0,
                  boxSizing: "border-box",
                  borderRadius: `0 0 ${item.r}px ${item.r}px`,
                  boxShadow: item.sh,
                  display: "flex",
                  flexDirection: "column",
                  justifyContent: "center",
                  gap: 8,
                  fontSize: 13,
                }}
                dangerouslySetInnerHTML={{ __html: item.render.html }}
              />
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
  const shoulder = "radial-gradient(circle at 0 100%, transparent 13.5px, #000 14px)";
  const shoulderRight = "radial-gradient(circle at 100% 100%, transparent 13.5px, #000 14px)";
  return (
    <Stage minHeight={560}>
      <div className="pv-chat-scene">
        <div className="pv-rewind-wrap">
          <span className="pv-pill-shoulder left" style={{ background: shoulder }} aria-hidden="true" />
          <span className="pv-pill-shoulder right" style={{ background: shoulderRight }} aria-hidden="true" />
          <div className="pv-rewind-surface" dangerouslySetInnerHTML={{ __html: card.html }} />
        </div>
        <div className="pv-chat-row">
          <span className="pv-comet" aria-hidden="true">
            <span className="pv-comet-tail" />
            <svg viewBox="0 0 24 24" width="26" height="26">
              <path d="M5 3l14 7-6 2-2 6z" fill="#5ee6f5" stroke="#06202a" strokeWidth="1.2" strokeLinejoin="round" />
            </svg>
          </span>
          <div className="pv-chat-card">
            <div className="me">How much free space is on D drive?</div>
            <div className="them">
              <svg viewBox="0 0 16 16" width="18" height="18" aria-hidden="true" style={{ flex: "0 0 auto", marginTop: 1 }}>
                <rect x="2" y="3" width="12" height="10" rx="3" fill="#5ee6f5" />
                <rect x="5" y="6" width="2" height="3" fill="#06202a" />
                <rect x="9" y="6" width="2" height="3" fill="#06202a" />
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

function Scene() {
  if (scr === "settings") return <SettingsScene />;
  if (scr === "welcome") return <WelcomeScene />;
  if (scr === "island") return <IslandScene />;
  if (scr === "pop") return <PopupsScene />;
  if (scr === "pill") return <PillsScene />;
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

import { useEffect, useMemo, useState, type ReactNode, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { DEFAULT_PREFS, type UiPrefs } from "../notch/model";
import "./settings.css";

type Mode = "classic" | "realtime";
type Provider = "compatible" | "codex" | "claude";
type Account = { installed: boolean; signed_in: boolean; connected: boolean; who: string };
type ModelChoice = { id: string; name: string; note: string };
type BrainView = { base_url: string; model: string; has_key: boolean; mode: Mode; live_model: string; provider: Provider; cli_model: string };
const BRAINS: { id: Provider; name: string }[] = [
  { id: "compatible", name: "Endpoint" },
  { id: "codex", name: "ChatGPT" },
  { id: "claude", name: "Claude" },
];
type Page = "brain" | "cursor" | "island" | "keys" | "about";

const DOCK_MAX = 8;
const DOCK_RESULTS = 8;

const PRESETS: ReadonlyArray<{ name: string; url: string }> = [
  { name: "Gemini", url: "https://generativelanguage.googleapis.com/v1beta/openai" },
  { name: "OpenRouter", url: "https://openrouter.ai/api/v1" },
  { name: "Ollama", url: "http://127.0.0.1:11434/v1" },
  { name: "LM Studio", url: "http://127.0.0.1:1234/v1" },
];
const CUSTOM = "Custom";

const icon = (d: string): ReactNode => (
  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d={d} />
  </svg>
);
const PAGES: ReadonlyArray<{ page: Page; name: string; icon: ReactNode }> = [
  { page: "brain", name: "Brain", icon: icon("M12 4a4 4 0 0 0-4 4 3.5 3.5 0 0 0-1 6.8V17a3 3 0 0 0 5 2.2A3 3 0 0 0 17 17v-2.2A3.5 3.5 0 0 0 16 8a4 4 0 0 0-4-4zM12 4v15") },
  { page: "cursor", name: "Cursor", icon: icon("M5 3l14 9-6 1.5L10 20z") },
  { page: "island", name: "Island", icon: icon("M7 4h10a4 4 0 0 1 0 8H7a4 4 0 0 1 0-8zM5 16h14M8 20h8") },
  { page: "keys", name: "Shortcuts", icon: icon("M4.5 6h15a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2zM6 10h1M10 10h1M14 10h1M7 14h10") },
  { page: "about", name: "About", icon: icon("M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 11v5M12 8v.1") },
];

function Row({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <div className="row">
      <span>
        {label}
        {hint && <span className="hint">{hint}</span>}
      </span>
      <div className="ctl">{children}</div>
    </div>
  );
}

function Toggle({ on, label, onChange }: { on: boolean; label: string; onChange: (on: boolean) => void }) {
  return <button type="button" role="switch" aria-checked={on} aria-label={label} className={`toggle${on ? " on" : ""}`} onClick={() => onChange(!on)} />;
}

function Brain() {
  const [url, setUrl] = useState("");
  const [key, setKey] = useState("");
  const [hasKey, setHasKey] = useState(false);
  const [model, setModel] = useState("");
  const [models, setModels] = useState<string[]>([]);
  const [status, setStatus] = useState("");
  const [mode, setMode] = useState<Mode>("classic");
  const [liveModel, setLiveModel] = useState("");
  const [liveModels, setLiveModels] = useState<string[]>([]);
  const [provider, setProvider] = useState<Provider>("compatible");
  const [cliModel, setCliModel] = useState("");
  const [cliModels, setCliModels] = useState<ModelChoice[]>([]);
  const asked = useRef<Provider>("compatible");
  const [account, setAccount] = useState<Account | null>(null);
  const [signing, setSigning] = useState(false);

  const loadAccount = async (next: Provider): Promise<void> => {
    setAccount(null);
    const found = await invoke<Account>("brain_cli_account", { provider: next });
    if (asked.current === next) setAccount(found);
  };

  const loadCliModels = async (next: Provider): Promise<void> => {
    asked.current = next;
    void loadAccount(next);
    setStatus("Loading models…");
    try {
      const list = await invoke<ModelChoice[]>("brain_cli_models", { provider: next });
      // A slower answer for a brain the user has since switched away from is dropped.
      if (asked.current !== next) return;
      setCliModels(list);
      setCliModel((current) => (list.some((m) => m.id === current) ? current : (list[0]?.id ?? "")));
      setStatus("");
    } catch (error) {
      if (asked.current !== next) return;
      setCliModels([]);
      setStatus(String(error));
    }
  };

  useEffect(() => {
    void invoke<BrainView>("brain_settings").then((view) => {
      setUrl(view.base_url);
      setModel(view.model);
      setMode(view.mode);
      setLiveModel(view.live_model);
      setProvider(view.provider);
      setCliModel(view.cli_model);
      setCliModels(view.cli_model ? [{ id: view.cli_model, name: view.cli_model, note: "" }] : []);
      if (view.provider !== "compatible") void loadCliModels(view.provider);
      if (view.live_model) setLiveModels([view.live_model]);
      setHasKey(view.has_key);
      if (view.model) setModels([view.model]);
    });
  }, []);

  const preset = PRESETS.find((p) => p.url === url)?.name ?? CUSTOM;

  const loadModels = async (): Promise<void> => {
    setStatus("Loading models…");
    try {
      const list = await invoke<string[]>("brain_models", { baseUrl: url, key: key || null });
      setModels(list);
      if (!list.includes(model)) setModel(list[0] ?? "");
      setStatus(list.length ? "" : "This endpoint lists no models.");
    } catch (error) {
      setStatus(String(error));
    }
  };

  const loadLiveModels = async (): Promise<void> => {
    setStatus("Loading models…");
    try {
      const list = await invoke<string[]>("live_models");
      setLiveModels(list);
      if (!list.includes(liveModel)) setLiveModel(list[0] ?? "");
      setStatus(list.length ? "" : "This key lists no Live models.");
    } catch (error) {
      setStatus(String(error));
    }
  };

  const pickBrain = (next: Provider): void => {
    setProvider(next);
    if (next !== "compatible") void loadCliModels(next);
  };

  const connect = async (disconnect: boolean): Promise<void> => {
    const next = provider;
    setSigning(true);
    setStatus(disconnect ? "" : `Approve ${brainName} in your browser…`);
    try {
      const found = await invoke<Account>(disconnect ? "brain_cli_disconnect" : "brain_cli_connect", { provider: next });
      if (asked.current !== next) return;
      setAccount(found);
      setStatus("");
      if (!disconnect) void loadCliModels(next);
    } catch (error) {
      setStatus(String(error));
    } finally {
      setSigning(false);
    }
  };

  const cli = provider !== "compatible";
  const brainName = BRAINS.find((b) => b.id === provider)?.name ?? "";
  const needsEndpoint = !cli || mode === "realtime";

  const save = async (): Promise<void> => {
    try {
      await invoke("brain_save", { baseUrl: url, model, key: key || null, mode, liveModel, provider, cliModel });
      if (key) setHasKey(true);
      setKey("");
      setStatus("Saved.");
    } catch (error) {
      setStatus(String(error));
    }
  };

  return (
    <>
      <h2>Brain</h2>
      <div className="group">
        <Row label="Mode" hint={mode === "realtime" ? "Gemini Live, in its own voice" : "Text replies, Windows voices"}>
          <select className="input" value={mode} onChange={(e) => setMode(e.target.value === "realtime" ? "realtime" : "classic")}>
            <option value="classic">Classic</option>
            <option value="realtime">Realtime</option>
          </select>
        </Row>
        {mode === "classic" && (
        <Row label="Brain" hint={cli ? "Uses its own sign-in on this PC" : undefined}>
          <div className="segmented" role="radiogroup" aria-label="Brain">
            {BRAINS.map((brain) => (
              <button key={brain.id} type="button" role="radio" aria-checked={provider === brain.id} className={provider === brain.id ? "on" : ""} onClick={() => pickBrain(brain.id)}>
                {brain.name}
              </button>
            ))}
          </div>
        </Row>
        )}
        {mode === "classic" && cli && (
          <Row label="Account" hint={account?.connected ? account.who : undefined}>
            <span className={account?.connected ? "state on" : "state"}>
              {account === null ? "Checking…" : !account.installed ? (provider === "codex" ? "Install the Codex CLI" : "Install Claude Code") : account.connected ? "Connected" : "Not connected"}
            </span>
            {account?.installed && account.connected && (
              <button type="button" className="btn" disabled={signing} onClick={() => void connect(false)}>
                Switch account
              </button>
            )}
            {account?.installed && (
              <button type="button" className={account.connected ? "btn" : "btn primary"} disabled={signing} onClick={() => void connect(account.connected)}>
                {account.connected ? "Disconnect" : `Connect ${brainName}`}
              </button>
            )}
          </Row>
        )}
        {mode === "classic" && cli && account?.connected && (
          <Row label="Model">
            <select className="input" value={cliModel} onChange={(e) => setCliModel(e.target.value)}>
              {cliModels.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.note ? `${m.name} — ${m.note}` : m.name}
                </option>
              ))}
            </select>
            <button type="button" className="btn icon" aria-label="Refresh models" onClick={() => void loadCliModels(provider)}>
              ↻
            </button>
          </Row>
        )}
      </div>
      {needsEndpoint && (
      <div className="group">
        <Row label="Provider">
          <select className="input" value={preset} onChange={(e) => setUrl(PRESETS.find((p) => p.name === e.target.value)?.url ?? "")}>
            {[...PRESETS.map((p) => p.name), CUSTOM].map((name) => (
              <option key={name}>{name}</option>
            ))}
          </select>
        </Row>
        <Row label="API key" hint={hasKey ? "Saved, encrypted on this PC" : "Not needed for local servers"}>
          <input className="input" type="password" value={key} onChange={(e) => setKey(e.target.value)} placeholder={hasKey ? "••••••••" : ""} />
        </Row>
        <Row label="Model">
          <select className="input" value={model} onChange={(e) => setModel(e.target.value)}>
            {models.map((m) => (
              <option key={m}>{m}</option>
            ))}
          </select>
          <button type="button" className="btn icon" aria-label="Refresh models" onClick={() => void loadModels()} disabled={!url}>
            ↻
          </button>
        </Row>
      </div>
      )}
      {mode === "realtime" && (
        <div className="group">
          <Row label="Live model" hint="Uses the Gemini key above">
            <select className="input" value={liveModel} onChange={(e) => setLiveModel(e.target.value)}>
              {liveModels.map((m) => (
                <option key={m}>{m}</option>
              ))}
            </select>
            <button type="button" className="btn icon" aria-label="Refresh Live models" onClick={() => void loadLiveModels()}>
              ↻
            </button>
          </Row>
        </div>
      )}
      {needsEndpoint && preset === CUSTOM && (
        <div className="group">
          <Row label="Endpoint">
            <input className="input" value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://host/v1" spellCheck={false} />
          </Row>
        </div>
      )}
      <div className="foot">
        <span className="status" role="status">
          {status}
        </span>
        <button type="button" className="btn primary" onClick={() => void save()} disabled={mode === "realtime" ? !url || !liveModel : cli ? !account?.connected : !url || !model}>
          Save
        </button>
      </div>
    </>
  );
}

function Cursor() {
  const [prefs, setPrefs] = useState<UiPrefs>(DEFAULT_PREFS);
  useEffect(() => {
    void invoke<UiPrefs>("ui_prefs").then(setPrefs);
  }, []);
  const change = (next: UiPrefs): void => {
    const before = prefs;
    setPrefs(next);
    invoke("ui_prefs_save", { prefs: next }).catch(() => setPrefs(before));
  };
  return (
    <>
      <h2>Cursor</h2>
      <div className="group">
        <Row label="Comet trail" hint="The soft tail behind Charlie">
          <Toggle label="Comet trail" on={prefs.trail} onChange={(trail) => change({ ...prefs, trail })} />
        </Row>
        <Row label="Captions while speaking">
          <select className="input" value={prefs.captions} onChange={(e) => change({ ...prefs, captions: e.target.value === "notch" ? "notch" : "cursor" })}>
            <option value="cursor">At the cursor</option>
            <option value="notch">In the notch</option>
          </select>
        </Row>
        <Row label="Chat" hint="Ctrl+Alt+Space">
          <select className="input" value={prefs.chat} onChange={(e) => change({ ...prefs, chat: e.target.value === "notch" ? "notch" : "cursor" })}>
            <option value="cursor">Beside the cursor</option>
            <option value="notch">Top of the screen</option>
          </select>
        </Row>
        <Row label="Keep answers for Rewind" hint="The last 50, on this PC">
          <Toggle label="Keep answers for Rewind" on={prefs.rewind} onChange={(rewind) => change({ ...prefs, rewind })} />
        </Row>
      </div>
    </>
  );
}

/** Charlie Buddy's dock editor: search the apps installed on this PC and pin up to eight; the backend keeps the list, so the island can launch only a pinned app. */
function Island() {
  const [pinned, setPinned] = useState<string[]>([]);
  const [installed, setInstalled] = useState<string[] | null>(null);
  const [query, setQuery] = useState("");
  const [error, setError] = useState("");
  useEffect(() => {
    void invoke<string[]>("dock_get").then(setPinned, () => undefined);
    void invoke<string[]>("dock_apps").then(setInstalled, () => setInstalled([]));
  }, []);
  const matches = useMemo(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    if (words.length === 0 || !installed) return [];
    return installed.filter((name) => !pinned.some((p) => p.toLowerCase() === name.toLowerCase()) && words.every((word) => name.toLowerCase().includes(word))).slice(0, DOCK_RESULTS);
  }, [installed, pinned, query]);
  const save = (next: string[]): void => {
    invoke<string[]>("dock_set", { apps: next }).then(
      (saved) => {
        setPinned(saved);
        setError("");
      },
      (error_: unknown) => setError(String(error_)),
    );
  };
  const full = pinned.length >= DOCK_MAX;
  return (
    <>
      <h2>Island</h2>
      <div className="group">
        <Row label="Add to the dock" hint={full ? "The dock is full" : installed === null ? "Reading installed apps…" : `${installed.length} apps found`}>
          <input className="input" aria-label="Search installed apps" placeholder="Search apps" value={query} disabled={full} onChange={(e) => setQuery(e.target.value)} />
        </Row>
        {matches.map((name) => (
          <Row key={`add-${name}`} label={name}>
            <button type="button" className="btn" onClick={() => { save([...pinned, name]); setQuery(""); }}>Add</button>
          </Row>
        ))}
        {pinned.map((name) => (
          <Row key={name} label={name} hint="In the dock">
            <button type="button" className="btn" onClick={() => save(pinned.filter((app) => app !== name))}>Remove</button>
          </Row>
        ))}
      </div>
      {error && <p className="status" role="alert">{error}</p>}
    </>
  );
}

const keys = (...k: string[]): ReactNode => (
  <span className="keys">
    {k.map((x) => (x.startsWith("+") ? <span key={x}>{x.slice(1)}</span> : <kbd key={x}>{x}</kbd>))}
  </span>
);

function Shortcuts() {
  return (
    <>
      <h2>Shortcuts</h2>
      <div className="group">
        <Row label="Talk">{keys("Ctrl", "Alt", "+hold")}</Row>
        <Row label="Circle to ask">{keys("Ctrl", "Alt", "+hold and drag")}</Row>
        <Row label="Type a question">{keys("Ctrl", "Alt", "Space")}</Row>
        <Row label="Stop">{keys("Esc")}</Row>
      </div>
    </>
  );
}

function About() {
  return (
    <>
      <h2>About</h2>
      <div className="group">
        <Row label="Charlie">
          <span className="hint">0.1.0 · MIT · no telemetry</span>
        </Row>
      </div>
    </>
  );
}

const BODY: Record<Page, () => ReactNode> = { brain: Brain, cursor: Cursor, island: Island, keys: Shortcuts, about: About };

export function Settings() {
  const [page, setPage] = useState<Page>("brain");
  const Body = BODY[page];
  return (
    <div className="settings">
      <nav className="side">
        {PAGES.map((p) => (
          <button type="button" key={p.page} className={p.page === page ? "on" : ""} onClick={() => setPage(p.page)}>
            {p.icon}
            {p.name}
          </button>
        ))}
      </nav>
      <main className="main">
        <Body />
      </main>
    </div>
  );
}

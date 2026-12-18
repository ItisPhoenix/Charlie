import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { UiPrefs } from "../notch/model";
import { DEFAULT_PREFS } from "../notch/model";
import "../ui/theme.css";
import { Select } from "../ui/Select";
import { invalidateRequest, isLatestRequest, startRequest } from "../ui/latestRequest";
import { CUSTOM_PROVIDER, CUSTOM_PROVIDER_LABEL, GEMINI_OPENAI_URL, providerByName, providerById, providerByUrl, providerOptions, providerSelection, resolvedProviderId, type ModelProvider } from "../modelProviders";
import type { BrainKind } from "../settings/brainUrl";
import "./onboarding.css";

type Provider = "compatible" | "codex" | "claude";
type BrainView = { base_url: string; model: string; has_key: boolean; has_live_key: boolean; brain_kind: BrainKind; live_model: string; provider: Provider; cli_model: string; provider_id?: string; listen: "hold" | "wake" | "always"; live_silence_ms: number; live_sensitivity: string; live_screen: string };
type Account = { installed: boolean; signed_in: boolean; connected: boolean; who: string };
type ScreenCheck = { width: number; height: number; ms: number; image: string };
type CatalogEntry = { id: string; title: string; installed: boolean };

const GEMINI_URL = GEMINI_OPENAI_URL;
const CLI_BRAINS: ReadonlyArray<{ id: Provider; name: string }> = [
  { id: "codex", name: "ChatGPT" },
  { id: "claude", name: "Claude" },
];
const PAGES = [
  { name: "Brain", title: "Choose how Charlie answers" },
  { name: "Mic and screen", title: "Check your mic and screen" },
  { name: "Try it", title: "Try Charlie" },
  { name: "Extras", title: "Finishing touches" },
] as const;

function BrainStep({ onSaved }: { onSaved: (ok: boolean) => void }) {
  const [kind, setKind] = useState<BrainKind>("cloud");
  const [provider, setProvider] = useState<Provider>("compatible");
  const [providers, setProviders] = useState<ModelProvider[]>([]);
  const [providerId, setProviderId] = useState(CUSTOM_PROVIDER);
  const [url, setUrl] = useState(GEMINI_URL);
  const [model, setModel] = useState("");
  const [key, setKey] = useState("");
  const [hasKey, setHasKey] = useState(false);
  const [liveKey, setLiveKey] = useState("");
  const [hasLiveKey, setHasLiveKey] = useState(false);
  const [models, setModels] = useState<string[]>([]);
  const [liveModel, setLiveModel] = useState("");
  const [liveModels, setLiveModels] = useState<string[]>([]);
  const [cliModel, setCliModel] = useState("");
  const [account, setAccount] = useState<Account | null>(null);
  const [status, setStatus] = useState("");
  const modelsRequest = useRef(0);
  const liveModelsRequest = useRef(0);

  useEffect(() => {
    void (async () => {
      try {
        const list = await invoke<ModelProvider[]>("brain_providers");
        setProviders(list);
        const view = await invoke<BrainView>("brain_settings");
        const base = view.base_url || GEMINI_URL;
        setKind(view.brain_kind);
        setProvider(view.provider);
        setUrl(base);
        setProviderId(resolvedProviderId(list, view.provider_id ?? "", base));
        setModel(view.model);
        setHasKey(view.has_key);
        setHasLiveKey(view.has_live_key);
        setLiveModel(view.live_model);
        setCliModel(view.cli_model);
        if (view.live_model) setLiveModels([view.live_model]);
        if (view.model) setModels([view.model]);
      } catch (error) {
        setStatus(String(error));
      }
    })();
  }, []);

  useEffect(() => {
    if (provider === "compatible") return;
    let alive = true;
    void invoke<Account>("brain_cli_account", { provider }).then((found) => {
      if (alive) setAccount(found);
    }, () => undefined);
    return () => {
      alive = false;
    };
  }, [provider]);

  useEffect(
    () => () => {
      invalidateRequest(modelsRequest);
      invalidateRequest(liveModelsRequest);
    },
    [],
  );

  const loadModels = async (): Promise<void> => {
    const request = startRequest(modelsRequest);
    setStatus("");
    try {
      const list = await invoke<string[]>("brain_models", { baseUrl: url, key: key || null });
      if (!isLatestRequest(modelsRequest, request)) return;
      setModels(model && !list.includes(model) ? [model, ...list] : list);
      setModel((current) => current || list[0] || "");
      if (list.length === 0) setStatus("This endpoint lists no models.");
    } catch (error) {
      if (!isLatestRequest(modelsRequest, request)) return;
      setModels([]);
      setStatus(String(error));
    }
  };
  const loadLiveModels = async (): Promise<void> => {
    const request = startRequest(liveModelsRequest);
    setStatus("");
    try {
      const list = await invoke<string[]>("live_models", { baseUrl: GEMINI_URL, key: liveKey.trim() || null });
      if (!isLatestRequest(liveModelsRequest, request)) return;
      setLiveModels(liveModel && !list.includes(liveModel) ? [liveModel, ...list] : list);
      setLiveModel((current) => current || list[0] || "");
      if (list.length === 0) setStatus("This key lists no Live models.");
    } catch (error) {
      if (!isLatestRequest(liveModelsRequest, request)) return;
      setStatus(String(error));
    }
  };
  const connect = async (): Promise<void> => {
    setStatus("Approve the sign-in in your browser…");
    try {
      setAccount(await invoke<Account>("brain_cli_connect", { provider }));
      setStatus("");
    } catch (error) {
      setStatus(String(error));
    }
  };
  const cli = kind === "cli";
  const live = kind === "gemini_live";
  const brainName = CLI_BRAINS.find((item) => item.id === provider)?.name ?? "CLI";
  const activeProvider = providerSelection(providers, providerId, url) === CUSTOM_PROVIDER_LABEL ? undefined : providerByUrl(providers, url);
  const changeKind = (next: BrainKind): void => {
    invalidateRequest(modelsRequest);
    invalidateRequest(liveModelsRequest);
    setKind(next);
    setStatus("");
    if (next === "cli") {
      setProvider(provider === "claude" ? "claude" : "codex");
    } else if (next === "cloud" || next === "local") {
      setProvider("compatible");
    }
  };
  const persist = async (): Promise<void> => {
    await invoke("brain_save", { baseUrl: url, model, key: key || null, liveKey: liveKey || null, brainKind: kind, liveModel, provider, cliModel, providerId });
  };
  const save = async (): Promise<void> => {
    try {
      await persist();
      if (key) setHasKey(true);
      if (liveKey) setHasLiveKey(true);
      setKey("");
      setLiveKey("");
      onSaved(true);
    } catch (error) {
      setStatus(String(error));
    }
  };
  // Skipping keeps any complete brain setup already on the page, so Settings inside the island shows it too.
  const skip = async (): Promise<void> => {
    const ready = live ? Boolean(liveModel) : cli ? Boolean(account?.connected) : Boolean(url && model);
    if (ready) {
      try {
        await persist();
      } catch {
        // Moving on without saving is still allowed when the page is incomplete or invalid.
      }
    }
    onSaved(true);
  };
  return (
    <>
      <p className="ob-lead">Pick the brain Charlie should use.</p>
      <div className="ob-group">
        <div className="ob-field">
          <span>Brain</span>
          <Select
            ariaLabel="Brain"
            value={kind}
            options={[
              { value: "local", label: "On this PC — a local model on this PC or local network" },
              { value: "cloud", label: "Online — a hosted endpoint with an API key" },
              { value: "gemini_live", label: "Gemini Live — hands-free realtime voice" },
              { value: "cli", label: "CLI — ChatGPT via Codex or Claude via Claude Code" },
            ]}
            onChange={(next) => changeKind(next as BrainKind)}
          />
        </div>
        <p className="ob-note">
          {live
            ? "Gemini Live hears, sees, answers and acts with the Gemini API key and Live model below."
            : cli
              ? `${brainName} uses its own sign-in on this PC; no API key is needed.`
              : kind === "local"
                ? "Answers use a local OpenAI-compatible model on this PC or your local network."
                : "Answers use a hosted OpenAI-compatible endpoint, key and model below."}
        </p>
        {cli && (
          <div className="ob-brains" role="radiogroup" aria-label="CLI brain">
            {CLI_BRAINS.map((brain) => (
              <button key={brain.id} type="button" role="radio" aria-checked={provider === brain.id} className={provider === brain.id ? "on" : ""} onClick={() => { invalidateRequest(modelsRequest); setProvider(brain.id); setAccount(null); }}>
                {brain.name}
              </button>
            ))}
          </div>
        )}
        {cli && (
          <div className="ob-row">
            <span>{account?.connected ? `Connected${account.who ? ` · ${account.who}` : ""}` : account === null ? "Checking…" : account.installed ? "Not connected" : "The CLI is not installed"}</span>
            {account?.installed && !account.connected && <button type="button" className="ob-btn" onClick={() => void connect()}>Connect</button>}
          </div>
        )}
        {!cli && !live && (
          <>
            <div className="ob-field">
              <span>Provider</span>
              <Select
                ariaLabel="Provider"
                value={providerSelection(providers, providerId, url)}
                options={providerOptions(providers)}
                onChange={(next) => {
                  invalidateRequest(modelsRequest);
                  if (next === CUSTOM_PROVIDER_LABEL) {
                    setProviderId(CUSTOM_PROVIDER);
                    return;
                  }
                  const picked = providerByName(providers, next);
                  if (!picked) return;
                  setProviderId(picked.id);
                  setUrl(picked.baseUrl);
                  setModels([]);
                  setModel("");
                  setHasKey(false);
                }}
              />
            </div>
            <p className="ob-note">
              {activeProvider
                ? `${activeProvider.name}: ${activeProvider.note}${activeProvider.keyless ? " - no API key needed." : activeProvider.envKey ? ` (CLIs often use ${activeProvider.envKey}.)` : "."}`
                : "Custom OpenAI-compatible endpoint. Enter its full base URL below."}
            </p>
            <label>
              <span>Endpoint URL</span>
              <input
                aria-label="Endpoint URL"
                value={url}
                onChange={(e) => {
                  const next = e.target.value;
                  invalidateRequest(modelsRequest);
                  setUrl(next);
                  setHasKey(false);
                  if (providerId !== CUSTOM_PROVIDER && providerById(providers, providerId)?.baseUrl !== next) setProviderId(CUSTOM_PROVIDER);
                }}
                placeholder="https://host/v1"
                spellCheck={false}
              />
            </label>
            <label>
              <span>API key</span>
              <input type="password" aria-label="API key" value={key} onChange={(e) => { invalidateRequest(modelsRequest); setKey(e.target.value); }} placeholder={hasKey ? "Saved on this PC" : activeProvider?.keyless ? "Not needed for local servers" : "Paste the key"} />
            </label>
            <div className="ob-row">
              {models.length > 0 ? (
                <Select ariaLabel="Model" value={model} placeholder="Choose a model" options={models.map((item) => ({ value: item, label: item }))} onChange={setModel} />
              ) : (
                <input aria-label="Model" placeholder="Type a model ID" value={model} onChange={(e) => setModel(e.target.value)} spellCheck={false} />
              )}
              <button type="button" className="ob-btn" disabled={!url} onClick={() => void loadModels()}>Load models</button>
            </div>
          </>
        )}
        {live && (
          <>
            <label>
              <span>Gemini API key</span>
              <input type="password" aria-label="Gemini API key" value={liveKey} onChange={(e) => { invalidateRequest(liveModelsRequest); setLiveKey(e.target.value); }} placeholder={hasLiveKey ? "Saved on this PC" : "Paste the key"} />
            </label>
            <div className="ob-row">
              <Select ariaLabel="Live model" value={liveModel} placeholder="Choose a Live model" options={liveModels.map((item) => ({ value: item, label: item }))} onChange={setLiveModel} />
              <button type="button" className="ob-btn" onClick={() => void loadLiveModels()}>Load Live models</button>
            </div>
          </>
        )}
      </div>
      {status && <p className="ob-status" role="status">{status}</p>}
      <div className="ob-actions">
        <button type="button" className="ob-link" onClick={() => void skip()}>Skip for now</button>
        <button
          type="button"
          className="ob-primary"
          onClick={() => void save()}
          disabled={live ? !liveModel : cli ? !account?.connected : !url || !model}
        >
          Next
        </button>
      </div>
    </>
  );
}

function MicScreenStep({ onBack, onNext }: { onBack: () => void; onNext: () => void }) {
  const [level, setLevel] = useState(0);
  const [micError, setMicError] = useState("");
  const [screen, setScreen] = useState<ScreenCheck | null>(null);
  const [screenError, setScreenError] = useState("");
  const [screenBusy, setScreenBusy] = useState(false);

  const checkScreen = (): void => {
    setScreenBusy(true);
    setScreenError("");
    void invoke<ScreenCheck>("onboarding_screen_check").then(setScreen, (error_: unknown) => setScreenError(String(error_))).finally(() => setScreenBusy(false));
  };
  useEffect(() => {
    let alive = true;
    void invoke<ScreenCheck>("onboarding_screen_check").then((shot) => {
      if (alive) setScreen(shot);
    }, (error_: unknown) => {
      if (alive) setScreenError(String(error_));
    });
    let timer = 0;
    const poll = async (): Promise<void> => {
      try {
        const next = await invoke<number>("onboarding_mic_level");
        if (!alive) return;
        setLevel(next);
        setMicError("");
      } catch (error) {
        if (!alive) return;
        setMicError(String(error));
      }
      if (alive) timer = window.setTimeout(() => void poll(), 180);
    };
    void poll();
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, []);
  const percent = Math.min(100, Math.round(level * 160));
  return (
    <>
      <p className="ob-lead">Say something and check that Charlie can see your screen.</p>
      <div className="ob-group">
        <div className="ob-meter-head"><span>Microphone</span><b>{micError ? "Unavailable" : percent > 55 ? "Loud and clear" : percent > 8 ? "Hearing you" : "Try speaking"}</b></div>
        <div className="ob-meter" role="meter" aria-label="Microphone level" aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent}><i style={{ width: `${percent}%` }} /></div>
        {micError && <p className="ob-status" role="alert">{micError}</p>}
        <div className="ob-row">
          <span>Screen check</span>
          <button type="button" className="ob-btn" disabled={screenBusy} onClick={checkScreen}>{screenBusy ? "Capturing…" : "Capture again"}</button>
        </div>
        {screen && <img className="ob-shot" alt="Screen capture preview" src={screen.image} />}
        {screen && <p className="ob-status">{screen.width} × {screen.height} captured in {screen.ms} ms</p>}
        {screenError && <p className="ob-status" role="alert">{screenError}</p>}
      </div>
      <div className="ob-actions">
        <button type="button" className="ob-link" onClick={onBack}>Back</button>
        <button type="button" className="ob-primary" onClick={onNext}>Next</button>
      </div>
    </>
  );
}

function TryStep({ onBack, onNext }: { onBack: () => void; onNext: () => void }) {
  const [asks, setAsks] = useState(0);
  useEffect(() => {
    const timer = window.setInterval(() => {
      void invoke<number>("onboarding_ask_count").then(setAsks, () => undefined);
    }, 800);
    return () => clearInterval(timer);
  }, []);
  return (
    <>
      <p className="ob-lead">Charlie is ready. Hold <kbd>Ctrl</kbd> + <kbd>Alt</kbd> and ask:</p>
      <div className="ob-demo">
        <div className="ob-keys"><kbd>Ctrl</kbd><span>+</span><kbd>Alt</kbd><span>hold</span></div>
        <strong>“What is on my screen?”</strong>
        <p>Release to let Charlie look, answer and point. Move the mouse or press Esc to take back control.</p>
        {asks > 0 && <p className="ob-success" role="status">Heard you — nice work.</p>}
      </div>
      <div className="ob-actions">
        <button type="button" className="ob-link" onClick={onBack}>Back</button>
        <button type="button" className="ob-primary" onClick={onNext}>Next</button>
      </div>
    </>
  );
}

function ExtrasStep({ prefs, onPrefs, onBack }: { prefs: UiPrefs; onPrefs: (next: UiPrefs) => void; onBack: () => void }) {
  const [catalog, setCatalog] = useState<CatalogEntry[]>([]);
  const [status, setStatus] = useState("");
  useEffect(() => {
    void invoke<CatalogEntry[]>("downloads_catalog").then(setCatalog, () => undefined);
  }, []);
  const missing = catalog.filter((entry) => ["stt", "tts"].includes(entry.id) && !entry.installed).length;
  const finish = async (): Promise<void> => {
    try {
      await invoke("ui_prefs_save", { prefs });
      await invoke("onboarding_finish");
    } catch (error) {
      setStatus(String(error));
    }
  };
  return (
    <>
      <p className="ob-lead">A few optional touches. Everything can be changed later in Settings.</p>
      <div className="ob-group">
        <label className="ob-toggle">
          <span><b>Keep answers for Rewind</b><small>Ctrl+Alt+Z steps back through the last 50 answers</small></span>
          <input type="checkbox" checked={prefs.rewind} onChange={(e) => onPrefs({ ...prefs, rewind: e.target.checked })} />
        </label>
        <div className="ob-field">
          <span>Theme</span>
          <Select
            ariaLabel="Theme"
            value={prefs.theme}
            options={[{ value: "dark", label: "Dark" }, { value: "light", label: "Light" }]}
            onChange={(next) => onPrefs({ ...prefs, theme: next === "light" ? "light" : "dark" })}
          />
        </div>
      </div>
      <div className="ob-group ob-notes">
        <p><b>Local voice:</b> {missing === 0 ? "installed" : `${missing} optional download${missing === 1 ? "" : "s"} in Settings → Downloads`}.</p>
        <p><b>Dictation:</b> hold Ctrl+Win in any field.</p>
        <p><b>Connections:</b> Hermes and Hindsight are optional services.</p>
      </div>
      {status && <p className="ob-status" role="alert">{status}</p>}
      <div className="ob-actions">
        <button type="button" className="ob-link" onClick={onBack}>Back</button>
        <button type="button" className="ob-primary" onClick={() => void finish()}>Finish</button>
      </div>
    </>
  );
}

export function Onboarding() {
  const [step, setStep] = useState(0);
  const [prefs, setPrefs] = useState<UiPrefs>(DEFAULT_PREFS);
  useEffect(() => {
    void invoke<UiPrefs>("ui_prefs").then((next) => {
      setPrefs(next);
      document.documentElement.dataset.theme = next.theme;
    }, () => undefined);
  }, []);
  useEffect(() => {
    document.documentElement.dataset.theme = prefs.theme;
  }, [prefs.theme]);
  // Reopening the welcome tour from Settings restarts it at the first page.
  useEffect(() => {
    const stop = listen("onboarding://reset", () => setStep(0));
    return () => {
      void stop.then((unlisten) => unlisten());
    };
  }, []);
  const updatePrefs = (next: UiPrefs): void => {
    setPrefs(next);
    void invoke("ui_prefs_save", { prefs: next }).catch(() => undefined);
  };
  return (
    <main className="ob" data-window="onboarding">
      <header>
        <span className="ob-brand">
          <span className="ob-mark" aria-hidden="true">
            <svg viewBox="0 0 24 24" width="15" height="15" fill="currentColor"><path d="M6.2 3.6c0-.9 1-1.4 1.7-.8l11 9.4c.7.6.3 1.7-.6 1.8l-4.6.4c-.4 0-.7.2-.9.5l-2.6 3.9c-.5.8-1.7.4-1.8-.5z" /></svg>
          </span>
          Charlie
        </span>
        <span className="ob-step">Step {step + 1} of {PAGES.length} · {PAGES[step].name}</span>
      </header>
      <div className="ob-rail" role="progressbar" aria-label="Onboarding progress" aria-valuemin={1} aria-valuemax={PAGES.length} aria-valuenow={step + 1}>
        {PAGES.map((page, index) => <i key={page.name} className={index < step ? "done" : index === step ? "on" : ""} />)}
      </div>
      <h1>{PAGES[step].title}</h1>
      <section>
        {step === 0 && <BrainStep onSaved={(ok) => ok && setStep(1)} />}
        {step === 1 && <MicScreenStep onBack={() => setStep(0)} onNext={() => setStep(2)} />}
        {step === 2 && <TryStep onBack={() => setStep(1)} onNext={() => setStep(3)} />}
        {step === 3 && <ExtrasStep prefs={prefs} onPrefs={updatePrefs} onBack={() => setStep(2)} />}
      </section>
    </main>
  );
}

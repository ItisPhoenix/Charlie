import { useEffect, useMemo, useState, type ReactNode, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { DEFAULT_PREFS, type UiPrefs } from "../notch/model";
import "../ui/theme.css";
import { Select } from "../ui/Select";
import { invalidateRequest, isLatestRequest, startRequest } from "../ui/latestRequest";
import { CUSTOM_PROVIDER, CUSTOM_PROVIDER_LABEL, GEMINI_OPENAI_URL, isGeminiUrl, isLocalUrl, providerById, providerByName, providerByUrl, providerOptions, providerSelection, resolvedProviderId, type ModelProvider } from "../modelProviders";
import { endpointUrlToSave, endpointUrlVisible, normalizedEndpointUrl, type BrainKind } from "./brainUrl";
import "./settings.css";

type Provider = "compatible" | "codex" | "claude";
type Account = { installed: boolean; signed_in: boolean; connected: boolean; who: string };
type ModelChoice = { id: string; name: string; note: string };
type ListenStyle = "hold" | "wake" | "always";
type BrainView = { base_url: string; model: string; has_key: boolean; has_live_key: boolean; brain_kind: BrainKind; live_model: string; provider: Provider; cli_model: string; provider_id?: string; listen: ListenStyle; live_silence_ms: number; live_sensitivity: string; live_screen: string };
type BrainFields = { baseUrl: string; model: string; brainKind: BrainKind; liveModel: string; provider: Provider; cliModel: string; providerId: string; liveSilenceMs: number; liveSensitivity: string; liveScreen: string };
const brainSnapshot = (fields: BrainFields): string =>
  JSON.stringify([fields.baseUrl, fields.model, fields.brainKind, fields.liveModel, fields.provider, fields.cliModel, fields.providerId, fields.liveSilenceMs, fields.liveSensitivity, fields.liveScreen]);
const TEXT_BRAINS: ReadonlyArray<{ id: BrainKind; name: string }> = [
  { id: "local", name: "On this PC" },
  { id: "cloud", name: "Online" },
  { id: "gemini_live", name: "Gemini Live" },
];
const CLI_BRAINS: ReadonlyArray<{ id: Provider; name: string }> = [
  { id: "codex", name: "ChatGPT" },
  { id: "claude", name: "Claude" },
];
const LISTEN_STYLES: ReadonlyArray<{ id: ListenStyle; name: string; hint: string }> = [
  { id: "hold", name: "Hold key only", hint: "Hold Ctrl+Alt while you talk." },
  { id: "wake", name: "Wake word", hint: "Say “Hey Charlie” to start." },
  { id: "always", name: "Always listening", hint: "Charlie listens hands-free." },
];
type Page = "brain" | "voice" | "control" | "island" | "downloads" | "keys" | "diagnostics" | "about";

const DOCK_MAX = 8;
const DOCK_RESULTS = 8;

const GEMINI_URL = GEMINI_OPENAI_URL;
const isGemini = isGeminiUrl;

const icon = (d: string): ReactNode => (
  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d={d} />
  </svg>
);
const REFRESH: ReactNode = (
  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M20 12a8 8 0 1 1-2.3-5.7" />
    <path d="M20 4v5h-5" />
  </svg>
);
const PAGES: ReadonlyArray<{ page: Page; name: string; icon: ReactNode }> = [
  { page: "brain", name: "Brain", icon: icon("M12 5a3 3 0 1 0-5.997.125 4 4 0 0 0-2.526 5.77 4 4 0 0 0 .556 6.588A4 4 0 1 0 12 18ZM12 5a3 3 0 1 1 5.997.125 4 4 0 0 1 2.526 5.77 4 4 0 0 1-.556 6.588A4 4 0 1 1 12 18ZM15 13a4.5 4.5 0 0 1-3-4 4.5 4.5 0 0 1-3 4M17.6 6.5a3 3 0 0 0 .4-1.375M6 5.125a3 3 0 0 0 .4 1.375M3.5 10.9a4 4 0 0 0 .6-.4M19.9 10.5a4 4 0 0 0 .6.4M6 18a4 4 0 0 0-1.97-.52M19.97 17.48A4 4 0 0 0 18 18") },
  { page: "voice", name: "Voice", icon: icon("M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M12 18v3") },
  { page: "control", name: "Control", icon: icon("M12 3l7 3v5.5c0 4.2-2.9 7.4-7 8.5-4.1-1.1-7-4.3-7-8.5V6zM9 12l2 2 4-4") },
  { page: "island", name: "Island", icon: icon("M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zM3 9h18") },
  { page: "downloads", name: "Downloads", icon: icon("M12 3v12M7 10l5 5 5-5M5 21h14") },
  { page: "keys", name: "Shortcuts", icon: icon("M5 6h14a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2zM6 10h.01M10 10h.01M14 10h.01M18 10h.01M7 14h.01M11 14h.01M15 14h.01M7 17h10") },
  { page: "diagnostics", name: "Diagnostics", icon: icon("M4 19V5M4 19h16M8 15l3-4 3 2 4-6") },
  { page: "about", name: "About", icon: icon("M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 11v5M12 8h.01") },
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
  const [liveKey, setLiveKey] = useState("");
  const [hasLiveKey, setHasLiveKey] = useState(false);
  const [model, setModel] = useState("");
  const [models, setModels] = useState<string[]>([]);
  const [status, setStatus] = useState("");
  const [brainKind, setBrainKind] = useState<BrainKind>("cloud");
  const [liveModel, setLiveModel] = useState("");
  const [liveModels, setLiveModels] = useState<string[]>([]);
  const [provider, setProvider] = useState<Provider>("compatible");
  const [providers, setProviders] = useState<ModelProvider[]>([]);
  const [providerId, setProviderId] = useState(CUSTOM_PROVIDER);
  const [cliModel, setCliModel] = useState("");
  const [cliModels, setCliModels] = useState<ModelChoice[]>([]);
  const [liveSilenceMs, setLiveSilenceMs] = useState(700);
  const [liveSensitivity, setLiveSensitivity] = useState("low");
  const [liveScreen, setLiveScreen] = useState("frames");
  const asked = useRef<Provider>("compatible");
  const [account, setAccount] = useState<Account | null>(null);
  const [signing, setSigning] = useState(false);
  const [busy, setBusy] = useState<"models" | "live" | "cli" | null>(null);
  const loaded = useRef(false);
  const savedSnapshot = useRef("");
  const savedUrl = useRef(GEMINI_URL);
  const pendingSave = useRef<{ snapshot: string; payload: Record<string, unknown> } | null>(null);
  const modelsRequest = useRef(0);
  const liveModelsRequest = useRef(0);
  const cliModelsRequest = useRef(0);

  const clearBusy = (kind: "models" | "live" | "cli"): void => {
    setBusy((current) => (current === kind ? null : current));
  };

  const loadAccount = async (next: Provider): Promise<void> => {
    setAccount(null);
    const found = await invoke<Account>("brain_cli_account", { provider: next });
    if (asked.current === next) setAccount(found);
  };

  const loadCliModels = async (next: Provider): Promise<void> => {
    asked.current = next;
    void loadAccount(next);
    const request = startRequest(cliModelsRequest);
    setBusy("cli");
    setStatus("Loading models…");
    try {
      const list = await invoke<ModelChoice[]>("brain_cli_models", { provider: next });
      // A slower answer for a brain the user has since switched away from is dropped.
      if (!isLatestRequest(cliModelsRequest, request)) return;
      setCliModels(list);
      // Never replace a saved or chosen text model just because a refresh returned a different list.
      setCliModel((current) => current || list[0]?.id || "");
      setStatus("");
    } catch (error) {
      if (!isLatestRequest(cliModelsRequest, request)) return;
      setCliModels([]);
      setStatus(String(error));
    } finally {
      if (isLatestRequest(cliModelsRequest, request)) setBusy(null);
    }
  };

  useEffect(() => {
    void (async () => {
      try {
        const list = await invoke<ModelProvider[]>("brain_providers");
        setProviders(list);
        const view = await invoke<BrainView>("brain_settings");
        const loadedUrl = view.base_url || GEMINI_URL;
        setUrl(loadedUrl);
        savedUrl.current = loadedUrl;
        setModel(view.model);
        setBrainKind(view.brain_kind);
        setLiveModel(view.live_model);
        setProvider(view.provider);
        setProviderId(resolvedProviderId(list, view.provider_id ?? "", loadedUrl));
        setCliModel(view.cli_model);
        setCliModels(view.cli_model ? [{ id: view.cli_model, name: view.cli_model, note: "" }] : []);
        if (view.live_model) setLiveModels([view.live_model]);
        setHasKey(view.has_key);
        setHasLiveKey(view.has_live_key);
        if (view.model) setModels([view.model]);
        setLiveSilenceMs(view.live_silence_ms);
        setLiveSensitivity(view.live_sensitivity);
        setLiveScreen(view.live_screen);
        const loadedProviderId = resolvedProviderId(list, view.provider_id ?? "", loadedUrl);
        savedSnapshot.current = brainSnapshot({
          baseUrl: loadedUrl,
          model: view.model,
          brainKind: view.brain_kind,
          liveModel: view.live_model,
          provider: view.provider,
          cliModel: view.cli_model,
          providerId: loadedProviderId,
          liveSilenceMs: view.live_silence_ms,
          liveSensitivity: view.live_sensitivity,
          liveScreen: view.live_screen,
        });
        loaded.current = true;
        if (view.provider !== "compatible") void loadCliModels(view.provider);
      } catch (error) {
        setStatus(String(error));
      }
    })();
  }, []);

  const persist = async (quiet: boolean): Promise<void> => {
    if (!loaded.current) return;
    const typed = key.trim();
    const typedLive = liveKey.trim();
    const baseUrl = endpointUrlToSave(brainKind, provider, url, savedUrl.current);
    const snapshot = brainSnapshot({ baseUrl, model, brainKind, liveModel, provider, cliModel, providerId, liveSilenceMs, liveSensitivity, liveScreen });
    try {
      // The brain kind and the text/Live connection settings are saved side by side; switching brains never overwrites either side.
      await invoke("brain_save", { baseUrl, model, key: typed || null, liveKey: typedLive || null, brainKind, liveModel, provider, cliModel, providerId, liveSilenceMs, liveSensitivity, liveScreen });
      if (typed) {
        setHasKey(true);
        setKey("");
      }
      if (typedLive) {
        setHasLiveKey(true);
        setLiveKey("");
      }
      const stored = normalizedEndpointUrl(baseUrl);
      savedUrl.current = stored;
      setUrl((current) => (current === stored ? current : stored));
      savedSnapshot.current = brainSnapshot({ baseUrl: stored, model, brainKind, liveModel, provider, cliModel, providerId, liveSilenceMs, liveSensitivity, liveScreen });
      if (pendingSave.current?.snapshot === snapshot) pendingSave.current = null;
      if (!quiet) setStatus("Saved.");
    } catch (error) {
      setStatus(String(error));
    }
  };

  // Discrete settings save themselves instead of depending on the owner finding the Save button or losing edits on close.
  useEffect(() => {
    if (!loaded.current) return;
    if (endpointUrlVisible(brainKind, provider) && url.trim() !== "" && !/^https?:\/\//i.test(url)) return;
    const baseUrl = endpointUrlToSave(brainKind, provider, url, savedUrl.current);
    const snapshot = brainSnapshot({ baseUrl, model, brainKind, liveModel, provider, cliModel, providerId, liveSilenceMs, liveSensitivity, liveScreen });
    if (snapshot === savedSnapshot.current) return;
    const payload = { baseUrl, model, key: null, liveKey: null, brainKind, liveModel, provider, cliModel, providerId, liveSilenceMs, liveSensitivity, liveScreen };
    pendingSave.current = { snapshot, payload };
    const timer = window.setTimeout(() => {
      void invoke("brain_save", payload).then(
        () => {
          // An older save finishing after a newer edit must not clear or regress the pending snapshot.
          if (pendingSave.current?.snapshot === snapshot) {
            const stored = normalizedEndpointUrl(baseUrl);
            savedUrl.current = stored;
            setUrl((current) => (current === stored ? current : stored));
            savedSnapshot.current = brainSnapshot({ baseUrl: stored, model, brainKind, liveModel, provider, cliModel, providerId, liveSilenceMs, liveSensitivity, liveScreen });
            pendingSave.current = null;
          }
          setStatus("Saved.");
        },
        (error_: unknown) => setStatus(String(error_)),
      );
    }, 350);
    return () => window.clearTimeout(timer);
  }, [url, model, brainKind, liveModel, provider, cliModel, providerId, liveSilenceMs, liveSensitivity, liveScreen]);

  // While the endpoint field is hidden, keep the last URL the backend kept instead of an unsaved invalid input.
  useEffect(() => {
    if (!loaded.current || endpointUrlVisible(brainKind, provider)) return;
    if (url !== savedUrl.current) setUrl(savedUrl.current);
  }, [brainKind, provider, url]);

  // Switching Settings tabs unmounts Brain: flush a debounced edit instead of dropping it with the timer.
  useEffect(
    () => () => {
      invalidateRequest(modelsRequest);
      invalidateRequest(liveModelsRequest);
      invalidateRequest(cliModelsRequest);
      const pending = pendingSave.current;
      if (loaded.current && pending && pending.snapshot !== savedSnapshot.current) {
        void invoke("brain_save", pending.payload).catch(() => undefined);
      }
    },
    [],
  );

  const activeProvider = providerSelection(providers, providerId, url) === CUSTOM_PROVIDER_LABEL ? undefined : providerByUrl(providers, url);
  const providerChoice = providerSelection(providers, providerId, url);

  const loadModels = async (): Promise<void> => {
    const request = startRequest(modelsRequest);
    setBusy("models");
    setStatus("Loading models…");
    try {
      const list = await invoke<string[]>("brain_models", { baseUrl: url, key: key || null });
      if (!isLatestRequest(modelsRequest, request)) return;
      // Keep the saved or chosen model visible even if this refresh omitted it; only fill an empty choice.
      setModels(model && !list.includes(model) ? [model, ...list] : list);
      setModel((current) => current || list[0] || "");
      setStatus(list.length ? "" : "This endpoint lists no models.");
    } catch (error) {
      if (!isLatestRequest(modelsRequest, request)) return;
      setModels([]);
      setStatus(String(error));
    } finally {
      if (isLatestRequest(modelsRequest, request)) setBusy(null);
    }
  };

  const loadLiveModels = async (): Promise<void> => {
    const request = startRequest(liveModelsRequest);
    setBusy("live");
    setStatus("Loading models…");
    try {
      const list = await invoke<string[]>("live_models", { baseUrl: GEMINI_URL, key: liveKey.trim() || null });
      if (!isLatestRequest(liveModelsRequest, request)) return;
      setLiveModels(liveModel && !list.includes(liveModel) ? [liveModel, ...list] : list);
      setLiveModel((current) => current || list[0] || "");
      setStatus(list.length ? "" : "This key lists no Live models.");
    } catch (error) {
      if (!isLatestRequest(liveModelsRequest, request)) return;
      setStatus(String(error));
    } finally {
      if (isLatestRequest(liveModelsRequest, request)) setBusy(null);
    }
  };

  const pickBrain = (next: Provider): void => {
    invalidateRequest(modelsRequest);
    clearBusy("models");
    setProvider(next);
    if (next !== "compatible") {
      void loadCliModels(next);
    } else {
      invalidateRequest(cliModelsRequest);
      clearBusy("cli");
    }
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

  const cli = brainKind === "cli";
  const live = brainKind === "gemini_live";
  const brainName = CLI_BRAINS.find((b) => b.id === provider)?.name ?? "CLI";

  const save = async (): Promise<void> => {
    await persist(false);
  };
  const changeKind = (next: BrainKind): void => {
    invalidateRequest(modelsRequest);
    invalidateRequest(liveModelsRequest);
    invalidateRequest(cliModelsRequest);
    setBusy(null);
    setBrainKind(next);
    if (next === "cli") {
      pickBrain(provider === "claude" ? "claude" : "codex");
    } else if (next === "cloud" || next === "local") {
      pickBrain("compatible");
    }
    setStatus("");
  };

  return (
    <>
      <h2>Brain</h2>
      <div className="group brain-card">
        <div className="brain-mode">
          <div className="brain-mode-copy">
            <span className="kicker">Brain</span>
            <b>{live ? "Gemini Live" : cli ? `CLI · ${brainName}` : brainKind === "local" ? "On this PC" : "Online"}</b>
            <p>
              {live
                ? "Hands-free Gemini Live hears, sees, answers and acts in Gemini's own voice. Your text brain settings are kept as a backup."
                : cli
                  ? `Answers use your signed-in ${brainName} CLI with local speech-to-text and the chosen local voice.`
                  : brainKind === "local"
                    ? "Answers use a local OpenAI-compatible model on this PC or local network, with local speech-to-text and the chosen local voice."
                    : "Answers use a hosted OpenAI-compatible endpoint and API key, with local speech-to-text and the chosen local voice."}
            </p>
          </div>
          <div className="segmented brain-mode-seg" role="radiogroup" aria-label="Brain">
            {TEXT_BRAINS.map((item) => (
              <button key={item.id} type="button" role="radio" aria-checked={brainKind === item.id} className={brainKind === item.id ? "on" : ""} onClick={() => changeKind(item.id)}>
                {item.name}
              </button>
            ))}
          </div>
        </div>
        <details className="brain-advanced">
          <summary>Advanced</summary>
          <Row label="CLI brains" hint="Use a signed-in ChatGPT (Codex) or Claude Code CLI as the text brain">
            <div className="segmented" role="radiogroup" aria-label="CLI brain">
              {CLI_BRAINS.map((brain) => (
                <button
                  key={brain.id}
                  type="button"
                  role="radio"
                  aria-checked={cli && provider === brain.id}
                  className={cli && provider === brain.id ? "on" : ""}
                  onClick={() => {
                    invalidateRequest(modelsRequest);
                    clearBusy("models");
                    setBrainKind("cli");
                    pickBrain(brain.id);
                  }}
                >
                  {brain.name}
                </button>
              ))}
            </div>
          </Row>
        </details>
        <div className="brain-section-head">
          <span>{live ? "Gemini Live connection" : cli ? `${brainName} connection` : "Text brain connection"}</span>
          <em>{live ? "Gemini Live only" : cli ? "CLI sign-in only" : "Endpoint and local voice"}</em>
        </div>
        {cli && (
          <Row label="Account" hint={account?.connected ? account.who : "Sign in once; no API key needed"}>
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
        {cli && account?.connected && (
          <Row label="Model" hint="Used for text answers, screen reading and acting">
            <Select
              ariaLabel="Model"
              value={cliModel}
              placeholder="Choose a model"
              options={cliModels.map((m) => ({ value: m.id, label: m.note ? `${m.name} — ${m.note}` : m.name }))}
              onChange={setCliModel}
            />
            <button type="button" className={`btn icon${busy === "cli" ? " busy" : ""}`} aria-label="Refresh models" onClick={() => void loadCliModels(provider)} disabled={busy !== null}>
              {REFRESH}
            </button>
          </Row>
        )}
        {!cli && !live && (
          <>
            <Row
              label="Provider"
              hint={
                activeProvider
                  ? `${activeProvider.note}${activeProvider.keyless ? " · no key needed" : activeProvider.envKey ? ` · CLIs often use ${activeProvider.envKey}` : ""}`
                  : "Any OpenAI-compatible endpoint; edit the URL below"
              }
            >
              <Select
                ariaLabel="Provider"
                value={providerChoice}
                options={providerOptions(providers)}
                onChange={(next) => {
                  invalidateRequest(modelsRequest);
                  clearBusy("models");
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
                  if (picked.baseUrl !== savedUrl.current) setHasKey(false);
                }}
              />
            </Row>
            <Row label="Endpoint URL" hint={`OpenAI-compatible base URL (${providers.length} providers in the catalog; edit directly for any custom server)`}>
              <input
                className="input"
                aria-label="Endpoint URL"
                value={url}
                onChange={(e) => {
                  const next = e.target.value;
                  invalidateRequest(modelsRequest);
                  clearBusy("models");
                  setUrl(next);
                  if (next !== savedUrl.current) setHasKey(false);
                  if (providerId !== CUSTOM_PROVIDER && providerById(providers, providerId)?.baseUrl !== next) setProviderId(CUSTOM_PROVIDER);
                }}
                placeholder="https://host/v1"
                spellCheck={false}
              />
            </Row>
            <Row
              label="API key"
              hint={
                hasKey
                  ? "Saved, encrypted on this PC for this endpoint"
                  : activeProvider?.keyless || (isLocalUrl(url) && !activeProvider)
                    ? "Not needed for local servers"
                    : isGemini(url)
                      ? "Your Google AI Studio key"
                      : activeProvider?.envKey
                        ? `API key (often kept in ${activeProvider.envKey} by CLIs; save it encrypted here)`
                        : "Paste the provider API key"
              }
            >
              <input
                className="input"
                type="password"
                aria-label="API key"
                value={key}
                onChange={(e) => {
                  invalidateRequest(modelsRequest);
                  clearBusy("models");
                  setKey(e.target.value);
                }}
                onBlur={() => { if (key.trim()) void persist(false); }}
                placeholder={hasKey ? "••••••••" : ""}
              />
            </Row>
            <Row label="Model" hint="Vision chat model, e.g. lfm3-omni-2b, gemma-4 or gpt-4o; type an ID if listing is unavailable">
              {models.length > 0 ? (
                <Select ariaLabel="Model" value={model} placeholder="Choose a model" options={models.map((m) => ({ value: m, label: m }))} onChange={setModel} />
              ) : (
                <input className="input" aria-label="Model" placeholder="Type a model ID" value={model} onChange={(e) => setModel(e.target.value)} spellCheck={false} />
              )}
              <button type="button" className={`btn icon${busy === "models" ? " busy" : ""}`} aria-label="Refresh models" onClick={() => void loadModels()} disabled={!url || busy !== null}>
                {REFRESH}
              </button>
            </Row>
          </>
        )}
        {live && (
          <>
            <Row label="Provider" hint="Built into Gemini Live — no separate provider">
              <span className="state on">Gemini Live</span>
            </Row>
            <Row label="Gemini API key" hint={hasLiveKey ? "Saved, encrypted on this PC; used by Gemini Live only" : "Required for Gemini Live; saved separately from the text brain key"}>
              <input
                className="input"
                type="password"
                aria-label="Gemini API key"
                value={liveKey}
                onChange={(e) => {
                  invalidateRequest(liveModelsRequest);
                  clearBusy("live");
                  setLiveKey(e.target.value);
                }}
                onBlur={() => { if (liveKey.trim()) void persist(false); }}
                placeholder={hasLiveKey ? "••••••••" : ""}
              />
            </Row>
            <Row label="Live model" hint="The AI model that hears, sees, answers and acts in Gemini Live">
              <Select ariaLabel="Live model" value={liveModel} placeholder="Choose a Live model" options={liveModels.map((m) => ({ value: m, label: m }))} onChange={setLiveModel} />
              <button type="button" className={`btn icon${busy === "live" ? " busy" : ""}`} aria-label="Refresh Live models" onClick={() => void loadLiveModels()} disabled={busy !== null}>
                {REFRESH}
              </button>
            </Row>
            <Row label="Hands-free listening" hint="Always listening while Gemini Live is on. Pause or stop from the notch pill; Ctrl+Alt interrupts, Esc stops speaking and acting. Separate voice downloads under Voice are not used by Gemini Live.">
              <span className="state on">On</span>
            </Row>
            <Row label="Wait before answering" hint="How long Charlie waits through a pause before it answers">
              <Select
                ariaLabel="Wait before answering"
                value={String(liveSilenceMs)}
                options={[
                  { value: "350", label: "Short" },
                  { value: "700", label: "Normal" },
                  { value: "1000", label: "Long" },
                ]}
                onChange={(next) => setLiveSilenceMs(Number(next))}
              />
            </Row>
            <Row label="Hearing" hint="Whether Charlie hears quiet speech more readily">
              <Select
                ariaLabel="Hearing"
                value={liveSensitivity}
                options={[
                  { value: "low", label: "Normal" },
                  { value: "high", label: "Sensitive" },
                ]}
                onChange={setLiveSensitivity}
              />
            </Row>
            <Row label="Share my screen" hint="When Charlie may look at your screen while Gemini Live is on">
              <Select
                ariaLabel="Share my screen"
                value={liveScreen}
                options={[
                  { value: "frames", label: "When it changes" },
                  { value: "on_ask", label: "Only when I ask" },
                  { value: "off", label: "Never" },
                ]}
                onChange={setLiveScreen}
              />
            </Row>
          </>
        )}
      </div>
      <div className="foot">
        <span className="status" role="status">
          {status}
        </span>
        <button type="button" className="btn primary" onClick={() => void save()} disabled={live ? !liveModel : cli ? !account?.connected : !url || !model}>
          Save
        </button>
      </div>
    </>
  );
}

type ControlMode = "background" | "drive";
type BehaviorView = { mode: ControlMode; dry_run: boolean; confirm_send: boolean; confirm_delete: boolean; confirm_pay: boolean; confirm_shell: boolean };

const CONTROL_MODES: ReadonlyArray<{ id: ControlMode; name: string; hint: string }> = [
  { id: "drive", name: "Hands on", hint: "Uses the real mouse and keyboard; moving the mouse or Esc takes back control." },
  { id: "background", name: "Background", hint: "Acts through controls without moving your mouse. Buttons, typing and scrolling work; keys and drag need Hands on." },
];

function Control() {
  const [view, setView] = useState<BehaviorView | null>(null);
  const [status, setStatus] = useState("");
  const loaded = useRef(false);
  useEffect(() => {
    void invoke<BehaviorView>("behavior_get").then((saved) => {
      setView(saved);
      loaded.current = true;
    }, (error_: unknown) => setStatus(String(error_)));
  }, []);
  const save = (next: BehaviorView): void => {
    void invoke<BehaviorView>("behavior_save", {
      mode: next.mode,
      dryRun: next.dry_run,
      confirmSend: next.confirm_send,
      confirmDelete: next.confirm_delete,
      confirmPay: next.confirm_pay,
      confirmShell: next.confirm_shell,
    }).then((saved) => {
      setView(saved);
      setStatus("Saved.");
    }, (error_: unknown) => setStatus(String(error_)));
  };
  const change = (patch: Partial<BehaviorView>): void => {
    if (!loaded.current) return;
    setView((current) => {
      if (!current) return current;
      const next = { ...current, ...patch };
      // Save at once; closing Settings can no longer throw away a mode or confirmation choice.
      window.setTimeout(() => save(next), 0);
      return next;
    });
  };
  const mode = CONTROL_MODES.find((item) => item.id === view?.mode) ?? CONTROL_MODES[0];
  return (
    <>
      <h2>Control</h2>
      <div className="group">
        <Row label="Mode" hint={mode.hint}>
          <div className="segmented" role="radiogroup" aria-label="Control mode">
            {CONTROL_MODES.map((item) => (
              <button type="button" key={item.id} role="radio" aria-checked={view?.mode === item.id} className={view?.mode === item.id ? "on" : ""} onClick={() => change({ mode: item.id })}>{item.name}</button>
            ))}
          </div>
        </Row>
        <Row label="Show the plan first" hint="Says what it would do and touches nothing until you say go.">
          <Toggle label="Show the plan first" on={view?.dry_run ?? false} onChange={(dry_run) => change({ dry_run })} />
        </Row>
      </div>
      <div className="group">
        <Row label="Confirm before sending" hint="A 30-second countdown pill with Cancel and Now">
          <Toggle label="Confirm before sending" on={view?.confirm_send ?? true} onChange={(confirm_send) => change({ confirm_send })} />
        </Row>
        <Row label="Confirm before deleting">
          <Toggle label="Confirm before deleting" on={view?.confirm_delete ?? true} onChange={(confirm_delete) => change({ confirm_delete })} />
        </Row>
        <Row label="Confirm before paying">
          <Toggle label="Confirm before paying" on={view?.confirm_pay ?? true} onChange={(confirm_pay) => change({ confirm_pay })} />
        </Row>
        <Row label="Confirm before commands" hint="Risky shell commands in a terminal window">
          <Toggle label="Confirm before commands" on={view?.confirm_shell ?? true} onChange={(confirm_shell) => change({ confirm_shell })} />
        </Row>
        <Row label="Always confirm" hint="Closing/quitting and credential-related actions always ask">
          <span className="hint">On</span>
        </Row>
      </div>
      <div className="foot">
        <span className="status" role="status">{status}</span>
        <button type="button" className="btn primary" onClick={() => { if (view) save(view); }}>Save</button>
      </div>
    </>
  );
}

type DictationView = { language: string; dictionary: [string, string][]; learned: [string, string][]; stt_installed: boolean; tts_installed: boolean };
type ModelChoiceView = { id: string; title: string; installed: boolean };
type VoiceModelsView = {
  stt_model: string;
  stt_clean: boolean;
  tts_model: string;
  tts_voice: string;
  stt_choices: ModelChoiceView[];
  tts_choices: ModelChoiceView[];
  voices: string[];
  stt_installed: boolean;
  tts_installed: boolean;
};
const VOICE_LABELS: Record<string, string> = {
  F1: "Female 1 (F1)", F2: "Female 2 (F2)", F3: "Female 3 (F3)", F4: "Female 4 (F4)", F5: "Female 5 (F5)",
  M1: "Male 1 (M1)", M2: "Male 2 (M2)", M3: "Male 3 (M3)", M4: "Male 4 (M4)", M5: "Male 5 (M5)",
  af_heart: "Heart — US female", af_bella: "Bella — US female", af_nicole: "Nicole — US female", af_sarah: "Sarah — US female",
  af_sky: "Sky — US female", am_adam: "Adam — US male", am_michael: "Michael — US male", am_echo: "Echo — US male",
  bf_emma: "Emma — UK female", bf_isabella: "Isabella — UK female", bm_george: "George — UK male", amy: "Amy — US female",
};

const VOICE_LANGUAGES: ReadonlyArray<[string, string]> = [
  ["auto", "Auto-detect"], ["en", "English"], ["de", "German"], ["es", "Spanish"], ["fr", "French"], ["it", "Italian"],
  ["pt", "Portuguese"], ["nl", "Dutch"], ["pl", "Polish"], ["cs", "Czech"], ["sv", "Swedish"], ["da", "Danish"],
  ["fi", "Finnish"], ["el", "Greek"], ["ru", "Russian"], ["uk", "Ukrainian"], ["hu", "Hungarian"], ["ro", "Romanian"],
  ["bg", "Bulgarian"], ["hr", "Croatian"], ["et", "Estonian"], ["lv", "Latvian"], ["lt", "Lithuanian"], ["mt", "Maltese"],
  ["sk", "Slovak"], ["sl", "Slovenian"],
];

const dictionaryLines = (pairs: [string, string][]): string => pairs.map(([from, to]) => `${from} = ${to}`).join("\n");
function parseDictionary(text: string): [string, string][] {
  return text
    .split(/\r?\n/)
    .map((line) => line.split("="))
    .filter((parts) => parts.length >= 2 && parts[0].trim() !== "")
    .map((parts) => [parts[0].trim(), parts.slice(1).join("=").trim()] as [string, string]);
}

function Voice() {
  const [view, setView] = useState<DictationView | null>(null);
  const [models, setModels] = useState<VoiceModelsView | null>(null);
  const [brain, setBrain] = useState<BrainView | null>(null);
  const [listen, setListen] = useState<ListenStyle>("hold");
  const [language, setLanguage] = useState("auto");
  const [dictionary, setDictionary] = useState("");
  const [status, setStatus] = useState("");
  const loaded = useRef(false);
  const brainKind = brain?.brain_kind ?? "cloud";
  const apply = (next: DictationView, markLoaded = true): void => {
    setView(next);
    setLanguage(next.language);
    setDictionary(dictionaryLines(next.dictionary));
    if (markLoaded) loaded.current = true;
  };
  useEffect(() => {
    void invoke<DictationView>("dictation_view").then((next) => apply(next), (error_: unknown) => setStatus(String(error_)));
    void invoke<VoiceModelsView>("voice_models_get").then(setModels, (error_: unknown) => setStatus(String(error_)));
    void invoke<BrainView>("brain_settings").then((settings) => {
      setBrain(settings);
      setListen(settings.listen);
    }, () => setBrain(null));
  }, []);
  const saveListen = (next: ListenStyle): void => {
    if (!brain) return;
    setListen(next);
    void invoke("brain_save", {
      baseUrl: brain.base_url,
      model: brain.model,
      key: null,
      liveKey: null,
      brainKind: brain.brain_kind,
      liveModel: brain.live_model,
      provider: brain.provider,
      cliModel: brain.cli_model,
      providerId: brain.provider_id ?? "",
      listen: next,
    }).then(
      () => setStatus("Saved."),
      (error_: unknown) => setStatus(String(error_)),
    );
  };
  const saveModels = (patch: Partial<VoiceModelsView>): void => {
    if (!models) return;
    const next = { ...models, ...patch };
    void invoke<VoiceModelsView>("voice_models_set", {
      sttModel: next.stt_model,
      sttClean: next.stt_clean,
      ttsModel: next.tts_model,
      ttsVoice: next.tts_voice,
    }).then(
      (saved) => {
        setModels(saved);
        setStatus("Saved.");
      },
      (error_: unknown) => setStatus(String(error_)),
    );
  };
  const save = (nextLanguage = language, nextDictionary = dictionary): void => {
    void invoke<DictationView>("dictation_save", { language: nextLanguage, dictionary: parseDictionary(nextDictionary) }).then(
      (next) => {
        apply(next, false);
        setStatus("Saved.");
      },
      (error_: unknown) => setStatus(String(error_)),
    );
  };
  const clearLearned = (): void => {
    void invoke<DictationView>("dictation_clear_learned").then(apply, (error_: unknown) => setStatus(String(error_)));
  };
  const installedStt = models?.stt_choices.filter((choice) => choice.installed) ?? [];
  const installedTts = models?.tts_choices.filter((choice) => choice.installed) ?? [];
  return (
    <>
      <h2>Voice</h2>
      <div className="group">
        <Row label="Listening style" hint={LISTEN_STYLES.find((style) => style.id === listen)?.hint}>
          <Select
            ariaLabel="Listening style"
            value={listen}
            options={LISTEN_STYLES.map((style) => ({ value: style.id, label: style.name }))}
            onChange={(next) => saveListen(next as ListenStyle)}
          />
        </Row>
      </div>
      {brainKind === "gemini_live" && (
        <div className="group">
          <Row label="Gemini Live voice" hint="Gemini Live hears and speaks with its own native audio. The local speech-to-text and voice models below are used by text brains (and dictation).">
            <span className="state on">Gemini Live</span>
          </Row>
        </div>
      )}
      {brainKind !== "gemini_live" && (
        <div className="group">
          <Row
            label="Speech-to-text"
            hint={installedStt.length === 0 ? "Not installed — download a model in Downloads" : "Transcribes voice questions and Ctrl+Win dictation on this PC"}
          >
            {installedStt.length > 0 ? (
              <Select
                ariaLabel="Speech-to-text model"
                value={models?.stt_model ?? ""}
                options={installedStt.map((choice) => ({ value: choice.id, label: choice.title }))}
                onChange={(next) => saveModels({ stt_model: next })}
              />
            ) : (
              <span className="hint">Not installed</span>
            )}
          </Row>
          {models?.stt_model === "stt" && models.stt_installed && (
            <Row label="Clean mode" hint="Removes filler words and repeated words (Fluid Speech Pro Clean)">
              <Toggle label="Clean mode" on={models.stt_clean} onChange={(sttClean) => saveModels({ stt_clean: sttClean })} />
            </Row>
          )}
          <Row
            label="Local voice"
            hint={installedTts.length === 0 ? "Not installed — download a voice model in Downloads" : "Speaks text-brain answers on this PC"}
          >
            {installedTts.length > 0 ? (
              <Select
                ariaLabel="Local voice model"
                value={models?.tts_model ?? ""}
                options={installedTts.map((choice) => ({ value: choice.id, label: choice.title }))}
                onChange={(next) => saveModels({ tts_model: next, tts_voice: "" })}
              />
            ) : (
              <span className="hint">Not installed</span>
            )}
          </Row>
          {models?.tts_installed && (models.voices.length > 0) && (
            <Row label="Voice" hint="Used for every text-brain answer">
              <Select
                ariaLabel="Voice"
                value={models.tts_voice}
                options={models.voices.map((voice) => ({ value: voice, label: VOICE_LABELS[voice] ?? voice }))}
                onChange={(ttsVoice) => saveModels({ tts_voice: ttsVoice })}
              />
            </Row>
          )}
        </div>
      )}
      <div className="group">
        <Row label="Dictation language" hint="Ctrl+Win hold to dictate (local speech-to-text)">
          <Select
            ariaLabel="Dictation language"
            value={language}
            options={VOICE_LANGUAGES.map(([code, name]) => ({ value: code, label: name }))}
            onChange={(next) => {
              setLanguage(next);
              if (loaded.current) save(next, dictionary);
            }}
          />
        </Row>
        <Row label="Custom dictionary" hint="One replacement per line: heard = written">
          <textarea className="input area" aria-label="Custom dictionary" value={dictionary} onChange={(e) => setDictionary(e.target.value)} />
        </Row>
        <Row label="Learned corrections" hint={view ? `${view.learned.length} learned` : " "}>
          <button type="button" className="btn" disabled={!view || view.learned.length === 0} onClick={clearLearned}>Clear</button>
        </Row>
      </div>
      <div className="foot">
        <span className="status" role="status">{status}</span>
        <button type="button" className="btn primary" onClick={() => save()}>Save</button>
      </div>
    </>
  );
}

/** Charlie Buddy's dock editor: search the apps installed on this PC and pin up to eight; the backend keeps the list, so the island can launch only a pinned app. */
function Island() {
  const [prefs, setPrefs] = useState<UiPrefs>(DEFAULT_PREFS);
  const current = useRef<UiPrefs>(DEFAULT_PREFS);
  const loaded = useRef(false);
  const [pinned, setPinned] = useState<string[]>([]);
  const [installed, setInstalled] = useState<string[] | null>(null);
  const [query, setQuery] = useState("");
  const [error, setError] = useState("");
  useEffect(() => {
    void invoke<UiPrefs>("ui_prefs").then((saved) => {
      current.current = saved;
      setPrefs(saved);
      loaded.current = true;
    }, () => undefined);
    void invoke<string[]>("dock_get").then(setPinned, () => undefined);
    void invoke<string[]>("dock_apps").then(setInstalled, () => setInstalled([]));
  }, []);
  const changePrefs = (patch: Partial<UiPrefs>): void => {
    if (!loaded.current) return;
    const next = { ...current.current, ...patch };
    current.current = next;
    setPrefs(next);
    void invoke("ui_prefs_save", { prefs: next }).catch(() => undefined);
  };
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
        <Row label="Theme" hint="Applies to the notch, island, Settings and cursor chat">
          <Select
            ariaLabel="Theme"
            value={prefs.theme}
            options={[{ value: "dark", label: "Dark" }, { value: "light", label: "Light" }]}
            onChange={(next) => changePrefs({ theme: next === "light" ? "light" : "dark" })}
          />
        </Row>
        <Row label="Minimized" hint="Keep only a small, very thin pill at the top while closed; click it to open Charlie.">
          <Toggle label="Minimized" on={prefs.minimized} onChange={(minimized) => changePrefs({ minimized })} />
        </Row>
        <Row label="Expanded media player" hint="Use a larger player card with bigger artwork and controls while media is active.">
          <Toggle label="Expanded media player" on={prefs.expandPlayer} onChange={(expandPlayer) => changePrefs({ expandPlayer })} />
        </Row>
      </div>
      <div className="group">
        <Row label="Captions while speaking">
          <Select
            ariaLabel="Captions while speaking"
            value={prefs.captions}
            options={[{ value: "cursor", label: "At the cursor" }, { value: "notch", label: "In the notch" }]}
            onChange={(next) => changePrefs({ captions: next === "notch" ? "notch" : "cursor" })}
          />
        </Row>
        <Row label="Chat" hint="Ctrl+Alt+Space">
          <Select
            ariaLabel="Chat"
            value={prefs.chat}
            options={[{ value: "cursor", label: "Beside the cursor" }, { value: "notch", label: "Top of the screen" }]}
            onChange={(next) => changePrefs({ chat: next === "notch" ? "notch" : "cursor" })}
          />
        </Row>
        <Row label="Comet trail" hint="The soft tail behind Charlie">
          <Toggle label="Comet trail" on={prefs.trail} onChange={(trail) => changePrefs({ trail })} />
        </Row>
        <Row label="Keep answers for Rewind" hint="The last 50, on this PC">
          <Toggle label="Keep answers for Rewind" on={prefs.rewind} onChange={(rewind) => changePrefs({ rewind })} />
        </Row>
      </div>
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
        <Row label="Dictate">{keys("Ctrl", "Win", "+hold")}</Row>
        <Row label="Stop">{keys("Esc")}</Row>
      </div>
    </>
  );
}

type CatalogEntry = { id: string; kind: string; title: string; description: string; license: string; license_note: string; repository: string; total_bytes: number; installed: boolean; files: { label: string; size: number }[] };
type DownloadState = { id: string; state: string; downloaded: number; total: number; error: string | null };

const megabytes = (bytes: number): string => `${(bytes / (1024 * 1024)).toFixed(bytes > 100 * 1024 * 1024 ? 0 : 1)} MB`;

function Downloads() {
  const [catalog, setCatalog] = useState<CatalogEntry[]>([]);
  const [states, setStates] = useState<Record<string, DownloadState>>({});
  const [error, setError] = useState("");
  useEffect(() => {
    const unlisten = listen<DownloadState>("downloads://progress", ({ payload }) => {
      setStates((current) => ({ ...current, [payload.id]: payload }));
      if (payload.state === "installed" || payload.state === "failed") {
        void invoke<CatalogEntry[]>("downloads_catalog").then(setCatalog, () => undefined);
      }
    });
    void invoke<CatalogEntry[]>("downloads_catalog").then((list) => {
      setCatalog(list);
      for (const entry of list) {
        void invoke<DownloadState>("downloads_state", { id: entry.id }).then((state) => setStates((current) => ({ ...current, [entry.id]: state })), () => undefined);
      }
    }, (error_: unknown) => setError(String(error_)));
    return () => {
      void unlisten.then((stop) => stop());
    };
  }, []);
  const start = (id: string): void => {
    setError("");
    void invoke("downloads_start", { id }).catch((error_: unknown) => setError(String(error_)));
  };
  const sections: ReadonlyArray<[string, string]> = [
    ["stt", "Speech-to-text"],
    ["tts", "Text-to-speech"],
    ["vision", "Screen helpers"],
  ];
  return (
    <>
      <h2>Downloads</h2>
      {sections.map(([kind, heading]) => {
        const entries = catalog.filter((entry) => entry.kind === kind);
        if (entries.length === 0) return null;
        return (
          <section key={kind}>
            <h3 className="dl-heading">{heading}</h3>
            {entries.map((entry) => {
              const state = states[entry.id];
              const total = state?.total || entry.total_bytes;
              const downloaded = state?.downloaded ?? (entry.installed ? total : 0);
              const percent = total > 0 ? Math.min(100, Math.round((downloaded / total) * 100)) : 0;
              const downloading = state?.state === "downloading";
              const installed = entry.installed || state?.state === "installed";
              return (
                <div className="group" key={entry.id}>
                  <Row label={entry.title} hint={entry.description}>
                    <span className="hint">{megabytes(entry.total_bytes)}</span>
                  </Row>
                  <Row label="License" hint={`${entry.license} · ${entry.license_note}`}>
                    <span className="hint">{entry.repository}</span>
                  </Row>
                  <Row label={installed ? "Installed" : downloading ? `Downloading ${percent}%` : "Not installed"} hint={state?.error ?? undefined}>
                    {installed ? (
                      <span className="hint">Ready</span>
                    ) : downloading ? (
                      <span className="hint">{megabytes(downloaded)} / {megabytes(total)}</span>
                    ) : (
                      <button type="button" className="btn" onClick={() => start(entry.id)}>Download</button>
                    )}
                  </Row>
                </div>
              );
            })}
          </section>
        );
      })}
      {error && <p className="status" role="alert">{error}</p>}
    </>
  );
}

type UpdateConfigView = { manifest_url: string; public_key: string; current_version: string };
type UpdateInfo = { available: boolean; current_version: string; version: string; notes: string; url: string; sha256: string; published_at: string };

function About() {
  const [config, setConfig] = useState<UpdateConfigView | null>(null);
  const [manifestUrl, setManifestUrl] = useState("");
  const [publicKey, setPublicKey] = useState("");
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [status, setStatus] = useState("");
  useEffect(() => {
    void invoke<UpdateConfigView>("update_get").then((view) => {
      setConfig(view);
      setManifestUrl(view.manifest_url);
      setPublicKey(view.public_key);
    }, () => undefined);
  }, []);
  const save = (): void => {
    setStatus("Saving…");
    void invoke<UpdateConfigView>("update_save", { manifestUrl, publicKey }).then((view) => {
      setConfig(view);
      setStatus("Saved.");
    }, (error_: unknown) => setStatus(String(error_)));
  };
  const check = (): void => {
    setStatus("Checking for updates…");
    void invoke<UpdateInfo>("update_check").then((info) => {
      setUpdate(info);
      setStatus(info.available ? `Version ${info.version} is available.` : "Charlie is up to date.");
    }, (error_: unknown) => setStatus(String(error_)));
  };
  const install = (): void => {
    setStatus("Downloading and verifying the update…");
    void invoke<string>("update_install").then((version) => setStatus(`Installing ${version}…`), (error_: unknown) => setStatus(String(error_)));
  };
  return (
    <>
      <h2>About</h2>
      <div className="group">
        <Row label="Charlie">
          <span className="hint">{config?.current_version ?? "0.1.0"} · MIT · no telemetry</span>
        </Row>
        <Row label="Welcome tour" hint="Reopen the first-run walkthrough">
          <button type="button" className="btn" onClick={() => void invoke("onboarding_open")}>Open</button>
        </Row>
      </div>
      <div className="group">
        <Row label="Updates" hint="Signed manifest; fails closed on a bad signature or SHA-256">
          <button type="button" className="btn" disabled={!config?.manifest_url} onClick={check}>Check for updates</button>
        </Row>
        <Row label="Manifest address">
          <input className="input" aria-label="Update manifest address" value={manifestUrl} onChange={(e) => setManifestUrl(e.target.value)} placeholder="https://…/latest.json" spellCheck={false} />
        </Row>
        <Row label="Public key" hint="Ed25519 public key, base64">
          <input className="input" aria-label="Update public key" value={publicKey} onChange={(e) => setPublicKey(e.target.value)} spellCheck={false} />
        </Row>
        <Row label="Save update settings">
          <button type="button" className="btn" disabled={!manifestUrl.trim() || !publicKey.trim()} onClick={save}>Save</button>
        </Row>
        {update?.available && (
          <Row label={`Version ${update.version}`} hint={update.notes || "A new version is ready"}>
            <button type="button" className="btn primary" onClick={install}>Install</button>
          </Row>
        )}
      </div>
      {status && <p className="status" role="status">{status}</p>}
    </>
  );
}

type FrameStats = { considered: number; sent: number; skipped: number; bytes_not_sent: number; skipped_share: number };

function Diagnostics() {
  const [stats, setStats] = useState<FrameStats | null>(null);
  const [prefs, setPrefs] = useState<UiPrefs>(DEFAULT_PREFS);
  const current = useRef<UiPrefs>(DEFAULT_PREFS);
  const loaded = useRef(false);
  useEffect(() => {
    void invoke<FrameStats>("frames_stats").then(setStats, () => undefined);
    void invoke<UiPrefs>("ui_prefs").then((saved) => {
      current.current = saved;
      setPrefs(saved);
      loaded.current = true;
    }, () => undefined);
  }, []);
  const changePrefs = (patch: Partial<UiPrefs>): void => {
    if (!loaded.current) return;
    const next = { ...current.current, ...patch };
    current.current = next;
    setPrefs(next);
    void invoke("ui_prefs_save", { prefs: next }).catch(() => undefined);
  };
  const share = stats && stats.considered > 0 ? Math.round(stats.skipped_share * 100) : 0;
  return (
    <>
      <h2>Diagnostics</h2>
      <div className="group">
        <Row label="Screen checks" hint="Only counts are saved, never pictures of your screen.">
          <span className="state on">{stats ? `${stats.skipped} of ${stats.considered} skipped (${share}%)` : "No checks yet"}</span>
        </Row>
        <Row label="Show what Charlie sees" hint="Draw a box around every screen item with its source and id.">
          <Toggle label="Show what Charlie sees" on={prefs.debugBoxes} onChange={(debugBoxes) => changePrefs({ debugBoxes })} />
        </Row>
      </div>
    </>
  );
}

const BODY: Record<Page, () => ReactNode> = { brain: Brain, voice: Voice, control: Control, island: Island, downloads: Downloads, keys: Shortcuts, diagnostics: Diagnostics, about: About };

export function Settings({ onClose }: { onClose: () => void }) {
  const [page, setPage] = useState<Page>("brain");
  const [theme, setTheme] = useState<"dark" | "light">("dark");
  useEffect(() => {
    void invoke<UiPrefs>("ui_prefs").then((prefs) => setTheme(prefs.theme), () => undefined);
    const stop = listen<UiPrefs>("ui://prefs", ({ payload }) => setTheme(payload.theme));
    return () => {
      void stop.then((unlisten) => unlisten());
    };
  }, []);
  const Body = BODY[page];
  return (
    <div className="settings" data-theme={theme}>
      <nav className="side" aria-label="Settings sections">
        <div className="side-head">
          <span className="mark" aria-hidden="true">
            <svg viewBox="0 0 24 24" width="15" height="15" fill="currentColor"><path d="M6.2 3.6c0-.9 1-1.4 1.7-.8l11 9.4c.7.6.3 1.7-.6 1.8l-4.6.4c-.4 0-.7.2-.9.5l-2.6 3.9c-.5.8-1.7.4-1.8-.5z" /></svg>
          </span>
          <b>Charlie</b>
          <small>v0.1.0</small>
        </div>
        {PAGES.map((p) => (
          <button type="button" key={p.page} className={p.page === page ? "on" : ""} aria-current={p.page === page ? "page" : undefined} onClick={() => setPage(p.page)}>
            {p.icon}
            {p.name}
          </button>
        ))}
        <div className="side-foot">
          <span>Close</span>
          <kbd>Esc</kbd>
        </div>
      </nav>
      <main className="main">
        <Body />
      </main>
      {onClose && (
        <button type="button" className="settings-close" aria-label="Close settings" title="Close" onClick={onClose}>
          <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" aria-hidden="true">
            <path d="M6 6l12 12M18 6L6 18" />
          </svg>
        </button>
      )}
    </div>
  );
}

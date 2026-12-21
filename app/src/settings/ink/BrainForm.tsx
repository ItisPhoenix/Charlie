import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  CUSTOM_PROVIDER,
  GEMINI_OPENAI_URL,
  providerByName,
  providerSelection,
  resolvedProviderId,
  type ModelProvider,
} from "../../modelProviders";
import { plainError } from "../../ui/plainError";
import { endpointUrlToSave, normalizedEndpointUrl, type BrainKind } from "../brainUrl";
import {
  BACKUP_BRAIN_OPTIONS,
  BRAIN_HINTS,
  BRAIN_OPTIONS,
  CLI_APP_OPTIONS,
  LIVE_SCREEN_OPTIONS,
  LIVE_SENSITIVITY_OPTIONS,
  LIVE_SILENCE_OPTIONS,
  LOCAL_APPS,
  LOCAL_APP_URLS,
  brainEndpointKind,
  brainProvider,
  cliAppName,
  formatLatency,
  localAppFrom,
  localAppHint,
} from "../settingsModel";
import { Button, Buttons } from "./Buttons";
import { Field } from "./Field";
import { Group } from "./Group";
import { REFRESH_ICON } from "./icons";
import { Note } from "./Note";
import { Row } from "./Row";
import { useSaved } from "./saved";
import { Segmented } from "./Segmented";
import { Select } from "./Select";

type CliProvider = "codex" | "claude";
type Account = { installed: boolean; signed_in: boolean; connected: boolean; who: string };
type Ping = { ok: boolean; ms: number; error?: string };
type BrainView = {
  base_url: string;
  model: string;
  has_key: boolean;
  has_live_key: boolean;
  brain_kind: BrainKind;
  live_model: string;
  provider: "compatible" | CliProvider;
  cli_model: string;
  provider_id?: string;
  backup_brain?: string | null;
  listen?: "hold" | "wake" | "always";
  live_voice?: string;
  live_silence_ms: number;
  live_sensitivity: string;
  live_screen: string;
  pointer_url?: string;
  pointer_model?: string;
};

interface BrainFields {
  baseUrl: string;
  model: string;
  kind: BrainKind;
  liveModel: string;
  provider: "compatible" | CliProvider;
  cliModel: string;
  providerId: string;
  backupBrain: string | null;
  listen: "hold" | "wake" | "always";
  liveVoice: string;
  liveSilenceMs: number;
  liveSensitivity: string;
  liveScreen: string;
  pointerUrl: string;
  pointerModel: string;
  key: string;
  liveKey: string;
}

const snapshotOf = (fields: BrainFields): string => JSON.stringify(fields);

/** Voices offered by Gemini Live models. */
const LIVE_VOICES = [
  "Zephyr",
  "Puck",
  "Charon",
  "Kore",
  "Fenrir",
  "Aoede",
  "Leda",
  "Orus",
  "Callirrhoe",
  "Autonoe",
  "Enceladus",
  "Iapetus",
  "Umbriel",
  "Algieba",
  "Despina",
  "Erinome",
  "Algenib",
  "Rasalgethi",
  "Laomedeia",
  "Achernar",
  "Alnilam",
  "Schedar",
  "Gacrux",
  "Pulcherrima",
  "Achird",
  "Zubenelgenubi",
  "Vindemiatrix",
  "Sadachbia",
  "Sadaltager",
  "Sulafat",
];

/** One Brain form for Settings and the welcome card, saving every change in place. */
export function BrainForm({ variant = "settings" }: { variant?: "settings" | "welcome" }) {
  const markSaved = useSaved();
  const [kind, setKind] = useState<BrainKind>("local");
  const [app, setApp] = useState<"lmstudio" | "ollama" | "other">("lmstudio");
  const [providers, setProviders] = useState<ModelProvider[]>([]);
  const [providerId, setProviderId] = useState(CUSTOM_PROVIDER);
  const [url, setUrl] = useState(LOCAL_APP_URLS.lmstudio);
  const [model, setModel] = useState("");
  const [models, setModels] = useState<string[]>([]);
  const [key, setKey] = useState("");
  const [hasKey, setHasKey] = useState(false);
  const [liveKey, setLiveKey] = useState("");
  const [hasLiveKey, setHasLiveKey] = useState(false);
  const [liveModel, setLiveModel] = useState("");
  const [liveModels, setLiveModels] = useState<string[]>([]);
  const [cliProvider, setCliProvider] = useState<CliProvider>("codex");
  const [cliModel, setCliModel] = useState("");
  const [backupBrain, setBackupBrain] = useState<string | null>(null);
  const [listen, setListen] = useState<"hold" | "wake" | "always">("hold");
  const [liveVoice, setLiveVoice] = useState("");
  const [liveSilenceMs, setLiveSilenceMs] = useState(700);
  const [liveSensitivity, setLiveSensitivity] = useState("low");
  const [liveScreen, setLiveScreen] = useState("frames");
  const [pointerUrl, setPointerUrl] = useState("");
  const [pointerModel, setPointerModel] = useState("");
  const [pointerResult, setPointerResult] = useState<{ text: string; ok: boolean } | null>(null);
  const [tested, setTested] = useState(false);
  const [testMs, setTestMs] = useState(0);
  const [backupResult, setBackupResult] = useState<{ text: string; ok: boolean } | null>(null);
  const [account, setAccount] = useState<Account | null>(null);
  const [signing, setSigning] = useState(false);
  const [cliNote, setCliNote] = useState("");
  const [busy, setBusy] = useState<"models" | "live" | "backup" | "pointer" | null>(null);
  const [error, setError] = useState("");
  const loaded = useRef(false);
  const savedSnapshot = useRef("");
  const savedUrl = useRef(LOCAL_APP_URLS.lmstudio);
  const pending = useRef<{ snapshot: string; payload: Record<string, unknown> } | null>(null);
  const fetchedLiveKey = useRef("");

  const fetchLiveModels = async (quiet = false, typedKey = liveKey): Promise<void> => {
    const key = typedKey.trim();
    if (!quiet) {
      setBusy("live");
      setError("");
    }
    try {
      const list = await invoke<string[]>("live_models", { baseUrl: GEMINI_OPENAI_URL, key: key || null });
      fetchedLiveKey.current = key || "saved";
      setLiveModels(list);
      setLiveModel((current) => current || list[0] || "");
      if (!quiet && list.length === 0) setError("No Gemini Live models were found for that key.");
    } catch (error) {
      if (!quiet) setError(String(error));
    } finally {
      if (!quiet) setBusy(null);
    }
  };

  useEffect(() => {
    let alive = true;
    void (async () => {
      try {
        const list = await invoke<ModelProvider[]>("brain_providers");
        const view = await invoke<BrainView>("brain_settings");
        if (!alive) return;
        const base = view.base_url || LOCAL_APP_URLS.lmstudio;
        const loadedProviderId = resolvedProviderId(list, view.provider_id ?? "", base);
        const loadedApp = localAppFrom(loadedProviderId, base);
        const loadedCli: CliProvider = view.provider === "claude" ? "claude" : "codex";
        const loadedBackupBrain = view.backup_brain ?? null;
        const fields: BrainFields = {
          baseUrl: base,
          model: view.model,
          kind: view.brain_kind,
          liveModel: view.live_model,
          provider: brainProvider(view.brain_kind, loadedBackupBrain, loadedCli),
          cliModel: view.cli_model,
          providerId: loadedProviderId,
          backupBrain: loadedBackupBrain,
          listen: view.listen ?? "hold",
          liveVoice: view.live_voice ?? "",
          liveSilenceMs: view.live_silence_ms,
          liveSensitivity: view.live_sensitivity,
          liveScreen: view.live_screen,
          pointerUrl: view.pointer_url ?? "",
          pointerModel: view.pointer_model ?? "",
          key: "",
          liveKey: "",
        };
        setProviders(list);
        setKind(view.brain_kind);
        setApp(loadedApp);
        setProviderId(loadedProviderId);
        setUrl(base);
        savedUrl.current = normalizedEndpointUrl(base);
        setModel(view.model);
        setModels(view.model ? [view.model] : []);
        setHasKey(view.has_key);
        setHasLiveKey(view.has_live_key);
        setLiveModel(view.live_model);
        setLiveModels(view.live_model ? [view.live_model] : []);
        setCliProvider(loadedCli);
        setCliModel(view.cli_model);
        setBackupBrain(fields.backupBrain);
        setListen(fields.listen);
        setLiveVoice(fields.liveVoice);
        setLiveSilenceMs(fields.liveSilenceMs);
        setLiveSensitivity(fields.liveSensitivity);
        setLiveScreen(fields.liveScreen);
        setPointerUrl(fields.pointerUrl);
        setPointerModel(fields.pointerModel);
        savedSnapshot.current = snapshotOf(fields);
        loaded.current = true;
        if (view.brain_kind === "gemini_live" && (view.has_live_key || view.has_key)) {
          void invoke<string[]>("live_models", { baseUrl: GEMINI_OPENAI_URL, key: null }).then(
            (list) => {
              if (!alive) return;
              fetchedLiveKey.current = "saved";
              setLiveModels(list);
              setLiveModel((current) => current || list[0] || "");
            },
            () => undefined,
          );
        }
      } catch (error) {
        if (alive) setError(String(error));
      }
    })();
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    let alive = true;
    void invoke<Account>("brain_cli_account", { provider: cliProvider }).then(
      (found) => {
        if (alive) setAccount(found);
      },
      () => {
        if (alive) setAccount(null);
      },
    );
    return () => {
      alive = false;
    };
  }, [cliProvider]);

  const fields = (): BrainFields => ({
    baseUrl: url,
    model,
    kind,
    liveModel,
    provider: brainProvider(kind, backupBrain, cliProvider),
    cliModel,
    providerId,
    backupBrain,
    listen,
    liveVoice,
    liveSilenceMs,
    liveSensitivity,
    liveScreen,
    pointerUrl,
    pointerModel,
    key,
    liveKey,
  });

  const payloadFor = (next: BrainFields): Record<string, unknown> => {
    const typedKey = next.key.trim();
    const typedLive = next.liveKey.trim();
    const endpointKind = brainEndpointKind(next.kind, next.backupBrain);
    const localAppUrl = endpointKind === "local" && (app === "lmstudio" || app === "ollama");
    const baseUrl = localAppUrl
      ? LOCAL_APP_URLS[app] ?? next.baseUrl
      : endpointUrlToSave(endpointKind, next.provider, next.baseUrl, savedUrl.current);
    return {
      baseUrl,
      model: next.model,
      key: typedKey || null,
      liveKey: typedLive || null,
      brainKind: next.kind,
      liveModel: next.liveModel,
      provider: next.provider,
      cliModel: next.cliModel,
      providerId: next.providerId,
      backupBrain: next.backupBrain,
      listen: next.listen,
      liveVoice: next.liveVoice,
      liveSilenceMs: next.liveSilenceMs,
      liveSensitivity: next.liveSensitivity,
      liveScreen: next.liveScreen,
      pointerUrl: next.pointerUrl,
      pointerModel: next.pointerModel,
    };
  };

  useEffect(() => {
    if (!loaded.current) return;
    const next = fields();
    const snap = snapshotOf(next);
    if (snap === savedSnapshot.current) return;
    const payload = payloadFor(next);
    pending.current = { snapshot: snap, payload };
    const timer = window.setTimeout(() => {
      void invoke("brain_save", payload).then(
        () => {
          if (pending.current?.snapshot === snap) pending.current = null;
          savedSnapshot.current = snap;
          savedUrl.current = normalizedEndpointUrl(String(payload.baseUrl ?? next.baseUrl));
          if (next.key.trim()) setHasKey(true);
          if (next.liveKey.trim()) {
            setHasLiveKey(true);
            if (next.kind === "gemini_live" && fetchedLiveKey.current !== next.liveKey.trim()) {
              void fetchLiveModels(true, next.liveKey);
            }
          }
          setError("");
          markSaved();
        },
        (error_: unknown) => setError(String(error_)),
      );
    }, 350);
    return () => window.clearTimeout(timer);
    // The form saves itself whenever any field changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [url, model, kind, liveModel, key, liveKey, providerId, backupBrain, listen, liveVoice, liveSilenceMs, liveSensitivity, liveScreen, pointerUrl, pointerModel, cliModel, cliProvider]);

  useEffect(
    () => () => {
      const wait = pending.current;
      if (loaded.current && wait && wait.snapshot !== savedSnapshot.current) {
        void invoke("brain_save", wait.payload).catch(() => undefined);
      }
    },
    [],
  );

  const displayKind = kind === "cli" ? "cloud" : kind;
  const cloudProviders = providers.filter((provider) => provider.group === "cloud");
  const serviceValue = providerSelection(providers, providerId, url);
  const serviceOptions = cloudProviders.map((provider) => ({ value: provider.name, label: provider.name }));
  if (serviceValue && !serviceOptions.some((option) => option.value === serviceValue)) {
    serviceOptions.unshift({ value: serviceValue, label: serviceValue });
  }
  const modelOptions = models.includes(model) || !model ? models.map((item) => ({ value: item, label: item })) : [{ value: model, label: model }, ...models.map((item) => ({ value: item, label: item }))];
  const liveOptions = liveModels.includes(liveModel) || !liveModel ? liveModels.map((item) => ({ value: item, label: item })) : [{ value: liveModel, label: liveModel }, ...liveModels.map((item) => ({ value: item, label: item }))];

  const pickKind = (nextValue: string): void => {
    const next = nextValue as BrainKind;
    setTested(false);
    setError("");
    if (next === kind) return;
    setKind(next);
    if (next === "local") {
      if (!LOCAL_APP_URLS[app] || app === "other") {
        setApp("lmstudio");
        setProviderId("lmstudio");
        setUrl(LOCAL_APP_URLS.lmstudio);
      }
      setModels(model ? [model] : []);
    } else if (next === "cloud") {
      const picked = cloudProviders.find((provider) => provider.name === "OpenRouter") ?? cloudProviders[0];
      if (picked && (!providerId || providerId === "lmstudio" || providerId === "ollama" || providerId === "custom")) {
        setProviderId(picked.id);
        setUrl(picked.baseUrl);
        setModel("");
        setModels([]);
        setHasKey(false);
      }
    } else if (next === "gemini_live") {
      setLiveModels(liveModel ? [liveModel] : []);
      if (hasLiveKey || liveKey.trim()) void fetchLiveModels(true);
    }
  };

  const pickApp = (nextValue: string): void => {
    const next = nextValue as "lmstudio" | "ollama" | "other";
    setApp(next);
    setTested(false);
    if (next === "other") {
      setProviderId(CUSTOM_PROVIDER);
      return;
    }
    setProviderId(next);
    setUrl(LOCAL_APP_URLS[next] ?? "");
    setModels([]);
  };

  const loadModels = async (): Promise<void> => {
    setBusy("models");
    setError("");
    try {
      const list = await invoke<string[]>("brain_models", { baseUrl: url, key: key.trim() || null });
      setModels(model && !list.includes(model) ? [model, ...list] : list);
      setModel((current) => current || list[0] || "");
    } catch (error) {
      setError(String(error));
    } finally {
      setBusy(null);
    }
  };

  const test = async (): Promise<void> => {
    setError("");
    setTested(false);
    if (kind === "cli") {
      setBusy("backup");
      try {
        const result = await invoke<Ping>("cli_ping", { provider: cliProvider });
        if (!result.ok) {
          setError(result.error ?? "Test failed.");
          return;
        }
        setTestMs(result.ms);
        setTested(true);
      } catch (error) {
        setError(String(error));
      } finally {
        setBusy(null);
      }
      return;
    }
    if (displayKind === "gemini_live") {
      setBusy("live");
      const started = performance.now();
      try {
        const list = await invoke<string[]>("live_models", { baseUrl: GEMINI_OPENAI_URL, key: liveKey.trim() || null });
        setLiveModels(list);
        setLiveModel((current) => current || list[0] || "");
        setTestMs(Math.round(performance.now() - started));
        setTested(true);
      } catch (error) {
        setError(String(error));
      } finally {
        setBusy(null);
      }
      return;
    }
    setBusy("backup");
    try {
      const result = await invoke<Ping>("brain_ping", { baseUrl: url, key: key.trim() || null, model });
      if (!result.ok) {
        setError(result.error ?? "Test failed.");
        return;
      }
      setTestMs(result.ms);
      setTested(true);
    } catch (error) {
      setError(String(error));
    } finally {
      setBusy(null);
    }
  };

  const testBackup = async (): Promise<void> => {
    setBackupResult(null);
    if (!backupBrain) return;
    setBusy("backup");
    try {
      const result =
        backupBrain === "cli"
          ? await invoke<Ping>("cli_ping", { provider: cliProvider })
          : await invoke<Ping>("brain_ping", { baseUrl: url, key: key.trim() || null, model });
      if (!result.ok) {
        setBackupResult({ text: result.error ?? "Test failed.", ok: false });
        return;
      }
      setBackupResult({ text: `Works · ${formatLatency(result.ms)}`, ok: true });
    } catch (error) {
      setBackupResult({ text: String(error), ok: false });
    } finally {
      setBusy(null);
    }
  };

  const testPointer = async (): Promise<void> => {
    setPointerResult(null);
    setBusy("pointer");
    try {
      const reply = await invoke<string>("pointer_model_test", { url: pointerUrl, model: pointerModel });
      setPointerResult({ text: reply, ok: true });
    } catch (error) {
      setPointerResult({ text: String(error), ok: false });
    } finally {
      setBusy(null);
    }
  };

  const connectCli = async (): Promise<void> => {
    setSigning(true);
    setCliNote("");
    try {
      const connecting = !account?.connected;
      const command = connecting ? "brain_cli_connect" : "brain_cli_disconnect";
      const found = await invoke<Account>(command, { provider: cliProvider });
      setAccount(found);
      if (connecting) {
        setKind("cli");
        setTested(false);
        markSaved();
      }
    } catch (error) {
      setCliNote(String(error));
    } finally {
      setSigning(false);
    }
  };

  const localFields = (
    <>
      <Segmented label="App" value={app} options={LOCAL_APPS} onChange={pickApp} />
      {app === "other" && <Field label="Address" hint="Shown in your app" value={url} onChange={setUrl} placeholder="http://localhost:8080/v1" mono />}
      <Row label="Model" hint={localAppHint(app)}>
        <Select bare label="Model" value={model} options={modelOptions} onChange={setModel} width={214} placeholder="Choose a model" />
        <button type="button" className={`ink-icon-btn${busy === "models" ? " busy" : ""}`} aria-label="Refresh the model list" onClick={() => void loadModels()} disabled={busy !== null}>
          {REFRESH_ICON}
        </button>
      </Row>
    </>
  );

  const cloudFields = (
    <>
      <Select
        label="Service"
        hint="26 to choose from"
        value={serviceValue}
        options={serviceOptions}
        placeholder="OpenRouter"
        onChange={(next) => {
          const picked = providerByName(cloudProviders, next);
          if (!picked) return;
          setProviderId(picked.id);
          setUrl(picked.baseUrl);
          setModels([]);
          setModel("");
          setHasKey(false);
          setTested(false);
        }}
      />
      <Field label="Key" hint="Kept on this PC" type="password" mono value={key} onChange={setKey} placeholder={hasKey ? "••••••••••••3f9a" : ""} />
      <Row label="Model">
        <Select bare label="Model" value={model} options={modelOptions} onChange={setModel} width={214} placeholder="Pick a model" />
        <button type="button" className={`ink-icon-btn${busy === "models" ? " busy" : ""}`} aria-label="Refresh the model list" onClick={() => void loadModels()} disabled={busy !== null}>
          {REFRESH_ICON}
        </button>
      </Row>
    </>
  );

  const appName = cliAppName(cliProvider);
  const errorNote = error ? plainError(error, "Couldn't save that. Try again.") : null;
  const backupNote = backupResult
    ? backupResult.ok
      ? { tone: "ok" as const, text: backupResult.text, detail: undefined }
      : { tone: "warn" as const, ...plainError(backupResult.text, "The backup test failed. Check the settings and try again.") }
    : null;
  const cliNoteInfo = cliNote ? plainError(cliNote, "Couldn't connect that app. Try again.") : null;
  const pointerNote = pointerResult
    ? pointerResult.ok
      ? { tone: "ok" as const, text: pointerResult.text, detail: undefined }
      : { tone: "warn" as const, ...plainError(pointerResult.text, "The pointer model is unavailable.") }
    : null;
  return (
    <>
      <Group>
        <Segmented label="Brain" hint={BRAIN_HINTS[displayKind]} value={displayKind} options={BRAIN_OPTIONS} onChange={pickKind} wide />
        {displayKind === "local" && localFields}
        {displayKind === "cloud" && cloudFields}
        {displayKind === "gemini_live" && (
          <>
            <Field label="Gemini key" hint="Kept on this PC" type="password" mono value={liveKey} onChange={setLiveKey} placeholder={hasLiveKey ? "••••••••••••a71c" : ""} />
            <Row label="Model">
              <Select bare label="Model" value={liveModel} options={liveOptions} onChange={setLiveModel} width={214} placeholder="Pick a live model" />
              <button type="button" className={`ink-icon-btn${busy === "live" ? " busy" : ""}`} aria-label="Refresh the model list" onClick={() => void fetchLiveModels()} disabled={busy !== null}>
                {REFRESH_ICON}
              </button>
            </Row>
          </>
        )}
        <Buttons label="Check it works">
          <Button onClick={() => void test()} disabled={busy !== null}>Test</Button>
        </Buttons>
        {tested && <Note tone="ok">{`Works · ${formatLatency(testMs)}`}</Note>}
        {errorNote && <Note tone="warn" detail={errorNote.detail}>{errorNote.text}</Note>}
      </Group>
      {variant === "settings" && displayKind === "gemini_live" && (
        <Group title="Gemini Live only">
          <Segmented label="Wait before answering" hint="Longer gives you time to pause mid sentence" value={String(liveSilenceMs)} options={LIVE_SILENCE_OPTIONS} onChange={(next) => setLiveSilenceMs(Number(next))} />
          <Segmented label="Hearing" hint="Sensitive hears quiet voices, and more noise" value={liveSensitivity} options={LIVE_SENSITIVITY_OPTIONS} onChange={setLiveSensitivity} />
          <Segmented label="Share my screen" value={liveScreen} options={LIVE_SCREEN_OPTIONS} onChange={setLiveScreen} wide />
          <Select
            label="Voice"
            value={liveVoice}
            options={[{ value: "", label: "Gemini default" }, ...LIVE_VOICES.map((voice) => ({ value: voice, label: voice }))]}
            onChange={setLiveVoice}
          />
          <Select
            label="Long tasks and backup"
            hint="Runs long tasks for Gemini Live, and answers if Live can't connect"
            value={backupBrain ?? "none"}
            options={BACKUP_BRAIN_OPTIONS}
            onChange={(next) => {
              setBackupBrain(next === "none" ? null : next);
              setBackupResult(null);
            }}
          />
          {backupBrain === "local" && localFields}
          {backupBrain === "cloud" && cloudFields}
          {backupBrain === "cli" && (
            <Field label="Model" hint={`${appName} · empty uses the app's default`} value={cliModel} onChange={setCliModel} />
          )}
          {backupBrain !== null && (
            <>
              <Buttons label="Backup check">
                <Button onClick={() => void testBackup()} disabled={busy !== null}>
                  Test
                </Button>
              </Buttons>
              {backupNote && <Note tone={backupNote.tone} detail={backupNote.detail}>{backupNote.text}</Note>}
            </>
          )}
        </Group>
      )}
      {variant === "settings" && (
        <Group title="Pointer model">
          <Field
            label="URL"
            value={pointerUrl}
            onChange={(next) => {
              setPointerUrl(next);
              setPointerResult(null);
            }}
            placeholder="http://127.0.0.1:1234/v1"
            mono
          />
          <Field
            label="Model"
            value={pointerModel}
            onChange={(next) => {
              setPointerModel(next);
              setPointerResult(null);
            }}
            placeholder="google/gemma-4-e2b"
            mono
          />
          <Buttons label="Pointer model test">
            <Button onClick={() => void testPointer()} disabled={busy !== null}>
              Test
            </Button>
          </Buttons>
          {pointerNote && <Note tone={pointerNote.tone} detail={pointerNote.detail}>{pointerNote.text}</Note>}
        </Group>
      )}
      {variant === "settings" && (
        <Group title="Coding apps as the brain">
          <Segmented label="App" hint="Also picks the app for a Gemini Live backup" value={cliProvider} options={CLI_APP_OPTIONS} onChange={(next) => setCliProvider(next as CliProvider)} />
          <Row label={appName} hint={account?.connected ? account.who || "Connected" : `Needs ${appName} installed and signed in on this PC`}>
            <Button primary disabled={signing} onClick={() => void connectCli()}>
              {account?.connected ? "Disconnect" : "Connect"}
            </Button>
          </Row>
          {cliNoteInfo && <Note tone="warn" detail={cliNoteInfo.detail}>{cliNoteInfo.text}</Note>}
        </Group>
      )}
    </>
  );
}

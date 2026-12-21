import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  CUSTOM_PROVIDER,
  GEMINI_OPENAI_URL,
  providerById,
  resolvedProviderId,
  type ModelProvider,
} from "../../modelProviders";
import { plainError } from "../../ui/plainError";
import type { BrainSettingsView } from "../brainApi";
import { endpointUrlToSave, normalizedEndpointUrl, type BrainKind, type CliProviderId } from "../brainUrl";
import {
  CLI_APP_OPTIONS,
  LIVE_PROVIDERS,
  LIVE_SCREEN_OPTIONS,
  LIVE_SENSITIVITY_OPTIONS,
  LIVE_SILENCE_OPTIONS,
  LOCAL_APP_URLS,
  brainEndpointKind,
  brainProvider,
  cliAppName,
  isCliProviderId,
  localAppFrom,
  savedKeyPlaceholder,
} from "../settingsModel";
import { Button } from "./Buttons";
import { Field } from "./Field";
import { Group } from "./Group";
import { REFRESH_ICON } from "./icons";
import { Note } from "./Note";
import { Row } from "./Row";
import { useSaved } from "./saved";
import { Segmented } from "./Segmented";
import { Select } from "./Select";
import { StatusChip, type ConnectionState } from "./StatusChip";

type TextKind = "local" | "cloud" | "cli";
type Account = { installed: boolean; signed_in: boolean; connected: boolean; who: string };
type Ping = { ok: boolean; ms: number; error?: string };

interface BrainFields {
  baseUrl: string;
  model: string;
  liveOn: boolean;
  textKind: TextKind;
  liveModel: string;
  provider: "compatible" | CliProviderId;
  cliModel: string;
  providerId: string;
  listen: "hold" | "wake" | "always";
  liveVoice: string;
  liveEchoTailMs: number;
  liveSilenceMs: number;
  liveSensitivity: string;
  liveScreen: string;
  audioOutput: string;
  delegateHermes: boolean;
  pointerUrl: string;
  pointerModel: string;
  key: string;
  liveKey: string;
}

const snapshotOf = (fields: BrainFields): string => JSON.stringify(fields);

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

function errorMessage(error: unknown, fallback: string): string {
  return plainError(String(error), fallback).text;
}

/** One Brain form for Settings and the welcome card, saving every change in place. */
export function BrainForm({ variant = "settings" }: { variant?: "settings" | "welcome" }) {
  const markSaved = useSaved();
  const [liveOn, setLiveOn] = useState(false);
  const [liveProvider, setLiveProvider] = useState<string>(LIVE_PROVIDERS[0].value);
  const [textKind, setTextKind] = useState<TextKind>("local");
  const [app, setApp] = useState<"lmstudio" | "ollama" | "other">("lmstudio");
  const [providers, setProviders] = useState<ModelProvider[]>([]);
  const [providerId, setProviderId] = useState("lmstudio");
  const [url, setUrl] = useState(LOCAL_APP_URLS.lmstudio);
  const [model, setModel] = useState("");
  const [models, setModels] = useState<string[]>([]);
  const [key, setKey] = useState("");
  const [hasKey, setHasKey] = useState(false);
  const [keyTail, setKeyTail] = useState<string | null>(null);
  const [liveKey, setLiveKey] = useState("");
  const [hasLiveKey, setHasLiveKey] = useState(false);
  const [liveKeyTail, setLiveKeyTail] = useState<string | null>(null);
  const [liveModel, setLiveModel] = useState("");
  const [liveModels, setLiveModels] = useState<string[]>([]);
  const [cliProvider, setCliProvider] = useState<CliProviderId>("codex");
  const [cliModel, setCliModel] = useState("");
  const [installedClis, setInstalledClis] = useState<CliProviderId[]>([]);
  const [listen, setListen] = useState<"hold" | "wake" | "always">("hold");
  const [liveVoice, setLiveVoice] = useState("");
  const [liveEchoTailMs, setLiveEchoTailMs] = useState(600);
  const [liveSilenceMs, setLiveSilenceMs] = useState(700);
  const [liveSensitivity, setLiveSensitivity] = useState("low");
  const [liveScreen, setLiveScreen] = useState("frames");
  const [audioOutput, setAudioOutput] = useState("auto");
  const [delegateHermes, setDelegateHermes] = useState(false);
  const [pointerUrl, setPointerUrl] = useState("");
  const [pointerModel, setPointerModel] = useState("");
  const [liveStatus, setLiveStatus] = useState<ConnectionState>({ kind: "not_set" });
  const [brainStatus, setBrainStatus] = useState<ConnectionState>({ kind: "not_set" });
  const [account, setAccount] = useState<Account | null>(null);
  const [signing, setSigning] = useState(false);
  const [busy, setBusy] = useState<"models" | "live" | null>(null);
  const [error, setError] = useState("");
  const loaded = useRef(false);
  const savedSnapshot = useRef("");
  const savedUrl = useRef(LOCAL_APP_URLS.lmstudio);
  const pending = useRef<{ snapshot: string; payload: Record<string, unknown> } | null>(null);
  const brainCheckSeq = useRef(0);
  const liveCheckSeq = useRef(0);

  const checkLive = useCallback(async (typedKey: string, hasSavedKey: boolean, currentModel: string): Promise<void> => {
    const cleanKey = typedKey.trim();
    if (!cleanKey && !hasSavedKey) {
      setLiveStatus({ kind: "not_set" });
      return;
    }
    const seq = ++liveCheckSeq.current;
    setLiveStatus({ kind: "checking" });
    try {
      const list = await invoke<string[]>("live_models", { baseUrl: GEMINI_OPENAI_URL, key: cleanKey || null });
      if (seq !== liveCheckSeq.current) return;
      setLiveModels(list);
      const picked = currentModel || list[0] || "";
      if (!currentModel && list[0]) setLiveModel(list[0]);
      if (list.length === 0) {
        setLiveStatus({ kind: "error", message: "No Gemini Live models were found." });
      } else {
        setLiveStatus({ kind: "connected", label: picked || undefined });
      }
    } catch (error_) {
      if (seq !== liveCheckSeq.current) return;
      setLiveStatus({ kind: "error", message: errorMessage(error_, "Couldn't reach Gemini Live.") });
    }
  }, []);

  const checkBrain = useCallback(async (
    kind: TextKind,
    opts: { url: string; key: string; hasKey: boolean; model: string; cliProvider: CliProviderId; cliModel: string; accountConnected?: boolean },
  ): Promise<void> => {
    const seq = ++brainCheckSeq.current;
    if (kind === "cli") {
      if (!opts.accountConnected) {
        setBrainStatus({ kind: "not_set" });
        return;
      }
      setBrainStatus({ kind: "checking" });
      try {
        const result = await invoke<Ping>("cli_ping", { provider: opts.cliProvider });
        if (seq !== brainCheckSeq.current) return;
        if (result.ok) {
          setBrainStatus({ kind: "connected", label: opts.cliModel || cliAppName(opts.cliProvider) });
        } else {
          setBrainStatus({ kind: "error", message: errorMessage(result.error ?? "Test failed.", "Couldn't reach that app.") });
        }
      } catch (error_) {
        if (seq !== brainCheckSeq.current) return;
        setBrainStatus({ kind: "error", message: errorMessage(error_, "Couldn't reach that app.") });
      }
      return;
    }

    const cleanKey = opts.key.trim();
    if (kind === "cloud" && !cleanKey && !opts.hasKey) {
      setBrainStatus({ kind: "not_set" });
      return;
    }
    setBrainStatus({ kind: "checking" });
    try {
      const result = await invoke<Ping>("brain_ping", { baseUrl: opts.url, key: cleanKey || null, model: opts.model });
      if (seq !== brainCheckSeq.current) return;
      if (result.ok) {
        setBrainStatus({ kind: "connected", label: opts.model || undefined });
      } else {
        setBrainStatus({ kind: "error", message: errorMessage(result.error ?? "Test failed.", "Couldn't connect.") });
      }
    } catch (error_) {
      if (seq !== brainCheckSeq.current) return;
      setBrainStatus({ kind: "error", message: errorMessage(error_, "Couldn't connect.") });
    }
  }, []);

  useEffect(() => {
    let alive = true;
    void (async () => {
      try {
        const list = await invoke<ModelProvider[]>("brain_providers");
        const view = await invoke<BrainSettingsView>("brain_settings");
        const accountEntries = await Promise.all(
          CLI_APP_OPTIONS.map(async (option) => {
            try {
              const found = await invoke<Account>("brain_cli_account", { provider: option.value });
              return { id: option.value, found };
            } catch {
              return { id: option.value, found: null };
            }
          }),
        );
        if (!alive) return;

        const base = view.base_url || LOCAL_APP_URLS.lmstudio;
        const loadedProviderId = resolvedProviderId(list, view.provider_id ?? "", base);
        const loadedApp = localAppFrom(loadedProviderId, base);
        const loadedCli: CliProviderId = isCliProviderId(view.provider) ? view.provider : "codex";
        const loadedLiveOn = view.brain_kind === "gemini_live";
        const loadedBackup = view.backup_brain;
        const loadedTextKind: TextKind = loadedLiveOn
          ? loadedBackup === "cloud" || loadedBackup === "cli" || loadedBackup === "local"
            ? loadedBackup
            : "local"
          : view.brain_kind === "cloud" || view.brain_kind === "cli"
            ? view.brain_kind
            : "local";

        const installed = accountEntries.filter((entry) => entry.found?.installed).map((entry) => entry.id);
        const selectedAccount = accountEntries.find((entry) => entry.id === loadedCli)?.found ?? null;

        const fields: BrainFields = {
          baseUrl: base,
          model: view.model,
          liveOn: loadedLiveOn,
          textKind: loadedTextKind,
          liveModel: view.live_model,
          provider: brainProvider(
            loadedLiveOn ? "gemini_live" : loadedTextKind,
            loadedLiveOn ? loadedTextKind : null,
            loadedCli,
          ),
          cliModel: view.cli_model,
          providerId: loadedProviderId,
          listen: view.listen ?? "hold",
          liveVoice: view.live_voice ?? "",
          liveEchoTailMs: view.live_echo_tail_ms ?? 600,
          liveSilenceMs: view.live_silence_ms,
          liveSensitivity: view.live_sensitivity,
          liveScreen: view.live_screen,
          audioOutput: view.audio_output ?? "auto",
          delegateHermes: Boolean(view.delegate_hermes),
          pointerUrl: view.pointer_url ?? "",
          pointerModel: view.pointer_model ?? "",
          key: "",
          liveKey: "",
        };

        setProviders(list);
        setInstalledClis(installed);
        setAccount(selectedAccount);
        setLiveOn(loadedLiveOn);
        setTextKind(loadedTextKind);
        setApp(loadedApp);
        setProviderId(loadedProviderId);
        setUrl(base);
        savedUrl.current = normalizedEndpointUrl(base);
        setModel(view.model);
        setModels(view.model ? [view.model] : []);
        setHasKey(view.has_key);
        setKeyTail(view.key_tail ?? null);
        setHasLiveKey(view.has_live_key);
        setLiveKeyTail(view.live_key_tail ?? null);
        setLiveModel(view.live_model);
        setLiveModels(view.live_model ? [view.live_model] : []);
        setCliProvider(loadedCli);
        setCliModel(view.cli_model);
        setListen(fields.listen);
        setLiveVoice(fields.liveVoice);
        setLiveEchoTailMs(fields.liveEchoTailMs);
        setLiveSilenceMs(fields.liveSilenceMs);
        setLiveSensitivity(fields.liveSensitivity);
        setLiveScreen(fields.liveScreen);
        setAudioOutput(fields.audioOutput);
        setDelegateHermes(fields.delegateHermes);
        setPointerUrl(fields.pointerUrl);
        setPointerModel(fields.pointerModel);
        savedSnapshot.current = snapshotOf(fields);
        loaded.current = true;

        if (loadedLiveOn) {
          void checkLive("", view.has_live_key || view.has_key, view.live_model);
        }
        void checkBrain(loadedTextKind, {
          url: base,
          key: "",
          hasKey: view.has_key,
          model: view.model,
          cliProvider: loadedCli,
          cliModel: view.cli_model,
          accountConnected: Boolean(selectedAccount?.connected),
        });
      } catch (error_) {
        if (alive) setError(String(error_));
      }
    })();
    return () => {
      alive = false;
    };
  }, [checkBrain, checkLive]);

  const effectiveKind: BrainKind = liveOn ? "gemini_live" : textKind;
  const effectiveBackup: string | null = liveOn ? textKind : null;

  const fields = (): BrainFields => ({
    baseUrl: url,
    model,
    liveOn,
    textKind,
    liveModel,
    provider: brainProvider(effectiveKind, effectiveBackup, cliProvider),
    cliModel,
    providerId,
    listen,
    liveVoice,
    liveEchoTailMs,
    liveSilenceMs,
    liveSensitivity,
    liveScreen,
    audioOutput,
    delegateHermes,
    pointerUrl,
    pointerModel,
    key,
    liveKey,
  });

  const payloadFor = (next: BrainFields): Record<string, unknown> => {
    const typedKey = next.key.trim();
    const typedLive = next.liveKey.trim();
    const nextKind: BrainKind = next.liveOn ? "gemini_live" : next.textKind;
    const nextBackup: string | null = next.liveOn ? next.textKind : null;
    const endpointKind = brainEndpointKind(nextKind, nextBackup);
    const localAppUrl = endpointKind === "local" && (app === "lmstudio" || app === "ollama");
    const baseUrl = localAppUrl
      ? LOCAL_APP_URLS[app] ?? next.baseUrl
      : endpointUrlToSave(endpointKind, next.provider, next.baseUrl, savedUrl.current);
    return {
      baseUrl,
      model: next.model,
      key: typedKey || null,
      liveKey: typedLive || null,
      brainKind: nextKind,
      liveModel: next.liveModel,
      provider: next.provider,
      cliModel: next.cliModel,
      providerId: next.providerId,
      backupBrain: nextBackup,
      listen: next.listen,
      liveVoice: next.liveVoice,
      liveEchoTailMs: next.liveEchoTailMs,
      liveSilenceMs: next.liveSilenceMs,
      liveSensitivity: next.liveSensitivity,
      liveScreen: next.liveScreen,
      audioOutput: next.audioOutput,
      delegateHermes: next.delegateHermes,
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
          const savedBase = normalizedEndpointUrl(String(payload.baseUrl ?? next.baseUrl));
          savedUrl.current = savedBase;
          const nextHasKey = next.key.trim() ? true : hasKey;
          const nextHasLive = next.liveKey.trim() ? true : hasLiveKey;
          if (next.key.trim()) {
            setHasKey(true);
            setKeyTail(next.key.trim().slice(-3));
          }
          if (next.liveKey.trim()) {
            setHasLiveKey(true);
            setLiveKeyTail(next.liveKey.trim().slice(-3));
          }
          setError("");
          markSaved();
          if (next.liveOn) {
            void checkLive(next.liveKey, nextHasLive || nextHasKey, next.liveModel);
          }
          void checkBrain(next.textKind, {
            url: savedBase || next.baseUrl,
            key: next.key,
            hasKey: nextHasKey,
            model: next.model,
            cliProvider,
            cliModel: next.cliModel,
            accountConnected: Boolean(account?.connected),
          });
        },
        (error_: unknown) => setError(String(error_)),
      );
    }, 350);
    return () => window.clearTimeout(timer);
    // Saves whenever any form field changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [url, model, liveOn, textKind, liveModel, key, liveKey, providerId, listen, liveVoice, liveSilenceMs, liveSensitivity, liveScreen, cliModel, cliProvider]);

  useEffect(
    () => () => {
      const wait = pending.current;
      if (loaded.current && wait && wait.snapshot !== savedSnapshot.current) {
        void invoke("brain_save", wait.payload).catch(() => undefined);
      }
    },
    [],
  );

  const cloudProviders = providers.filter((provider) => provider.group === "cloud");
  const modelOptions = models.includes(model) || !model
    ? models.map((item) => ({ value: item, label: item }))
    : [{ value: model, label: model }, ...models.map((item) => ({ value: item, label: item }))];
  const liveOptions = liveModels.includes(liveModel) || !liveModel
    ? liveModels.map((item) => ({ value: item, label: item }))
    : [{ value: liveModel, label: liveModel }, ...liveModels.map((item) => ({ value: item, label: item }))];

  const sourceOptions = [
    { value: "local:lmstudio", label: "LM Studio", group: "On this PC" },
    { value: "local:ollama", label: "Ollama", group: "On this PC" },
    { value: "local:other", label: "Other", group: "On this PC" },
    ...cloudProviders.map((provider) => ({ value: `cloud:${provider.id}`, label: provider.name, group: "Online" })),
    { value: `cloud:${CUSTOM_PROVIDER}`, label: "Custom", group: "Online" },
    ...installedClis.map((id) => ({ value: `cli:${id}`, label: cliAppName(id), group: "Sign-in apps" })),
  ];

  const currentSource =
    textKind === "local"
      ? `local:${app}`
      : textKind === "cli"
        ? `cli:${cliProvider}`
        : `cloud:${providerById(cloudProviders, providerId) ? providerId : CUSTOM_PROVIDER}`;

  const pickSource = (next: string): void => {
    setError("");
    const [group, id] = next.split(":");
    if (!group || !id) return;
    if (group === "local") {
      const nextApp = id === "ollama" ? "ollama" : id === "other" ? "other" : "lmstudio";
      setTextKind("local");
      setApp(nextApp);
      if (nextApp === "other") {
        setProviderId(CUSTOM_PROVIDER);
      } else {
        setProviderId(nextApp);
        setUrl(LOCAL_APP_URLS[nextApp] ?? "");
      }
      setModels(model ? [model] : []);
      return;
    }
    if (group === "cloud") {
      setTextKind("cloud");
      setKey("");
      if (id === CUSTOM_PROVIDER) {
        setProviderId(CUSTOM_PROVIDER);
        setHasKey(false);
        setKeyTail(null);
        return;
      }
      const picked = providerById(cloudProviders, id);
      if (!picked) return;
      setProviderId(picked.id);
      setUrl(picked.baseUrl);
      setModels([]);
      setModel("");
      setHasKey(false);
      setKeyTail(null);
      return;
    }
    if (group === "cli" && isCliProviderId(id)) {
      setTextKind("cli");
      setCliProvider(id);
      void invoke<Account>("brain_cli_account", { provider: id }).then(
        (found) => {
          setAccount(found);
          void checkBrain("cli", {
            url,
            key,
            hasKey,
            model,
            cliProvider: id,
            cliModel,
            accountConnected: found.connected,
          });
        },
        () => setAccount(null),
      );
    }
  };

  const fetchLiveModels = async (): Promise<void> => {
    setBusy("live");
    setError("");
    try {
      await checkLive(liveKey, hasLiveKey || hasKey, liveModel);
    } finally {
      setBusy(null);
    }
  };

  const loadModels = async (): Promise<void> => {
    setBusy("models");
    setError("");
    try {
      const list = await invoke<string[]>("brain_models", { baseUrl: url, key: key.trim() || null });
      setModels(model && !list.includes(model) ? [model, ...list] : list);
      setModel((current) => current || list[0] || "");
    } catch (error_) {
      setError(String(error_));
    } finally {
      setBusy(null);
    }
  };

  const connectCli = async (): Promise<void> => {
    setSigning(true);
    setError("");
    try {
      const connecting = !account?.connected;
      const command = connecting ? "brain_cli_connect" : "brain_cli_disconnect";
      const found = await invoke<Account>(command, { provider: cliProvider });
      setAccount(found);
      if (connecting) {
        setTextKind("cli");
        markSaved();
      }
      void checkBrain("cli", {
        url,
        key,
        hasKey,
        model,
        cliProvider,
        cliModel,
        accountConnected: found.connected,
      });
    } catch (error_) {
      setError(String(error_));
    } finally {
      setSigning(false);
    }
  };

  const errorNote = error ? plainError(error, "Couldn't save that. Try again.") : null;
  const appName = cliAppName(cliProvider);

  return (
    <>
      <Group title="Live">
        <Row label="Live">
          <StatusChip state={liveOn ? liveStatus : { kind: "not_set" }} />
          <button
            type="button"
            role="switch"
            aria-checked={liveOn}
            aria-label="Live"
            className="ink-toggle"
            onClick={() => {
              const next = !liveOn;
              setLiveOn(next);
              if (next) void checkLive(liveKey, hasLiveKey || hasKey, liveModel);
            }}
          >
            <span className="ink-knob" aria-hidden="true" />
          </button>
        </Row>
        {liveOn && (
          <>
            <Select
              label="Provider"
              value={liveProvider}
              options={LIVE_PROVIDERS}
              onChange={setLiveProvider}
            />
            <Field
              label="Gemini key"
              type="password"
              mono
              value={liveKey}
              onChange={setLiveKey}
              placeholder={hasLiveKey ? savedKeyPlaceholder(liveKeyTail) : ""}
            />
            <Row label="Model">
              <Select bare label="Model" value={liveModel} options={liveOptions} onChange={setLiveModel} width={214} placeholder="Pick a live model" />
              <button type="button" className={`ink-icon-btn${busy === "live" ? " busy" : ""}`} aria-label="Refresh the model list" onClick={() => void fetchLiveModels()} disabled={busy !== null}>
                {REFRESH_ICON}
              </button>
            </Row>
            {variant === "settings" && (
              <>
                <Segmented label="Wait before answering" value={String(liveSilenceMs)} options={LIVE_SILENCE_OPTIONS} onChange={(next) => setLiveSilenceMs(Number(next))} />
                <Segmented label="Hearing" value={liveSensitivity} options={LIVE_SENSITIVITY_OPTIONS} onChange={setLiveSensitivity} />
                <Segmented label="Share my screen" value={liveScreen} options={LIVE_SCREEN_OPTIONS} onChange={setLiveScreen} wide />
                <Select
                  label="Voice"
                  value={liveVoice}
                  options={[{ value: "", label: "Gemini default" }, ...LIVE_VOICES.map((voice) => ({ value: voice, label: voice }))]}
                  onChange={setLiveVoice}
                />
              </>
            )}
          </>
        )}
      </Group>

      <Group title={liveOn ? "Brain (backup)" : "Brain"}>
        <Row label="Source">
          <StatusChip state={brainStatus} />
          <Select bare label="Source" value={currentSource} options={sourceOptions} onChange={pickSource} width={220} />
        </Row>
        {textKind === "local" && (
          <>
            {app === "other" && <Field label="Address" value={url} onChange={setUrl} placeholder="http://localhost:8080/v1" mono />}
            <Row label="Model">
              <Select bare label="Model" value={model} options={modelOptions} onChange={setModel} width={214} placeholder="Choose a model" />
              <button type="button" className={`ink-icon-btn${busy === "models" ? " busy" : ""}`} aria-label="Refresh the model list" onClick={() => void loadModels()} disabled={busy !== null}>
                {REFRESH_ICON}
              </button>
            </Row>
          </>
        )}
        {textKind === "cloud" && (
          <>
            {providerId === CUSTOM_PROVIDER && (
              <Field label="Address" value={url} onChange={setUrl} placeholder="https://api.example.com/v1" mono />
            )}
            <Field
              label="Key"
              type="password"
              mono
              value={key}
              onChange={setKey}
              placeholder={hasKey ? savedKeyPlaceholder(keyTail) : ""}
            />
            <Row label="Model">
              <Select bare label="Model" value={model} options={modelOptions} onChange={setModel} width={214} placeholder="Pick a model" />
              <button type="button" className={`ink-icon-btn${busy === "models" ? " busy" : ""}`} aria-label="Refresh the model list" onClick={() => void loadModels()} disabled={busy !== null}>
                {REFRESH_ICON}
              </button>
            </Row>
          </>
        )}
        {textKind === "cli" && (
          <>
            <Row label={appName} hint={account?.connected ? account.who || "Signed in" : "Not signed in"}>
              <Button primary disabled={signing} onClick={() => void connectCli()}>
                {account?.connected ? "Disconnect" : "Sign in"}
              </Button>
            </Row>
            <Field label="Model" value={cliModel} onChange={setCliModel} placeholder="App default" />
          </>
        )}
        {errorNote && <Note tone="warn" detail={errorNote.detail}>{errorNote.text}</Note>}
      </Group>
    </>
  );
}

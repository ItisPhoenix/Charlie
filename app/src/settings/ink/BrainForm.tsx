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
import { CLI_APP_OPTIONS, LIVE_PROVIDERS, LIVE_SCREEN_OPTIONS, LIVE_SENSITIVITY_OPTIONS, LIVE_SILENCE_OPTIONS, LOCAL_APP_URLS, brainEndpointKind, brainProvider, cliAppName, isCliProviderId, localAppFrom, originOf, savedKeyPlaceholder, withCurrent, LOCAL_APPS } from "../settingsModel";
import { Button } from "./Buttons";
import { Field } from "./Field";
import { Group } from "./Group";
import { PLAY_ICON, REFRESH_ICON } from "./icons";
import { Note } from "./Note";
import { Row } from "./Row";
import { useSaved } from "./saved";
import { Segmented } from "./Segmented";
import { Select } from "./Select";
import { StatusChip, type ConnectionState } from "./StatusChip";
import {
  notifyBrainChanged,
  readCachedBrainSettings,
  readCachedConnection,
  writeCachedBrainSettings,
  writeCachedConnection,
} from "../settingsCache";

type TextKind = "local" | "cloud" | "cli";
type BrainSection = "live" | "classic";
type Account = { installed: boolean; signed_in: boolean; connected: boolean; who: string };
type Ping = { ok: boolean; ms: number; error?: string };
type CliModelOption = { value: string; label: string };

const BRAIN_SECTION_KEY = "charlie.settings.brainSection";
const RECHECK_DEBOUNCE_MS = 800;

function readLastSection(): BrainSection {
  try {
    const saved = window.localStorage.getItem(BRAIN_SECTION_KEY);
    if (saved === "live" || saved === "classic") return saved;
  } catch {
    // Ignore storage errors in restricted environments.
  }
  return "classic";
}

function saveLastSection(section: BrainSection): void {
  try {
    window.localStorage.setItem(BRAIN_SECTION_KEY, section);
  } catch {
    // Ignore storage errors in restricted environments.
  }
}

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

const liveConfigKey = (model: string, hasKey: boolean): string => `live:${model.trim()}:${hasKey ? "1" : "0"}`;
const brainConfigKey = (
  kind: TextKind,
  url: string,
  model: string,
  cliProvider: CliProviderId,
  cliModel: string,
  hasKey: boolean,
): string => (kind === "cli" ? `cli:${cliProvider}:${cliModel.trim()}` : `${kind}:${url.trim()}:${model.trim()}:${hasKey ? "1" : "0"}`);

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

function normalizeCliProvider(raw: string): CliProviderId {
  if (raw === "geminicli") return "antigravity";
  return isCliProviderId(raw) ? raw : "codex";
}

/** One Brain form for Settings and the welcome card, saving every change in place. */
export function BrainForm({ variant = "settings" }: { variant?: "settings" | "welcome" }) {
  const markSaved = useSaved();
  const [cachedBrain, setCachedBrain] = useState<BrainSettingsView | null>(() => readCachedBrainSettings());
  const cachedBrainRef = useRef<BrainSettingsView | null>(cachedBrain);
  const initialLiveOn = cachedBrain?.brain_kind === "gemini_live";
  const initialBackup = cachedBrain?.backup_brain;
  const initialTextKind: TextKind = initialLiveOn
    ? initialBackup === "cloud" || initialBackup === "cli" || initialBackup === "local"
      ? initialBackup
      : "local"
    : cachedBrain?.brain_kind === "cloud" || cachedBrain?.brain_kind === "cli"
      ? cachedBrain.brain_kind
      : "local";
  const initialUrl = cachedBrain?.base_url || LOCAL_APP_URLS.lmstudio;
  const initialCli = normalizeCliProvider(cachedBrain?.provider ?? "codex");

  const [section, setSection] = useState<BrainSection>(() => readLastSection());
  const [liveOn, setLiveOn] = useState(() => initialLiveOn);
  const [liveProvider, setLiveProvider] = useState<string>(LIVE_PROVIDERS[0].value);
  const [textKind, setTextKind] = useState<TextKind>(() => initialTextKind);
  const [app, setApp] = useState<"lmstudio" | "ollama" | "other">(() => localAppFrom(cachedBrain?.provider_id ?? "", initialUrl));
  const [providers, setProviders] = useState<ModelProvider[]>([]);
  const [providerId, setProviderId] = useState(() => cachedBrain?.provider_id || "lmstudio");
  const [url, setUrl] = useState(() => initialUrl);
  const [model, setModel] = useState(() => cachedBrain?.model ?? "");
  const [models, setModels] = useState<string[]>(() => (cachedBrain?.model ? [cachedBrain.model] : []));
  const [key, setKey] = useState("");
  const [hasKey, setHasKey] = useState(() => Boolean(cachedBrain?.has_key));
  const [keyTail, setKeyTail] = useState<string | null>(() => cachedBrain?.key_tail ?? null);
  const [keyTails, setKeyTails] = useState<Record<string, string>>(() => ({ ...(cachedBrain?.key_tails ?? {}) }));
  const [liveKey, setLiveKey] = useState("");
  const [hasLiveKey, setHasLiveKey] = useState(() => Boolean(cachedBrain?.has_live_key));
  const [liveKeyTail, setLiveKeyTail] = useState<string | null>(() => cachedBrain?.live_key_tail ?? null);
  const [liveModel, setLiveModel] = useState(() => cachedBrain?.live_model ?? "");
  const [liveModels, setLiveModels] = useState<string[]>(() => (cachedBrain?.live_model ? [cachedBrain.live_model] : []));
  const [cliProvider, setCliProvider] = useState<CliProviderId>(() => initialCli);
  const [cliModel, setCliModel] = useState(() => cachedBrain?.cli_model ?? "");
  const [cliModelOptions, setCliModelOptions] = useState<CliModelOption[]>([]);
  const [installedClis, setInstalledClis] = useState<CliProviderId[]>([]);
  const [listen, setListen] = useState<"hold" | "wake" | "always">(() => cachedBrain?.listen ?? "hold");
  const [liveVoice, setLiveVoice] = useState(() => cachedBrain?.live_voice ?? "");
  const [liveEchoTailMs, setLiveEchoTailMs] = useState(() => cachedBrain?.live_echo_tail_ms ?? 600);
  const [liveSilenceMs, setLiveSilenceMs] = useState(() => cachedBrain?.live_silence_ms ?? 700);
  const [liveSensitivity, setLiveSensitivity] = useState(() => cachedBrain?.live_sensitivity ?? "low");
  const [liveScreen, setLiveScreen] = useState(() => cachedBrain?.live_screen ?? "frames");
  const [audioOutput, setAudioOutput] = useState(() => cachedBrain?.audio_output ?? "auto");
  const [delegateHermes, setDelegateHermes] = useState(() => Boolean(cachedBrain?.delegate_hermes));
  const [pointerUrl, setPointerUrl] = useState(() => cachedBrain?.pointer_url ?? "");
  const [pointerModel, setPointerModel] = useState(() => cachedBrain?.pointer_model ?? "");
  const [liveStatus, setLiveStatus] = useState<ConnectionState>(() => {
    if (!cachedBrain) return { kind: "not_set" };
    return readCachedConnection(liveConfigKey(cachedBrain.live_model, cachedBrain.has_live_key)) ?? { kind: "not_set" };
  });
  const [brainStatus, setBrainStatus] = useState<ConnectionState>(() => {
    if (!cachedBrain) return { kind: "not_set" };
    return readCachedConnection(brainConfigKey(initialTextKind, initialUrl, cachedBrain.model, initialCli, cachedBrain.cli_model, cachedBrain.has_key)) ?? { kind: "not_set" };
  });
  const [account, setAccount] = useState<Account | null>(null);
  const [signing, setSigning] = useState(false);
  const [busy, setBusy] = useState<"models" | "live" | "cliModels" | "voice" | null>(null);
  const [error, setError] = useState("");
  const loaded = useRef(false);
  const savedSnapshot = useRef("");
  const savedUrl = useRef(LOCAL_APP_URLS.lmstudio);
  const pending = useRef<{ snapshot: string; payload: Record<string, unknown> } | null>(null);
  const brainCheckSeq = useRef(0);
  const liveCheckSeq = useRef(0);
  const cliModelSeq = useRef(0);
  const recheckBrainTimer = useRef(0);
  const recheckLiveTimer = useRef(0);

  const loadCliModels = useCallback(async (provider: CliProviderId): Promise<void> => {
    const seq = ++cliModelSeq.current;
    try {
      const list = await invoke<CliModelOption[]>("cli_models", { provider });
      if (seq === cliModelSeq.current) setCliModelOptions(Array.isArray(list) ? list : []);
    } catch {
      if (seq === cliModelSeq.current) setCliModelOptions([]);
    }
  }, []);

  const checkLive = useCallback(async (typedKey: string, hasSavedKey: boolean, currentModel: string): Promise<void> => {
    const cleanKey = typedKey.trim();
    if (!cleanKey && !hasSavedKey) {
      setLiveStatus({ kind: "not_set" });
      return;
    }
    const seq = ++liveCheckSeq.current;
    setLiveStatus({ kind: "checking" });
    const started = performance.now();
    try {
      const list = await invoke<string[]>("live_models", { baseUrl: GEMINI_OPENAI_URL, key: cleanKey || null });
      const ms = Math.round(performance.now() - started);
      if (seq !== liveCheckSeq.current) return;
      setLiveModels(list);
      const picked = currentModel || list[0] || "";
      if (!currentModel && list[0]) setLiveModel(list[0]);
      const result: ConnectionState = list.length === 0
        ? { kind: "error", message: "No Gemini Live models were found." }
        : { kind: "connected", label: picked || undefined, ms };
      setLiveStatus(result);
      writeCachedConnection(liveConfigKey(picked, hasSavedKey || Boolean(cleanKey)), result);
    } catch (error_) {
      if (seq !== liveCheckSeq.current) return;
      const result: ConnectionState = { kind: "error", message: errorMessage(error_, "Couldn't reach Gemini Live.") };
      setLiveStatus(result);
      writeCachedConnection(liveConfigKey(currentModel, hasSavedKey || Boolean(cleanKey)), result);
    }
  }, []);

  // The Live model list is metadata, not a connection test: fetch it when the menu opens, once per Settings session.
  const liveListLoaded = useRef(false);
  const loadLiveModels = useCallback(async (typedKey: string, hasSavedKey: boolean): Promise<void> => {
    if (liveListLoaded.current || (!typedKey.trim() && !hasSavedKey)) return;
    liveListLoaded.current = true;
    try {
      const list = await invoke<string[]>("live_models", { baseUrl: GEMINI_OPENAI_URL, key: typedKey.trim() || null });
      if (list.length) setLiveModels(list);
    } catch {
      liveListLoaded.current = false;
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
      const cfgKey = brainConfigKey(kind, opts.url, opts.model, opts.cliProvider, opts.cliModel, opts.hasKey);
      try {
        const result = await invoke<Ping>("cli_ping", { provider: opts.cliProvider });
        if (seq !== brainCheckSeq.current) return;
        const next: ConnectionState = result.ok
          ? { kind: "connected", label: opts.cliModel || cliAppName(opts.cliProvider), ms: result.ms }
          : { kind: "error", message: errorMessage(result.error ?? "Test failed.", "Couldn't reach that app.") };
        setBrainStatus(next);
        writeCachedConnection(cfgKey, next);
      } catch (error_) {
        if (seq !== brainCheckSeq.current) return;
        const next: ConnectionState = { kind: "error", message: errorMessage(error_, "Couldn't reach that app.") };
        setBrainStatus(next);
        writeCachedConnection(cfgKey, next);
      }
      return;
    }

    const cleanKey = opts.key.trim();
    if (kind === "cloud" && !cleanKey && !opts.hasKey) {
      setBrainStatus({ kind: "not_set" });
      return;
    }
    const cfgKey = brainConfigKey(kind, opts.url, opts.model, opts.cliProvider, opts.cliModel, opts.hasKey || Boolean(cleanKey));
    setBrainStatus({ kind: "checking" });
    try {
      const result = await invoke<Ping>("brain_ping", { baseUrl: opts.url, key: cleanKey || null, model: opts.model });
      if (seq !== brainCheckSeq.current) return;
      const next: ConnectionState = result.ok
        ? { kind: "connected", label: opts.model || undefined, ms: result.ms }
        : { kind: "error", message: errorMessage(result.error ?? "Test failed.", "Couldn't connect.") };
      setBrainStatus(next);
      writeCachedConnection(cfgKey, next);
    } catch (error_) {
      if (seq !== brainCheckSeq.current) return;
      const next: ConnectionState = { kind: "error", message: errorMessage(error_, "Couldn't connect.") };
      setBrainStatus(next);
      writeCachedConnection(cfgKey, next);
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
        const loadedCli = normalizeCliProvider(view.provider);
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
        const loadedTails = { ...(view.key_tails ?? {}) };
        const baseOrigin = originOf(base);
        if (view.has_key && view.key_tail && baseOrigin && !loadedTails[baseOrigin]) {
          loadedTails[baseOrigin] = view.key_tail;
        }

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
        setKeyTails(loadedTails);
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
        prevSavedRef.current = fields;
        cachedBrainRef.current = view;
        setCachedBrain(view);
        writeCachedBrainSettings(view);
        loaded.current = true;

        if (loadedTextKind === "cli") {
          void loadCliModels(loadedCli);
        }
        // Never auto-test on page open; show the last cached result for the current config if known.
        setLiveStatus(readCachedConnection(liveConfigKey(view.live_model, view.has_live_key)) ?? { kind: "not_set" });
        setBrainStatus(readCachedConnection(brainConfigKey(loadedTextKind, base, view.model, loadedCli, view.cli_model, view.has_key)) ?? { kind: "not_set" });
      } catch (error_) {
        if (alive) setError(String(error_));
      }
    })();
    return () => {
      alive = false;
      window.clearTimeout(recheckBrainTimer.current);
      window.clearTimeout(recheckLiveTimer.current);
    };
  }, [checkBrain, checkLive, loadCliModels]);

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
          const typedKey = next.key.trim();
          const typedLive = next.liveKey.trim();
          if (typedKey) {
            const tail = typedKey.slice(-3);
            setHasKey(true);
            setKeyTail(tail);
            const orig = originOf(savedBase);
            if (orig) setKeyTails((prev) => ({ ...prev, [orig]: tail }));
          }
          if (typedLive) {
            setHasLiveKey(true);
            setLiveKeyTail(typedLive.slice(-3));
          }
          const savedView = cachedBrainRef.current;
          if (savedView) {
            const updatedView: BrainSettingsView = {
              ...savedView,
              brain_kind: next.liveOn ? "gemini_live" : next.textKind,
              base_url: savedBase,
              model: next.model,
              live_model: next.liveModel,
              provider: next.provider,
              cli_model: next.cliModel,
              provider_id: next.providerId,
              backup_brain: next.liveOn ? next.textKind : null,
              listen: next.listen,
              live_voice: next.liveVoice,
              live_echo_tail_ms: next.liveEchoTailMs,
              live_silence_ms: next.liveSilenceMs,
              live_sensitivity: next.liveSensitivity,
              live_screen: next.liveScreen,
              audio_output: next.audioOutput,
              delegate_hermes: next.delegateHermes,
              has_key: typedKey ? true : hasKey,
              has_live_key: typedLive ? true : hasLiveKey,
            };
            cachedBrainRef.current = updatedView;
            setCachedBrain(updatedView);
            writeCachedBrainSettings(updatedView);
          }
          notifyBrainChanged(next.liveOn ? "gemini_live" : next.textKind);
          setError("");
          markSaved();

          // Re-test only after the user explicitly changes and saves a key, address or model (debounced).
          const prevParsed = prevSavedRef.current;
          const brainKeyUrlModelChanged = prevParsed
            && (prevParsed.key !== next.key || prevParsed.baseUrl !== next.baseUrl || prevParsed.model !== next.model || prevParsed.cliModel !== next.cliModel);
          if (brainKeyUrlModelChanged) {
            brainCheckSeq.current += 1;
            window.clearTimeout(recheckBrainTimer.current);
            recheckBrainTimer.current = window.setTimeout(() => {
              void checkBrain(next.textKind, {
                url: savedBase,
                key: next.key,
                hasKey: Boolean(typedKey) || hasKey,
                model: next.model,
                cliProvider: next.provider === "compatible" ? cliProvider : next.provider,
                cliModel: next.cliModel,
                accountConnected: Boolean(account?.connected),
              });
            }, RECHECK_DEBOUNCE_MS);
          }
          const liveKeyModelChanged = prevParsed
            && next.liveOn
            && (prevParsed.liveKey !== next.liveKey || prevParsed.liveModel !== next.liveModel);
          if (liveKeyModelChanged) {
            liveCheckSeq.current += 1;
            window.clearTimeout(recheckLiveTimer.current);
            recheckLiveTimer.current = window.setTimeout(() => {
              void checkLive(next.liveKey, Boolean(typedLive) || hasLiveKey, next.liveModel);
            }, RECHECK_DEBOUNCE_MS);
          }
          prevSavedRef.current = next;
        },
        (error_: unknown) => setError(String(error_)),
      );
    }, 350);
    return () => window.clearTimeout(timer);
    // Saves whenever any form field changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [url, model, liveOn, textKind, liveModel, key, liveKey, providerId, listen, liveVoice, liveSilenceMs, liveSensitivity, liveScreen, cliModel, cliProvider]);

  const prevSavedRef = useRef<BrainFields | null>(null);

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
  const asOptions = (ids: string[]) => ids.map((id) => ({ value: id, label: id }));
  const modelOptions = withCurrent(asOptions(models), model);
  const liveOptions = withCurrent(asOptions(liveModels), liveModel);
  const cliOptions = withCurrent(cliModelOptions, cliModel);

  const sourceOptions = [
    ...LOCAL_APPS.map((localApp) => ({ value: `local:${localApp.value}`, label: localApp.label, group: "On this PC" })),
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

  const showCachedBrainStatus = (kind: TextKind, nextUrl: string, nextModel: string, nextCli: CliProviderId, nextCliModel: string, nextHasKey: boolean): void => {
    brainCheckSeq.current += 1;
    window.clearTimeout(recheckBrainTimer.current);
    setBrainStatus(readCachedConnection(brainConfigKey(kind, nextUrl, nextModel, nextCli, nextCliModel, nextHasKey)) ?? { kind: "not_set" });
  };

  const pickSource = (next: string): void => {
    setError("");
    const [group, id] = next.split(":");
    if (!group || !id) return;
    if (group === "local") {
      const nextApp = id === "ollama" ? "ollama" : id === "other" ? "other" : "lmstudio";
      const nextUrl = nextApp === "other" ? url : LOCAL_APP_URLS[nextApp] ?? "";
      setTextKind("local");
      setApp(nextApp);
      setKey("");
      setHasKey(false);
      setKeyTail(null);
      if (nextApp === "other") {
        setProviderId(CUSTOM_PROVIDER);
      } else {
        setProviderId(nextApp);
        setUrl(nextUrl);
      }
      setModels([]);
      setModel("");
      showCachedBrainStatus("local", nextUrl, "", cliProvider, cliModel, false);
      return;
    }
    if (group === "cloud") {
      setTextKind("cloud");
      setKey("");
      if (id === CUSTOM_PROVIDER) {
        setProviderId(CUSTOM_PROVIDER);
        const orig = originOf(url);
        const savedTail = orig ? keyTails[orig] ?? null : null;
        setHasKey(Boolean(savedTail));
        setKeyTail(savedTail);
        showCachedBrainStatus("cloud", url, model, cliProvider, cliModel, Boolean(savedTail));
        return;
      }
      const picked = providerById(cloudProviders, id);
      if (!picked) return;
      setProviderId(picked.id);
      setUrl(picked.baseUrl);
      setModels([]);
      setModel("");
      const orig = originOf(picked.baseUrl);
      const savedTail = orig ? keyTails[orig] ?? null : null;
      setHasKey(Boolean(savedTail));
      setKeyTail(savedTail);
      showCachedBrainStatus("cloud", picked.baseUrl, "", cliProvider, cliModel, Boolean(savedTail));
      return;
    }
    if (group === "cli" && isCliProviderId(id)) {
      setTextKind("cli");
      setCliProvider(id);
      setCliModelOptions([]);
      void loadCliModels(id);
      showCachedBrainStatus("cli", url, model, id, cliModel, false);
      void invoke<Account>("brain_cli_account", { provider: id }).then(
        (found) => {
          setAccount(found);
        },
        () => {
          setAccount(null);
        },
      );
    }
  };

  const fetchLiveModels = async (): Promise<void> => {
    setBusy("live");
    setError("");
    try {
      await checkLive(liveKey, hasLiveKey, liveModel);
    } finally {
      setBusy(null);
    }
  };

  const playLiveVoice = async (): Promise<void> => {
    setBusy("voice");
    setError("");
    try {
      await invoke("live_voice_preview", { voice: liveVoice, key: liveKey.trim() || null });
    } catch (error_) {
      setError(errorMessage(error_, "Couldn't play the Gemini voice."));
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

  const refreshCliModels = async (): Promise<void> => {
    setBusy("cliModels");
    try {
      await loadCliModels(cliProvider);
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
  const chooseSection = (next: string): void => {
    const picked: BrainSection = next === "live" ? "live" : "classic";
    setSection(picked);
    saveLastSection(picked);
  };

  return (
    <>
      {variant === "settings" && (
        <Segmented
          label="Section"
          value={section}
          options={[
            { value: "live", label: "Live" },
            { value: "classic", label: "Classic" },
          ]}
          onChange={chooseSection}
        />
      )}

      {(variant === "welcome" || section === "live") && (
        <Group title="Live">
          <Row label="Live">
            <button
              type="button"
              role="switch"
              aria-checked={liveOn}
              aria-label="Live"
              className="ink-toggle"
              onClick={() => {
                const next = !liveOn;
                setLiveOn(next);
                if (next) {
                  setLiveStatus(readCachedConnection(liveConfigKey(liveModel, hasLiveKey)) ?? { kind: "not_set" });
                } else {
                  setLiveStatus({ kind: "not_set" });
                }
              }}
            >
              <span className="ink-knob" aria-hidden="true" />
            </button>
          </Row>
          {liveOn && (
            <>
              <div className="ink-status-row">
                <div className="ink-status-slot">
                  <StatusChip state={liveStatus} />
                </div>
                <Button onClick={() => void checkLive(liveKey, hasLiveKey, liveModel)} disabled={liveStatus.kind === "checking"}>
                  Test
                </Button>
              </div>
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
                onChange={(next) => {
                  setLiveKey(next);
                  setLiveStatus({ kind: "not_set" });
                }}
                placeholder={hasLiveKey ? savedKeyPlaceholder(liveKeyTail) : ""}
              />
              <Row label="Model">
                <Select bare label="Model" value={liveModel} options={liveOptions} onChange={setLiveModel} onOpen={() => void loadLiveModels(liveKey, hasLiveKey)} width={214} placeholder="Pick a live model" />
                <button type="button" className={`ink-icon-btn${busy === "live" ? " busy" : ""}`} aria-label="Refresh the model list" onClick={() => void fetchLiveModels()} disabled={busy !== null}>
                  {REFRESH_ICON}
                </button>
              </Row>
              {variant === "settings" && (
                <>
                  <Segmented label="Wait before answering" value={String(liveSilenceMs)} options={LIVE_SILENCE_OPTIONS} onChange={(next) => setLiveSilenceMs(Number(next))} />
                  <Segmented label="Hearing" value={liveSensitivity} options={LIVE_SENSITIVITY_OPTIONS} onChange={setLiveSensitivity} />
                  <Segmented label="Share my screen" value={liveScreen} options={LIVE_SCREEN_OPTIONS} onChange={setLiveScreen} wide />
                  <Row label="Voice">
                    <Select
                      bare
                      label="Voice"
                      value={liveVoice}
                      options={[{ value: "", label: "Gemini default" }, ...LIVE_VOICES.map((voice) => ({ value: voice, label: voice }))]}
                      onChange={setLiveVoice}
                      width={214}
                    />
                    <button type="button" className={`ink-icon-btn${busy === "voice" ? " busy" : ""}`} aria-label="Play a sample of this voice" onClick={() => void playLiveVoice()} disabled={busy !== null || (!liveKey.trim() && !hasLiveKey)}>
                      {PLAY_ICON}
                    </button>
                  </Row>
                </>
              )}
            </>
          )}
        </Group>
      )}

      {(variant === "welcome" || section === "classic") && (
        <Group title="Classic">
          <Row label="Source">
            <Select bare label="Source" value={currentSource} options={sourceOptions} onChange={pickSource} width={220} />
          </Row>
          <div className="ink-status-row">
            <div className="ink-status-slot">
              <StatusChip state={brainStatus} />
            </div>
            <Button
              onClick={() =>
                void checkBrain(textKind, {
                  url,
                  key,
                  hasKey,
                  model,
                  cliProvider,
                  cliModel,
                  accountConnected: Boolean(account?.connected),
                })
              }
              disabled={brainStatus.kind === "checking"}
            >
              Test
            </Button>
          </div>
          {textKind === "local" && (
            <>
              {app === "other" && <Field label="Address" value={url} onChange={(next) => { setUrl(next); setBrainStatus({ kind: "not_set" }); }} placeholder="http://localhost:8080/v1" mono />}
              <Row label="Model">
                <Select bare label="Model" value={model} options={modelOptions} onChange={(next) => { setModel(next); setBrainStatus({ kind: "not_set" }); }} width={214} placeholder="Choose a model" />
                <button type="button" className={`ink-icon-btn${busy === "models" ? " busy" : ""}`} aria-label="Refresh the model list" onClick={() => void loadModels()} disabled={busy !== null}>
                  {REFRESH_ICON}
                </button>
              </Row>
            </>
          )}
          {textKind === "cloud" && (
            <>
              {providerId === CUSTOM_PROVIDER && (
                <Field label="Address" value={url} onChange={(next) => { setUrl(next); setBrainStatus({ kind: "not_set" }); }} placeholder="https://api.example.com/v1" mono />
              )}
              <Field
                label="Key"
                type="password"
                mono
                value={key}
                onChange={(next) => {
                  setKey(next);
                  setBrainStatus({ kind: "not_set" });
                }}
                placeholder={hasKey ? savedKeyPlaceholder(keyTail) : ""}
              />
              <Row label="Model">
                <Select bare label="Model" value={model} options={modelOptions} onChange={(next) => { setModel(next); setBrainStatus({ kind: "not_set" }); }} width={214} placeholder="Pick a model" />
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
              {cliOptions.length > 0 ? (
                <Row label="Model">
                  <Select bare label="Model" value={cliModel} options={cliOptions} onChange={(next) => { setCliModel(next); setBrainStatus({ kind: "not_set" }); }} width={214} placeholder="App default" />
                  <button type="button" className={`ink-icon-btn${busy === "cliModels" ? " busy" : ""}`} aria-label="Refresh the model list" onClick={() => void refreshCliModels()} disabled={busy !== null}>
                    {REFRESH_ICON}
                  </button>
                </Row>
              ) : (
                <Field label="Model" value={cliModel} onChange={(next) => { setCliModel(next); setBrainStatus({ kind: "not_set" }); }} placeholder="App default" />
              )}
            </>
          )}
          {errorNote && <Note tone="warn" detail={errorNote.detail}>{errorNote.text}</Note>}
        </Group>
      )}
    </>
  );
}

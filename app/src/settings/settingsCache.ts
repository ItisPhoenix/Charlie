import type { UiPrefs } from "../notch/model";
import type { BrainSettingsView } from "./brainApi";
import type { ConnectionState } from "./ink/StatusChip";
import type { VoiceGroupView } from "./ink/voiceTypes";

export interface CachedVoiceModels {
  stt_model: string;
  stt_clean: boolean;
  tts_model: string;
  tts_voice: string;
  voice_groups: VoiceGroupView[];
  voices: string[];
}

export interface CachedDictation {
  language: string;
  dictionary: [string, string][];
  learned: [string, string][];
}

const PREFIX = "charlie.cache.";
const CONN_KEY = `${PREFIX}connections`;
const memory = new Map<string, unknown>();

function readJson<T>(key: string): T | null {
  if (memory.has(key)) return memory.get(key) as T;
  try {
    const raw = window.localStorage.getItem(key);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as T;
    memory.set(key, parsed);
    return parsed;
  } catch {
    return null;
  }
}

function writeJson<T>(key: string, value: T): void {
  memory.set(key, value);
  try {
    window.localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // Ignore storage errors in restricted environments.
  }
}

/** Reads the last known UI preferences synchronously for instant Settings rendering. */
export function readCachedUiPrefs(): UiPrefs | null {
  return readJson<UiPrefs>(`${PREFIX}uiPrefs`);
}

export function writeCachedUiPrefs(prefs: UiPrefs): void {
  writeJson(`${PREFIX}uiPrefs`, prefs);
}

/** Reads the last known non-secret brain settings view. */
export function readCachedBrainSettings(): BrainSettingsView | null {
  return readJson<BrainSettingsView>(`${PREFIX}brainSettings`);
}

export function writeCachedBrainSettings(view: BrainSettingsView): void {
  writeJson(`${PREFIX}brainSettings`, view);
}

export function readCachedVoiceModels(): CachedVoiceModels | null {
  return readJson<CachedVoiceModels>(`${PREFIX}voiceModels`);
}

export function writeCachedVoiceModels(view: CachedVoiceModels): void {
  writeJson(`${PREFIX}voiceModels`, view);
}

export function readCachedDictation(): CachedDictation | null {
  return readJson<CachedDictation>(`${PREFIX}dictation`);
}

export function writeCachedDictation(view: CachedDictation): void {
  writeJson(`${PREFIX}dictation`, view);
}

export function readCachedConnection(configKey: string): ConnectionState | null {
  const map = readJson<Record<string, ConnectionState>>(CONN_KEY);
  const found = map?.[configKey];
  if (!found || found.kind === "checking") return null;
  return found;
}

export function writeCachedConnection(configKey: string, state: ConnectionState): void {
  if (state.kind === "checking") return;
  const current = { ...(readJson<Record<string, ConnectionState>>(CONN_KEY) ?? {}) };
  if (state.kind === "not_set") {
    delete current[configKey];
  } else {
    current[configKey] = state;
  }
  writeJson(CONN_KEY, current);
}

/** Dispatches an in-window event when Brain settings change so sibling pages (e.g. Voice) update live. */
export const BRAIN_CHANGED_EVENT = "charlie:brain-changed";

export function notifyBrainChanged(brainKind: string): void {
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent(BRAIN_CHANGED_EVENT, { detail: { brainKind } }));
  }
}

export function resetSettingsCacheForTests(): void {
  memory.clear();
  try {
    for (const key of Object.keys(window.localStorage)) {
      if (key.startsWith(PREFIX)) window.localStorage.removeItem(key);
    }
  } catch {
    // Ignore storage errors in restricted environments.
  }
}

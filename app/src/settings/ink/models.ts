import type { VoiceGroupView, VoiceView } from "./voiceTypes";

export type { VoiceGroupView, VoiceView };

export type ModelKind = "stt" | "tts" | "listen" | "click";

export interface ModelView {
  id: string;
  kind: string;
  title: string;
  description: string;
  size: number;
  languages: string;
  speed: string;
  quality: string;
  license: string;
  license_note: string;
  source: "builtin" | "user";
  source_label: string;
  note: string;
  needed: boolean;
  state: string;
  pct: number | null;
  voices: VoiceGroupView[];
}

export interface ModelFact {
  key: string;
  value: string;
}

export type ModelRowState = "download" | "downloading" | "use" | "in_use" | "ready";

export interface ModelRowView {
  id: string;
  kind: string;
  name: string;
  short: string;
  sizeLabel: string;
  rowState: ModelRowState;
  percent: number;
  canRemove: boolean;
  installed: boolean;
  inUse: boolean;
  ready: boolean;
  note: string;
  facts: ModelFact[];
}

interface ModelMeta {
  name: string;
  short: string;
  languages?: string;
  speed?: string;
  accuracy?: string;
  sound?: string;
  license: string;
  note?: string;
  order: number;
}

/** Plain display copy from the approved Ink mockup, keyed by backend catalogue id. */
export const MODEL_META: Record<string, ModelMeta> = {
  "stt": { name: "Fluid Speech Pro", short: "English. Fast and accurate.", languages: "English", speed: "Fast", accuracy: "Best", license: "CC-BY-4.0", note: "A good pick for most PCs.", order: 0 },
  "stt-parakeet-v2": { name: "Parakeet TDT v2", short: "English. Very fast with a graphics card.", languages: "English", speed: "Very fast", accuracy: "Good", license: "CC-BY-4.0", order: 1 },
  "stt-whisper-large-v3-turbo": { name: "Whisper Large v3 Turbo", short: "Many languages. Slower.", languages: "99 languages", speed: "Slower", accuracy: "Best", license: "MIT", note: "Pick this if you speak Hindi or mix languages.", order: 2 },
  "tts": { name: "Supertonic 3", short: "Natural sounding. 10 voices.", languages: "English", speed: "Fast", sound: "Best", license: "OpenRAIL-M", order: 0 },
  "tts-kokoro": { name: "Kokoro 82M", short: "Small and quick. Many voices, including Hindi.", languages: "English, Hindi and 7 more", speed: "Very fast", sound: "Good", license: "Apache-2.0", order: 1 },
  "tts-2": { name: "Supertonic 2", short: "Older, lighter version.", languages: "English", speed: "Fast", sound: "Good", license: "OpenRAIL-M", order: 2 },
  "tts-piper-amy": { name: "Piper Amy", short: "Tiny. Runs on any PC. One voice.", languages: "English", speed: "Very fast", sound: "OK", license: "See model card", order: 3 },
  "silero-vad": { name: "Silero VAD", short: "Knows when you stop talking.", languages: "Any", license: "MIT", note: "Needed for Wake word and Always listening.", order: 0 },
  "wake": { name: "Wake word", short: 'Hears "Hey Charlie" on this PC.', languages: "English", license: "Apache-2.0 code, check the model card", note: "Needed for Wake word.", order: 1 },
  "laya": { name: "Laya decision model", short: "Checks the target before a click.", license: "Apache-2.0", order: 0 },
  "icons": { name: "Icon detector", short: "Optional. Finds icons other tools miss.", license: "AGPL-3.0", order: 1 },
};

const KIND_ORDER: Record<string, number> = { stt: 0, tts: 1, listen: 2, click: 3 };

export function modelName(id: string, fallback = ""): string {
  return MODEL_META[id]?.name ?? fallback;
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 MB";
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
  return `${Math.max(1, Math.round(bytes / 1024 ** 2))} MB`;
}

export function sortModels(models: readonly ModelView[]): ModelView[] {
  return [...models].sort((a, b) => {
    const kind = (KIND_ORDER[a.kind] ?? 9) - (KIND_ORDER[b.kind] ?? 9);
    if (kind !== 0) return kind;
    const order = (MODEL_META[a.id]?.order ?? 99) - (MODEL_META[b.id]?.order ?? 99);
    return order !== 0 ? order : a.title.localeCompare(b.title);
  });
}

/** One model row's state, actions and facts, derived from the backend model state. */
export function modelRowView(model: ModelView): ModelRowView {
  const meta = MODEL_META[model.id];
  const name = meta?.name ?? model.title;
  const installed = model.state === "downloaded" || model.state === "in_use";
  const downloading = model.state === "downloading";
  const pick = model.kind === "stt" || model.kind === "tts";
  const inUse = pick && model.state === "in_use";
  let rowState: ModelRowState;
  let canRemove = false;
  if (downloading) rowState = "downloading";
  else if (!pick) {
    rowState = installed ? "ready" : "download";
    canRemove = installed && !model.needed;
  } else if (inUse) rowState = "in_use";
  else if (installed) {
    rowState = "use";
    canRemove = !model.needed;
  } else rowState = "download";
  const sizeLabel = formatBytes(model.size);
  const short = meta?.short ?? model.description;
  const languages = meta?.languages ?? model.languages;
  const speed = meta?.speed ?? model.speed;
  const quality = meta ? (model.kind === "tts" ? meta.sound : meta.accuracy) : model.quality;
  const license = meta?.license ?? model.license;
  const note = meta?.note ?? model.note;
  const facts: ModelFact[] = [
    { key: "Size", value: sizeLabel },
    ...(languages ? [{ key: "Languages", value: languages }] : []),
    ...(speed ? [{ key: "Speed", value: speed }] : []),
    ...(quality ? [{ key: model.kind === "tts" ? "Sound" : "Accuracy", value: quality }] : []),
    { key: "Licence", value: license },
    { key: "Saved", value: installed ? "On this PC" : "Not yet" },
  ];
  return {
    id: model.id,
    kind: model.kind,
    name,
    short,
    sizeLabel,
    rowState,
    percent: downloading ? Math.min(100, Math.max(0, Math.round(model.pct ?? 0))) : 0,
    canRemove,
    installed,
    inUse,
    ready: rowState === "ready",
    note,
    facts,
  };
}

export function removeQuestion(name: string): string {
  return `Remove ${name}? You can download it again later.`;
}

export function flatVoices(groups: readonly VoiceGroupView[]): VoiceView[] {
  return groups.flatMap((group) => group.voices);
}

export function oneVoiceLine(modelNameText: string): string {
  return `${modelNameText} has one voice, so there is nothing to pick.`;
}

/** Picks a voice id from the model's own list, falling back to its first voice. */
export function resolveVoice(groups: readonly VoiceGroupView[], wanted: string): string {
  const voices = flatVoices(groups);
  return voices.find((voice) => voice.id.toLowerCase() === wanted.trim().toLowerCase())?.id ?? voices[0]?.id ?? "";
}

export function voiceLabel(groups: readonly VoiceGroupView[], id: string): string {
  return flatVoices(groups).find((voice) => voice.id === id)?.name ?? id;
}

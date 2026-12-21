import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen as listenEvent } from "@tauri-apps/api/event";
import { plainError } from "../../ui/plainError";
import type { ListenStyle } from "../../notch/model";
import { AudioOutputControl } from "../AudioOutputControl";
import { brainSaveArgs, type BrainSettingsView } from "../brainApi";
import { Button, Buttons } from "../ink/Buttons";
import { Group } from "../ink/Group";
import { ModelRow } from "../ink/ModelRow";
import { Note } from "../ink/Note";
import { Row } from "../ink/Row";
import { useSaved } from "../ink/saved";
import { Segmented } from "../ink/Segmented";
import { Select } from "../ink/Select";
import { Toggle } from "../ink/Toggle";
import { useModels } from "../ink/useModels";
import { modelName, sortModels } from "../ink/models";
import { VoicePicker } from "../ink/VoicePicker";
import type { VoiceGroupView } from "../ink/voiceTypes";
import { DICTATION_LANGUAGES, LISTEN_OPTIONS, audioOutputSetting, listenLineFor, VOICE_SOURCE_OPTIONS, voiceSourceHint, type DetectedOutput } from "../settingsModel";
import {
  BRAIN_CHANGED_EVENT,
  readCachedBrainSettings,
  readCachedDictation,
  readCachedVoiceModels,
  writeCachedBrainSettings,
  writeCachedDictation,
  writeCachedVoiceModels,
} from "../settingsCache";

type VoiceModelsView = {
  stt_model: string;
  stt_clean: boolean;
  tts_model: string;
  tts_voice: string;
  voice_groups: VoiceGroupView[];
  voices: string[];
};

type DictationView = {
  language: string;
  dictionary: [string, string][];
  learned: [string, string][];
};

type WakeTestResult = {
  heard: string;
  matched: boolean;
  score: number;
};

const dictionaryLines = (pairs: readonly [string, string][]): string => pairs.map(([from, to]) => `${from} = ${to}`).join("\n");

function parseDictionary(text: string): [string, string][] {
  return text
    .split(/\r?\n/)
    .map((line) => line.split("="))
    .filter((parts) => parts.length >= 2 && (parts[0]?.trim() ?? "") !== "")
    .map((parts) => [(parts[0] ?? "").trim(), parts.slice(1).join("=").trim()]);
}

export function VoicePage() {
  const markSaved = useSaved();
  const { models, loaded, error: modelError, download, stop, activateModel, remove, playSample, chooseFile, setError } = useModels();
  const [voice, setVoice] = useState<VoiceModelsView | null>(() => readCachedVoiceModels());
  const [brain, setBrain] = useState<BrainSettingsView | null>(() => readCachedBrainSettings());
  const [dictation, setDictation] = useState<DictationView | null>(() => readCachedDictation());
  const [listen, setListen] = useState<ListenStyle>(() => readCachedBrainSettings()?.listen ?? "hold");
  const [detectedOutput, setDetectedOutput] = useState<DetectedOutput | null>(null);
  const [sttAdd, setSttAdd] = useState(false);
  const [ttsAdd, setTtsAdd] = useState(false);
  const [groups, setGroups] = useState<VoiceGroupView[]>(() => readCachedVoiceModels()?.voice_groups ?? []);
  const [editingDict, setEditingDict] = useState(false);
  const [dictText, setDictText] = useState(() => {
    const cached = readCachedDictation();
    return cached ? dictionaryLines(cached.dictionary) : "";
  });
  const [wakeTesting, setWakeTesting] = useState(false);
  const [wakeResult, setWakeResult] = useState<WakeTestResult | null>(null);

  const applyDictation = (next: DictationView): void => {
    setDictation(next);
    setDictText(dictionaryLines(next.dictionary));
    writeCachedDictation(next);
  };

  useEffect(() => {
    let alive = true;
    const refreshBrain = () => {
      void invoke<BrainSettingsView>("brain_settings").then(
        (next) => {
          if (!alive) return;
          setBrain(next);
          setListen(next.listen ?? "hold");
          writeCachedBrainSettings(next);
        },
        () => undefined,
      );
    };
    void invoke<VoiceModelsView>("voice_models_get").then(
      (next) => {
        if (!alive) return;
        setVoice(next);
        setGroups(next.voice_groups ?? []);
        writeCachedVoiceModels(next);
      },
      (error_: unknown) => {
        if (alive) setError(String(error_));
      },
    );
    refreshBrain();
    void invoke<DictationView>("dictation_view").then(
      (next) => {
        if (alive) applyDictation(next);
      },
      (error_: unknown) => {
        if (alive) setError(String(error_));
      },
    );
    const onBrainChanged = () => refreshBrain();
    window.addEventListener(BRAIN_CHANGED_EVENT, onBrainChanged);
    const stopCaps = listenEvent<unknown>("capabilities://changed", onBrainChanged);
    return () => {
      alive = false;
      window.removeEventListener(BRAIN_CHANGED_EVENT, onBrainChanged);
      void stopCaps.then((unlisten) => unlisten());
    };
  }, [setError]);

  useEffect(() => {
    let alive = true;
    void invoke<DetectedOutput>("audio_output_state").then(
      (next) => {
        if (alive) setDetectedOutput(next);
      },
      () => undefined,
    );
    const stop = listenEvent<DetectedOutput>("audio://output", ({ payload }) => {
      if (alive) setDetectedOutput(payload);
    });
    return () => {
      alive = false;
      void stop.then((unlisten) => unlisten());
    };
  }, []);

  useEffect(() => {
    if (!voice?.tts_model) return;
    let alive = true;
    void invoke<VoiceGroupView[]>("voice_groups", { modelId: voice.tts_model }).then(
      (list) => {
        if (alive) setGroups(list);
      },
      () => {
        if (alive) setGroups(voice.voice_groups ?? []);
      },
    );
    return () => {
      alive = false;
    };
  }, [voice?.tts_model, voice?.voice_groups]);

  const reloadVoice = async (): Promise<VoiceModelsView | null> => {
    try {
      const next = await invoke<VoiceModelsView>("voice_models_get");
      setVoice(next);
      setGroups(next.voice_groups ?? []);
      writeCachedVoiceModels(next);
      return next;
    } catch (error) {
      setError(String(error));
      return null;
    }
  };

  const saveListen = async (next: ListenStyle): Promise<void> => {
    setListen(next);
    if (!brain) return;
    try {
      await invoke("brain_save", brainSaveArgs(brain, { listen: next }));
      const updated = { ...brain, listen: next };
      setBrain(updated);
      writeCachedBrainSettings(updated);
      markSaved();
    } catch (error) {
      setError(String(error));
    }
  };

  const saveVoiceModels = async (patch: Partial<Pick<VoiceModelsView, "stt_model" | "stt_clean" | "tts_model" | "tts_voice">>): Promise<void> => {
    if (!voice) return;
    const next = { ...voice, ...patch };
    try {
      await invoke("voice_models_set", {
        sttModel: next.stt_model,
        sttClean: next.stt_clean,
        ttsModel: next.tts_model,
        ttsVoice: next.tts_voice,
      });
      await reloadVoice();
      markSaved();
    } catch (error) {
      setError(String(error));
    }
  };

  const changeSource = async (kind: "stt" | "tts", next: "builtin" | "user"): Promise<void> => {
    if (kind === "stt") setSttAdd(next === "user");
    else setTtsAdd(next === "user");
    if (next === "user" || !voice) return;
    const list = models.filter((model) => model.kind === kind && model.source === "builtin");
    const activeId = kind === "stt" ? voice.stt_model : voice.tts_model;
    const active = list.find((model) => model.id === activeId);
    if (active) return;
    const installed = list.find((model) => model.state === "downloaded" || model.state === "in_use");
    const fallback = installed?.id ?? (kind === "stt" ? "stt" : "tts");
    if (kind === "stt") await saveVoiceModels({ stt_model: fallback });
    else await saveVoiceModels({ tts_model: fallback });
  };

  const pickFile = async (kind: "stt" | "tts"): Promise<void> => {
    const added = await chooseFile(kind);
    if (!added) return;
    await activateModel(added.id);
    await reloadVoice();
    markSaved();
  };

  const changeActiveModel = async (command: "use" | "remove", id: string): Promise<void> => {
    if (command === "use") {
      await activateModel(id);
      await reloadVoice();
    } else {
      await remove(id);
      await reloadVoice();
    }
    markSaved();
  };

  const saveDictation = async (language: string, dictionary: string): Promise<void> => {
    try {
      const next = await invoke<DictationView>("dictation_save", { language, dictionary: parseDictionary(dictionary) });
      applyDictation(next);
      markSaved();
    } catch (error) {
      setError(String(error));
    }
  };

  const clearLearned = async (): Promise<void> => {
    try {
      applyDictation(await invoke<DictationView>("dictation_clear_learned"));
      markSaved();
    } catch (error) {
      setError(String(error));
    }
  };

  const saveOutput = async (next: string): Promise<void> => {
    if (!brain) return;
    try {
      await invoke("brain_save", brainSaveArgs(brain, { audioOutput: next }));
      const updated = { ...brain, audio_output: next };
      setBrain(updated);
      writeCachedBrainSettings(updated);
      markSaved();
    } catch (error) {
      setError(String(error));
    }
  };

  const runWakeTest = async (): Promise<void> => {
    if (wakeTesting) return;
    setWakeTesting(true);
    setWakeResult(null);
    try {
      setWakeResult(await invoke<WakeTestResult>("wake_word_test"));
    } catch (error) {
      setError(String(error));
    } finally {
      setWakeTesting(false);
    }
  };

  const live = brain?.brain_kind === "gemini_live";
  const ordered = sortModels(models);
  const sttRows = ordered.filter((model) => model.kind === "stt" && model.source === "builtin");
  const ttsRows = ordered.filter((model) => model.kind === "tts" && model.source === "builtin");
  const activeStt = models.find((model) => model.id === voice?.stt_model);
  const activeTts = models.find((model) => model.id === voice?.tts_model);
  const sttSource = sttAdd || activeStt?.source === "user" ? "user" : "builtin";
  const ttsSource = ttsAdd || activeTts?.source === "user" ? "user" : "builtin";
  const activeTtsName = activeTts ? modelName(activeTts.id, activeTts.title.split(" — ")[0] ?? activeTts.title) : "";
  const activeUserStt = models.find((model) => model.id === voice?.stt_model && model.source === "user");
  const activeUserTts = models.find((model) => model.id === voice?.tts_model && model.source === "user");
  const audioOutputSettingValue = audioOutputSetting(brain?.audio_output);
  const modelErrorInfo = modelError ? plainError(modelError, "Couldn't load the models. Try again.") : null;

  return (
    <>
      <div className="ink-page-head">
        <h2>Voice</h2>
        <p>How Charlie hears you and how it sounds. Models run on this PC.</p>
      </div>
      {modelErrorInfo && (
        <Group>
          <Note tone="warn" detail={modelErrorInfo.detail}>{modelErrorInfo.text}</Note>
        </Group>
      )}
      <Group title="Listening">
        <Segmented label="Listening style" value={listen} options={LISTEN_OPTIONS} onChange={(next) => void saveListen(next as ListenStyle)} wide />
        <Row label="Follow-up window">
          <span className="ink-pill">15 s</span>
        </Row>
        <Buttons label="Test wake word">
          <Button disabled={wakeTesting} onClick={() => void runWakeTest()}>{wakeTesting ? "Listening…" : "Test wake word"}</Button>
        </Buttons>
        {wakeResult && (
          <Note tone={wakeResult.matched ? undefined : "warn"}>
            {`${wakeResult.matched ? "Matched" : "No match"}${wakeResult.heard ? ` — "${wakeResult.heard}"` : ""}`}
          </Note>
        )}
        <Note>Holding Ctrl+Alt talks in all three.</Note>
        <Note>{listenLineFor(listen, live)}</Note>
      </Group>
      <Group title="Speech to text" dim={live} note={live ? "Gemini Live uses its own voice" : undefined}>
        <Segmented label="Source" hint={voiceSourceHint(sttSource)} value={sttSource} options={VOICE_SOURCE_OPTIONS} onChange={(next) => void changeSource("stt", next as "builtin" | "user")} />
        {sttSource === "builtin" && <Toggle label="Tidy my words" hint="Removes um, uh and repeated words" checked={Boolean(voice?.stt_clean)} onChange={(checked) => void saveVoiceModels({ stt_clean: checked })} />}
        {sttSource === "builtin" && !loaded && <Note>Loading models…</Note>}
        {sttSource === "builtin" && loaded && sttRows.length === 0 && <Note>No models found.</Note>}
        {sttSource === "builtin" &&
          sttRows.map((model) => (
            <ModelRow
              key={model.id}
              model={model}
              onDownload={(id) => void download(id)}
              onStop={(id) => void stop(id)}
              onUse={(id) => void changeActiveModel("use", id)}
              onRemove={(id) => void changeActiveModel("remove", id)}
            />
          ))}
        {sttSource === "user" && (
          <>
            <Buttons label="Model file" hint={activeUserStt?.title ?? "No model file added yet"}>
              <Button onClick={() => void pickFile("stt")}>Choose file</Button>
            </Buttons>
            <Note tone="warn">Added by you, not checked by Charlie.</Note>
          </>
        )}
      </Group>
      <Group title="Voice" dim={live} note={live ? "Gemini Live uses its own voice" : undefined}>
        <Segmented label="Source" hint={voiceSourceHint(ttsSource)} value={ttsSource} options={VOICE_SOURCE_OPTIONS} onChange={(next) => void changeSource("tts", next as "builtin" | "user")} />
        {ttsSource === "builtin" && voice && (
          <VoicePicker
            modelName={activeTtsName}
            groups={groups}
            value={voice.tts_voice}
            onChange={(voiceId) => void saveVoiceModels({ tts_voice: voiceId })}
          />
        )}
        {ttsSource === "builtin" && !loaded && <Note>Loading models…</Note>}
        {ttsSource === "builtin" && loaded && ttsRows.length === 0 && <Note>No models found.</Note>}
        {ttsSource === "builtin" &&
          ttsRows.map((model) => (
            <ModelRow
              key={model.id}
              model={model}
              onDownload={(id) => void download(id)}
              onStop={(id) => void stop(id)}
              onUse={(id) => void changeActiveModel("use", id)}
              onRemove={(id) => void changeActiveModel("remove", id)}
              onPlaySample={(id) => void playSample(id)}
            />
          ))}
        {ttsSource === "user" && (
          <>
            <Buttons label="Model file" hint={activeUserTts?.title ?? "No model file added yet"}>
              <Button onClick={() => void pickFile("tts")}>Choose file</Button>
            </Buttons>
            <Note tone="warn">Added by you, not checked by Charlie.</Note>
          </>
        )}
      </Group>
      <Group title="Audio output">
        <AudioOutputControl value={audioOutputSettingValue} detected={detectedOutput} onChange={(next) => void saveOutput(next)} />
      </Group>
      <Group title="Dictation">
        <Select
          label="Language"
          hint="Hold Ctrl+Win to dictate anywhere"
          value={dictation?.language ?? "auto"}
          options={DICTATION_LANGUAGES}
          onChange={(next) => void saveDictation(next, dictText)}
        />
        <Buttons label="Word fixes" hint="Teach Charlie names it gets wrong, like charly to Charlie">
          <Button onClick={() => setEditingDict((current) => !current)}>{editingDict ? "Done" : "Edit"}</Button>
        </Buttons>
        {editingDict && (
          <Row label="Word list" hint="One replacement per line: heard = written" wide start>
            <textarea
              className="ink-input"
              aria-label="Word fixes"
              style={{ width: "100%", height: 84, padding: "8px 12px", lineHeight: 1.45, resize: "vertical" }}
              value={dictText}
              onChange={(event) => setDictText(event.target.value)}
              onBlur={() => void saveDictation(dictation?.language ?? "auto", dictText)}
            />
          </Row>
        )}
        <Buttons label="Fixes Charlie learned" hint={`${dictation?.learned.length ?? 0} so far`}>
          <Button disabled={!dictation || dictation.learned.length === 0} onClick={() => void clearLearned()}>Clear</Button>
        </Buttons>
      </Group>
    </>
  );
}

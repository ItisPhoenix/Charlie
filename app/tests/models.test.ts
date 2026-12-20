import { readFileSync } from "node:fs";
import path from "node:path";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ModelRow } from "../src/settings/ink/ModelRow";
import { VoicePicker } from "../src/settings/ink/VoicePicker";
import { MODEL_META, flatVoices, formatBytes, modelRowView, oneVoiceLine, removeQuestion, resolveVoice, sortModels, type ModelView } from "../src/settings/ink/models";

const appRoot = path.resolve(import.meta.dirname, "..");
const read = (relative: string): string => readFileSync(path.join(appRoot, relative), "utf8");
const MB = 1024 * 1024;

function model(id: string, kind: string, state: string, options: Partial<ModelView> = {}): ModelView {
  return {
    id,
    kind,
    title: `${id} title`,
    description: "A model description.",
    size: 765 * MB,
    languages: "English",
    speed: "Fast",
    quality: "Best",
    license: "MIT",
    license_note: "",
    source: "builtin",
    source_label: "Built-in",
    note: "",
    needed: false,
    state,
    pct: null,
    voices: [],
    ...options,
  };
}

const noop = () => undefined;

describe("model rows", () => {
  it("model_row_state_machine", () => {
    const ready = model("stt-parakeet-v2", "stt", "not_downloaded", { size: 631 * MB });
    expect(formatBytes(631 * MB)).toBe("631 MB");
    expect(modelRowView(ready)).toMatchObject({ rowState: "download", sizeLabel: "631 MB", percent: 0, canRemove: false, installed: false });
    const downloading = model("stt-parakeet-v2", "stt", "downloading", { pct: 37, size: 631 * MB });
    expect(modelRowView(downloading)).toMatchObject({ rowState: "downloading", percent: 37, installed: false });
    const downloaded = model("tts-kokoro", "tts", "downloaded", { size: 94 * MB });
    expect(modelRowView(downloaded)).toMatchObject({ rowState: "use", canRemove: true, installed: true, inUse: false });
    const active = model("stt", "stt", "in_use", { size: 765 * MB });
    const activeRow = modelRowView(active);
    expect(activeRow).toMatchObject({ rowState: "in_use", inUse: true, canRemove: false, installed: true });
    expect(activeRow.facts.map((fact) => fact.key)).toEqual(["Size", "Languages", "Speed", "Accuracy", "Licence", "Saved"]);
    expect(activeRow.facts.find((fact) => fact.key === "Saved")?.value).toBe("On this PC");
    expect(modelRowView(model("tts", "tts", "in_use")).facts.map((fact) => fact.key)).toContain("Sound");
    expect(modelRowView(downloading).facts.find((fact) => fact.key === "Saved")?.value).toBe("Not yet");

    const downloadMarkup = renderToStaticMarkup(createElement(ModelRow, { model: ready, onDownload: noop, onStop: noop, onUse: noop, onRemove: noop }));
    expect(downloadMarkup).toContain("Download");
    expect(downloadMarkup).toContain("631 MB");
    expect(downloadMarkup).toContain("Details");
    const downloadingMarkup = renderToStaticMarkup(createElement(ModelRow, { model: downloading, onDownload: noop, onStop: noop, onUse: noop, onRemove: noop }));
    expect(downloadingMarkup).toContain("role=\"progressbar\"");
    expect(downloadingMarkup).toContain("37%");
    expect(downloadingMarkup).toContain("Stop the download");
    const useMarkup = renderToStaticMarkup(createElement(ModelRow, { model: downloaded, onDownload: noop, onStop: noop, onUse: noop, onRemove: noop }));
    expect(useMarkup).toContain(">Use</button>");
    expect(useMarkup).toContain("Remove Kokoro 82M");
    const activeMarkup = renderToStaticMarkup(createElement(ModelRow, { model: active, onDownload: noop, onStop: noop, onUse: noop, onRemove: noop }));
    expect(activeMarkup).toContain("In use");
    expect(activeMarkup).not.toContain("ink-model-bin");
  });

  it("needed_models_have_no_bin", () => {
    for (const id of ["silero-vad", "wake", "laya"]) {
      expect(MODEL_META[id], id).toBeTruthy();
      const installed = model(id, id === "laya" ? "click" : id === "wake" || id === "silero-vad" ? "listen" : "tts", "in_use", { needed: true, size: 2 * MB });
      const row = modelRowView(installed);
      expect(row.rowState, id).toBe("ready");
      expect(row.canRemove, id).toBe(false);
      const markup = renderToStaticMarkup(createElement(ModelRow, { model: installed, onDownload: noop, onStop: noop, onUse: noop, onRemove: noop }));
      expect(markup, id).toContain("Ready");
      expect(markup, id).not.toContain("ink-model-bin");
      expect(markup, id).not.toContain(">Use</button>");
    }
    const optional = model("icons", "click", "downloaded", { size: 12 * MB });
    const optionalRow = modelRowView(optional);
    expect(optionalRow.rowState).toBe("ready");
    expect(optionalRow.canRemove).toBe(true);
    const markup = renderToStaticMarkup(createElement(ModelRow, { model: optional, onDownload: noop, onStop: noop, onUse: noop, onRemove: noop }));
    expect(markup).toContain("ink-model-bin");
    const missing = model("silero-vad", "listen", "not_downloaded", { needed: true, size: 2 * MB });
    expect(modelRowView(missing).rowState).toBe("download");
  });

  it("remove_asks_first", () => {
    expect(removeQuestion("Kokoro 82M")).toBe("Remove Kokoro 82M? You can download it again later.");
    const source = read("src/settings/ink/ModelRow.tsx");
    expect(source).toContain("removeQuestion(row.name)");
    expect(source).toContain("setConfirming(true)");
    expect(source).toContain('role="alertdialog"');
    expect(source).toContain("removeQuestion(row.name)");
    expect(source).toMatch(/onClick=\{\(\) => setConfirming\(true\)\}/);
    expect(source).not.toMatch(/className="ink-model-bin"[^>]*onClick=\{\(\) => onRemove/);
    expect(source).toMatch(/onRemove\(model\.id\)/);
    expect(read("src/settings/ink/models.ts")).toContain("You can download it again later.");
    const markup = renderToStaticMarkup(createElement(ModelRow, { model: model("tts-kokoro", "tts", "downloaded"), onDownload: noop, onStop: noop, onUse: noop, onRemove: noop }));
    expect(markup).toContain('aria-label="Remove Kokoro 82M"');
    expect(markup).not.toContain("You can download it again later.");
  });
});

describe("voices", () => {
  const groups = [
    { name: "Women", language: "multi", language_name: "31 languages", voices: [{ id: "F1", name: "Female 1", language: "multi", language_name: "31 languages" }, { id: "F2", name: "Female 2", language: "multi", language_name: "31 languages" }] },
    { name: "Men", language: "multi", language_name: "31 languages", voices: [{ id: "M1", name: "Male 1", language: "multi", language_name: "31 languages" }] },
  ];

  it("voice_list_read_from_model", () => {
    expect(flatVoices(groups).map((voice) => voice.name)).toEqual(["Female 1", "Female 2", "Male 1"]);
    expect(resolveVoice(groups, "M1")).toBe("M1");
    expect(resolveVoice(groups, "missing")).toBe("F1");
    const markup = renderToStaticMarkup(createElement(VoicePicker, { modelName: "Supertonic 3", groups, value: "M1", onChange: noop }));
    expect(markup).toContain("3 voices in Supertonic 3");
    expect(markup).toContain("Male 1");
    expect(markup).toContain("ink-voice-trigger");
    const other = [{ name: "Custom group", language: "en", language_name: "English", voices: [{ id: "x", name: "Model voice X", language: "en", language_name: "English" }, { id: "y", name: "Model voice Y", language: "en", language_name: "English" }] }];
    const otherMarkup = renderToStaticMarkup(createElement(VoicePicker, { modelName: "User voice", groups: other, value: "x", onChange: noop }));
    expect(otherMarkup).toContain("Model voice X");
    const pickerSource = read("src/settings/ink/VoicePicker.tsx");
    expect(pickerSource).toContain("{group.name}");
    expect(pickerSource).toContain("groups.map");
    expect(modelsSource()).not.toMatch(/Female 5|af_heart|F1.*F2/);
    expect(pickerSource).toContain("onChange(voice.id)");
    expect(read("src/settings/pages/VoicePage.tsx")).toContain('invoke<VoiceGroupView[]>("voice_groups", { modelId: voice.tts_model })');
    expect(pickerSource).not.toMatch(/const (voices|VOICES) = \[/);
  });

  it("one_voice_model_hides_picker", () => {
    expect(oneVoiceLine("Piper Amy")).toBe("Piper Amy has one voice, so there is nothing to pick.");
    const single = [{ name: "", language: "en", language_name: "English", voices: [{ id: "amy", name: "Amy", language: "en", language_name: "English" }] }];
    const singleMarkup = renderToStaticMarkup(createElement(VoicePicker, { modelName: "Piper Amy", groups: single, value: "amy", onChange: noop }));
    expect(singleMarkup).toContain("Piper Amy has one voice, so there is nothing to pick.");
    expect(singleMarkup).not.toContain("ink-voice-trigger");
    const emptyMarkup = renderToStaticMarkup(createElement(VoicePicker, { modelName: "Piper Amy", groups: [], value: "", onChange: noop }));
    expect(emptyMarkup).toBe("");
    expect(read("src/settings/ink/VoicePicker.tsx")).toContain("if (voices.length === 1) return <Note>{oneVoiceLine(modelName)}</Note>");
  });

  it("voice_remembered_per_model", () => {
    const voicePage = read("src/settings/pages/VoicePage.tsx");
    expect(voicePage).toContain('invoke("voice_models_set"');
    expect(voicePage).toContain("ttsVoice: next.tts_voice");
    expect(voicePage).toContain("saveVoiceModels({ tts_voice: voiceId })");
    expect(voicePage).toContain("reloadVoice");
    const rust = read("src-tauri/src/voice_models.rs");
    expect(rust).toContain("voice_by_model");
    expect(rust).toContain("remembered_voice");
    expect(rust).toContain("fn voice_remembered_per_model()");
  });

  it("sorted_models_keep_catalogue_order", () => {
    const ordered = sortModels([model("tts-piper-amy", "tts", "not_downloaded"), model("stt", "stt", "in_use"), model("tts-kokoro", "tts", "downloaded"), model("silero-vad", "listen", "in_use")]);
    expect(ordered.map((item) => item.id)).toEqual(["stt", "tts-kokoro", "tts-piper-amy", "silero-vad"]);
  });
});

function modelsSource(): string {
  return read("src/settings/ink/models.ts");
}

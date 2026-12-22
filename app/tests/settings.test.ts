import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { endpointUrlVisible } from "../src/settings/brainUrl";
import { AudioOutputControl } from "../src/settings/AudioOutputControl";
import {
  withCurrent,
  AUDIO_OUTPUT_OPTIONS,
  CLI_APP_OPTIONS,
  CLOSED_STYLE_OPTIONS,
  CONTROL_MODE_OPTIONS,
  LISTEN_OPTIONS,
  LIVE_SCREEN_OPTIONS,
  LIVE_SENSITIVITY_OPTIONS,
  LIVE_SILENCE_OPTIONS,
  LOCAL_APPS,
  PAGES,
  PLACE_OPTIONS,
  THEME_OPTIONS,
  VOICE_SOURCE_OPTIONS,
  audioOutputNote,
  audioOutputSetting,
  backupToSave,
  brainEndpointKind,
  savedBackup,
  brainProvider,
  controlModeNote,
  formatLatency,
  HINDSIGHT_BUDGET_OPTIONS,
  HINDSIGHT_MEMORY_MODE_OPTIONS,
  isCliProviderId,
  joinTags,
  listenLineFor,
  savedKeyPlaceholder,
  splitTags,
  tryCopy,
  voiceSourceHint,
} from "../src/settings/settingsModel";

const appRoot = path.resolve(import.meta.dirname, "..");
const read = (relative: string): string => readFileSync(path.join(appRoot, relative), "utf8");
const sourceDir = (relative: string, ext = ".tsx"): string =>
  readdirSync(path.join(appRoot, relative))
    .filter((name) => name.endsWith(ext))
    .map((name) => read(`${relative}/${name}`))
    .join("\n");

const brainForm = read("src/settings/ink/BrainForm.tsx");
const brainApi = read("src/settings/brainApi.ts");
const voicePage = read("src/settings/pages/VoicePage.tsx");
const audioOutputControl = read("src/settings/AudioOutputControl.tsx");
const controlPage = read("src/settings/pages/ControlPage.tsx");
const islandPage = read("src/settings/pages/IslandPage.tsx");
const downloadsPage = read("src/settings/pages/DownloadsPage.tsx");
const shortcutsPage = read("src/settings/pages/ShortcutsPage.tsx");
const connectionsPage = read("src/settings/pages/ConnectionsPage.tsx");
const advancedPage = read("src/settings/pages/AdvancedPage.tsx");
const diagnosticsPage = read("src/settings/pages/DiagnosticsPage.tsx");
const aboutPage = read("src/settings/pages/AboutPage.tsx");
const settingsShell = read("src/settings/Settings.tsx");
const modelRowSource = read("src/settings/ink/ModelRow.tsx");
const onboardingSource = read("src/onboarding/Onboarding.tsx");
const onboardingCss = read("src/onboarding/onboarding.css");
const settingsCss = read("src/settings/settings.css");
const inkCss = read("src/settings/ink/ink.css");
const themeCss = read("src/ui/theme.css");
const inkTokens = read("src/ui/ink-tokens.css");
const pagesSource = sourceDir("src/settings/pages");
const inkSource = sourceDir("src/settings/ink");
const onboardingDir = path.join(appRoot, "src/onboarding");
const onboardingFiles = readdirSync(onboardingDir)
  .filter((name) => /\.(tsx|css)$/.test(name))
  .map((name) => read(`src/onboarding/${name}`))
  .join("\n");

describe("brain kind settings", () => {
  it("settings_has_no_mode_switch", () => {
    expect(brainForm).not.toContain('aria-label="Mode"');
    expect(brainForm).not.toContain("setMode(");
    expect(brainForm).not.toContain("brainKind: BrainKind");
    expect(brainForm).toContain("On this PC");
    expect(brainForm).toContain("Online");
    expect(brainForm).toContain("Sign-in apps");
    expect(brainForm).toContain('"Backup brain" : "Classic"');
    // The top Live | Classic switch is the brain itself, not a view tab: choosing Classic turns Live off.
    expect(brainForm).not.toContain('charlie.settings.brainSection');
    expect(brainForm).toContain('value={liveOn ? "live" : "classic"}');
    expect(brainForm).toContain('onChange={(next) => setLive(next === "live")}');
    expect(brainForm).toContain('cli_models');
    expect(settingsShell).toContain('charlie.settings.page');
    expect(islandPage).toContain('label="Ambient mode"');
    expect(brainForm).toContain('label="Source"');
    expect(brainForm).not.toContain("Coding apps as the brain");
    expect(brainForm).not.toContain("Codex and Claude Code are in Advanced.");
    expect(brainForm).toMatch(/brainKind:\s*nextKind/);
    expect(brainForm).toMatch(/invoke\("brain_save"/);
    expect(brainForm).toContain("brain_kind");
    expect(brainForm).not.toMatch(/invoke\("brain_save",\s*\{[^}]*\bmode\b/);
    expect(brainForm).not.toMatch(/const payload = \{[^}]*\bmode\b/);
    expect(endpointUrlVisible("cloud", "compatible")).toBe(true);
    expect(endpointUrlVisible("local", "compatible")).toBe(true);
    expect(endpointUrlVisible("gemini_live", "compatible")).toBe(false);
    expect(endpointUrlVisible("cli", "codex")).toBe(false);
    expect(onboardingSource).toContain("BrainForm");
    expect(onboardingSource).toContain('variant="welcome"');
    expect(onboardingSource).not.toMatch(/view\.mode\b/);
  });

  it("brain_choice_sets_brain_kind", () => {
    expect(LOCAL_APPS.map((option) => option.label)).toEqual(["LM Studio", "Ollama", "Other"]);
    expect(brainForm).not.toContain("BRAIN_OPTIONS");
    expect(brainForm).toContain("sourceOptions");
    expect(brainForm).toContain("savedKeyPlaceholder");
    expect(brainForm).not.toContain("3f9a");
    expect(brainForm).not.toContain("a71c");
    expect(savedKeyPlaceholder("xyz")).toBe("•••xyz");
    expect(withCurrent([{ value: "a", label: "a" }], "old").map((option) => option.value)).toEqual(["old", "a"]);
    expect(withCurrent([{ value: "a", label: "a" }], "a")).toHaveLength(1);
    expect(savedKeyPlaceholder(null)).toBe("•••");
    expect(savedKeyPlaceholder(undefined)).toBe("•••");
    expect(brainApi).toMatch(/brainKind:\s*view\.brain_kind/);
  });

  it("live model picker is fetched and can be refreshed", () => {
    expect(brainForm).toContain("const fetchLiveModels");
    expect(brainForm).toMatch(/invoke<string\[\]>\("live_models", \{ baseUrl: GEMINI_OPENAI_URL, key: cleanKey \|\| null \}\)/);
    expect(brainForm).toContain("setLiveModels(list)");
    expect(brainForm).toMatch(/<Row label="Model">[\s\S]*?<Select bare label="Model" value=\{liveModel\} options=\{liveOptions\}/);
    expect(brainForm).toContain('aria-label="Refresh the model list"');
    expect(brainForm).toContain("fetchLiveModels()");
  });

  it("live_group_maps_to_settings", () => {
    expect(LIVE_SILENCE_OPTIONS.map((option) => [option.label, option.value])).toEqual([["Short", "350"], ["Normal", "700"], ["Long", "1000"]]);
    expect(LIVE_SENSITIVITY_OPTIONS.map((option) => [option.label, option.value])).toEqual([["Normal", "low"], ["Sensitive", "high"]]);
    expect(LIVE_SCREEN_OPTIONS.map((option) => [option.label, option.value])).toEqual([["When it changes", "frames"], ["Only when I ask", "on_ask"], ["Never", "off"]]);
    for (const field of ["liveSilenceMs", "liveSensitivity", "liveScreen", "liveVoice", "backupBrain"]) {
      expect(brainForm).toContain(field);
    }
    expect(brainForm).not.toContain("liveLanguage");
    expect(brainForm).not.toContain('label="Language"');
    expect(brainApi).not.toContain("liveLanguage");
    expect(brainForm).toContain('"Backup brain" : "Classic"');
    // The top Live | Classic switch is the brain itself, not a view tab: choosing Classic turns Live off.
    expect(brainForm).not.toContain('charlie.settings.brainSection');
    expect(brainForm).toContain('value={liveOn ? "live" : "classic"}');
    expect(brainForm).toContain('onChange={(next) => setLive(next === "live")}');
    expect(brainForm).toContain('cli_models');
    expect(settingsShell).toContain('charlie.settings.page');
    expect(islandPage).toContain('label="Ambient mode"');
    expect(brainForm).toContain("LIVE_PROVIDERS");
    expect(brainForm).not.toContain("Codex and Claude Code are in Advanced.");
    expect(brainForm).not.toContain("Coding apps as the brain");
  });

  it("gemini_live_backup_reuses_classic_fields_and_cli_provider", () => {
    expect(brainProvider("gemini_live", "cli", "claude")).toBe("claude");
    expect(brainProvider("gemini_live", "cli", "codex")).toBe("codex");
    expect(brainProvider("gemini_live", "cli", "antigravity")).toBe("antigravity");
    expect(brainProvider("gemini_live", "cloud", "claude")).toBe("compatible");
    expect(brainProvider("gemini_live", "local", "claude")).toBe("compatible");
    expect(brainProvider("gemini_live", null, "claude")).toBe("compatible");
    expect(brainProvider("cli", null, "claude")).toBe("claude");
    expect(brainForm).toMatch(/provider:\s*brainProvider\(effectiveKind, effectiveBackup, cliProvider\)/);
    expect(brainForm).toMatch(/textKind === "local"/);
    expect(brainForm).toMatch(/textKind === "cloud"/);
    expect(brainForm).toMatch(/textKind === "cli"/);
    expect(CLI_APP_OPTIONS.map((option) => [option.value, option.label])).toEqual([
      ["codex", "ChatGPT (Codex)"],
      ["claude", "Claude Code"],
      ["antigravity", "Antigravity"],
      ["grok", "Grok"],
      ["copilot", "GitHub Copilot"],
    ]);
    expect(isCliProviderId("copilot")).toBe(true);
    expect(isCliProviderId("unknown")).toBe(false);
    expect(brainForm).toContain("installedClis");
    expect(brainForm).not.toContain("not installed");
  });

  it("live_can_run_without_a_backup_brain", () => {
    // "none" is sent outright: leaving the field out keeps the earlier backup.
    expect(backupToSave(true, false, "cloud")).toBe("none");
    expect(backupToSave(true, true, "cloud")).toBe("cloud");
    expect(backupToSave(false, false, "local")).toBeNull();
    expect([savedBackup(null), savedBackup("none"), savedBackup("cli")]).toEqual([null, null, "cli"]);
    expect(brainProvider("gemini_live", "none", "claude")).toBe("compatible");
    expect(brainEndpointKind("gemini_live", "none")).toBe("gemini_live");
    expect(brainForm).toContain('...(liveOn ? [{ value: NO_BACKUP, label: "None" }] : [])');
  });

  it("gemini_live_backup_saves_endpoint_fields_without_touching_live", () => {
    expect(brainEndpointKind("gemini_live", "local")).toBe("local");
    expect(brainEndpointKind("gemini_live", "cloud")).toBe("cloud");
    expect(brainEndpointKind("gemini_live", "cli")).toBe("gemini_live");
    expect(brainEndpointKind("gemini_live", null)).toBe("gemini_live");
    expect(brainEndpointKind("cloud", "local")).toBe("cloud");
    expect(brainForm).toContain("brainEndpointKind(nextKind, nextBackup)");
    expect(brainForm).toMatch(/key: typedKey \|\| null/);
    expect(brainForm).toMatch(/liveKey: typedLive \|\| null/);
    expect(brainForm).toMatch(/providerId: next\.providerId/);
    expect(brainForm).toMatch(/live_models/);
    expect(brainForm).toMatch(/liveKey/);
  });

  it("pointer_model_group_saves_and_tests_keylessly", () => {
    expect(brainForm).not.toContain('title="Pointer model"');
    expect(advancedPage).toContain('title="Pointer model"');
    expect(advancedPage).toContain('placeholder="http://127.0.0.1:1234/v1"');
    expect(advancedPage).toContain('placeholder="google/gemma-4-e2b"');
    expect(advancedPage).toContain('invoke<Ping>("pointer_model_test"');
    expect(advancedPage).toContain("pointerUrl, pointerModel");
    expect(brainApi).toContain('pointerUrl: view.pointer_url ?? ""');
    expect(brainApi).toContain('pointerModel: view.pointer_model ?? ""');
  });
});

describe("control settings", () => {
  it("settings_lists_two_control_modes", () => {
    expect(CONTROL_MODE_OPTIONS.map((option) => option.label)).toEqual(["Hands on", "Background"]);
    expect(CONTROL_MODE_OPTIONS.map((option) => option.value)).toEqual(["drive", "background"]);
    expect(controlPage).not.toContain("Show the plan first");
    expect(controlPage).not.toContain("dry_run");
    expect(controlPage).not.toContain("Guide");
    expect(controlPage).not.toContain("Dry-run");
    expect(controlPage).not.toContain("Drive");
    expect(controlModeNote("drive")).toBe("Charlie moves your mouse and types. Touch the mouse to pause it, press Esc to stop.");
    expect(controlModeNote("background")).toBe("Charlie works in the background, so you can keep using your PC.");
  });

  it("control_page_saves_mode_without_plan_or_confirm_fields", () => {
    expect(controlPage).not.toMatch(/dryRun|dry_run|confirmSend|confirm_send|confirmDelete|confirmPay|confirmShell/);
    expect(controlPage).toContain('invoke<BehaviorView>("behavior_save"');
    expect(controlPage).toMatch(/mode:\s*next\.mode/);
    expect(controlPage).toMatch(/judgeEnabled:/);
  });

  it("lists what is never allowed instead of asking", () => {
    expect(controlPage).toContain('title="Never allowed"');
    expect(controlPage).not.toContain('label="Sending messages"');
  });
});

describe("listening style settings", () => {
  it("voice_page_saves_listening_style_with_brain_settings_preserved", () => {
    expect(LISTEN_OPTIONS.map((option) => option.label)).toEqual(["Hold key only", "Wake word", "Always listening"]);
    expect(voicePage).toContain('label="Listening style"');
    expect(voicePage).toMatch(/invoke\("brain_save", brainSaveArgs\(brain, \{ listen: next \}\)\)/);
    for (const field of ["baseUrl: view.base_url", "model: view.model", "brainKind: view.brain_kind", "liveModel: view.live_model", "provider: view.provider", "cliModel: view.cli_model"]) {
      expect(brainApi).toContain(field);
    }
    expect(listenLineFor("hold", false)).toBe("Charlie hears nothing until you hold Ctrl+Alt.");
    expect(listenLineFor("wake", false)).toBe('Charlie waits for "Hey Charlie". Your voice stays on this PC.');
    expect(listenLineFor("wake", true)).toBe('Charlie waits for "Hey Charlie" on this PC. Only then does your voice go to Gemini.');
    expect(listenLineFor("always", false)).toBe("Charlie listens all the time. Your voice stays on this PC.");
    expect(listenLineFor("always", true)).toBe("Your voice and screen go to Gemini while this is on.");
  });

  it("gemini_live_has_wait_hearing_and_screen_controls", () => {
    for (const label of ["Wait before answering", "Hearing", "Share my screen"]) {
      expect(brainForm).toContain(`label="${label}"`);
    }
    for (const option of ["Short", "Normal", "Long", "Sensitive", "When it changes", "Only when I ask", "Never"]) {
      expect(brainForm + read("src/settings/settingsModel.ts")).toContain(option);
    }
    expect(brainForm).toMatch(/liveSilenceMs/);
    expect(brainForm).toMatch(/liveSensitivity/);
    expect(brainForm).toMatch(/liveScreen/);
  });

  it("listening_controls_use_plain_language", () => {
    const listenBlock = JSON.stringify({ LISTEN_OPTIONS, LIVE_SILENCE_OPTIONS, LIVE_SENSITIVITY_OPTIONS, LIVE_SCREEN_OPTIONS });
    expect(listenBlock).not.toMatch(/\b(STT|TTS|VAD|endpoint|inference|Classic|Realtime|judge|ONNX)\b/i);
    expect(voicePage + brainForm).not.toMatch(/label="[^"]*\b(STT|TTS|VAD|endpoint|inference|Classic|Realtime|judge|ONNX)\b/i);
  });

  it("voice_source_has_two_options", () => {
    expect(VOICE_SOURCE_OPTIONS.map((option) => option.label)).toEqual(["Built-in", "Model you add"]);
    expect(VOICE_SOURCE_OPTIONS).toHaveLength(2);
    expect(voiceSourceHint("builtin")).toBe("Runs on this PC. Pick a model below.");
    expect(voiceSourceHint("user")).toBe("A model file you downloaded yourself.");
    expect(voicePage).toContain("Added by you, not checked by Charlie.");
  });

  it("voice_groups_dim_for_live", () => {
    expect(voicePage.match(/dim=\{live\}/g)?.length).toBe(2);
    expect(voicePage.match(/Gemini Live uses its own voice/g)?.length).toBeGreaterThanOrEqual(2);
    expect(voicePage).toContain('title="Speech to text"');
    expect(voicePage).toContain('title="Voice"');
  });

  it("play_through_maps_audio_output", () => {
    expect(AUDIO_OUTPUT_OPTIONS.map((option) => [option.label, option.value])).toEqual([["Auto", "auto"], ["Earphones", "earphones"], ["Speakers", "speakers"]]);
    expect(audioOutputControl).toContain('label="Play through"');
    expect(voicePage).toMatch(/brainSaveArgs\(brain, \{ audioOutput: next \}\)/);
    expect(voicePage).toContain('invoke<DetectedOutput>("audio_output_state")');
    expect(voicePage).toContain('listenEvent<DetectedOutput>("audio://output"');
    expect(audioOutputSetting(undefined)).toBe("auto");
    expect(audioOutputSetting(null)).toBe("auto");
    expect(audioOutputSetting("earphones")).toBe("earphones");
    expect(audioOutputSetting("speakers")).toBe("speakers");
    expect(audioOutputSetting("Earphones")).toBe("earphones");
    expect(audioOutputSetting("legacy")).toBe("auto");
    expect(audioOutputNote("auto", { kind: "earphones", name: "Headphones (Bluetooth)", bluetooth: true })).toBe("Auto · Earphones (Bluetooth)");
    expect(audioOutputNote("auto", { kind: "speakers", name: "Speakers (Realtek Audio)", bluetooth: false })).toBe("Auto · Speakers");
    expect(audioOutputNote("earphones", { kind: "speakers", name: "Speakers (Realtek Audio)", bluetooth: false })).toBeNull();
    const markup = renderToStaticMarkup(
      createElement(AudioOutputControl, {
        value: "auto",
        detected: { kind: "earphones", name: "Headphones (Bluetooth)", bluetooth: true },
        onChange: () => undefined,
      }),
    );
    expect(markup).toContain("Auto · Earphones (Bluetooth)");
    expect(markup).toMatch(/aria-checked="true"[^>]*>Auto</);
  });
});

describe("Ink settings pages", () => {
  it("format_latency_uses_ms_then_seconds", () => {
    expect(formatLatency(0)).toBe("0 ms");
    expect(formatLatency(840)).toBe("840 ms");
    expect(formatLatency(999)).toBe("999 ms");
    expect(formatLatency(1000)).toBe("1.0 s");
    expect(formatLatency(1200)).toBe("1.2 s");
    expect(formatLatency(1250)).toBe("1.3 s");
  });

  it("connections_page_has_three_groups_and_commands", () => {
    for (const title of ["Web search", "Hermes", "Hindsight memory"]) {
      expect(connectionsPage).toContain(`title="${title}"`);
    }
    for (const command of ['"tinyfish_save"', '"tinyfish_test"', '"tinyfish_status"', '"tinyfish_disconnect"', '"hermes_save"', '"hermes_test"', '"hermes_disconnect"', '"hindsight_connect"', '"hindsight_test"', '"hindsight_disconnect"', '"hindsight_status"']) {
      expect(connectionsPage).toContain(command);
    }
    expect(connectionsPage).toContain('label="TinyFish key"');
    expect(connectionsPage).toContain('label="Hand long tasks to Hermes"');
    expect(connectionsPage).toContain("savedKeyPlaceholder");
    expect(connectionsPage).toContain("StatusChip");
    expect(connectionsPage).toMatch(/hindsight_connect", \{ endpoint: hindsightEndpoint, bank: hindsightBank, key: hindsightKey \}/);
    expect(brainForm).toContain('invoke<Ping>("brain_ping"');
    expect(brainForm).toContain('invoke<Ping>("cli_ping"');
    expect(brainForm).toContain("StatusChip");
    expect(connectionsPage).toContain("ms: saved.ms");
    expect(connectionsPage).toContain("ms: saved.ms");
    expect(connectionsPage).toContain("ms: result.ms");
  });

  it("hindsight_connections_ui_has_shared_bank_choices_and_advanced", () => {
    for (const command of ['"hindsight_upload"', '"hindsight_remove_key"', '"hindsight_save_settings"']) {
      expect(connectionsPage).toContain(command);
    }
    expect(connectionsPage).toContain("Facts ${counts.facts}");
    expect(connectionsPage).toContain("Upload all");
    expect(connectionsPage).toContain("Facts + prefs only");
    expect(connectionsPage).toContain("Nothing");
    for (const label of ["Memory mode", "Auto retain", "Auto recall", "Sync recall", "Timeline sync", "Retain tags", "Recall tags", "Exclude tags", "Types", "Budget", "Max tokens", "Max items"]) {
      expect(connectionsPage).toContain(`label="${label}"`);
    }
    expect(HINDSIGHT_MEMORY_MODE_OPTIONS.map((option) => [option.value, option.label])).toEqual([
      ["hybrid", "Hybrid"],
      ["context", "Context"],
      ["tools", "Tools"],
    ]);
    expect(HINDSIGHT_BUDGET_OPTIONS.map((option) => [option.value, option.label])).toEqual([
      ["low", "Low"],
      ["mid", "Mid"],
      ["high", "High"],
    ]);
    expect(splitTags(" charlie, , team ")).toEqual(["charlie", "team"]);
    expect(joinTags(["charlie", "team"])).toBe("charlie, team");
  });

  it("settings_has_ten_pages_in_order", () => {
    expect(PAGES.map((page) => page.id)).toEqual(["brain", "voice", "control", "island", "downloads", "shortcuts", "connections", "advanced", "diagnostics", "about"]);
    expect(PAGES.map((page) => page.name)).toEqual(["Brain", "Voice", "Control", "Island", "Downloads", "Shortcuts", "Connections", "Advanced", "Diagnostics", "About"]);
    expect(PAGES.find((page) => page.id === "connections")?.line).toBe("Web search, Hermes and Hindsight memory.");
    expect(PAGES.find((page) => page.id === "advanced")?.line).toBe("");
    expect(PAGES.find((page) => page.id === "shortcuts")?.line).toBe("");
    expect(settingsShell).toContain("PAGES.map");
    for (const page of ["BrainPage", "VoicePage", "ControlPage", "IslandPage", "DownloadsPage", "ShortcutsPage", "ConnectionsPage", "AdvancedPage", "DiagnosticsPage", "AboutPage"]) {
      expect(settingsShell).toContain(page);
    }
    expect(read("src/settings/ink/Group.tsx")).toContain("ink-group");
    for (const control of ["Group", "Row", "Segmented", "Toggle", "Field", "Select", "Note", "Buttons", "Keys", "ModelRow", "VoicePicker", "Meter", "Dock"]) {
      expect(read(`src/settings/ink/${control}.tsx`)).toBeTruthy();
    }
  });

  it("page_strings_match_screens_md", () => {
    const pagesCopy = [brainForm, voicePage, audioOutputControl, controlPage, islandPage, downloadsPage, shortcutsPage, connectionsPage, advancedPage, diagnosticsPage, aboutPage, read("src/settings/settingsModel.ts"), read("src/settings/ink/models.ts"), modelRowSource, read("src/onboarding/Onboarding.tsx")].join("\n");
    const settingsCopy = [settingsShell, pagesCopy].join("\n");
    const expected = [
      "Which AI thinks and answers for Charlie.",
      "How Charlie hears you and how it sounds. Models run on this PC.",
      "How Charlie uses your mouse and keyboard.",
      "The notch, the island and where text shows.",
      "Other models Charlie runs on this PC.",
      "Web search, Hermes and Hindsight memory.",
      "Help when something is not working.",
      "Version, updates and the welcome tour.",
      "Holding Ctrl+Alt talks in all three.",
      "Tidy my words",
      "Removes um, uh and repeated words",
      "Choose file",
      "Added by you, not checked by Charlie.",
      "Notch, island, Settings and cursor chat",
      "Closed style",
      "Ambient mode",
      "Bigger player when music plays",
      "The soft tail behind Charlie's cursor",
      "The last 50, on this PC",
      "Search installed apps",
      "Speech and voice models are in Voice. Charlie is MIT, and each model keeps its own licence.",
      "Only counts are saved, never pictures of your screen.",
      "Copy them into a bug report",
      "Draws a box around every item Charlie can click",
      "Free and open source (MIT)",
      "Each update is checked before it installs",
      "See the first steps again",
      "Welcome to Charlie",
      "Pick a brain",
      "This is the same form as Settings, Brain. You can change it any time.",
      "Check your mic and screen",
      "Then pick how Charlie should listen.",
      "Try it once",
      "Ask about whatever is on your screen right now.",
      "A few extras",
      "All of these live in Settings too.",
      "Hold Ctrl+Win anywhere to dictate.",
      "Hermes and long tasks are in Settings, Connections.",
      "Skip for now",
      "Step {step + 1} of 4",
      "Fluid Speech Pro",
      "Parakeet TDT v2",
      "Whisper Large v3 Turbo",
      "Supertonic 3",
      "Kokoro 82M",
      "Supertonic 2",
      "Piper Amy",
      "Silero VAD",
      "Wake word",
      "Laya decision model",
      "Icon detector",
      "In use",
      "Ready",
      "Play a sample",
      "Details",
      "Hide",
      "Remove",
    ];
    for (const copy of expected) expect(settingsCopy, copy).toContain(copy);
    expect(tryCopy("wake").line).toBe('Say: "Hey Charlie, what is on my screen?"');
    expect(PLACE_OPTIONS.map((option) => option.label)).toEqual(["At the cursor", "In the notch"]);
  });

  it("brain_autosave_is_ready_before_slow_sign_in_checks", () => {
    // Toggling Live off right after opening Settings must save, not be reverted when the CLI probes finish.
    const ready = brainForm.indexOf("loaded.current = true;");
    expect(ready).toBeGreaterThan(-1);
    expect(brainForm.indexOf('"brain_cli_account"')).toBeGreaterThan(ready);
    expect(brainForm).not.toMatch(/await Promise\.all\(\s*CLI_APP_OPTIONS/);
  });

  it("pages_autosave_without_save_button", () => {
    for (const source of [brainForm, voicePage, controlPage, islandPage, connectionsPage, advancedPage, diagnosticsPage]) {
      expect(source).toContain("markSaved");
    }
    expect(brainForm).toContain("window.setTimeout");
    expect(brainForm).toMatch(/350/);
    expect(voicePage).toContain('invoke("voice_models_set"');
    expect(controlPage).toContain('invoke<BehaviorView>("behavior_save"');
    expect(islandPage).toContain('invoke("ui_prefs_save"');
    expect(connectionsPage).toContain("saveDelegate");
    expect(advancedPage).not.toContain("saveJudge");
    expect(advancedPage).not.toContain("saveDelegate");
    expect(advancedPage).not.toContain("Hand long tasks to Hermes");
    expect(advancedPage).not.toContain("Coding apps as the brain");
    expect(advancedPage).not.toContain('title="Click check"');
    expect(advancedPage).not.toContain('title="Routines"');
    expect(advancedPage).toContain('title="Pointer model"');
    expect(advancedPage).toContain('title="Startup"');
    expect(diagnosticsPage).toContain('invoke("ui_prefs_save"');
    expect(settingsShell).toContain("markSaved");
    expect(settingsShell).toMatch(/1500/);
    expect(settingsShell).toContain("Saved");
    expect(settingsShell).not.toMatch(/<Button[^>]*>\s*Save\s*</);
    for (const source of [brainForm, voicePage, controlPage, islandPage, downloadsPage, connectionsPage, advancedPage, diagnosticsPage, aboutPage, shortcutsPage]) {
      expect(source).not.toMatch(/>\s*Save\s*</);
      expect(source).not.toMatch(/label="Save"/);
    }
    expect(advancedPage).toContain("Test");
  });

  it("read_only_rows_are_sentences", () => {
    expect(read("src/settings/ink/Row.tsx")).toMatch(/ink-row-text/);
    expect(aboutPage).toContain("TextRow");
    expect(aboutPage).toMatch(/<TextRow label="Charlie" hint="Free and open source \(MIT\)"/);
    expect(aboutPage).toContain("Automatic updates");
    expect(aboutPage).toContain("Channel");
    expect(aboutPage).not.toContain("<Select");
    expect(read("src/island/views.ts")).toContain("Pin apps in Settings, Island.");
  });

  it("ui_strings_have_no_jargon", () => {
    const sourceList = [settingsShell, brainForm, brainApi, voicePage, audioOutputControl, controlPage, islandPage, downloadsPage, shortcutsPage, connectionsPage, advancedPage, diagnosticsPage, aboutPage, read("src/settings/settingsModel.ts"), modelRowSource, read("src/settings/ink/VoicePicker.tsx"), read("src/settings/ink/Note.tsx"), read("src/settings/ink/Buttons.tsx"), read("src/settings/ink/Row.tsx"), read("src/settings/ink/Field.tsx"), read("src/settings/ink/Segmented.tsx"), read("src/settings/ink/Toggle.tsx"), read("src/settings/ink/Keys.tsx"), read("src/settings/ink/Meter.tsx"), read("src/settings/ink/Dock.tsx"), onboardingSource];
    const copy = sourceList
      .map(visibleStrings)
      .join("\n")
      .split("\n")
      .filter((line) => !/^[a-z0-9_-]+$/.test(line.trim()))
      .join("\n")
      .replaceAll("Silero VAD", "")
      .replaceAll('"Classic"', "");
    expect(copy).not.toMatch(/\b(STT|TTS|VAD|endpoint|inference|Realtime|judge|ONNX)\b/i);
    const downloadsRust = readFileSync(path.join(appRoot, "src-tauri", "src", "downloads.rs"), "utf8");
    const catalog = downloadsRust.slice(downloadsRust.indexOf("const CATALOG"), downloadsRust.indexOf("pub(crate) fn catalog"));
    const displayFields = catalog
      .split(/\n/)
      .filter((line) => /^\s*(title|description|languages|speed|quality|license):/.test(line))
      .join("\n");
    expect(displayFields).not.toMatch(/\b(STT|TTS|VAD|endpoint|inference|Classic|Realtime|judge|ONNX)\b/i);
    const speechModel = readFileSync(path.join(appRoot, "src-tauri", "src", "voice", "speech_model.rs"), "utf8");
    expect(speechModel).not.toMatch(/USER_MODEL_NOTE.*(STT|TTS|VAD|endpoint|inference|Classic|Realtime|judge|ONNX)/);
  });

  it("hints_at_most_20_words", () => {
    const hints = collectHints();
    expect(hints.length).toBeGreaterThan(20);
    for (const hint of hints) {
      expect(hint.trim().split(/\s+/).filter(Boolean).length, hint).toBeLessThanOrEqual(20);
    }
  });

  it("hint_contrast_meets_aa", () => {
    expect(inkTokens).toContain("--ink-pFg2: #8a877f;");
    expect(inkTokens).toContain("--ink-colour-hintOnLight: #67635b;");
    expect(inkTokens).toMatch(/html\[data-theme="light"\][\s\S]*--ink-pFg2:\s*#67635b;/);
    expect(inkCss).toMatch(/\.ink-row-hint\s*\{[^}]*color:\s*var\(--ink-pFg2\)/);
    expect(inkCss).toMatch(/\.ink-note\s*\{[^}]*color:\s*var\(--ink-pFg\)/);
    expect(contrast("#8a877f", "#18181a")).toBeGreaterThanOrEqual(4.5);
    expect(contrast("#8a877f", "#202023")).toBeGreaterThanOrEqual(4.5);
    expect(contrast("#67635b", "#f6f3ec")).toBeGreaterThanOrEqual(4.5);
    expect(contrast("#1a1a1a", "#c4b5fd")).toBeGreaterThanOrEqual(4.5);
    expect(onboardingCss + settingsCss).toContain("var(--ink-pFg2)");
  });

  it("no_missing_page_links", () => {
    const pageNames = new Set(PAGES.map((page) => page.name));
    const copy = [pagesSource, inkSource, onboardingFiles, settingsShell, read("src/settings/settingsModel.ts"), audioOutputControl].join("\n");
    expect(pageNames.has("Connections")).toBe(true);
    expect(copy).not.toMatch(/Settings\s*(?:→|,)\s*Downloads/i);
    for (const match of copy.matchAll(/Settings\s*(?:→|,)\s*([A-Z][A-Za-z]+)/g)) {
      expect(pageNames.has(match[1] ?? ""), match[0]).toBe(true);
    }
    expect(onboardingSource).toContain("Hermes and long tasks are in Settings, Connections.");
  });

  it("version_read_from_app", () => {
    expect(aboutPage).toContain("getVersion");
    expect(settingsShell).toContain("getVersion");
    expect(aboutPage).not.toMatch(/0\.1\.0|0\.2\.0/);
    expect(settingsShell).not.toMatch(/0\.1\.0|0\.2\.0/);
    expect(aboutPage).not.toMatch(/Version\s+"?\d+\.\d+\.\d+/);
    expect(settingsShell).toContain("Charlie {version}");
  });
});

describe("island and advanced settings", () => {
  it("glass_notch_round_trips_and_styles_both_surfaces", () => {
    expect(islandPage).toContain("glassNotch");
    expect(islandPage).toContain('label="Glass"');
    const notch = read("src/notch/notch.ts");
    expect(notch).toContain('shape.dataset.surface = next.glassNotch ? "glass" : "solid"');
    expect(notch).toContain('surface: prefs.glassNotch ? "glass" : "solid"');
    expect(read("src/notch/notch.css")).toMatch(/\.notch\[data-surface="glass"\]\s*\{[^}]*--notch-fill:[^;]*var\(--ink-glassBg\)/);
    expect(read("src/island/island.css")).toMatch(/\.island\[data-surface="glass"\]\s*\{[^}]*--island-fill:[^;]*var\(--ink-glassBg\)/);
    expect(read("src/livepill/livepill.css")).toMatch(/\.livepill\[data-surface="glass"\] \.livepill-controls[\s\S]*backdrop-filter:\s*var\(--ink-glassBlur\)/);
    expect(read("src/preview/preview.css")).toMatch(/html\[data-glass="true"\] \.pv-settings-shell\s*\{[^}]*backdrop-filter:\s*var\(--ink-glassBlur\)/);
    expect(inkTokens).toContain("--ink-glassBg: rgba(22,22,28,.70);");
    expect(inkTokens).toContain("--ink-glassBorder: rgba(244,241,234,.22);");
    expect(inkTokens).toContain("--ink-glassHi: rgba(255,255,255,.16);");
    expect(inkTokens).toContain("--ink-glassBlur: blur(28px) saturate(160%);");
    expect(inkTokens).toMatch(/html\[data-theme="light"\][\s\S]*--ink-glassBg: rgba\(246,243,236,\.72\);/);
    expect(inkTokens).toMatch(/html\[data-theme="light"\][\s\S]*--ink-glassBorder: rgba\(26,26,26,\.14\);/);
    expect(themeCss).toContain("backdrop-filter: var(--ink-glassBlur);");
  });

  it("glass_light_keeps_body_and_muted_text_readable", () => {
    const paperGlass = composite([246, 243, 236], 0.72, "#14161f");
    expect(contrast("#1a1a1a", paperGlass)).toBeGreaterThanOrEqual(4.5);
    expect(contrast("#33302b", paperGlass)).toBeGreaterThanOrEqual(4.5);
    const graphiteGlass = composite([22, 22, 28], 0.70, "#ffffff");
    expect(contrast("#f4f1ea", graphiteGlass)).toBeGreaterThanOrEqual(4.5);
    expect(contrast("#dedad0", graphiteGlass)).toBeGreaterThanOrEqual(4.5);
  });

  it("settings_look_shows_closed_style_glass_and_bigger_player", () => {
    expect(CLOSED_STYLE_OPTIONS.map((option) => [option.value, option.label])).toEqual([
      ["clock", "Clock"],
      ["line", "Minimized line"],
    ]);
    const look = /<Group title="Look">([\s\S]*?)<\/Group>/.exec(islandPage)?.[1] ?? "";
    expect(look).not.toBe("");
    expect((look.match(/<(Segmented|Toggle)\b/g) ?? []).length).toBe(4);
    expect(look).toContain('label="Closed style"');
    expect(look).toContain("CLOSED_STYLE_OPTIONS");
    expect(look).toContain('label="Glass"');
    expect(look).toContain('label="Ambient mode"');
    expect(look).toContain('label="Bigger player when music plays"');
    expect(look).not.toContain("Minimized");
    expect(look).not.toContain("Expanded media player");
    expect(look).not.toContain("Theme");
    expect(islandPage).toContain('title="Theme"');
    expect(islandPage).not.toContain("prefs.minimized");
  });

  it("voice_sample_is_wired_from_settings_to_backend", () => {
    const useModels = read("src/settings/ink/useModels.ts");
    expect(useModels).toContain('invoke("voice_preview"');
    expect(useModels).toContain("playSample");
    expect(voicePage).toContain("onPlaySample");
    const lib = readFileSync(path.join(appRoot, "src-tauri", "src", "lib.rs"), "utf8");
    expect(lib).toContain("voice_preview::voice_preview");
  });

  it("place_labels_match_for_captions_and_chat", () => {
    expect(PLACE_OPTIONS.map((option) => option.label)).toEqual(["At the cursor", "In the notch"]);
    expect(islandPage).toMatch(/label="Captions"[^>]*options=\{PLACE_OPTIONS\}/);
    expect(islandPage).toMatch(/label="Chat"[^>]*options=\{PLACE_OPTIONS\}/);
    expect(islandPage).toContain('label="Show Charlie in recordings"');
    expect(islandPage).toContain("THEME_OPTIONS");
    expect(THEME_OPTIONS.map((option) => option.label)).toEqual(["Dark", "Light", "System"]);
    expect(themeCss + inkTokens).toBeTruthy();
  });

  it("advanced_page_has_pointer_model_and_startup_only", () => {
    expect(advancedPage).toContain('title="Pointer model"');
    expect(advancedPage).toContain('title="Startup"');
    expect(advancedPage).not.toContain('title="Click check"');
    expect(advancedPage).not.toContain('title="Routines"');
    expect(advancedPage).not.toContain("judge_enabled");
    expect(shortcutsPage).not.toContain("hint=");
    expect(shortcutsPage).not.toContain("Keys that work anywhere.");
    expect(shortcutsPage).toContain('extra="drag"');
  });

  it("diagnostics_logs_are_wired", () => {
    expect(diagnosticsPage).toContain("frames_stats");
    expect(diagnosticsPage).toContain("diagnostics_copy_logs");
    expect(diagnosticsPage).toContain("diagnostics_open_folder");
    expect(diagnosticsPage).toContain("debugBoxes");
    const lib = readFileSync(path.join(appRoot, "src-tauri", "src", "lib.rs"), "utf8");
    expect(lib).toContain("diagnostics::diagnostics_copy_logs");
    expect(lib).toContain("diagnostics::diagnostics_open_folder");
  });
});

function visibleStrings(source: string): string {
  const clean = source.replaceAll(/\/\*[\s\S]*?\*\//g, "").replaceAll(/^\s*\/\/.*$/gm, "");
  const literals = [...clean.matchAll(/(["'`])((?:\\.|(?!\1)[\s\S])*?)\1/g)].map((match) => match[2] ?? "");
  const jsxText = [...clean.matchAll(/>([^<>{}\n]+)</g)].flatMap((match) => {
    const text = match[1] ?? "";
    return text.trim() === "" ? [] : [text];
  });
  return [...literals, ...jsxText].join("\n");
}

function collectHints(): string[] {
  const hints: string[] = [
    "Kept on this PC",
    "26 to choose from",
    "Shown in your app",
    "Longer gives you time to pause mid sentence",
    "Sensitive hears quiet voices, and more noise",
    "Runs long tasks for Gemini Live, and answers if Live can't connect",
    voiceSourceHint("builtin"),
    voiceSourceHint("user"),
    "Removes um, uh and repeated words",
    "Hold Ctrl+Win to dictate anywhere",
    "Teach Charlie names it gets wrong, like charly to Charlie",
    "One replacement per line: heard = written",
    "Ctrl+Alt+Space",
    "Notch, island, Settings and cursor chat",
    "Clock or a thin line while closed",
    "Wider island and bigger artwork while music plays",
    "The soft tail behind Charlie's cursor",
    "The last 50, on this PC",
    "Search installed apps",
    "Works in every listening style",
    "The last 50 answers",
    "Stops speaking and acting",
    "Off by default. Without it, Charlie stops after a few steps and tells you what is left.",
    "Runs your saved routines while you work",
    "Address of the Hermes server",
    "A small model on this PC makes sure Charlie clicks the right thing",
    "Like installing apps or running system commands",
    "Skipped today",
    "Charlie skips screens that have not changed, to save time",
    "Copy them into a bug report",
    "Draws a box around every item Charlie can click",
    "Each update is checked before it installs",
    "See the first steps again",
    "Ctrl+Alt+Z steps back through the last 50",
    "Then pick how Charlie should listen.",
  ];
  const hintAttrs = [...(pagesSource + inkSource + onboardingSource).matchAll(/\bhint="([^"]+)"/g)].map((match) => match[1] ?? "");
  hints.push(...hintAttrs, "Hears \"Hey Charlie\" on this PC.");
  return hints;
}

describe("owner regression fixes", () => {
  it("voice_page_refreshes_brain_kind_live_when_changed", () => {
    expect(voicePage).toContain("BRAIN_CHANGED_EVENT");
    expect(voicePage).toContain('listenEvent<unknown>("capabilities://changed"');
    expect(brainForm).toContain("notifyBrainChanged(");
    expect(voicePage).toContain('const live = brain?.brain_kind === "gemini_live";');
  });

  it("settings_render_from_cache_without_auto_testing_connections_on_open", () => {
    expect(settingsShell).toContain("readCachedUiPrefs");
    expect(islandPage).toContain("readCachedUiPrefs");
    expect(voicePage).toContain("readCachedVoiceModels");
    expect(voicePage).toContain("readCachedBrainSettings");
    expect(brainForm).toContain("readCachedConnection");
    expect(connectionsPage).toContain("readCachedConnection");
    // Connections page never invokes tests inside its initial mount effect.
    const mountBlock = connectionsPage.slice(connectionsPage.indexOf("useEffect(() => {"), connectionsPage.indexOf("const saveDelegate"));
    expect(mountBlock).not.toContain('"tinyfish_test"');
    expect(mountBlock).not.toContain('"hermes_test"');
    expect(mountBlock).not.toContain('"hindsight_test"');
  });

  it("opening_settings_closes_the_island_and_hiding_clears_hover", () => {
    const notch = read("src/notch/notch.ts");
    const openFn = notch.slice(notch.indexOf("const openSettings = ()"), notch.indexOf("const closeSettings = ()"));
    expect(openFn).toContain("island.close();");
    const islandSrc = read("src/island/island.ts");
    expect(islandSrc).toMatch(/if \(mode === "hidden"\)\s*\{[^}]*this\.hover = false;/);
  });
});

function channel(value: number): number {
  const normalized = value / 255;
  return normalized <= 0.04045 ? normalized / 12.92 : ((normalized + 0.055) / 1.055) ** 2.4;
}

function contrast(foreground: string, background: string): number {
  const luminance = (hex: string): number => {
    const value = hex.replace("#", "");
    const r = Number.parseInt(value.slice(0, 2), 16);
    const g = Number.parseInt(value.slice(2, 4), 16);
    const b = Number.parseInt(value.slice(4, 6), 16);
    return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
  };
  const first = luminance(foreground);
  const second = luminance(background);
  return (Math.max(first, second) + 0.05) / (Math.min(first, second) + 0.05);
}

function composite(rgb: [number, number, number], alpha: number, background: string): string {
  const value = background.replace("#", "");
  const channels = [0, 2, 4].map((offset, index) =>
    Math.round(rgb[index] * alpha + Number.parseInt(value.slice(offset, offset + 2), 16) * (1 - alpha)),
  );
  return `#${channels.map((part) => part.toString(16).padStart(2, "0")).join("")}`;
}

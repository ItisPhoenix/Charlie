import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { endpointUrlVisible } from "../src/settings/brainUrl";
import {
  AUDIO_OUTPUT_OPTIONS,
  BRAIN_HINTS,
  BRAIN_OPTIONS,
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
  clickCheckNote,
  controlModeNote,
  listenLineFor,
  localAppHint,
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
const controlPage = read("src/settings/pages/ControlPage.tsx");
const islandPage = read("src/settings/pages/IslandPage.tsx");
const downloadsPage = read("src/settings/pages/DownloadsPage.tsx");
const shortcutsPage = read("src/settings/pages/ShortcutsPage.tsx");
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
    expect(brainForm + read("src/settings/settingsModel.ts")).toContain("On this PC");
    expect(brainForm + read("src/settings/settingsModel.ts")).toContain("Online");
    expect(brainForm + read("src/settings/settingsModel.ts")).toContain("Gemini Live");
    expect(brainForm).toContain("Advanced");
    expect(brainForm).toMatch(/brainKind:\s*next\.kind/);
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
    expect(BRAIN_OPTIONS.map((option) => option.label)).toEqual(["On this PC", "Online", "Gemini Live"]);
    expect(BRAIN_OPTIONS.map((option) => option.value)).toEqual(["local", "cloud", "gemini_live"]);
    expect(BRAIN_HINTS.local).toBe("Private and free. Uses an app like LM Studio or Ollama.");
    expect(BRAIN_HINTS.cloud).toBe("Pick from 26 services. You need a key from that service.");
    expect(BRAIN_HINTS.gemini_live).toBe("Talks back fast and sees your screen. Needs a Gemini key.");
    expect(LOCAL_APPS.map((option) => option.label)).toEqual(["LM Studio", "Ollama", "Other"]);
    expect(brainForm).toMatch(/Segmented label="Brain"[^>]*value=\{displayKind\}[^>]*options=\{BRAIN_OPTIONS\}/);
    expect(brainForm).toMatch(/setKind\(next\)/);
    expect(brainApi).toMatch(/brainKind:\s*view\.brain_kind/);
    expect(localAppHint("lmstudio")).toBe("Models loaded in LM Studio");
  });

  it("live model picker is fetched and can be refreshed", () => {
    expect(brainForm).toContain("const fetchLiveModels");
    expect(brainForm).toMatch(/invoke<string\[\]>\("live_models", \{ baseUrl: GEMINI_OPENAI_URL, key: key \|\| null \}\)/);
    expect(brainForm).toContain("setLiveModels(list)");
    expect(brainForm).toMatch(/<Row label="Model">[\s\S]*?<Select bare label="Model" value=\{liveModel\} options=\{liveOptions\}/);
    expect(brainForm).toContain('aria-label="Refresh the model list"');
    expect(brainForm).toContain("fetchLiveModels()");
  });

  it("live_group_maps_to_settings", () => {
    expect(LIVE_SILENCE_OPTIONS.map((option) => [option.label, option.value])).toEqual([["Short", "350"], ["Normal", "700"], ["Long", "1000"]]);
    expect(LIVE_SENSITIVITY_OPTIONS.map((option) => [option.label, option.value])).toEqual([["Normal", "low"], ["Sensitive", "high"]]);
    expect(LIVE_SCREEN_OPTIONS.map((option) => [option.label, option.value])).toEqual([["When it changes", "frames"], ["Only when I ask", "on_ask"], ["Never", "off"]]);
    for (const field of ["liveSilenceMs", "liveSensitivity", "liveScreen", "liveVoice", "liveLanguage", "backupBrain"]) {
      expect(brainForm).toContain(field);
    }
    expect(brainForm).toContain('title="Gemini Live only"');
    expect(brainForm).toContain("Codex and Claude Code are in Advanced.");
  });
});

describe("control settings", () => {
  it("settings_lists_two_control_modes", () => {
    expect(CONTROL_MODE_OPTIONS.map((option) => option.label)).toEqual(["Hands on", "Background"]);
    expect(CONTROL_MODE_OPTIONS.map((option) => option.value)).toEqual(["drive", "background"]);
    expect(controlPage).toContain("Show the plan first");
    expect(controlPage).toContain("dry_run");
    expect(controlPage).not.toContain("Guide");
    expect(controlPage).not.toContain("Dry-run");
    expect(controlPage).not.toContain("Drive");
    expect(controlModeNote("drive")).toBe("Charlie moves your mouse and types. Touch the mouse to pause it, press Esc to stop.");
    expect(controlModeNote("background")).toBe("Charlie works in the background, so you can keep using your PC.");
  });

  it("show_plan_first_maps_dry_run", () => {
    expect(controlPage).toMatch(/Toggle label="Show the plan first"[^>]*checked=\{view\.dry_run\}[^>]*onChange=\{\(dry_run\)/);
    expect(controlPage).toMatch(/dryRun:\s*next\.dry_run/);
    expect(controlPage).toContain('invoke<BehaviorView>("behavior_save"');
  });

  it("ask_me_first_maps_confirm_kinds", () => {
    expect(controlPage).toContain('label="Sending messages"');
    expect(controlPage).toContain('label="Deleting files"');
    expect(controlPage).toContain('label="Paying for things"');
    expect(controlPage).toContain('label="Changing PC settings"');
    expect(controlPage).toMatch(/confirmSend:\s*next\.confirm_send/);
    expect(controlPage).toMatch(/confirmDelete:\s*next\.confirm_delete/);
    expect(controlPage).toMatch(/confirmPay:\s*next\.confirm_pay/);
    expect(controlPage).toMatch(/confirmShell:\s*next\.confirm_shell/);
    expect(controlPage).toMatch(/onChange=\{\(confirm_send\)\s*=>\s*change\(\{ confirm_send \}\)\}/);
    expect(controlPage).toMatch(/onChange=\{\(confirm_delete\)\s*=>\s*change\(\{ confirm_delete \}\)\}/);
    expect(controlPage).toMatch(/onChange=\{\(confirm_pay\)\s*=>\s*change\(\{ confirm_pay \}\)\}/);
    expect(controlPage).toMatch(/onChange=\{\(confirm_shell\)\s*=>\s*change\(\{ confirm_shell \}\)\}/);
  });

  it("sending_hint_says_cancels", () => {
    expect(controlPage).toContain('hint="Charlie waits 30 seconds for your OK, then cancels."');
    expect(controlPage).not.toContain("You get 30 seconds to cancel");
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
    const listenBlock = JSON.stringify({ LISTEN_OPTIONS, LIVE_SILENCE_OPTIONS, LIVE_SENSITIVITY_OPTIONS, LIVE_SCREEN_OPTIONS, hints: Object.values(BRAIN_HINTS) });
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
    expect(voicePage).toContain('label="Play through"');
    expect(voicePage).toMatch(/brainSaveArgs\(brain, \{ audioOutput: next \}\)/);
  });
});

describe("Ink settings pages", () => {
  it("settings_has_nine_pages_in_order", () => {
    expect(PAGES.map((page) => page.id)).toEqual(["brain", "voice", "control", "island", "downloads", "shortcuts", "advanced", "diagnostics", "about"]);
    expect(PAGES.map((page) => page.name)).toEqual(["Brain", "Voice", "Control", "Island", "Downloads", "Shortcuts", "Advanced", "Diagnostics", "About"]);
    expect(settingsShell).toContain("PAGES.map");
    for (const page of ["BrainPage", "VoicePage", "ControlPage", "IslandPage", "DownloadsPage", "ShortcutsPage", "AdvancedPage", "DiagnosticsPage", "AboutPage"]) {
      expect(settingsShell).toContain(page);
    }
    expect(read("src/settings/ink/Group.tsx")).toContain("ink-group");
    for (const control of ["Group", "Row", "Segmented", "Toggle", "Field", "Select", "Note", "Buttons", "Keys", "ModelRow", "VoicePicker", "Meter", "Dock"]) {
      expect(read(`src/settings/ink/${control}.tsx`)).toBeTruthy();
    }
  });

  it("page_strings_match_screens_md", () => {
    const pagesCopy = [brainForm, voicePage, controlPage, islandPage, downloadsPage, shortcutsPage, advancedPage, diagnosticsPage, aboutPage, read("src/settings/settingsModel.ts"), read("src/settings/ink/models.ts"), modelRowSource, read("src/onboarding/Onboarding.tsx")].join("\n");
    const settingsCopy = [settingsShell, pagesCopy].join("\n");
    const expected = [
      "Which AI thinks and answers for Charlie.",
      "How Charlie hears you and how it sounds. Models run on this PC.",
      "How Charlie uses your mouse and keyboard.",
      "The notch, the island and where text shows.",
      "Other models Charlie runs on this PC.",
      "Keys that work anywhere.",
      "Long tasks, coding apps and the click check.",
      "Help when something is not working.",
      "Version, updates and the welcome tour.",
      "Charlie waits 30 seconds for your OK, then cancels.",
      "Holding Ctrl+Alt talks in all three.",
      "Tidy my words",
      "Removes um, uh and repeated words",
      "Choose file",
      "Added by you, not checked by Charlie.",
      "Auto picked Earphones. The notch shows which one is in use.",
      "Charlie always asks before closing apps, and never types your passwords.",
      "Notch, island, Settings and cursor chat",
      "A thin line while closed. Click it to open.",
      "Bigger artwork and controls while music plays",
      "The soft tail behind Charlie's cursor",
      "The last 50, on this PC",
      "Search installed apps",
      "Speech and voice models are in Voice. Charlie is MIT, and each model keeps its own licence.",
      "Works in every listening style",
      "The last 50 answers",
      "Stops speaking and acting",
      "Off by default. Without it, Charlie stops after a few steps and tells you what is left.",
      "Runs your saved routines while you work",
      "Check before every click",
      "A small model on this PC makes sure Charlie clicks the right thing",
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
      "Hermes and long tasks are in Settings, Advanced.",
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
    expect(clickCheckNote(true, true)).toBe("Uses Laya first. If Laya is not sure, your brain makes the call. Nothing leaves your PC.");
    expect(PLACE_OPTIONS.map((option) => option.label)).toEqual(["At the cursor", "In the notch"]);
  });

  it("pages_autosave_without_save_button", () => {
    for (const source of [brainForm, voicePage, controlPage, islandPage, advancedPage, diagnosticsPage]) {
      expect(source).toContain("markSaved");
    }
    expect(brainForm).toContain("window.setTimeout");
    expect(brainForm).toMatch(/350/);
    expect(voicePage).toContain('invoke("voice_models_set"');
    expect(controlPage).toContain('invoke<BehaviorView>("behavior_save"');
    expect(islandPage).toContain('invoke("ui_prefs_save"');
    expect(advancedPage).toContain("saveJudge");
    expect(advancedPage).toContain("saveDelegate");
    expect(diagnosticsPage).toContain('invoke("ui_prefs_save"');
    expect(settingsShell).toContain("markSaved");
    expect(settingsShell).toMatch(/1500/);
    expect(settingsShell).toContain("Saved");
    expect(settingsShell).not.toMatch(/<Button[^>]*>\s*Save\s*</);
    for (const source of [brainForm, voicePage, controlPage, islandPage, downloadsPage, advancedPage, diagnosticsPage, aboutPage, shortcutsPage]) {
      expect(source).not.toMatch(/>\s*Save\s*</);
      expect(source).not.toMatch(/label="Save"/);
    }
    expect(brainForm).toContain("Test");
  });

  it("read_only_rows_are_sentences", () => {
    expect(read("src/settings/ink/Row.tsx")).toMatch(/ink-row-text/);
    expect(aboutPage).toContain("TextRow");
    expect(aboutPage).toMatch(/<TextRow label="Charlie" hint="Free and open source \(MIT\)"/);
    expect(aboutPage).not.toContain("<Toggle");
    expect(aboutPage).not.toContain("<Select");
    expect(read("src/island/views.ts")).toContain("Pin apps in Settings, Island.");
  });

  it("ui_strings_have_no_jargon", () => {
    const sourceList = [settingsShell, brainForm, brainApi, voicePage, controlPage, islandPage, downloadsPage, shortcutsPage, advancedPage, diagnosticsPage, aboutPage, read("src/settings/settingsModel.ts"), modelRowSource, read("src/settings/ink/VoicePicker.tsx"), read("src/settings/ink/Note.tsx"), read("src/settings/ink/Buttons.tsx"), read("src/settings/ink/Row.tsx"), read("src/settings/ink/Field.tsx"), read("src/settings/ink/Segmented.tsx"), read("src/settings/ink/Toggle.tsx"), read("src/settings/ink/Keys.tsx"), read("src/settings/ink/Meter.tsx"), read("src/settings/ink/Dock.tsx"), onboardingSource];
    const copy = sourceList
      .map(visibleStrings)
      .join("\n")
      .split("\n")
      .filter((line) => !/^[a-z0-9_-]+$/.test(line.trim()))
      .join("\n")
      .replaceAll("Silero VAD", "");
    expect(copy).not.toMatch(/\b(STT|TTS|VAD|endpoint|inference|Classic|Realtime|judge|ONNX)\b/i);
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
    expect(inkTokens).toContain("--ink-pFg2: #8f929d;");
    expect(inkTokens).toContain("--ink-colour-hintOnLight: #5b6070");
    expect(themeCss).toMatch(/--ink-pFg2:\s*#5b6070;/);
    expect(inkCss).toMatch(/\.ink-row-hint\s*\{[^}]*color:\s*var\(--ink-pFg2\)/);
    expect(inkCss).toMatch(/\.ink-note\s*\{[^}]*color:\s*var\(--ink-pFg\)/);
    expect(contrast("#8f929d", "#000000")).toBeGreaterThanOrEqual(4.5);
    expect(contrast("#8f929d", "#121214")).toBeGreaterThanOrEqual(4.5);
    expect(contrast("#8f929d", "#1c1c1f")).toBeGreaterThanOrEqual(4.5);
    expect(contrast("#5b6070", "#ffffff")).toBeGreaterThanOrEqual(4.5);
    expect(contrast("#5b6070", "#f1f2f4")).toBeGreaterThanOrEqual(4.5);
    expect(onboardingCss + settingsCss).toContain("var(--ink-pFg2)");
  });

  it("no_missing_page_links", () => {
    const pageNames = new Set(PAGES.map((page) => page.name));
    const copy = [pagesSource, inkSource, onboardingFiles, settingsShell, read("src/settings/settingsModel.ts")].join("\n");
    expect(copy).not.toMatch(/Settings\s*(?:→|,)\s*Connections/i);
    expect(copy).not.toMatch(/Settings\s*(?:→|,)\s*Downloads/i);
    for (const match of copy.matchAll(/Settings\s*(?:→|,)\s*([A-Z][A-Za-z]+)/g)) {
      expect(pageNames.has(match[1] ?? ""), match[0]).toBe(true);
    }
    expect(onboardingSource).toContain("Hermes and long tasks are in Settings, Advanced.");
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
    expect(islandPage).toContain('label="Glass notch"');
    const notch = read("src/notch/notch.ts");
    expect(notch).toContain("shape.dataset.surface = next.glassNotch ? \"glass\" : \"solid\"");
    expect(notch).toContain('surface: prefs.glassNotch ? "glass" : "solid"');
    expect(read("src/notch/notch.css")).toMatch(/\.notch\[data-surface="glass"\] \.notch-surface\s*\{[^}]*backdrop-filter:\s*blur\(22px\)/);
    expect(read("src/island/island.css")).toMatch(/\.island\[data-surface="glass"\]\s*\{[^}]*backdrop-filter:\s*blur\(22px\)/);
    expect(themeCss).toContain("--ink-glassBg:");
    expect(themeCss).toMatch(/html\[data-theme="light"\]\s*\{[^}]*--ink-glassBg:/);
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
    expect(islandPage).toContain("THEME_OPTIONS");
    expect(THEME_OPTIONS.map((option) => option.label)).toEqual(["Dark", "Light", "System"]);
    expect(themeCss + inkTokens).toBeTruthy();
  });

  it("click_check_maps_judge_enabled", () => {
    expect(advancedPage).toMatch(/label="Check before every click"/);
    expect(advancedPage).toMatch(/judgeEnabled:\s*next/);
    expect(advancedPage).toContain('invoke<BehaviorView>("behavior_save"');
    expect(advancedPage).toContain("judge_enabled");
    expect(advancedPage).toContain("Click check");
  });

  it("privacy_note_only_for_local_brain", () => {
    expect(clickCheckNote(true, true)).toBe("Uses Laya first. If Laya is not sure, your brain makes the call. Nothing leaves your PC.");
    expect(clickCheckNote(false, true)).toBe("Uses Laya first. If Laya is not sure, your brain makes the call. Laya runs on this PC.");
    expect(clickCheckNote(false, true)).not.toContain("Nothing leaves your PC.");
    expect(clickCheckNote(true, false)).toBe("Charlie clicks without a second check. It may click the wrong thing more often.");
    expect(advancedPage).toContain("clickCheckNote(localBrain, judge)");
    expect(advancedPage).toContain('brain?.brain_kind === "local"');
    expect(advancedPage).toMatch(/tone=\{judge \? "info" : "warn"\}/);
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
    ...Object.values(BRAIN_HINTS),
    localAppHint("lmstudio"),
    "Kept on this PC",
    "26 to choose from",
    "Shown in your app",
    "Longer gives you time to pause mid sentence",
    "Sensitive hears quiet voices, and more noise",
    "Used if Gemini Live cannot connect",
    voiceSourceHint("builtin"),
    voiceSourceHint("user"),
    "Removes um, uh and repeated words",
    "Hold Ctrl+Win to dictate anywhere",
    "Teach Charlie names it gets wrong, like charly to Charlie",
    "One replacement per line: heard = written",
    "Ctrl+Alt+Space",
    "Notch, island, Settings and cursor chat",
    "A thin line while closed. Click it to open.",
    "Bigger artwork and controls while music plays",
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
    "Charlie lists its steps and waits until you say go",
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

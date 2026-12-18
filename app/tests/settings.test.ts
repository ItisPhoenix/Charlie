import { describe, expect, it } from "vitest";
import onboardingSource from "../src/onboarding/Onboarding.tsx?raw";
import settingsSource from "../src/settings/Settings.tsx?raw";
import { endpointUrlVisible } from "../src/settings/brainUrl";

describe("brain kind settings", () => {
  it("settings_has_no_mode_switch", () => {
    const brainSource = settingsSource.slice(settingsSource.indexOf("function Brain()"), settingsSource.indexOf("type ControlMode"));
    expect(brainSource).not.toContain('aria-label="Mode"');
    expect(brainSource).not.toContain("setMode(");
    expect(brainSource).not.toContain("brainKind: BrainKind");
    expect(brainSource).toContain('aria-label="Brain"');
    expect(brainSource).toContain("On this PC");
    expect(brainSource).toContain("Online");
    expect(brainSource).toContain("Gemini Live");
    expect(brainSource).toContain("Advanced");
    expect(brainSource).toMatch(/invoke\("brain_save",\s*\{[^}]*brainKind/);
    expect(brainSource).not.toMatch(/invoke\("brain_save",\s*\{[^}]*\bmode\b/);
    expect(brainSource).not.toMatch(/const payload = \{[^}]*\bmode\b/);
    expect(brainSource).toContain("brain_kind");
    expect(endpointUrlVisible("cloud", "compatible")).toBe(true);
    expect(endpointUrlVisible("local", "compatible")).toBe(true);
    expect(endpointUrlVisible("gemini_live", "compatible")).toBe(false);
    expect(endpointUrlVisible("cli", "codex")).toBe(false);
    expect(onboardingSource).toContain("brain_kind");
    expect(onboardingSource).toContain("brainKind: kind");
    expect(onboardingSource).not.toMatch(/view\.mode\b/);
  });
});

describe("control settings", () => {
  it("settings_lists_two_control_modes", () => {
    const controlSource = settingsSource.slice(settingsSource.indexOf("type ControlMode"), settingsSource.indexOf("type DictationView"));
    expect(controlSource).toContain('name: "Hands on"');
    expect(controlSource).toContain('name: "Background"');
    expect(controlSource).toContain('"Show the plan first"');
    expect(controlSource).toContain("dryRun: next.dry_run");
    expect(controlSource).not.toContain('id: "guide"');
    expect(controlSource).not.toContain('id: "dry_run"');
    expect(controlSource).not.toContain('name: "Guide"');
    expect(controlSource).not.toContain('name: "Dry-run"');
    expect(controlSource).not.toContain('name: "Drive"');
  });
});

describe("listening style settings", () => {
  it("voice_page_saves_listening_style_with_brain_settings_preserved", () => {
    const voiceSource = settingsSource.slice(settingsSource.indexOf("function Voice()"), settingsSource.indexOf("function Island()"));
    expect(voiceSource).toContain('ariaLabel="Listening style"');
    expect(settingsSource).toContain('name: "Hold key only"');
    expect(settingsSource).toContain('name: "Wake word"');
    expect(settingsSource).toContain('name: "Always listening"');
    expect(voiceSource).toMatch(/invoke\("brain_save",\s*\{[^}]*listen: next/);
    expect(voiceSource).toContain("baseUrl: brain.base_url");
    expect(voiceSource).toContain("model: brain.model");
    expect(voiceSource).toContain("brainKind: brain.brain_kind");
    expect(voiceSource).toContain("liveModel: brain.live_model");
    expect(voiceSource).toContain("provider: brain.provider");
    expect(voiceSource).toContain("cliModel: brain.cli_model");
  });

  it("gemini_live_has_wait_hearing_and_screen_controls", () => {
    const brainSource = settingsSource.slice(settingsSource.indexOf("function Brain()"), settingsSource.indexOf("type ControlMode"));
    for (const label of ["Wait before answering", "Hearing", "Share my screen"]) {
      expect(brainSource).toContain(`ariaLabel="${label}"`);
    }
    for (const option of ["Short", "Normal", "Long", "Sensitive", "When it changes", "Only when I ask", "Never"]) {
      expect(brainSource).toContain(`label: "${option}"`);
    }
    expect(brainSource).toMatch(/invoke\("brain_save",\s*\{[^}]*liveSilenceMs/);
    expect(brainSource).toMatch(/liveSensitivity/);
    expect(brainSource).toMatch(/liveScreen/);
  });

  it("listening_controls_use_plain_language", () => {
    const listenBlock = settingsSource.slice(settingsSource.indexOf("const LISTEN_STYLES"), settingsSource.indexOf("type Page"));
    const brainSource = settingsSource.slice(settingsSource.indexOf("function Brain()"), settingsSource.indexOf("type ControlMode"));
    const liveBlock = brainSource.slice(brainSource.indexOf('label="Wait before answering"'), brainSource.indexOf("</>", brainSource.indexOf('label="Share my screen"')));
    expect(`${listenBlock}\n${liveBlock}`).not.toMatch(/\b(STT|TTS|VAD|endpoint|inference|Classic|Realtime|judge|ONNX)\b/i);
  });
});

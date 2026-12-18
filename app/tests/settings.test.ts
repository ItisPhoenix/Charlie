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

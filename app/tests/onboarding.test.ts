import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { PAGES, WELCOME_STEPS, tryCopy } from "../src/settings/settingsModel";

const appRoot = path.resolve(import.meta.dirname, "..");
const read = (relative: string): string => readFileSync(path.join(appRoot, relative), "utf8");
const onboardingSource = read("src/onboarding/Onboarding.tsx");
const onboardingCss = read("src/onboarding/onboarding.css");
const settingsShell = read("src/settings/Settings.tsx");
const brainPage = read("src/settings/pages/BrainPage.tsx");
const brainForm = read("src/settings/ink/BrainForm.tsx");

describe("welcome card", () => {
  it("brain_form_shared_by_settings_and_onboarding", () => {
    expect(brainPage).toContain('import { BrainForm } from "../ink/BrainForm"');
    expect(brainPage).toContain("<BrainForm />");
    expect(onboardingSource).toContain('import { BrainForm } from "../settings/ink/BrainForm"');
    expect(onboardingSource).toContain('<BrainForm variant="welcome" />');
    expect(brainForm).toContain('variant = "settings"');
    expect(brainForm).toContain('variant === "settings"');
    expect(brainForm).toContain("Codex and Claude Code are in Advanced.");
    expect(brainForm).not.toContain("Skip for now");
    expect(onboardingSource).toContain("Skip for now");
  });

  it("welcome_has_four_steps", () => {
    expect(WELCOME_STEPS.map((item) => item.label)).toEqual(["Brain", "Mic and screen", "Try it", "Extras"]);
    expect(WELCOME_STEPS.map((item) => item.title)).toEqual(["Pick a brain", "Check your mic and screen", "Try it once", "A few extras"]);
    expect(WELCOME_STEPS.map((item) => item.line)).toEqual([
      "This is the same form as Settings, Brain. You can change it any time.",
      "Then pick how Charlie should listen.",
      "Ask about whatever is on your screen right now.",
      "All of these live in Settings too.",
    ]);
    expect(onboardingSource).toContain("WELCOME_STEPS.map");
    expect(onboardingSource).toContain("Step {step + 1} of 4");
    expect(onboardingSource).toContain("step === 0 && <BrainForm");
    expect(onboardingSource).toContain('{step === 1 && <MicScreenStep');
    expect(onboardingSource).toContain('{step === 2 && <TryStep');
    expect(onboardingSource).toContain('{step === 3 && <ExtrasStep');
    expect(onboardingSource).toContain("Skip for now");
    expect(onboardingSource).toContain("Back");
    expect(onboardingSource).toContain('step < 3 ? "Next" : "Finish"');
    expect(onboardingCss).toMatch(/\.ob\s*\{[^}]*width:\s*560px;[^}]*height:\s*700px;/);
    expect(onboardingCss).toContain("border-radius: var(--ink-pR)");
    expect(onboardingCss).toContain("animation: cpop .5s var(--ink-ease) both");
    expect(onboardingSource).toContain("Keep answers for Rewind");
    expect(onboardingSource).toContain("Hold Ctrl+Win anywhere to dictate.");
    expect(onboardingSource).toContain("Hermes and long tasks are in Settings, Advanced.");
  });

  it("onboarding_has_no_missing_page_links", () => {
    const pageNames = new Set(PAGES.map((page) => page.name));
    const copy = `${onboardingSource}\n${brainForm}\n${read("src/settings/settingsModel.ts")}\n${settingsShell}`;
    expect(copy).not.toMatch(/Settings\s*(?:→|,)\s*Connections/i);
    expect(copy).not.toMatch(/Settings\s*(?:→|,)\s*Downloads/i);
    expect(copy).not.toContain("Connections:");
    for (const match of copy.matchAll(/Settings\s*(?:→|,)\s*([A-Z][A-Za-z]+)/g)) {
      expect(pageNames.has(match[1] ?? ""), match[0]).toBe(true);
    }
    expect(onboardingSource).toContain("Hermes and long tasks are in Settings, Advanced.");
  });

  it("try_step_follows_listening_style", () => {
    expect(tryCopy("hold")).toEqual({ pill: "Listening", line: 'Hold Ctrl+Alt and ask: "What is on my screen?"' });
    expect(tryCopy("wake")).toEqual({ pill: 'Say "Hey Charlie"', line: 'Say: "Hey Charlie, what is on my screen?"' });
    expect(tryCopy("always")).toEqual({ pill: "Listening", line: 'Just ask: "What is on my screen?"' });
    expect(onboardingSource).toContain("tryCopy(listen)");
    expect(onboardingSource).toContain("<TryStep listen={listen} />");
    expect(onboardingSource).toMatch(/function MicScreenStep\(\{ listen, onListen \}/);
    expect(onboardingSource).toContain("Holding Ctrl+Alt talks in all three.");
    expect(onboardingSource).not.toContain("Hold <kbd>Ctrl</kbd> + <kbd>Alt</kbd>");
  });
});

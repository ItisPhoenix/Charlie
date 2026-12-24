import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { WELCOME_PANEL } from "../src/notch/model";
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
    expect(brainForm).not.toContain("Codex and Claude Code are in Advanced.");
    expect(brainForm).toContain("Sign-in apps");
    expect(brainForm).not.toContain("Skip for now");
    expect(onboardingSource).toContain("Skip for now");
  });

  it("welcome_asks_the_name_first_and_ends_with_a_try", () => {
    expect(WELCOME_STEPS.map((item) => item.label)).toEqual(["Name", "Brain", "Mic and screen", "Extras", "Try it"]);
    expect(WELCOME_STEPS.map((item) => item.title)).toEqual(["What should I call you?", "Pick a brain", "Check your mic and screen", "A few extras", "Try it once"]);
    expect(onboardingSource).toContain("WELCOME_STEPS.map");
    expect(onboardingSource).toContain("{step + 1} of {WELCOME_STEPS.length}");
    expect(onboardingSource).toContain("step === 0 && <NameStep");
    expect(onboardingSource).toContain('{step === 1 && <BrainForm');
    expect(onboardingSource).toContain('{step === 2 && <MicScreenStep');
    expect(onboardingSource).toContain('{step === 3 && <ExtrasStep');
    expect(onboardingSource).toContain('{step === 4 && <TryStep');
    expect(onboardingSource).toContain("if (name === savedName) return;");
    expect(onboardingSource.match(/await saveName\(\)/g)).toHaveLength(2);
    expect(onboardingSource).toContain("Skip for now");
    expect(onboardingSource).toContain("Back");
    expect(onboardingSource).toContain('step < LAST_STEP ? "Next" : "Finish"');
    expect(onboardingSource).toContain("Keep answers for Rewind");
    expect(onboardingSource).toContain('<Keys label="Dictate anywhere" keys={["Ctrl", "Win"]} hold />');
  });

  it("onboarding_has_no_missing_page_links", () => {
    const pageNames = new Set(PAGES.map((page) => page.name));
    const copy = `${onboardingSource}\n${brainForm}\n${read("src/settings/settingsModel.ts")}\n${settingsShell}`;
    expect(copy).not.toContain("Connections:");
    for (const match of copy.matchAll(/Settings\s*(?:→|,)\s*([A-Z][A-Za-z]+)/g)) {
      expect(pageNames.has(match[1] ?? ""), match[0]).toBe(true);
    }
  });

  it("try_step_never_says_listening_when_charlie_is_not", () => {
    expect(tryCopy("always", { kind: "idle" }, false).pill).toBe("Starting");
    expect(tryCopy("always", { kind: "idle" }, true)).toEqual({ pill: "Not listening", line: 'Hold Ctrl+Alt and ask: "What is on my screen?"', active: false });
    expect(tryCopy("always", { kind: "listen", paused: true }, false)).toMatchObject({ pill: "Paused", active: false });
    expect(tryCopy("always", { kind: "status", caption: "Couldn't connect" }, false)).toMatchObject({ pill: "Couldn't connect", active: false });
    // A Stop from earlier outlives a restart, so the last step starts listening itself.
    expect(onboardingSource).toContain('invoke("listening_start")');
  });

  it("welcome_lives_in_the_notch_and_replaces_settings", () => {
    const notch = read("src/notch/notch.ts");
    expect(notch).toContain('listen("notch://welcome", openWelcome)');
    expect(notch).toContain('invoke<boolean>("onboarding_due")');
    expect(notch).toContain('if (!focused && kind === "settings"');
    expect(read("src/settings/pages/AboutPage.tsx")).toContain('emit("notch://welcome")');
    expect(WELCOME_PANEL).toEqual({ width: 560, height: 620 });
    // The notch window is see-through, so the welcome must never paint the page behind it.
    expect(onboardingCss).not.toMatch(/(^|[\s,}])(html|body|#root)[\s,{]/);
  });

  it("try_step_follows_listening_style", () => {
    const listening = { kind: "listen", continuous: true } as const;
    expect(tryCopy("hold", { kind: "idle" }, false)).toEqual({ pill: "Ready", line: 'Hold Ctrl+Alt and ask: "What is on my screen?"', active: false });
    expect(tryCopy("wake", listening, false)).toEqual({ pill: 'Say "Hey Charlie"', line: 'Say: "Hey Charlie, what is on my screen?"', active: true });
    expect(tryCopy("always", listening, false)).toEqual({ pill: "Listening", line: 'Just ask: "What is on my screen?"', active: true });
    expect(onboardingSource).toMatch(/function MicScreenStep\(\{ listen, onListen \}/);
    expect(onboardingSource).toContain('<Keys label="Talk any time" keys={["Ctrl", "Alt"]} hold />');
    expect(onboardingSource).not.toContain("Hold <kbd>Ctrl</kbd> + <kbd>Alt</kbd>");
  });
});

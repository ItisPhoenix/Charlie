import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { popupFor, sizeFor, type SizeInput } from "../src/island/model";
import { idleView, liveView, popupView } from "../src/island/views";
import {
  CLOSED_NOTCH_SIZE,
  HAND_SIZE,
  PLAN_SIZE,
  REWIND_WIDTH,
  SETTINGS_PANEL,
  SETTINGS_SHADOW_PAD,
  SETTINGS_SIZE,
  NOTCH_SHADOW_PAD,
  SHOULDER,
  confirmExpired,
  confirmSecondsLeft,
  micControl,
  notchWindowSize,
  pillOpensSettings,
  pillWidth,
  reconnectCaption,
  rewindTime,
  settingsClosesOn,
} from "../src/notch/model";
import { pillView, rewindCardView, speakingOutputIcon } from "../src/notch/pills";

const appRoot = path.resolve(import.meta.dirname, "..");
const repoRoot = path.resolve(appRoot, "..");
const read = (relative: string) => readFileSync(path.join(appRoot, relative), "utf8");
const tokensJson = JSON.parse(readFileSync(path.join(repoRoot, "docs/design/ink/tokens.json"), "utf8")) as {
  tokens: Record<string, string | number | boolean>;
  colours: Record<string, string>;
  motion: Record<string, string>;
  keyframes: Record<string, string>;
};

function walk(dir: string, extensions: readonly string[]): string[] {
  const files: string[] = [];
  for (const entry of readdirSync(dir)) {
    const full = path.join(dir, entry);
    if (statSync(full).isDirectory()) files.push(...walk(full, extensions));
    else if (extensions.some((ext) => entry.endsWith(ext))) files.push(full);
  }
  return files;
}

function cssDeclarations(css: string): Record<string, string> {
  const map: Record<string, string> = {};
  for (const match of css.matchAll(/--ink-([A-Za-z0-9_-]+)\s*:\s*([^;]+);/g)) map[match[1]] = match[2].trim();
  return map;
}

describe("Ink foundation", () => {
  it("ink_tokens_match_json", () => {
    const css = read("src/ui/ink-tokens.css");
    const declarations = cssDeclarations(css);
    for (const [key, value] of Object.entries(tokensJson.tokens)) {
      const expected = typeof value === "number" ? `${value}px` : String(value);
      expect(declarations[key], `token --ink-${key}`).toBe(expected);
    }
    for (const [key, value] of Object.entries(tokensJson.colours)) {
      expect(declarations[`colour-${key}`], `colour ${key}`).toBe(value);
    }
    const compactCss = css.replaceAll(/\s+/g, "");
    for (const [name, body] of Object.entries(tokensJson.keyframes)) {
      expect(compactCss, `keyframes ${name}`).toContain(`@keyframes${name}{${body.replaceAll(/\s+/g, "")}}`);
    }
    expect(declarations.ease).toBe(tokensJson.motion.ease);
  });

  it("fonts_bundled_no_network", () => {
    const css = read("src/ui/ink-tokens.css");
    expect(css).toContain("@font-face");
    expect(css).toMatch(/url\("\.\/fonts\/geist-latin\.woff2"\) format\("woff2"\)/);
    expect(css).toMatch(/url\("\.\/fonts\/geist-mono-latin\.woff2"\) format\("woff2"\)/);
    expect(css).not.toMatch(/fonts\.googleapis\.com|fonts\.gstatic\.com/);
    const fonts = path.join(appRoot, "src/ui/fonts");
    for (const file of ["geist-latin.woff2", "geist-mono-latin.woff2"]) {
      const full = path.join(fonts, file);
      expect(existsSync(full), file).toBe(true);
      expect(statSync(full).size, file).toBeGreaterThan(1000);
    }
    expect(read("src/ui/fonts/OFL.txt")).toContain("SIL Open Font License");
    for (const file of walk(path.join(appRoot, "src"), [".css", ".html", ".ts", ".tsx"])) {
      expect(readFileSync(file, "utf8"), path.relative(appRoot, file)).not.toMatch(/fonts\.googleapis\.com|fonts\.gstatic\.com/);
    }
    const dist = path.join(appRoot, "dist");
    if (existsSync(dist)) {
      for (const file of walk(dist, [".css", ".html", ".js"])) {
        expect(readFileSync(file, "utf8"), path.relative(appRoot, file)).not.toMatch(/fonts\.googleapis\.com|fonts\.gstatic\.com/);
      }
    }
  });

  it("notch_closed_is_176x36", () => {
    const at: SizeInput = { tab: "now", viewportWidth: 1920, scene: null, idle: "clock", level: false };
    expect(CLOSED_NOTCH_SIZE).toEqual({ width: 176, height: 36 });
    expect(sizeFor("idle", at)).toEqual({ width: 176, height: 36 });
    const css = read("src/notch/notch.css");
    expect(css).toMatch(/\.notch\s*\{[^}]*width:\s*176px;\s*height:\s*36px;/);
    expect(css).toContain("border-radius: 0 0 var(--ink-nR) var(--ink-nR)");
    const islandCss = read("src/island/island.css");
    expect(islandCss).toMatch(/\.isl-idle\s*\{[^}]*padding:\s*0 14px;/);
  });

  it("settings_panel_is_900x620", () => {
    expect(SETTINGS_PANEL).toEqual({ width: 900, height: 620 });
    expect(SETTINGS_SIZE.width).toBe(SETTINGS_PANEL.width + SETTINGS_SHADOW_PAD.x * 2);
    expect(SETTINGS_SIZE.height).toBe(SETTINGS_PANEL.height + SETTINGS_SHADOW_PAD.bottom);
    const notchCss = read("src/notch/notch.css");
    expect(notchCss).toContain("border-radius: 0 0 var(--ink-pR) var(--ink-pR)");
    expect(notchCss).toContain("box-shadow: var(--ink-pSh)");
    expect(notchCss).toContain("animation: cdrop var(--ink-drop) var(--ink-ease) both");
    const notchSource = read("src/notch/notch.ts");
    expect(notchSource).toContain("SETTINGS_PANEL.width, SETTINGS_PANEL.height, SETTINGS_SIZE");
    const settingsCss = read("src/settings/settings.css");
    expect(settingsCss).toMatch(/\.settings\s*\{[^}]*grid-template-columns:\s*206px/);
  });

  it("settings_stays_open_on_blur", () => {
    expect(settingsClosesOn("blur")).toBe(false);
    const source = read("src/notch/notch.ts");
    expect(source).not.toContain("onFocusChanged");
    expect(source).not.toMatch(/BLUR_GRACE_MS/);
    expect(source).not.toMatch(/!focused[\s\S]{0,80}closeSettings/);
  });

  it("settings_closes_on_esc_x_and_fold", () => {
    expect(settingsClosesOn("esc")).toBe(true);
    expect(settingsClosesOn("x")).toBe(true);
    expect(settingsClosesOn("fold")).toBe(true);
    const source = read("src/notch/notch.ts");
    const settingsSource = read("src/settings/Settings.tsx");
    expect(settingsSource).toContain('aria-label="Fold Settings back into the notch"');
    expect(settingsSource).toContain('aria-label="Close Settings"');
    expect(settingsSource).toContain('data-shell="fold"');
    expect(settingsSource).toContain('data-shell="close"');
    expect(source).toContain('e.key === "Escape" && settings && settingsClosesOn("esc")');
    expect(source).toMatch(/shell\.dataset\.shell === "fold"[\s\S]{0,120}closeSettings\(true\)/);
  });

  it("island_tab_heights_match", () => {
    const at: SizeInput = { tab: "now", viewportWidth: 1920, scene: null, idle: "clock", level: false };
    const heights = { now: 272, dock: 280, shelf: 340, clip: 340, tasks: 448 } as const;
    for (const [tab, height] of Object.entries(heights)) {
      expect(sizeFor("open", { ...at, tab: tab as keyof typeof heights }).height, tab).toBe(height);
    }
    expect(sizeFor("open", at).width).toBe(480);
  });

  it("idle_forms_render", () => {
    const at: SizeInput = { tab: "now", viewportWidth: 1920, scene: null, idle: "clock", level: false };
    const date = new Date(2026, 11, 18, 10, 24);
    const clock = idleView(date, "#5ee6f5", "clock");
    expect(clock).toContain("isl-idle");
    expect(clock).toContain("isl-clock");
    expect(clock).toContain("isl-mark");
    expect(clock).toContain("isl-time");
    expect(sizeFor("idle", at)).toEqual({ width: 176, height: 36 });

    const pill = idleView(date, "#5ee6f5", "pill");
    expect(pill).toContain("isl-pill");
    expect(pill).toContain("isl-dot");
    expect(pill).not.toContain("<b>");
    expect(sizeFor("idle", { ...at, idle: "pill" })).toEqual({ width: 92, height: 24 });

    expect(idleView(date, "#5ee6f5", "line")).toBe("");
    expect(sizeFor("idle", { ...at, idle: "line" })).toEqual({ width: 112, height: 6 });
    expect(sizeFor("mini", at)).toEqual({ width: 112, height: 6 });

    const music = liveView({ available: true, title: "Midnight Study", artist: "Lofi Radio, Spotify", playing: true, positionMs: 0, durationMs: 1000 }, null, date);
    expect(music).toContain("isl-live");
    expect(music).toContain("isl-live-art");
    expect(music).toContain("Midnight Study");
    expect(music).toContain("isl-bars");
    expect(sizeFor("live", at)).toEqual({ width: 300, height: 36 });
  });

  it("popups_render_both_sizes", () => {
    const at: SizeInput = { tab: "now", viewportWidth: 1920, scene: null, idle: "clock", level: false };
    expect(sizeFor("popup", { ...at, level: true })).toEqual({ width: 236, height: 40 });
    expect(sizeFor("popup", { ...at, level: false })).toEqual({ width: 316, height: 48 });
    const volume = popupView(popupFor("volume", { percent: 64, muted: false })!);
    expect(volume).toContain("isl-popup has-level");
    expect(volume).toContain("Volume");
    expect(volume).toContain("64%");
    expect(volume).toContain("isl-level");
    const brightness = popupView(popupFor("brightness", 80)!);
    expect(brightness).toContain("Brightness");
    const charging = popupView(popupFor("battery", { percent: 76, charging: true })!);
    expect(charging).toContain("Charging");
    expect(charging).toContain("76%");
    for (const [kind, value, label] of [
      ["audio-device", "Headphones (WH-1000XM4)", "Headphones (WH-1000XM4)"],
      ["mic", "wake", "Microphone"],
      ["caps-lock", true, "Caps Lock"],
      ["wifi", { connected: true, name: "Home-5G" }, "Home-5G"],
    ] as const) {
      const html = popupView(popupFor(kind, value)!);
      expect(html).toContain("isl-popup info");
      expect(html).toContain(label);
    }
  });

  it("status_pills_render_all_11_states", () => {
    const wake = pillView({ kind: "listen", style: "wake", cloud_audio: false })!;
    expect(wake.width).toBe(208);
    expect(wake.html).toContain('Say "Hey Charlie"');
    expect(wake.html).toContain("This PC");
    expect(wake.html).toContain("pill-face");

    const hold = pillView({ kind: "listen", style: "hold" })!;
    expect(hold.width).toBe(208);
    expect(hold.html).toContain("Listening");
    expect(hold.html).toContain("Ctrl+Alt");
    expect(hold.html).toContain("pill-kbd");

    const live = pillView({ kind: "listen", continuous: true, style: "always", cloud_audio: true, paused: false, screen_paused: false, output: "Earphones" })!;
    expect(live.width).toBe(330);
    expect(live.html).toContain("Listening");
    expect(live.html).toContain("To Gemini");
    expect(live.html).toContain("Pause the microphone");
    expect(live.html).toContain("Pause screen sharing");
    expect(live.html).toContain("Stop");

    const think = pillView({ kind: "think" })!;
    expect(think.width).toBe(220);
    expect(think.html).toContain("Looking at your screen");
    expect(think.html).toContain("cspin");

    const speak = pillView({ kind: "speak", caption: "Your next meeting is at 4 PM with the design team, and the deck is already open.", output: "Earphones" })!;
    expect(speak.width).toBe(380);
    expect(speak.html).toContain("ctick");
    expect(speak.html).toContain("Your next meeting is at 4 PM");
    expect(speak.html).toContain("Playing on earphones");

    const act = pillView({ kind: "act", caption: "Opening Settings", sub: "2 of 3" })!;
    expect(act.width).toBe(320);
    expect(act.html).toContain("Opening Settings");
    expect(act.html).toContain("2 of 3");
    expect(act.html).toContain("Stop");

    const confirm = pillView({ kind: "confirm", id: 1, prompt: 'Send "See you at 5" to Sam in WhatsApp?', label: "", seconds: 30 })!;
    expect(confirm.width).toBe(468);
    expect(confirm.height).toBe(44);
    expect(confirm.html).toContain('Send "See you at 5" to Sam in WhatsApp?');
    expect(confirm.html).toContain("confirm-ring");
    expect(confirm.html).toContain("cring");
    expect(confirm.html).toContain("Cancel");
    expect(confirm.html).toContain("Now");

    const plan = pillView({
      kind: "plan",
      steps: [{ text: "Open WhatsApp" }, { text: "Search for Sam" }, { text: 'Type "See you at 5"' }, { text: "Press Send", risky: true }],
    })!;
    expect(plan.width).toBe(420);
    expect(plan.html).toContain("Dry run. Nothing is touched yet.");
    expect(plan.html).toContain("Open WhatsApp");
    expect(plan.html).toContain("Press Send");
    expect(plan.html).toContain("Asks you first");
    expect(plan.html).toContain("Cancel");
    expect(plan.html).toContain("Go");

    const hand = pillView({ kind: "hand", caption: 'Type your password, then say "continue".' })!;
    expect(hand.width).toBe(420);
    expect(hand.height).toBe(86);
    expect(hand.html).toContain("Your turn");
    expect(hand.html).toContain('Type your password, then say "continue".');

    const paused = pillView({ kind: "paused" })!;
    expect(paused.width).toBe(240);
    expect(paused.html).toContain('Paused. Say "go on"');

    const reconnecting = pillView({ kind: "reconnecting", seconds: 3 })!;
    expect(reconnecting.width).toBe(290);
    expect(reconnecting.html).toContain("Gemini Live: reconnecting in 3 s");
    expect(reconnecting.html).toContain("cspin");
    expect(reconnecting.html).toContain("pill-amber");
    const statusReconnect = pillView({ kind: "status", caption: reconnectCaption(3), retry_in_s: 3 })!;
    expect(statusReconnect.width).toBe(290);
    expect(statusReconnect.html).toContain("Gemini Live: reconnecting in 3 s");

    expect(HAND_SIZE).toEqual({ width: 420, height: 86 });
    expect(PLAN_SIZE.width).toBe(420);
    expect(REWIND_WIDTH).toBe(368);
    expect(notchWindowSize({ width: 330, height: 36 }).width).toBe(330 + Math.max(SHOULDER, NOTCH_SHADOW_PAD.x) * 2);
  });

  it("confirm_ring_cancels_on_timeout", () => {
    expect(confirmExpired(30, 29_999)).toBe(false);
    expect(confirmExpired(30, 30_000)).toBe(true);
    expect(confirmSecondsLeft(30, 30_000)).toBe(0);
    const source = read("src/notch/notch.ts");
    expect(source).toContain("if (confirmExpired(state.seconds, elapsed)) answerConfirm(false);");
    expect(source).toContain("invoke(\"confirm_answer\", { id, accept: ok })");
    expect(read("src/notch/notch.css")).toMatch(/\.cring\s*\{\s*animation:\s*cring 30s linear infinite;/);
    expect(tokensJson.motion.confirmRing).toContain("cring 30s linear infinite");
  });

  it("live_pill_shows_pause_state_and_stops_bars", () => {
    const running = pillView({ kind: "listen", continuous: true, style: "always", cloud_audio: true, paused: false, screen_paused: false, output: "Earphones" })!;
    expect(running.html).toContain("pill-icon-btn cbtn is-on");
    expect(running.html).toContain('aria-pressed="false"');
    expect(running.html).not.toContain("is-paused");
    const paused = pillView({ kind: "listen", continuous: true, style: "always", cloud_audio: true, paused: true, screen_paused: true })!;
    expect(paused.html).toContain("pill-live is-paused is-screen-paused");
    expect(paused.html).toContain(">Paused<");
    expect(paused.html).toContain("Resume the microphone");
    expect(paused.html).toContain("Resume screen sharing");
    expect(paused.html).toContain('aria-pressed="true"');
    expect(paused.html).toContain("M4 4l16 16");
    expect(micControl(true).pressed).toBe(true);
    expect(micControl(false).aria).toBe("Pause the microphone");
    const css = read("src/notch/notch.css");
    expect(css).toMatch(/\.pill-live\.is-paused \.cb i\s*\{\s*animation:\s*none;/);
    expect(css).toContain(".pill-icon-btn.is-paused");
  });

  it("pill_clicks_open_settings_outside_special_actions", () => {
    for (const kind of ["listen", "speak", "think", "act", "status", "paused", "reconnecting"] as const) {
      expect(pillOpensSettings(kind), kind).toBe(true);
    }
    for (const kind of ["idle", "hand", "confirm", "plan"] as const) {
      expect(pillOpensSettings(kind), kind).toBe(false);
    }
    const source = read("src/notch/notch.ts");
    expect(source).toContain("pillOpensSettings(state.kind)");
    expect(source).toMatch(/if \(!action\) \{\s*if \(!settings && pillOpensSettings\(state\.kind\)\) openSettings\(\);/);
  });

  it("speaking_pill_shows_output_icon", () => {
    const ears = speakingOutputIcon("Earphones");
    expect(ears.kind).toBe("earphones");
    expect(ears.html).toContain('aria-label="Playing on earphones"');
    expect(ears.html).toContain("M4 15v-3a8 8 0 0 1 16 0v3");
    const speakers = speakingOutputIcon("Speakers");
    expect(speakers.kind).toBe("speakers");
    expect(speakers.html).toContain('aria-label="Playing on speakers"');
    const withEars = pillView({ kind: "speak", caption: "A sentence", audio_output: "Earphones" })!;
    expect(withEars.width).toBe(380);
    expect(withEars.html).toContain('aria-label="Playing on earphones"');
    const withSpeakers = pillView({ kind: "speak", caption: "A sentence", output: "Speakers" })!;
    expect(withSpeakers.html).toContain('aria-label="Playing on speakers"');
    expect(pillWidth({ kind: "speak", caption: "A sentence" }, "notch")).toBe(380);
  });

  it("reduced_motion_uses_fade_only", () => {
    const theme = read("src/ui/theme.css");
    const reduced = theme.slice(theme.indexOf("@media (prefers-reduced-motion: reduce)"));
    expect(reduced).toContain("prefers-reduced-motion: reduce");
    expect(reduced).toContain("animation: none !important;");
    expect(reduced).toContain("transition: opacity .15s ease !important;");
    expect(reduced).toContain("animation: ink-reduced-fade .15s ease both !important;");
    const fade = /@keyframes ink-reduced-fade\s*\{([\s\S]*?)\n\}/.exec(theme)?.[1] ?? "";
    expect(fade).toContain("opacity: 0");
    expect(fade).toContain("opacity: 1");
    expect(fade).not.toMatch(/transform|scale|translate|rotate|clip-path/);
    const overlay = read("src/companion/overlay.ts");
    expect(overlay).toContain("prefers-reduced-motion: reduce");
    expect(overlay).toContain("opacity .15s ease");
    expect(overlay).toContain("ink-reduced-fade .15s ease both");
  });

  it("focus_ring_uses_accent", () => {
    const theme = read("src/ui/theme.css");
    expect(theme).toContain("outline: 2px solid var(--ink-acc);");
    expect(theme).toContain("outline-offset: 2px;");
    expect(tokensJson.tokens.acc).toBe("#5ee6f5");
    for (const file of walk(path.join(appRoot, "src"), [".css", ".ts", ".tsx"])) {
      expect(readFileSync(file, "utf8"), path.relative(appRoot, file)).not.toContain("#4c9dff");
    }
    for (const file of ["src/settings/settings.css", "src/notch/notch.css", "src/island/island.css", "src/companion/overlay.ts"]) {
      expect(read(file), file).toContain("outline: 2px solid var(--ink-acc)");
    }
  });

  it("rewind_card_matches_mockup", () => {
    const entry = { ask: "What failed?", reply: "The build failed because a semicolon is missing.", at_ms: new Date(2026, 11, 18, 10, 12).getTime() };
    const card = rewindCardView(entry, 1, 3);
    expect(card.width).toBe(368);
    expect(card.html).toContain("Rewind");
    expect(card.html).toContain(rewindTime(entry.at_ms));
    expect(card.html).toContain("2 of 3");
    expect(card.html).toContain("Older answer");
    expect(card.html).toContain("Newer answer");
    expect(card.html).toContain("The build failed because a semicolon is missing.");
  });

  it("cursor_chat_bubble_uses_ink_tokens", () => {
    const overlay = read("src/companion/overlay.ts");
    expect(overlay).toContain("border-radius: var(--ink-bubR)");
    expect(overlay).toContain("background: var(--ink-chatBg)");
    expect(overlay).toContain("border-radius: var(--ink-chatR)");
    expect(overlay).toContain("border-radius: var(--ink-sendR)");
    expect(overlay).toContain('placeholder="Ask about your screen"');
    expect(overlay).not.toContain("chat-tail");
    expect(read("src/companion/chat.ts")).toContain("export const CHAT_WIDTH = 360;");
  });
});

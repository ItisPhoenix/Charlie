import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { clockText, popupFor, sizeFor, type SizeInput } from "../src/island/model";
import { idleView, liveView, popupView } from "../src/island/views";
import {
  CLOSED_NOTCH_SIZE,
  HAND_SIZE,
  LIVE_PILL_WIDTH,
  REWIND_WIDTH,
  SETTINGS_PANEL,
  SETTINGS_SHADOW_PAD,
  SETTINGS_SIZE,
  SHOULDER,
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

interface CssRule {
  selectors: string[];
  declarations: Record<string, string>;
}

function splitSelectors(text: string): string[] {
  const out: string[] = [];
  let depth = 0;
  let start = 0;
  for (let index = 0; index < text.length; index += 1) {
    const ch = text[index];
    if (ch === "(" || ch === "[") depth += 1;
    else if (ch === ")" || ch === "]") depth = Math.max(0, depth - 1);
    else if (ch === "," && depth === 0) {
      out.push(text.slice(start, index).trim());
      start = index + 1;
    }
  }
  out.push(text.slice(start).trim());
  return out.filter(Boolean);
}

/** Flattens top-level CSS rules (and @media contents) into selector groups and declarations. */
function parseCssRules(css: string): CssRule[] {
  const source = css.replaceAll(/\/\*[\s\S]*?\*\//g, "");
  const rules: CssRule[] = [];
  let index = 0;
  while (index < source.length) {
    const open = source.indexOf("{", index);
    if (open < 0) break;
    const prelude = source.slice(index, open).trim();
    let depth = 1;
    let close = open + 1;
    while (close < source.length && depth > 0) {
      const ch = source[close];
      if (ch === "{") depth += 1;
      else if (ch === "}") depth -= 1;
      close += 1;
    }
    const body = source.slice(open + 1, close - 1);
    if (prelude.startsWith("@media")) rules.push(...parseCssRules(body));
    else if (!prelude.startsWith("@")) {
      const declarations: Record<string, string> = {};
      for (const part of body.split(";")) {
        const colon = part.indexOf(":");
        if (colon > 0) declarations[part.slice(0, colon).trim().toLowerCase()] = part.slice(colon + 1).trim();
      }
      rules.push({ selectors: splitSelectors(prelude), declarations });
    }
    index = close;
  }
  return rules;
}

function declarationsFor(rules: readonly CssRule[], selector: string, property: string): string[] {
  const values: string[] = [];
  for (const rule of rules) {
    if (!rule.selectors.includes(selector)) continue;
    const value = rule.declarations[property];
    if (value !== undefined) values.push(value);
  }
  return values;
}

function hasMatchingShoulders(rules: readonly CssRule[], expected: readonly [string, string], value: string): boolean {
  return expected.every((selector) => declarationsFor(rules, selector, "background").some((background) => background === value));
}
interface TokensJson {
  tokens: Record<string, string | number | boolean>;
  colours: Record<string, string>;
  motion: Record<string, string>;
  keyframes: Record<string, string>;
}

const tokensPath = path.join(repoRoot, "docs", "design", "ink", "tokens.json");
const tokensJson: TokensJson | null = existsSync(tokensPath) ? (JSON.parse(readFileSync(tokensPath, "utf8")) as TokensJson) : null;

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
  const root = /^:root\s*\{([\s\S]*?)\n\}/m.exec(css)?.[1] ?? css;
  const map: Record<string, string> = {};
  for (const match of root.matchAll(/--ink-([A-Za-z0-9_-]+)\s*:\s*([^;]+);/g)) map[match[1]] = match[2].trim();
  return map;
}

describe("Ink foundation", () => {
  it.skipIf(!tokensJson)("ink_tokens_match_json", () => {
    if (!tokensJson) return;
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
    expect(SETTINGS_SHADOW_PAD).toEqual({ x: 0, bottom: 0 });
    expect(SETTINGS_SIZE).toEqual(SETTINGS_PANEL);
    const notchCss = read("src/notch/notch.css");
    expect(notchCss).toContain("border-radius: 0 0 var(--ink-pR) var(--ink-pR)");
    expect(notchCss).toContain('.notch[data-kind="settings"] .notch-surface { box-shadow: none; }');
    expect(notchCss).toContain("animation: cdrop var(--ink-drop) var(--ink-ease) backwards");
    const notchSource = read("src/notch/notch.ts");
    expect(notchSource).toContain("SETTINGS_PANEL.width, SETTINGS_PANEL.height, SETTINGS_SIZE");
    const settingsCss = read("src/settings/settings.css");
    expect(settingsCss).toMatch(/\.settings\s*\{[^}]*grid-template-columns:\s*206px/);
  });

  it("island_and_notch_shoulders_share_the_body_fill_for_every_state", () => {
    const islandCss = read("src/island/island.css");
    const notchCss = read("src/notch/notch.css");
    const islandRules = parseCssRules(islandCss);
    const notchRules = parseCssRules(notchCss);

    const islandElement = (selector: string) => /^\.island(?:\[[^\]]+\]|\.[A-Za-z0-9_-]+)*$/.test(selector);
    const notchElement = (selector: string) => /^\.notch(?:\[[^\]]+\]|\.[A-Za-z0-9_-]+)*$/.test(selector);
    const notchBody = (selector: string) => {
      const parts = selector.split(/\s+/).filter(Boolean);
      return parts.at(-1) === ".notch-surface";
    };
    const shouldersFor = (selector: string, kind: "island" | "notch"): [string, string] => {
      if (kind === "island") return [`${selector}::before`, `${selector}::after`];
      if (selector === ".notch-surface") return [".notch::before", ".notch::after"];
      const parts = selector.split(/\s+/).filter(Boolean);
      const prefix = parts.slice(0, -1).join(" ");
      return [`${prefix}::before`, `${prefix}::after`];
    };
    const bodyBackgrounds = (rules: readonly CssRule[], isBody: (selector: string) => boolean) => {
      const entries: Array<{ selector: string; property: string; value: string }> = [];
      for (const rule of rules) {
        for (const selector of rule.selectors) {
          if (!isBody(selector)) continue;
          for (const property of ["background", "background-color", "background-image"]) {
            const value = rule.declarations[property];
            if (value !== undefined) entries.push({ selector, property, value });
          }
        }
      }
      return entries;
    };

    const islandBackgrounds = bodyBackgrounds(islandRules, islandElement);
    expect(islandBackgrounds.length).toBeGreaterThan(0);
    expect(declarationsFor(islandRules, ".island::before", "background")).toContain("var(--island-fill)");
    expect(declarationsFor(islandRules, ".island::after", "background")).toContain("var(--island-fill)");
    for (const entry of islandBackgrounds) {
      if (entry.value.includes("var(--island-fill)")) {
        expect(hasMatchingShoulders(islandRules, [".island::before", ".island::after"], "var(--island-fill)"), entry.selector).toBe(true);
      } else {
        expect(hasMatchingShoulders(islandRules, shouldersFor(entry.selector, "island"), entry.value), entry.selector).toBe(true);
      }
    }
    for (const rule of islandRules) {
      if (rule.declarations["--island-fill"] === undefined) continue;
      for (const selector of rule.selectors) expect(islandElement(selector), `--island-fill on ${selector}`).toBe(true);
    }

    const notchBackgrounds = bodyBackgrounds(notchRules, notchBody);
    expect(notchBackgrounds.length).toBeGreaterThan(0);
    expect(declarationsFor(notchRules, ".notch::before", "background")).toContain("var(--notch-fill)");
    expect(declarationsFor(notchRules, ".notch::after", "background")).toContain("var(--notch-fill)");
    for (const entry of notchBackgrounds) {
      if (entry.value.includes("var(--notch-fill)")) {
        expect(hasMatchingShoulders(notchRules, [".notch::before", ".notch::after"], "var(--notch-fill)"), entry.selector).toBe(true);
      } else {
        expect(hasMatchingShoulders(notchRules, shouldersFor(entry.selector, "notch"), entry.value), entry.selector).toBe(true);
      }
    }
    for (const rule of notchRules) {
      if (rule.declarations["--notch-fill"] === undefined) continue;
      for (const selector of rule.selectors) expect(notchElement(selector), `--notch-fill on ${selector}`).toBe(true);
    }

    expect(declarationsFor(islandRules, ".island", "--sh")).toContain("20px");
    expect(declarationsFor(notchRules, ".notch", "--sh")).toContain("20px");
    for (const selector of ['.island[data-mode="idle"][data-idle="line"]']) {
      expect(declarationsFor(islandRules, selector, "--sh")).toEqual(["10px"]);
    }
    for (const removed of ['data-idle="pill"', 'data-mode="mini"']) {
      expect(islandCss).not.toContain(removed);
    }
    for (const [rules, selectors] of [
      [islandRules, [".island::before", ".island::after"]],
      [notchRules, [".notch::before", ".notch::after"]],
    ] as const) {
      for (const selector of selectors) {
        expect(declarationsFor(rules, selector, "top")).toContain("0");
        expect(declarationsFor(rules, selector, "width")).toContain("calc(var(--sh) * var(--ink-shW))");
        expect(declarationsFor(rules, selector, "height")).toContain("calc(var(--sh) * var(--ink-shH))");
      }
    }

    expect(declarationsFor(islandRules, '.island[data-mode="hidden"]::before', "display")).toContain("none");
    expect(declarationsFor(notchRules, ".notch[hidden]::before", "display")).toContain("none");
    expect(declarationsFor(notchRules, '.notch[data-float="true"]::before', "display")).toContain("none");
    expect(declarationsFor(notchRules, ".notch-surface", "border")).toEqual(["0"]);
    expect(declarationsFor(notchRules, ".notch-surface", "box-shadow")).toEqual(["none"]);
    expect(declarationsFor(islandRules, ".island", "box-shadow")).toContain("none");

    expect(declarationsFor(islandRules, '.island[data-mode="open"]', "animation")).toContain("cdrop var(--ink-drop) var(--ink-ease) backwards");
    expect(declarationsFor(notchRules, '.notch[data-kind="rewind"] .notch-surface', "animation")).toContain("cdrop var(--ink-drop) var(--ink-ease) backwards");
    expect(declarationsFor(notchRules, '.notch.open[data-kind="settings"] .notch-surface', "animation")).toContain("cdrop var(--ink-drop) var(--ink-ease) backwards");
    expect(islandCss).not.toMatch(/animation:\s*cdrop[^;]*\bboth\b/);
    expect(notchCss).not.toMatch(/animation:\s*cdrop[^;]*\bboth\b/);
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
    const heights = { now: 240, dock: 248, shelf: 308, clip: 308, tasks: 416 } as const;
    for (const [tab, height] of Object.entries(heights)) {
      expect(sizeFor("open", { ...at, tab: tab as keyof typeof heights }).height, tab).toBe(height);
    }
    expect(sizeFor("open", at).width).toBe(480);
  });

  it("idle_forms_render", () => {
    const at: SizeInput = { tab: "now", viewportWidth: 1920, scene: null, idle: "clock", level: false };
    const date = new Date(2026, 11, 18, 10, 24);
    const clock = idleView(date, "var(--ink-pFg)", "clock");
    expect(clock).toContain("isl-idle");
    expect(clock).toContain("isl-clock");
    expect(clock).toContain("isl-time");
    expect(clock).toContain("isl-date");
    expect(clock).not.toContain("isl-mark");
    expect(clock).not.toContain("isl-dot");
    expect(clock).not.toContain("<svg");
    const wrapped = document.createElement("div");
    wrapped.innerHTML = clock;
    expect(wrapped.textContent).toBe(clockText(date));
    expect(read("src/island/island.css")).toMatch(/\.isl-idle\s*\{[^}]*justify-content:\s*center/);
    expect(sizeFor("idle", at)).toEqual({ width: 176, height: 36 });

    expect(idleView(date, "var(--ink-pFg)", "line")).toBe("");
    expect(sizeFor("idle", { ...at, idle: "line" })).toEqual({ width: 112, height: 6 });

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

  it("status_pills_render_all_states", () => {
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
    expect(live.width).toBe(LIVE_PILL_WIDTH);
    expect(live.html).toContain("Listening");
    expect(live.html).toContain("To Gemini");
    expect(live.html).toContain("Pause the microphone");
    expect(live.html).toContain("Pause screen sharing");
    expect(live.html).toContain(">Pause</span>");
    expect(live.html).toContain('aria-label="Pause listening"');
    expect(live.html).toContain('aria-label="Stop listening"');
    const stopped = pillView({ kind: "listen", continuous: true, style: "always", cloud_audio: true, paused: true, screen_paused: true, output: "Earphones" })!;
    expect(stopped.html).toContain("Paused");
    expect(stopped.html).toContain("is-paused");
    expect(stopped.html).toContain(">Resume</span>");
    expect(stopped.html).toContain('aria-label="Resume listening"');
    expect(stopped.html).not.toContain('data-action="live-stop"');
    expect(stopped.html).toContain('data-action="listening-stop"');
    expect(stopped.html).toContain('aria-label="Stop listening"');
    const local = pillView({ kind: "listen", continuous: true, style: "wake", cloud_audio: false, paused: false, screen_paused: false })!;
    expect(local.width).toBe(LIVE_PILL_WIDTH);
    expect(local.html).toContain('aria-label="Pause listening"');
    expect(local.html).toContain('aria-label="Stop listening"');
    expect(local.html).not.toContain('data-action="live-screen"');
    expect(local.html).not.toContain("To Gemini");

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
    expect(REWIND_WIDTH).toBe(368);
    expect(notchWindowSize({ width: 330, height: 36 }).width).toBe(330 + SHOULDER * 2);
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
    expect(paused.html).toContain(">Resume</span>");
    expect(paused.html).toContain('aria-label="Stop listening"');
    expect(micControl(true).pressed).toBe(true);
    expect(micControl(false).aria).toBe("Pause the microphone");
    const css = read("src/notch/notch.css");
    expect(css).toMatch(/\.pill-live\.is-paused \.cb i\s*\{\s*animation:\s*none;/);
    expect(css).toContain(".pill-icon-btn.is-paused");
    expect(css).toContain(".pill-quiet");
    expect(css).toContain(".pill-kill");
  });

  it("pill_clicks_open_settings_outside_special_actions", () => {
    for (const kind of ["listen", "speak", "think", "act", "status", "paused", "reconnecting"] as const) {
      expect(pillOpensSettings(kind), kind).toBe(true);
    }
    for (const kind of ["idle", "hand"] as const) {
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

  it("focus_ring_uses_ink_at_60_percent", () => {
    const theme = read("src/ui/theme.css");
    const tokens = read("src/ui/ink-tokens.css");
    expect(theme).toContain("outline: 2px solid var(--ink-focus);");
    expect(theme).toContain("outline-offset: 2px;");
    expect(tokens).toContain("--ink-focus: rgba(244,241,234,.6);");
    expect(tokens).toMatch(/html\[data-theme="light"\][\s\S]*--ink-focus: rgba\(26,26,26,\.6\);/);
    if (tokensJson) expect(tokensJson.tokens.acc).toBe("#c4b5fd");
    for (const file of walk(path.join(appRoot, "src"), [".css", ".ts", ".tsx"])) {
      expect(readFileSync(file, "utf8"), path.relative(appRoot, file)).not.toContain("#4c9dff");
    }
    for (const file of ["src/settings/settings.css", "src/notch/notch.css", "src/island/island.css", "src/companion/overlay.ts"]) {
      expect(read(file), file).toContain("outline: 2px solid var(--ink-focus)");
    }
  });

  it("brand_tokens_are_the_single_source_and_old_accents_are_gone", () => {
    const tokens = read("src/ui/ink-tokens.css");
    expect(tokens).toContain("--brand-highlight: #c4b5fd;");
    expect(tokens).toContain("--brand-pencil: #e5484d;");
    expect(tokens).toContain("--brand-support: #8a877f;");
    expect(tokens).toContain("--brand-ground: #18181a;");
    expect(tokens).toMatch(/html\[data-theme="light"\]\s*\{[^}]*--brand-ground: #f6f3ec;/);
    expect(tokens).toMatch(/html\[data-theme="light"\]\s*\{[^}]*--brand-ink: #1a1a1a;/);
    expect(read("src/ui/theme.css")).not.toMatch(/--ink-[A-Za-z0-9-]+\s*:/);
    for (const file of walk(path.join(appRoot, "src"), [".css", ".ts", ".tsx"])) {
      const source = readFileSync(file, "utf8");
      const rel = path.relative(appRoot, file);
      // The comet's pastel drift pairs are the one place these hues belong.
      if (rel.endsWith(path.join("companion", "palette.ts"))) continue;
      for (const old of ["#22d3ee", "#5ee6f5", "#4f46e5", "#7a2cff", "#67e8f9"]) {
        expect(source, `${rel} still has ${old}`).not.toContain(old);
      }
    }
  });

  it("glass_finish_is_optional_and_uses_the_margin_notes_palette", () => {
    const tokens = read("src/ui/ink-tokens.css");
    const theme = read("src/ui/theme.css");
    expect(tokens).toContain("--ink-glassBg: rgba(22,22,28,.70);");
    expect(tokens).toContain("--ink-glassBorder: rgba(244,241,234,.22);");
    expect(tokens).toContain("--ink-glassHi: rgba(255,255,255,.16);");
    expect(tokens).toContain("--ink-glassInner:");
    expect(tokens).toContain("--ink-glassBlur: blur(28px) saturate(160%);");
    expect(tokens).toMatch(/html\[data-theme="light"\][\s\S]*--ink-glassBg: rgba\(246,243,236,\.72\);/);
    expect(tokens).toMatch(/html\[data-theme="light"\]\[data-glass="true"\]\s*\{[^}]*--ink-pFg2: #33302b;/);
    expect(theme).toContain("backdrop-filter: var(--ink-glassBlur);");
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

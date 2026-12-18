import type { ListenStyle } from "../notch/model";

export type PageId = "brain" | "voice" | "control" | "island" | "downloads" | "shortcuts" | "advanced" | "diagnostics" | "about";

export interface PageDef {
  id: PageId;
  name: string;
  line: string;
  icon: string;
}

/** The nine Settings pages in the approved Ink order, with the mockup's exact names, lines and icons. */
export const PAGES: readonly PageDef[] = [
  { id: "brain", name: "Brain", line: "Which AI thinks and answers for Charlie.", icon: "M9 4a3 3 0 0 0-3 3v.5A3 3 0 0 0 4 10.4 3 3 0 0 0 5 16a3 3 0 0 0 4 3V4zM15 4a3 3 0 0 1 3 3v.5a3 3 0 0 1 2 2.9 3 3 0 0 1-1 5.6 3 3 0 0 1-4 3V4z" },
  { id: "voice", name: "Voice", line: "How Charlie hears you and how it sounds. Models run on this PC.", icon: "M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M12 18v3" },
  { id: "control", name: "Control", line: "How Charlie uses your mouse and keyboard.", icon: "M5 3l14 7-6 2-2 6z" },
  { id: "island", name: "Island", line: "The notch, the island and where text shows.", icon: "M3 5h18v14H3zM9 5v2.5a1.5 1.5 0 0 0 1.5 1.5h3A1.5 1.5 0 0 0 15 7.5V5" },
  { id: "downloads", name: "Downloads", line: "Other models Charlie runs on this PC.", icon: "M12 4v11M7 10l5 5 5-5M5 20h14" },
  { id: "shortcuts", name: "Shortcuts", line: "Keys that work anywhere.", icon: "M3 7h18v10H3zM7 11h.01M11 11h.01M15 11h.01M8 14h8" },
  { id: "advanced", name: "Advanced", line: "Long tasks, coding apps and the click check.", icon: "M4 7h10M18 7h2M4 17h4M12 17h8M16 5v4M10 15v4" },
  { id: "diagnostics", name: "Diagnostics", line: "Help when something is not working.", icon: "M3 12h4l2-5 4 10 2-5h6" },
  { id: "about", name: "About", line: "Version, updates and the welcome tour.", icon: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 11v5M12 8h.01" },
];

export const BRAIN_OPTIONS = [
  { value: "local", label: "On this PC" },
  { value: "cloud", label: "Online" },
  { value: "gemini_live", label: "Gemini Live" },
] as const;

export const BRAIN_HINTS: Record<string, string> = {
  local: "Private and free. Uses an app like LM Studio or Ollama.",
  cloud: "Pick from 26 services. You need a key from that service.",
  gemini_live: "Talks back fast and sees your screen. Needs a Gemini key.",
};

export const LOCAL_APPS = [
  { value: "lmstudio", label: "LM Studio" },
  { value: "ollama", label: "Ollama" },
  { value: "other", label: "Other" },
] as const;

export const LOCAL_APP_URLS: Record<string, string> = {
  lmstudio: "http://127.0.0.1:1234/v1",
  ollama: "http://127.0.0.1:11434/v1",
};

export function localAppFrom(providerId: string, baseUrl: string): "lmstudio" | "ollama" | "other" {
  const id = providerId.trim().toLowerCase();
  const url = baseUrl.trim().replace(/\/+$/, "").toLowerCase();
  if (id === "lmstudio" || url === LOCAL_APP_URLS.lmstudio) return "lmstudio";
  if (id === "ollama" || url === LOCAL_APP_URLS.ollama) return "ollama";
  return "other";
}

export function localAppHint(app: string): string {
  return `Models loaded in ${app === "other" ? "your app" : app === "ollama" ? "Ollama" : "LM Studio"}`;
}

export const LIVE_SILENCE_OPTIONS = [
  { value: "350", label: "Short" },
  { value: "700", label: "Normal" },
  { value: "1000", label: "Long" },
] as const;

export const LIVE_SENSITIVITY_OPTIONS = [
  { value: "low", label: "Normal" },
  { value: "high", label: "Sensitive" },
] as const;

export const LIVE_SCREEN_OPTIONS = [
  { value: "frames", label: "When it changes" },
  { value: "on_ask", label: "Only when I ask" },
  { value: "off", label: "Never" },
] as const;

export const BACKUP_BRAIN_OPTIONS = [
  { value: "none", label: "None" },
  { value: "local", label: "On this PC" },
  { value: "cloud", label: "Online" },
  { value: "cli", label: "Coding app" },
] as const;

export function backupBrainLabel(value: string | null | undefined): string {
  return BACKUP_BRAIN_OPTIONS.find((option) => option.value === (value ?? "none"))?.label ?? "None";
}

export const LISTEN_OPTIONS: ReadonlyArray<{ value: ListenStyle; label: string }> = [
  { value: "hold", label: "Hold key only" },
  { value: "wake", label: "Wake word" },
  { value: "always", label: "Always listening" },
];

/** The plain listening line under the listening style, which changes with Gemini Live. */
export function listenLineFor(style: ListenStyle, live: boolean): string {
  if (style === "hold") return "Charlie hears nothing until you hold Ctrl+Alt.";
  if (style === "wake") {
    return live
      ? 'Charlie waits for "Hey Charlie" on this PC. Only then does your voice go to Gemini.'
      : 'Charlie waits for "Hey Charlie". Your voice stays on this PC.';
  }
  return live ? "Your voice and screen go to Gemini while this is on." : "Charlie listens all the time. Your voice stays on this PC.";
}

export const VOICE_SOURCE_OPTIONS = [
  { value: "builtin", label: "Built-in" },
  { value: "user", label: "Model you add" },
] as const;

export function voiceSourceHint(source: string): string {
  return source === "user" ? "A model file you downloaded yourself." : "Runs on this PC. Pick a model below.";
}

export const AUDIO_OUTPUT_OPTIONS = [
  { value: "auto", label: "Auto" },
  { value: "earphones", label: "Earphones" },
  { value: "speakers", label: "Speakers" },
] as const;

export const DICTATION_LANGUAGES = [
  { value: "auto", label: "Auto-detect" },
  { value: "en", label: "English" },
  { value: "de", label: "German" },
  { value: "es", label: "Spanish" },
  { value: "fr", label: "French" },
  { value: "it", label: "Italian" },
  { value: "pt", label: "Portuguese" },
  { value: "nl", label: "Dutch" },
  { value: "pl", label: "Polish" },
  { value: "cs", label: "Czech" },
  { value: "sv", label: "Swedish" },
  { value: "da", label: "Danish" },
  { value: "fi", label: "Finnish" },
  { value: "el", label: "Greek" },
  { value: "ru", label: "Russian" },
  { value: "uk", label: "Ukrainian" },
  { value: "hu", label: "Hungarian" },
  { value: "ro", label: "Romanian" },
  { value: "bg", label: "Bulgarian" },
  { value: "hr", label: "Croatian" },
  { value: "et", label: "Estonian" },
  { value: "lv", label: "Latvian" },
  { value: "lt", label: "Lithuanian" },
  { value: "mt", label: "Maltese" },
  { value: "sk", label: "Slovak" },
  { value: "sl", label: "Slovenian" },
] as const;

export const PLACE_OPTIONS = [
  { value: "cursor", label: "At the cursor" },
  { value: "notch", label: "In the notch" },
] as const;

export const THEME_OPTIONS = [
  { value: "dark", label: "Dark" },
  { value: "light", label: "Light" },
  { value: "system", label: "System" },
] as const;

export const CONTROL_MODE_OPTIONS = [
  { value: "drive", label: "Hands on" },
  { value: "background", label: "Background" },
] as const;

export function controlModeNote(mode: string): string {
  return mode === "background"
    ? "Charlie works in the background, so you can keep using your PC."
    : "Charlie moves your mouse and types. Touch the mouse to pause it, press Esc to stop.";
}

export const CLI_APP_OPTIONS = [
  { value: "codex", label: "Codex" },
  { value: "claude", label: "Claude Code" },
] as const;

export function cliAppName(provider: string): string {
  return provider === "claude" ? "Claude Code" : "Codex";
}

export const CLICK_CHECK_NOTE = "Uses Laya first. If Laya is not sure, your brain makes the call.";
export const CLICK_CHECK_LOCAL_END = "Nothing leaves your PC.";
export const CLICK_CHECK_REMOTE_END = "Laya runs on this PC.";
export const CLICK_CHECK_OFF = "Charlie clicks without a second check. It may click the wrong thing more often.";

/** Click check note: the privacy sentence only appears when the brain runs on this PC. */
export function clickCheckNote(localBrain: boolean, enabled: boolean): string {
  if (!enabled) return CLICK_CHECK_OFF;
  return `${CLICK_CHECK_NOTE} ${localBrain ? CLICK_CHECK_LOCAL_END : CLICK_CHECK_REMOTE_END}`;
}

export const WELCOME_STEPS = [
  { label: "Brain", title: "Pick a brain", line: "This is the same form as Settings, Brain. You can change it any time." },
  { label: "Mic and screen", title: "Check your mic and screen", line: "Then pick how Charlie should listen." },
  { label: "Try it", title: "Try it once", line: "Ask about whatever is on your screen right now." },
  { label: "Extras", title: "A few extras", line: "All of these live in Settings too." },
] as const;

/** Try-step copy follows the listening style picked in the previous step. */
export function tryCopy(style: ListenStyle): { pill: string; line: string } {
  if (style === "hold") return { pill: "Listening", line: 'Hold Ctrl+Alt and ask: "What is on my screen?"' };
  if (style === "wake") return { pill: 'Say "Hey Charlie"', line: 'Say: "Hey Charlie, what is on my screen?"' };
  return { pill: "Listening", line: 'Just ask: "What is on my screen?"' };
}

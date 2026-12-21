type ThemeSetting = "dark" | "light" | "system";
type ResolvedTheme = "dark" | "light";

function prefersLight(): boolean {
  return typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia("(prefers-color-scheme: light)").matches;
}

/** Resolves a saved theme choice to the palette actually drawn. */
function resolvedTheme(setting: ThemeSetting, light: boolean): ResolvedTheme {
  if (setting === "system") return light ? "light" : "dark";
  return setting === "light" ? "light" : "dark";
}

let current: ThemeSetting = "dark";
let watching = false;

function paint(): void {
  if (typeof document === "undefined") return;
  document.documentElement.dataset.theme = resolvedTheme(current, prefersLight());
}

/** Glass finish for every Charlie surface in this window: the notch, island, floating pill, chat and captions. */
export function applyGlass(on: boolean): void {
  if (typeof document !== "undefined") document.documentElement.dataset.glass = String(on);
}

/** Applies the ambient cover tint CSS variable and state across Charlie surfaces in this window. */
export function applyAmbient(enabled: boolean, cover: string | null): void {
  if (typeof document === "undefined") return;
  const active = enabled && Boolean(cover);
  document.documentElement.dataset.ambient = active ? "on" : "off";
  if (active && cover) {
    const escaped = cover.replaceAll("\\", String.raw`\\`).replaceAll('"', String.raw`\"`);
    document.documentElement.style.setProperty("--ambient-art", `url("${escaped}")`);
  } else {
    document.documentElement.style.removeProperty("--ambient-art");
  }
}

/** Shared markup for the blurred ambient cover tint layer placed inside a rounded surface. */
export function ambientTintHtml(active: boolean): string {
  return `<div class="amb-tint${active ? " on" : ""}" aria-hidden="true"><div class="amb-tint-art"></div><div class="amb-tint-scrim"></div></div>`;
}

/** Applies the theme at once; System follows the OS preference as it changes. */
export function applyTheme(setting: ThemeSetting): void {
  current = setting;
  paint();
  if (watching || typeof window === "undefined" || typeof window.matchMedia !== "function") return;
  watching = true;
  const media = window.matchMedia("(prefers-color-scheme: light)");
  media.addEventListener?.("change", () => {
    if (current === "system") paint();
  });
}

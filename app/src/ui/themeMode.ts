export type ThemeSetting = "dark" | "light" | "system";
export type ResolvedTheme = "dark" | "light";

export function prefersLight(): boolean {
  return typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia("(prefers-color-scheme: light)").matches;
}

/** Resolves a saved theme choice to the palette actually drawn. */
export function resolvedTheme(setting: ThemeSetting, light: boolean): ResolvedTheme {
  if (setting === "system") return light ? "light" : "dark";
  return setting === "light" ? "light" : "dark";
}

let current: ThemeSetting = "dark";
let watching = false;

function paint(): void {
  if (typeof document === "undefined") return;
  document.documentElement.dataset.theme = resolvedTheme(current, prefersLight());
}

/** Applies the theme at once; System follows the OS preference as it changes. */
/** Glass mode for every Charlie surface in this window: the notch, island, floating pill, chat, captions and on-screen cards. */
export function applyGlass(on: boolean): void {
  if (typeof document !== "undefined") document.documentElement.dataset.glass = String(on);
}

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

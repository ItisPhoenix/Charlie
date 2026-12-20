/** App tile colours shared by the island dock and Settings → Island chips. */
export const APP_COLOURS: Record<string, string> = {
  Chrome: "#1a73e8",
  Discord: "#5865f2",
  "File Explorer": "#925f14",
  Terminal: "#374151",
  Notepad: "#0f766e",
};

export function appInitial(name: string): string {
  return Array.from(name.trim())[0]?.toUpperCase() ?? "?";
}

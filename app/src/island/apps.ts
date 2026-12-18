/** App tile colours shared by the island dock and Settings → Island chips. */
export const APP_COLOURS: Record<string, string> = {
  Chrome: "#1a73e8",
  Discord: "#5865f2",
  "File Explorer": "#b7791f",
  Terminal: "#374151",
  Notepad: "#0f766e",
};

export function appInitial(name: string): string {
  return (name.trim()[0] ?? "?").toUpperCase();
}

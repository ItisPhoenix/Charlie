export type BrainMode = "classic" | "realtime";
export type BrainProvider = "compatible" | "codex" | "claude";

/** Classic's OpenAI-compatible endpoint URL is editable only while its field is shown. */
export function endpointUrlVisible(mode: BrainMode, provider: BrainProvider): boolean {
  return mode === "classic" && provider === "compatible";
}

/** The URL sent to brain_save: the visible input, or the last URL kept by the backend while hidden. */
export function endpointUrlToSave(mode: BrainMode, provider: BrainProvider, typedUrl: string, savedUrl: string): string {
  return endpointUrlVisible(mode, provider) ? typedUrl : savedUrl;
}

/** Matches the backend endpoint() normalization applied before brain_save stores a URL. */
export function normalizedEndpointUrl(url: string): string {
  return url.trim().replace(/\/+$/, "");
}

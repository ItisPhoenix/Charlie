export type BrainKind = "gemini_live" | "cloud" | "local" | "cli";
export type CliProviderId = "codex" | "claude" | "antigravity" | "geminicli" | "grok" | "copilot";
type BrainProvider = "compatible" | CliProviderId;

/** The endpoint URL is editable for cloud and local text brains, not Gemini Live or CLI brains. */
export function endpointUrlVisible(kind: BrainKind, provider: BrainProvider): boolean {
  return (kind === "cloud" || kind === "local") && provider === "compatible";
}

/** The URL sent to brain_save: the visible input, or the last URL kept by the backend while hidden. */
export function endpointUrlToSave(kind: BrainKind, provider: BrainProvider, typedUrl: string, savedUrl: string): string {
  return endpointUrlVisible(kind, provider) ? typedUrl : savedUrl;
}

/** Matches the backend endpoint() normalization applied before brain_save stores a URL. */
export function normalizedEndpointUrl(url: string): string {
  return url.trim().replace(/\/+$/, "");
}

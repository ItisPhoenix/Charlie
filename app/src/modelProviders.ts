/**
 * Helpers for the built-in provider catalog returned by the Rust `brain_providers` command.
 * The catalog is metadata for Classic OpenAI-compatible endpoints; the saved base URL stays authoritative.
 */

export type ProviderGroup = "cloud" | "local";

export interface ModelProvider {
  id: string;
  name: string;
  baseUrl: string;
  group: ProviderGroup;
  /** Environment variable other CLIs commonly use; shown as a hint only. */
  envKey: string;
  /** One short hint about suitable models or setup. */
  note: string;
  /** True for local servers that need no API key. */
  keyless: boolean;
}

export const GEMINI_OPENAI_URL = "https://generativelanguage.googleapis.com/v1beta/openai";
export const CUSTOM_PROVIDER = "custom";
export const CUSTOM_PROVIDER_LABEL = "Custom endpoint";

const normalizeUrl = (value: string): string => value.trim().replace(/\/+$/, "").toLowerCase();

export function providerById(providers: readonly ModelProvider[], id: string): ModelProvider | undefined {
  return providers.find((provider) => provider.id === id);
}

export function providerByUrl(providers: readonly ModelProvider[], url: string): ModelProvider | undefined {
  const wanted = normalizeUrl(url);
  return wanted ? providers.find((provider) => normalizeUrl(provider.baseUrl) === wanted) : undefined;
}

export function providerByName(providers: readonly ModelProvider[], name: string): ModelProvider | undefined {
  return providers.find((provider) => provider.name === name);
}

/** Stored catalog id, or the provider matching the saved URL for legacy configs, else custom. */
export function resolvedProviderId(providers: readonly ModelProvider[], storedId: string, url: string): string {
  if (storedId === CUSTOM_PROVIDER) return CUSTOM_PROVIDER;
  if (providerById(providers, storedId)) return storedId;
  return providerByUrl(providers, url)?.id ?? CUSTOM_PROVIDER;
}

/** The catalog name shown by the provider dropdown for the current URL/id pair. */
export function providerSelection(providers: readonly ModelProvider[], id: string, url: string): string {
  const resolved = resolvedProviderId(providers, id, url);
  if (resolved === CUSTOM_PROVIDER) return CUSTOM_PROVIDER_LABEL;
  const selected = providerById(providers, resolved);
  if (selected && normalizeUrl(selected.baseUrl) === normalizeUrl(url)) return selected.name;
  return providerByUrl(providers, url)?.name ?? CUSTOM_PROVIDER_LABEL;
}

/** True when the current URL uses a local/private HTTP server (no key usually needed). */
export function isLocalUrl(url: string): boolean {
  try {
    const parsed = new URL(url.trim());
    if (parsed.protocol !== "http:") return false;
    const host = parsed.hostname.toLowerCase();
    if (host === "localhost" || host === "::1" || host === "[::1]") return true;
    if (host.endsWith(".local") || host.endsWith(".lan") || host.endsWith(".home.arpa")) return true;
    const parts = host.split(".");
    if (parts.length === 4 && parts.every((part) => /^\d{1,3}$/.test(part) && Number(part) <= 255)) {
      const [a, b] = parts.map(Number);
      return a === 127 || a === 10 || (a === 192 && b === 168) || (a === 172 && b >= 16 && b <= 31);
    }
    return !host.includes(".");
  } catch {
    return false;
  }
}

/** True only for the Google Generative Language HTTPS origin. */
export function isGeminiUrl(url: string): boolean {
  try {
    const parsed = new URL(url.trim());
    return parsed.protocol === "https:" && parsed.hostname === "generativelanguage.googleapis.com";
  } catch {
    return false;
  }
}

export function providerLabel(provider: ModelProvider): string {
  return provider.group === "local" ? `${provider.name} (local)` : provider.name;
}

export function providerOptions(providers: readonly ModelProvider[]): Array<{ value: string; label: string }> {
  return [
    ...providers.map((provider) => ({ value: provider.name, label: providerLabel(provider) })),
    { value: CUSTOM_PROVIDER_LABEL, label: CUSTOM_PROVIDER_LABEL },
  ];
}

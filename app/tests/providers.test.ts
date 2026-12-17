import { describe, expect, it } from "vitest";
import { CUSTOM_PROVIDER, GEMINI_OPENAI_URL, isGeminiUrl, isLocalUrl, providerById, providerByName, providerByUrl, providerLabel, providerOptions, providerSelection, resolvedProviderId, type ModelProvider } from "../src/modelProviders";

const providers: ModelProvider[] = [
  { id: "gemini", name: "Google Gemini", baseUrl: GEMINI_OPENAI_URL, group: "cloud", envKey: "GEMINI_API_KEY", note: "Gemini chat models", keyless: false },
  { id: "lmstudio", name: "LM Studio", baseUrl: "http://127.0.0.1:1234/v1", group: "local", envKey: "", note: "Vision models", keyless: true },
];

describe("model provider helpers", () => {
  it("looks up providers by id, name and normalized URL", () => {
    expect(providerById(providers, "lmstudio")?.name).toBe("LM Studio");
    expect(providerByName(providers, "Google Gemini")?.id).toBe("gemini");
    expect(providerByUrl(providers, `${GEMINI_OPENAI_URL}/`)?.id).toBe("gemini");
    expect(providerByUrl(providers, "HTTPS://API.EXAMPLE.TEST/v1")).toBeUndefined();
    expect(providerById(providers, "missing")).toBeUndefined();
  });

  it("resolves saved catalog ids, legacy URLs and custom endpoints", () => {
    expect(resolvedProviderId(providers, "", "http://127.0.0.1:1234/v1/")).toBe("lmstudio");
    expect(resolvedProviderId(providers, "", "https://example.test/v1")).toBe(CUSTOM_PROVIDER);
    expect(resolvedProviderId(providers, CUSTOM_PROVIDER, GEMINI_OPENAI_URL)).toBe(CUSTOM_PROVIDER);
    expect(resolvedProviderId(providers, "missing", "https://example.test/v1")).toBe(CUSTOM_PROVIDER);
    expect(providerSelection(providers, "lmstudio", "http://127.0.0.1:1234/v1")).toBe("LM Studio");
    expect(providerSelection(providers, CUSTOM_PROVIDER, "http://127.0.0.1:1234/v1")).toBe("Custom endpoint");
    expect(providerSelection(providers, "lmstudio", "http://127.0.0.1:9999/v1")).toBe("Custom endpoint");
  });

  it("offers every provider plus a custom choice and labels locals clearly", () => {
    const options = providerOptions(providers);
    expect(options).toHaveLength(providers.length + 1);
    expect(providerLabel(providers[1])).toBe("LM Studio (local)");
    expect(options.at(-1)).toEqual({ value: "Custom endpoint", label: "Custom endpoint" });
  });

  it("recognizes only real local hosts and the exact Gemini origin", () => {
    for (const url of ["http://127.0.0.1:1234/v1", "http://localhost:11434/v1", "http://[::1]:8080/v1", "http://10.0.0.5:8000/v1", "http://192.168.1.20/v1", "http://172.20.1.5/v1", "http://mybox.local/v1", "http://server:8080/v1"]) {
      expect(isLocalUrl(url), url).toBe(true);
    }
    for (const url of ["https://localhost.evil.test/v1", "http://localhost.evil.test/v1", "http://10.evil.test/v1", "http://127.0.0.1.evil.test/v1", "https://api.openai.com/v1", "not a url"]) {
      expect(isLocalUrl(url), url).toBe(false);
    }
    expect(isGeminiUrl(GEMINI_OPENAI_URL)).toBe(true);
    expect(isGeminiUrl("https://generativelanguage.googleapis.com.evil.test/v1beta/openai")).toBe(false);
    expect(isGeminiUrl("http://generativelanguage.googleapis.com/v1beta/openai")).toBe(false);
  });
});

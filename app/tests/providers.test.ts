import { describe, expect, it } from "vitest";
import { CUSTOM_PROVIDER, GEMINI_OPENAI_URL, providerById, providerByName, providerByUrl, providerLabel, providerOptions, providerSelection, resolvedProviderId, type ModelProvider } from "../src/modelProviders";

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
});

import { describe, expect, it } from "vitest";
import { endpointUrlToSave, endpointUrlVisible, normalizedEndpointUrl } from "../src/settings/brainUrl";

describe("brain endpoint URL state", () => {
  it("saves only the visible endpoint URL and keeps the loaded URL while hidden", () => {
    expect(endpointUrlVisible("classic", "compatible")).toBe(true);
    expect(endpointUrlVisible("realtime", "compatible")).toBe(false);
    expect(endpointUrlVisible("classic", "codex")).toBe(false);
    expect(endpointUrlVisible("classic", "claude")).toBe(false);
    expect(endpointUrlToSave("classic", "compatible", "https://example.test/v1", "https://saved.test/v1")).toBe("https://example.test/v1");
    expect(endpointUrlToSave("realtime", "compatible", "not a url", "https://saved.test/v1")).toBe("https://saved.test/v1");
    expect(endpointUrlToSave("classic", "codex", "not a url", "https://saved.test/v1")).toBe("https://saved.test/v1");
    expect(endpointUrlToSave("classic", "claude", "not a url", "https://saved.test/v1")).toBe("https://saved.test/v1");
  });

  it("reconciles stored URLs with the backend trim and trailing-slash normalization", () => {
    expect(normalizedEndpointUrl(" https://example.test/v1/ ")).toBe("https://example.test/v1");
    expect(normalizedEndpointUrl("http://127.0.0.1:1234/v1///")).toBe("http://127.0.0.1:1234/v1");
    expect(normalizedEndpointUrl("   ")).toBe("");
  });
});

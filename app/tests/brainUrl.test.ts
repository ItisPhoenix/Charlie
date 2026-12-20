import { describe, expect, it } from "vitest";
import { endpointUrlToSave, endpointUrlVisible, normalizedEndpointUrl } from "../src/settings/brainUrl";

describe("brain endpoint URL state", () => {
  it("shows the endpoint URL only for cloud and local text brains", () => {
    expect(endpointUrlVisible("cloud", "compatible")).toBe(true);
    expect(endpointUrlVisible("local", "compatible")).toBe(true);
    expect(endpointUrlVisible("gemini_live", "compatible")).toBe(false);
    expect(endpointUrlVisible("cli", "codex")).toBe(false);
    expect(endpointUrlVisible("cli", "claude")).toBe(false);
    expect(endpointUrlVisible("cloud", "codex")).toBe(false);
  });

  it("saves only the visible endpoint URL and keeps the loaded URL while hidden", () => {
    expect(endpointUrlToSave("cloud", "compatible", "https://example.test/v1", "https://saved.test/v1")).toBe("https://example.test/v1");
    expect(endpointUrlToSave("local", "compatible", "http://127.0.0.1:1234/v1", "https://saved.test/v1")).toBe("http://127.0.0.1:1234/v1");
    expect(endpointUrlToSave("gemini_live", "compatible", "not a url", "https://saved.test/v1")).toBe("https://saved.test/v1");
    expect(endpointUrlToSave("cli", "codex", "not a url", "https://saved.test/v1")).toBe("https://saved.test/v1");
    expect(endpointUrlToSave("cli", "claude", "not a url", "https://saved.test/v1")).toBe("https://saved.test/v1");
  });

  it("reconciles stored URLs with the backend trim and trailing-slash normalization", () => {
    expect(normalizedEndpointUrl(" https://example.test/v1/ ")).toBe("https://example.test/v1");
    expect(normalizedEndpointUrl("http://127.0.0.1:1234/v1///")).toBe("http://127.0.0.1:1234/v1");
    expect(normalizedEndpointUrl("   ")).toBe("");
  });
});

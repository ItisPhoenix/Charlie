import { describe, expect, it } from "vitest";
import { errorDetail, plainError } from "../src/ui/plainError";

describe("plain error copy", () => {
  it("maps technical failures to short plain sentences and keeps the detail", () => {
    const timeout = plainError(new Error("Request timed out after 30000 ms (plugin:app|hindsight_test)"));
    expect(timeout.text).toBe("That took too long. Try again.");
    expect(timeout.detail).toContain("hindsight_test");
    expect(timeout.text).not.toMatch(/30000|plugin|Error/i);

    const offline = plainError("TypeError: fetch failed: ECONNREFUSED 127.0.0.1:8080");
    expect(offline.text).toBe("Couldn't connect. Check the connection and try again.");
    expect(offline.detail).toContain("ECONNREFUSED");

    const refused = plainError("Gemini Live refused (1008): Requested entity was not found.");
    expect(refused.text).toBe("The service did not accept that request. Check the settings and try again.");
    expect(refused.text).not.toContain("1008");

    const server = plainError("Error: Request failed with status 500");
    expect(server.text).toBe("The service had a problem. Try again.");
    expect(server.text).not.toContain("500");
  });

  it("falls back for opaque technical strings and preserves readable sentences", () => {
    expect(plainError("TypeError: cannot read properties of undefined").text).toBe("Something went wrong. Try again.");
    expect(plainError("No Gemini Live models were found for that key.").text).toBe("No Gemini Live models were found for that key.");
    expect(plainError("That app needs to be installed and signed in.").text).toBe("That app needs to be installed and signed in.");
    expect(plainError("", "Couldn't save that. Try again.").text).toBe("Couldn't save that. Try again.");
    expect(plainError(null, "Try again.").text).toBe("Try again.");
  });

  it("extracts error detail for hover titles", () => {
    expect(errorDetail(new TypeError("bad value"))).toBe("TypeError: bad value");
    expect(errorDetail("plain detail")).toBe("plain detail");
    expect(errorDetail({ code: 42 })).toContain("object");
  });
});

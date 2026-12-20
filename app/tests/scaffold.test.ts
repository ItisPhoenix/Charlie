import { describe, expect, it } from "vitest";
import conf from "../src-tauri/tauri.conf.json";
import capability from "../src-tauri/capabilities/default.json";

describe("window scaffold", () => {
  it("declares the static windows; overlays are created per monitor at runtime", () => {
    expect(conf.app.windows.map((w) => w.label)).toEqual(["island", "livepill", "onboarding"]);
  });

  it("never lets a hidden window take focus from the user's app at launch", () => {
    expect(conf.app.windows.every((w) => w.focus === false)).toBe(true);
  });

  it("grants the capability to every per-monitor overlay and the live pill", () => {
    expect(capability.windows).toContain("overlay-*");
    expect(capability.windows).toContain("livepill");
    expect(capability.permissions).toContain("core:window:allow-start-dragging");
  });
});

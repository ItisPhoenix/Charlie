import { describe, expect, it } from "vitest";
import conf from "../src-tauri/tauri.conf.json";


describe("window scaffold", () => {
  it("declares exactly the four product windows", () => {
    expect(conf.app.windows.map((w) => w.label)).toEqual([
      "overlay",
      "island",
      "settings",
      "onboarding",
    ]);
  });

  it("keeps the overlay transparent, topmost and out of the taskbar", () => {
    const overlay = conf.app.windows[0];
    expect(overlay).toMatchObject({ transparent: true, alwaysOnTop: true, skipTaskbar: true, focus: false });
  });
});

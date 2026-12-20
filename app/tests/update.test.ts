import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { UPDATE_PILL_WIDTH, updatePillView, shouldShowUpdatePill } from "../src/notch/pills";
import { UPDATE_CHANNEL_OPTIONS, shortUpdateNotes } from "../src/settings/pages/AboutPage";

const root = path.resolve(import.meta.dirname, "..");
const read = (relative: string): string => readFileSync(path.join(root, relative), "utf8");

describe("update pill", () => {
  it("shows once per version and is dismissible", () => {
    expect(shouldShowUpdatePill("0.2.0", null)).toBe(true);
    expect(shouldShowUpdatePill("0.2.0", "0.1.0")).toBe(true);
    expect(shouldShowUpdatePill("0.2.0", "0.2.0")).toBe(false);
    expect(shouldShowUpdatePill("", null)).toBe(false);
    const view = updatePillView("0.2.0");
    expect(view?.width).toBe(UPDATE_PILL_WIDTH);
    expect(view?.html).toContain("Update ready");
    expect(view?.html).toContain("0.2.0");
    expect(view?.html).toContain('data-action="update-dismiss"');
    expect(view?.html).toContain('aria-label="Dismiss update"');
    expect(updatePillView("0.2.0", { shownVersion: "0.2.0" })).toBeNull();
  });
});

describe("update settings in About", () => {
  it("uses stable and beta channels and clips long notes", () => {
    expect(UPDATE_CHANNEL_OPTIONS.map((option) => [option.value, option.label])).toEqual([
      ["stable", "Stable"],
      ["beta", "Beta"],
    ]);
    expect(shortUpdateNotes("\n\nFixes and polish.\nMore details")).toBe("Fixes and polish.");
    expect(shortUpdateNotes("x".repeat(200)).length).toBe(160);
    const about = read("src/settings/pages/AboutPage.tsx");
    expect(about).toContain('label="Automatic updates"');
    expect(about).toContain('label="Channel"');
    expect(about).toContain('label="Update ready"');
    expect(about).toContain("Install & restart");
    expect(about).toContain('"update_save"');
    expect(about).toContain('"update://available"');
  });
});

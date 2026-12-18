import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

const appRoot = path.resolve(import.meta.dirname, "..");

describe("overlay bundle", () => {
  it("scene3d_loaded_lazily", () => {
    const overlaySource = readFileSync(path.join(appRoot, "src/companion/overlay.ts"), "utf8");
    expect(overlaySource).toMatch(/import\("\.\.\/annotate\/scene3d"\)/);
    expect(overlaySource).not.toMatch(/^import\s+\{?\s*Scene3dPainter/m);

    const assets = path.join(appRoot, "dist/assets");
    if (!existsSync(assets)) return;
    const files = readdirSync(assets).filter((name) => name.endsWith(".js"));
    const overlays = files.filter((name) => /^overlay-.*\.js$/.test(name));
    expect(overlays.length).toBeGreaterThan(0);
    for (const name of overlays) {
      expect(statSync(path.join(assets, name)).size).toBeLessThan(300 * 1024);
    }
    const lazy = files.filter((name) => !/^(overlay|island|onboarding|modelProviders|theme)-/.test(name));
    expect(lazy.length).toBeGreaterThan(0);
  });
});

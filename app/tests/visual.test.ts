// @vitest-environment node
import { spawn, type ChildProcess } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { inflateSync } from "node:zlib";
import { chromium, type Browser } from "playwright";
import pixelmatch from "pixelmatch";
import { afterAll, beforeAll, describe, expect, it } from "vitest";

interface Shot {
  file: string;
  state: Record<string, string | number | boolean>;
}

interface Decoded {
  width: number;
  height: number;
  data: Uint8Array;
}

const appRoot = path.resolve(import.meta.dirname, "..");
const repoRoot = path.resolve(appRoot, "..");
const shotsPath = path.join(repoRoot, "docs", "design", "ink", "tools", "shots.json");
const referenceDir = path.join(repoRoot, "docs", "design", "ink", "reference");
const PORT = 5199;
const BASE = `http://127.0.0.1:${PORT}`;
const MAX_DIFF = 0.02;

function paeth(a: number, b: number, c: number): number {
  const p = a + b - c;
  const pa = Math.abs(p - a);
  const pb = Math.abs(p - b);
  const pc = Math.abs(p - c);
  return pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
}

/** Minimal 8-bit non-interlaced PNG decoder (RGB/RGBA/grayscale) so pixelmatch gets raw RGBA. */
function decodePng(buffer: Buffer): Decoded {
  if (buffer.readUInt32BE(0) !== 0x89504e47 || buffer.readUInt32BE(4) !== 0x0d0a1a0a) throw new Error("not a PNG");
  let offset = 8;
  let width = 0;
  let height = 0;
  let bitDepth = 0;
  let colourType = 0;
  let interlace = 0;
  const idat: Buffer[] = [];
  while (offset < buffer.length) {
    const length = buffer.readUInt32BE(offset);
    const type = buffer.toString("ascii", offset + 4, offset + 8);
    const body = buffer.subarray(offset + 8, offset + 8 + length);
    if (type === "IHDR") {
      width = body.readUInt32BE(0);
      height = body.readUInt32BE(4);
      bitDepth = body[8] ?? 0;
      colourType = body[9] ?? 0;
      interlace = body[12] ?? 0;
    } else if (type === "IDAT") {
      idat.push(body);
    } else if (type === "IEND") {
      break;
    }
    offset += 12 + length;
  }
  if (bitDepth !== 8 || interlace !== 0) throw new Error(`unsupported PNG (depth ${bitDepth}, interlace ${interlace})`);
  const channels = colourType === 6 ? 4 : colourType === 2 ? 3 : colourType === 4 ? 2 : colourType === 0 ? 1 : 0;
  if (!channels) throw new Error(`unsupported PNG colour type ${colourType}`);
  const raw = inflateSync(Buffer.concat(idat));
  const rowLength = width * channels;
  const pixels = new Uint8Array(height * rowLength);
  let read = 0;
  for (let y = 0; y < height; y += 1) {
    const filter = raw[read] ?? 0;
    read += 1;
    for (let x = 0; x < rowLength; x += 1) {
      const value = raw[read + x] ?? 0;
      const left = x >= channels ? pixels[y * rowLength + x - channels] ?? 0 : 0;
      const up = y > 0 ? pixels[(y - 1) * rowLength + x] ?? 0 : 0;
      const upLeft = y > 0 && x >= channels ? pixels[(y - 1) * rowLength + x - channels] ?? 0 : 0;
      let out = value;
      if (filter === 1) out = value + left;
      else if (filter === 2) out = value + up;
      else if (filter === 3) out = value + Math.floor((left + up) / 2);
      else if (filter === 4) out = value + paeth(left, up, upLeft);
      pixels[y * rowLength + x] = out & 0xff;
    }
    read += rowLength;
  }
  const rgba = new Uint8Array(width * height * 4);
  for (let i = 0; i < width * height; i += 1) {
    const p = i * channels;
    if (channels === 4) {
      rgba[i * 4] = pixels[p] ?? 0;
      rgba[i * 4 + 1] = pixels[p + 1] ?? 0;
      rgba[i * 4 + 2] = pixels[p + 2] ?? 0;
      rgba[i * 4 + 3] = pixels[p + 3] ?? 0;
    } else if (channels === 3) {
      rgba[i * 4] = pixels[p] ?? 0;
      rgba[i * 4 + 1] = pixels[p + 1] ?? 0;
      rgba[i * 4 + 2] = pixels[p + 2] ?? 0;
      rgba[i * 4 + 3] = 255;
    } else if (channels === 2) {
      const grey = pixels[p] ?? 0;
      rgba[i * 4] = grey;
      rgba[i * 4 + 1] = grey;
      rgba[i * 4 + 2] = grey;
      rgba[i * 4 + 3] = pixels[p + 1] ?? 255;
    } else {
      const grey = pixels[p] ?? 0;
      rgba[i * 4] = grey;
      rgba[i * 4 + 1] = grey;
      rgba[i * 4 + 2] = grey;
      rgba[i * 4 + 3] = 255;
    }
  }
  return { width, height, data: rgba };
}

function compare(expected: Decoded, actual: Decoded): { diff: number; total: number; pct: number; note: string } {
  const width = Math.max(expected.width, actual.width);
  const height = Math.max(expected.height, actual.height);
  const pad = (image: Decoded): Uint8Array => {
    if (image.width === width && image.height === height) return image.data;
    const out = new Uint8Array(width * height * 4);
    for (let y = 0; y < image.height; y += 1) {
      out.set(image.data.subarray(y * image.width * 4, (y + 1) * image.width * 4), y * width * 4);
    }
    return out;
  };
  const a = pad(expected);
  const b = pad(actual);
  const diff = pixelmatch(a, b, null, width, height, { threshold: 0.1 });
  const total = width * height;
  const note = expected.width === actual.width && expected.height === actual.height ? "" : ` (sizes ${expected.width}x${expected.height} vs ${actual.width}x${actual.height})`;
  return { diff, total, pct: (diff / total) * 100, note };
}

async function waitForServer(url: string): Promise<void> {
  const deadline = Date.now() + 45_000;
  while (Date.now() < deadline) {
    try {
      const response = await fetch(url);
      if (response.ok) return;
    } catch {
      // Vite still starting.
    }
    await new Promise<void>((resolve) => {
      setTimeout(resolve, 250);
    });
  }
  throw new Error("Vite dev server did not start in time");
}

describe.skipIf(!existsSync(shotsPath))("Ink visual match", () => {
  let server: ChildProcess | null = null;
  let browser: Browser | null = null;

  beforeAll(async () => {
    const viteBin = path.join(appRoot, "node_modules", "vite", "bin", "vite.js");
    server = spawn(process.execPath, [viteBin, "--host", "127.0.0.1", "--port", String(PORT), "--strictPort"], {
      cwd: appRoot,
      stdio: "ignore",
      windowsHide: true,
    });
    await waitForServer(`${BASE}/preview.html`);
    for (const channel of ["msedge", "chrome"]) {
      try {
        browser = await chromium.launch({ channel });
        break;
      } catch {
        // Try the next installed browser; never download one.
      }
    }
    if (!browser) throw new Error("No Edge or Chrome is installed for the visual check.");
  }, 90_000);

  afterAll(async () => {
    if (browser) await browser.close().catch(() => undefined);
    if (server) {
      server.kill();
      server = null;
    }
  });

  it(
    "visual_match_per_screen",
    async () => {
      if (!browser) throw new Error("browser missing");
      const shots = JSON.parse(readFileSync(shotsPath, "utf8")) as Shot[];
      const context = await browser.newContext({
        viewport: { width: 1280, height: 1000 },
        deviceScaleFactor: 1,
        reducedMotion: "reduce",
        colorScheme: "light",
      });
      const failures: string[] = [];
      const missing: string[] = [];
      const results: string[] = [];
      for (const shot of shots) {
        const referencePath = path.join(referenceDir, shot.file);
        if (!existsSync(referencePath)) {
          missing.push(shot.file);
          failures.push(`${shot.file}: reference missing`);
          continue;
        }
        const page = await context.newPage();
        const pageErrors: string[] = [];
        const external: string[] = [];
        page.on("pageerror", (error) => pageErrors.push(String(error)));
        await page.route("**/*", (route) => {
          const url = route.request().url();
          if (url.startsWith(`${BASE}/`) || url.startsWith("data:") || url.startsWith("blob:")) return route.continue();
          external.push(url);
          return route.abort();
        });
        const query = new URLSearchParams();
        for (const [key, value] of Object.entries(shot.state)) query.set(key, String(value));
        await page.goto(`${BASE}/preview.html?${query.toString()}`, { waitUntil: "load" });
        await page.waitForSelector(".pv-stage[data-preview-ready='true']", { timeout: 30_000 });
        const fontsOk = await page.evaluate(async () => {
          await document.fonts.ready;
          const geist = await document.fonts.load("16px Geist");
          const mono = await document.fonts.load("12px 'Geist Mono'");
          return geist.length > 0 && mono.length > 0 && document.fonts.check("16px Geist") && document.fonts.check("12px 'Geist Mono'");
        });
        if (!fontsOk) {
          failures.push(`${shot.file}: bundled Geist fonts did not load`);
          await page.close();
          continue;
        }
        if (shot.state.page === "voice") {
          const toggle = page.locator('[data-model="stt"] .ink-model-toggle');
          if ((await toggle.count()) === 0) {
            failures.push(`${shot.file}: Fluid Speech Pro details control missing`);
            await page.close();
            continue;
          }
          await toggle.click();
          await page.waitForTimeout(80);
        }
        await page.waitForTimeout(120);
        const stage = page.locator(".pv-stage");
        const screenshot = await stage.screenshot({ animations: "disabled" });
        // UPDATE_VISUAL=1 re-baselines the references after an intended visual change.
        if (process.env.UPDATE_VISUAL === "1") writeFileSync(referencePath, screenshot);
        const expected = decodePng(readFileSync(referencePath));
        const actual = decodePng(screenshot);
        const { diff, pct, note } = compare(expected, actual);
        const line = `${shot.file}: ${pct.toFixed(2)}% diff (${diff} px)${note}`;
        results.push(line);
        if (pct > MAX_DIFF * 100) failures.push(line);
        if (pageErrors.length > 0) failures.push(`${shot.file}: page errors: ${pageErrors.join(" | ")}`);
        if (external.length > 0) failures.push(`${shot.file}: external requests attempted: ${external.join(", ")}`);
        await page.close();
      }
      await context.close();
      for (const line of results) console.log(`visual ${line}`);
      if (missing.length > 0) console.log(`visual missing references: ${missing.join(", ")}`);
      expect(missing, "missing reference PNGs").toEqual([]);
      expect(failures, failures.join("\n")).toEqual([]);
    },
    240_000,
  );
});

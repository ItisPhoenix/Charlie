/**
 * UTF-8 gate for all shipped Charlie text.
 *
 * Fails on invalid UTF-8 bytes, byte-order marks, replacement characters and
 * the common mojibake signatures produced by CP1252/UTF-8 confusion. Source,
 * Rust, public metadata, scripts and (optionally) the built dist are checked.
 *
 * Mojibake literals are assembled from code points so this checker cannot flag
 * its own source.
 */
import { readdirSync, readFileSync } from "node:fs";
import { extname, join, relative, resolve } from "node:path";

const TEXT_EXTS = new Set([".ts", ".tsx", ".css", ".html", ".json", ".mjs", ".js", ".rs", ".toml", ".svg"]);
const ROOT_DIRS = ["src", "src-tauri/src", "public", "scripts"];
const ROOT_FILES = [
  "index.html",
  "settings.html",
  "island.html",
  "onboarding.html",
  "package.json",
  "tsconfig.json",
  "vite.config.ts",
  "src-tauri/Cargo.toml",
  "src-tauri/tauri.conf.json",
];

const A_TILDE = String.fromCharCode(0x00c3);
const A_CIRCUMFLEX = String.fromCharCode(0x00c2);
const A_CIRCUMFLEX_SMALL = String.fromCharCode(0x00e2);
const EURO = String.fromCodePoint(0x20ac);
const ETH = String.fromCharCode(0x00f0);
const Y_DIAERESIS = String.fromCharCode(0x00fd);

const MOJIBAKE = [
  { name: "Ã+Latin-1", re: new RegExp(`${A_TILDE}[\\u0080-\\u00ff]`, "g") },
  { name: "Â+punctuation", re: new RegExp(`${A_CIRCUMFLEX}[\\u00a0-\\u00bf]`, "g") },
  { name: "â€+punctuation", re: new RegExp(`${A_CIRCUMFLEX_SMALL}${EURO}[\\u0098-\\u00ff\\u2000-\\u206f]`, "g") },
  { name: "ðŸ+byte", re: new RegExp(`${ETH}${Y_DIAERESIS}[\\u0080-\\u00bf]`, "g") },
  { name: "replacement character", re: /\uFFFD/g },
];

function findFiles(root, includeDist) {
  const files = ROOT_FILES.map((name) => join(root, name));
  for (const dir of ROOT_DIRS) collect(join(root, dir), files);
  if (includeDist) collect(join(root, "dist"), files);
  return files.filter((file) => TEXT_EXTS.has(extname(file)));
}

function collect(dir, output) {
  let entries;
  try {
    entries = readdirSync(dir, { withFileTypes: true });
  } catch {
    return;
  }
  for (const entry of entries) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) collect(path, output);
    else if (TEXT_EXTS.has(extname(path))) output.push(path);
  }
}

function lineOf(text, index) {
  return text.slice(0, index).split(/\r?\n/).length;
}

/** Checks one decoded text file. Returns { ok, issues }. */
export function scanText(name, text) {
  const issues = [];
  if (text.charCodeAt(0) === 0xfeff) issues.push({ name, line: 1, kind: "UTF-8 BOM", detail: "remove the byte-order mark" });
  if (/\.html$/i.test(name) && !/<meta\s+charset=["']?UTF-8["']?\s*\/?>/i.test(text)) {
    issues.push({ name, line: 1, kind: "missing charset", detail: 'add <meta charset="UTF-8">' });
  }
  for (const pattern of MOJIBAKE) {
    pattern.re.lastIndex = 0;
    for (const match of text.matchAll(pattern.re)) {
      issues.push({ name, line: lineOf(text, match.index), kind: pattern.name, detail: JSON.stringify(match[0]) });
    }
  }
  return { ok: issues.length === 0, issues };
}

/** Checks the workspace. Returns { ok, files, issues }. */
export function scanWorkspace(root = process.cwd(), includeDist = false) {
  const files = findFiles(root, includeDist);
  const issues = [];
  const decoder = new TextDecoder("utf-8", { fatal: true });
  for (const file of files) {
    const name = relative(root, file).replaceAll("\\", "/");
    let text;
    try {
      text = decoder.decode(readFileSync(file));
    } catch {
      issues.push({ name, line: 0, kind: "invalid UTF-8", detail: "file is not valid UTF-8" });
      continue;
    }
    issues.push(...scanText(name, text).issues);
  }
  return { ok: issues.length === 0, files: files.length, issues };
}

const invokedDirectly = process.argv[1] && resolve(process.argv[1]) === import.meta.filename;
if (invokedDirectly) {
  const result = scanWorkspace(process.cwd(), process.argv.includes("--dist"));
  if (result.ok) {
    console.log(`encoding OK: ${result.files} UTF-8 files checked`);
  } else {
    console.error(`encoding FAILED: ${result.issues.length} issue(s) in ${result.files} files`);
    for (const issue of result.issues) {
      console.error(`  ${issue.name}:${issue.line} ${issue.kind} ${issue.detail}`);
    }
    process.exitCode = 1;
  }
}

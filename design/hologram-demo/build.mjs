import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import esbuild from 'esbuild';

const root = path.dirname(fileURLToPath(import.meta.url));
const srcDir = path.join(root, 'src');
const distDir = path.join(root, 'dist');
const fontsDir = path.resolve(root, '../../app/src/ui/fonts');

async function fontFaceCss(family, filename) {
  const buf = await fs.readFile(path.join(fontsDir, filename));
  const b64 = buf.toString('base64');
  return `@font-face{font-family:"${family}";font-style:normal;font-weight:100 900;font-display:swap;src:url(data:font/woff2;base64,${b64}) format("woff2");}`;
}

async function build() {
  const [html, css, geist, geistMono, bundle] = await Promise.all([
    fs.readFile(path.join(srcDir, 'index.html'), 'utf8'),
    fs.readFile(path.join(srcDir, 'style.css'), 'utf8'),
    fontFaceCss('Geist', 'geist-latin.woff2'),
    fontFaceCss('Geist Mono', 'geist-mono-latin.woff2'),
    esbuild.build({
      entryPoints: [path.join(srcDir, 'main.mjs')],
      bundle: true,
      minify: true,
      format: 'iife',
      target: ['es2022'],
      write: false,
      legalComments: 'none',
    }),
  ]);

  const rawJs = bundle.outputFiles[0].text;
  const safeJs = rawJs.replace(/<\/script/gi, '<\\/script');
  const styleBlock = `<style>${geist}\n${geistMono}\n${css}</style>`;
  const scriptBlock = `<script>${safeJs}</script>`;

  const outHtml = html
    .replace('<link rel="stylesheet" href="./style.css" />', () => styleBlock)
    .replace('<script type="module" src="./main.mjs"></script>', () => scriptBlock);

  await fs.mkdir(distDir, { recursive: true });
  const outPath = path.join(distDir, 'index.html');
  await fs.writeFile(outPath, outHtml, 'utf8');

  const stat = await fs.stat(outPath);
  const kb = (stat.size / 1024).toFixed(1);
  console.log(`Built ${path.relative(root, outPath)} (${stat.size} bytes, ${kb} KiB)`);
}

build().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});

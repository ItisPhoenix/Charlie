# Charlie brand guide

The direction is **Margin notes**: graphite and paper grounds, ink lines, one hand-drawn highlighter swipe, and red-pencil marks kept for Stop and errors. Dark and light are the default looks, with flat fills only — no gradients, glow, blur, translucency or cyan/violet. An optional Glass finish wraps either look in translucent graphite or paper with a 1px light hairline and faint top sheen; it stays free of cyan, violet and glow.

## Name

**Charlie** — always one capital, never "CHARLIE" and not "Charlie Buddy" (the separate older app). "Charlie" names both the product and the pointer companion.

## Mark

The pointer mark is the comet pointer reduced to one filled arrow shape (`design/brand/mark.svg`), drawn in a 24×24 box:

```text
M6.2 3.6c0-.9 1-1.4 1.7-.8l11 9.4c.7.6.3 1.7-.6 1.8l-4.6.4c-.4 0-.7.2-.9.5l-2.6 3.9c-.5.8-1.7.4-1.8-.5z
```

It is filled with highlighter `#ffd84d` and outlined in `#1a1a1a` at 1.5 with round joins, using `vector-effect="non-scaling-stroke"` so the outline stays 1.5 at any size. Use the path as supplied; do not rotate or redraw it. The app icon (`design/icon.svg`) puts the mark centred on a graphite `#18181a` tile with corner radius 22 of 96. Installer artwork uses the same tile and mark.

## Wordmark

- "Charlie" is set in **Geist 600** with tight tracking, in one ink colour only: `#f4f1ea` on graphite, `#1a1a1a` on paper.
- A hand-drawn uneven highlighter swipe `#ffd84d` (one fixed shape, deterministic) sits under **"Ch"** only. It is part of the wordmark; do not put it under other letters.
- `design/brand/wordmark-dark.svg` is the light-ink version for dark or graphite grounds; `wordmark-light.svg` is the dark-ink version for paper or light grounds. Both backgrounds are transparent.
- SVG text uses the stack `Geist, Segoe UI, sans-serif`: Geist is used where the local font is available, otherwise Segoe UI Semibold. It does not fetch a web font.

## Palette

| Token | Hex | Role | Contrast notes |
|---|---|---|---|
| Graphite | `#18181a` | Dark ground; app icon tile; installer ground; default dark surface | Ink `#f4f1ea` on graphite: 15.7:1 |
| Paper | `#f6f3ec` | Light ground; paper surfaces | Ink `#1a1a1a` on paper: 15.7:1 |
| Ink, dark mode | `#f4f1ea` | Text, lines and icon strokes on graphite | 15.7:1 on `#18181a` |
| Ink, light mode | `#1a1a1a` | Text, lines and icon strokes on paper | 15.7:1 on `#f6f3ec` |
| Highlighter | `#ffd84d` | Hand-drawn swipe behind one live word; fill of the pointer mark | Ink `#1a1a1a` on highlighter: 12.8:1 |
| Red pencil | `#e5484d` | Stop and errors only | 4.5:1 on graphite; 3.5:1 on paper — use for marks, borders, icons or large bold text, and keep error copy in ink on paper |
| Support | `#8a877f` | Quiet metadata, hairlines, dot grid | 4.9:1 on graphite; 3.2:1 on paper — not body text on paper |
| Amber hand-back | existing app amber (reference `#f4b860`) | "Your turn" pill and field mark when control is handed back; unchanged | Reference dark ink on amber ~10:1; amber on graphite 10.0:1 |
| Glass (optional) | dark `rgba(24,24,26,.72)`, light `rgba(246,243,236,.86)` | Translucent finish behind the notch, island, floating pill, chat and on-screen cards when Glass is on | 1px light hairline and faint top sheen, 22px blur + 140% saturation; paper opacity is raised from the reference 64% so text keeps AA contrast over dark content |

## Type

Geist 500/600 for display and headings, Geist 400 for text; Geist Mono 400/500 for time, marks and micro labels. Both are bundled locally in `app/src/ui/fonts/` under SIL OFL 1.1. Diagrams and SVGs use `font-family="Geist, Segoe UI, sans-serif"` with Geist Mono falling back to Consolas/monospace; no web fonts.

## Highlighter rule

One live word at a time. The highlighter `#ffd84d` is a hand-drawn uneven swipe behind a single live word or state such as the active tab, Listening, the playing track or the active step, with ink text over it. Text under 13px (tabs, chips, steps) uses the same shape as a shorter underline at about 45% height in the surface's ink so it stays legible. The shape is fixed and deterministic — never randomised per render, animated or redrawn. The fixed wordmark swipe under "Ch" is the only other standing use, and the same highlighter fills the pointer mark.

Never highlight two live words on one surface, never use it for static labels, selection or decoration, and never gradient, glow, rotate or randomise it.

## Red-pencil rule

Red pencil `#e5484d` marks **Stop and errors only**: Stop controls, error carets and notes, failed or stop states. It stays rare. Do not use it for brand, emphasis, success or ordinary navigation. On paper, pair it with ink text (red is below 4.5:1 there but fine for marks, icons and large bold labels).

## Amber hand-back

The amber "Your turn" pill and its field mark stay exactly as the existing app draws them. Amber is reserved for a hard-stop hand-back (password, CAPTCHA, card, UAC) and is not a second brand accent: it does not replace red pencil for Stop/errors or highlighter for live state.

## Dark, light and the optional Glass finish

Two grounds: graphite `#18181a` (dark) and paper `#f6f3ec` (light). Use ink `#f4f1ea` on graphite and `#1a1a1a` on paper. The app icon, installer artwork and social banner use graphite; diagrams use paper.

Dark and light are the default looks and use flat fills only — no translucency, gradients, glow, cyan or violet. **Glass** (`Island → Look → Glass`, `ui.json` → `glassNotch`, off by default) is an optional finish of either look: translucent graphite or paper surfaces with a 1px light hairline, a faint top sheen and 22px backdrop blur at 140% saturation. Paper glass is more opaque than the reference 64% so body and muted text keep AA contrast over dark content. The hand-drawn highlighter, red-pencil marks and amber hand-back stay solid on glass for contrast; never use cyan, violet or glow in glass.

## Do / don't

1. **Do** put one hand-drawn highlighter swipe behind the single live word, and use `#ffd84d` as the fill of the pointer mark.
2. **Do** keep red pencil for Stop and errors only, and leave the amber hand-back unchanged.
3. **Do** set text and lines in ink on a graphite or paper ground with Geist and Geist Mono.
4. **Don't** add gradients, glow, cyan or violet to the default dark and light looks; the optional Glass finish is limited to the faint top sheen, 22px blur and light hairline, and highlighter, red pencil and amber stay solid on glass.
5. **Don't** highlight more than one word at once or use highlighter as decoration.
6. **Don't** recolor or redraw the pointer mark, restyle or randomise the wordmark swipe, or use red pencil outside Stop and errors.

## Assets

- `design/icon.svg` — app icon source (graphite tile, pointer mark, 1.5 `#1a1a1a` outline).
- `app/src-tauri/icons/` — icon set generated by `pnpm tauri icon ../design/icon.svg` from `app/`.
- `design/brand/wordmark-dark.svg`, `wordmark-light.svg` — wordmark for graphite and paper.
- `design/brand/mark.svg` — pointer mark on transparent.
- `design/brand/banner.svg` and `banner.png` — 1280×320 README banner (graphite, wordmark, pointer mark and cursor).
- `design/brand/social-preview.svg` and `social-preview.png` — 1280×640 social preview.
- `design/installer/header.bmp` (150×57) and `sidebar.bmp` (164×314) — 24-bit NSIS artwork, wired under `bundle.windows.nsis` in `app/src-tauri/tauri.conf.json`.
- `docs/img/*.svg` — paper-ground diagrams for `docs/HOW-IT-WORKS.md`.

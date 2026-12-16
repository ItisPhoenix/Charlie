import "../vendor/sakuga/core.js";

type Options = Record<string, number | string | boolean>;
type At = (x: number, y: number, options?: Options) => void;

/** The parts of the vendored Sakuga VFX core the island draws with; it paints on one canvas over the window. */
interface Sakuga {
  tune: { fxScale: number; sfxSize: number };
  P: { line: string; shade: string; shadeDeep: string; accent: string; sfx: [string, string] };
  puff: At;
  burst: At;
  kira: At;
  ring: At;
  impactFlash: At;
  brakeDust: At;
  groundSlamSmoke: At;
  starNova: At;
  ticks: At;
  shards: At;
  splashCrown: At;
  suctionLines(x: number, y: number, rx?: number, ry?: number, options?: Options): void;
  windRibbon: At;
  smokeRingWisp: At;
  afterimageDash(x0: number, x1: number, y: number, options?: Options): void;
  sfx(word: string, x: number, y: number, options?: Options): void;
}

const fx = (window as unknown as { SakugaFX?: Sakuga }).SakugaFX;
if (fx) {
  fx.tune.fxScale = 0.45;
  fx.tune.sfxSize = 0.5;
  Object.assign(fx.P, { line: "#7a2cff", shade: "#2be4ea", shadeDeep: "#1a8fa8", accent: "#ff3df2", sfx: ["#0b0b10", "#ffffff"] });
}

/** Where an effect lands: the centre of an element, or a given point. */
export interface Spot {
  x: number;
  y: number;
}

export const centre = (element: Element): Spot => {
  const box = element.getBoundingClientRect();
  return { x: box.left + box.width / 2, y: box.top + box.height / 2 };
};

/** Every island reaction by name, so the island says what happened and this module says how it looks. */
const REACTIONS = {
  /** A button press: a 2-frame impact flash and a click word. */
  press: (s: Spot) => {
    fx?.impactFlash(s.x, s.y, { r: 40 });
    fx?.sfx("kachi", s.x + 18, s.y - 14, { size: 44 });
  },
  /** Launching an app: a starburst and ドン! */
  launch: (s: Spot) => {
    fx?.burst(s.x, s.y, { r: 30 });
    fx?.sfx("don", s.x, s.y - 22, { size: 56 });
  },
  /** Opening: the island pops out with a ring of smoke. */
  open: (s: Spot) => {
    fx?.ring(s.x, s.y, { rx: 120, ry: 14, life: 0.4 });
    fx?.puff(s.x - 140, s.y, { n: 4, size: 10, vx: -30 });
    fx?.puff(s.x + 140, s.y, { n: 4, size: 10, vx: 30 });
  },
  /** A new page picked: a sparkle and a swish. */
  pick: (s: Spot) => {
    fx?.kira(s.x - 60, s.y, { r: 8 });
    fx?.sfx("shun", s.x + 40, s.y - 14, { size: 38 });
  },
  /** A new clipboard entry lands with a liquid crown. */
  clip: (s: Spot) => {
    fx?.splashCrown(s.x, s.y, { w: 90, h: 36 });
    fx?.sfx("pon", s.x + 30, s.y - 18, { size: 36 });
  },
  /** Files dragged over the island: it draws them in. */
  pull: (s: Spot) => {
    fx?.suctionLines(s.x, s.y, 150, 30, { n: 18 });
    fx?.sfx("gogo", s.x, s.y - 26, { size: 46 });
  },
  /** A text field takes focus: ink ticks fly off its corner. */
  focus: (s: Spot) => fx?.ticks(s.x - 6, s.y - 4, { dir: -1.05, n: 3, r: 5, len: 17, fan: 0.36, life: 0.5 }),
  /** A key lands: dust at the caret, now and then a chip. */
  key: (s: Spot) => {
    fx?.puff(s.x, s.y + 10, { size: 5, n: 2, vy: -22, life: 0.4 });
    if (Math.random() < 0.35) fx?.shards(s.x, s.y + 6, { n: 2, speed: 110, size: 3, life: 0.5 });
  },
  /** A popup: a small sparkle. */
  pop: (s: Spot) => fx?.kira(s.x, s.y, { r: 7 }),
  /** Files land on the shelf: a crater slam. */
  drop: (s: Spot) => {
    fx?.groundSlamSmoke(s.x, s.y, { halfW: 160, height: 60, bolts: false });
    fx?.sfx("dogon", s.x, s.y - 30, { size: 70 });
  },
  /** The shelf empties in a smoke ring. */
  clear: (s: Spot) => {
    fx?.smokeRingWisp(s.x, s.y, { r: 30 });
    fx?.sfx("pon", s.x, s.y - 16, { size: 40 });
  },
  /** Copying: a camera-shutter flash. */
  copy: (s: Spot) => {
    fx?.impactFlash(s.x, s.y, { r: 36 });
    fx?.sfx("kasha", s.x, s.y - 18, { size: 46 });
  },
  /** A Chief task finished: a star nova and キラァン!! */
  done: (s: Spot) => {
    fx?.starNova(s.x, s.y, { r: 60 });
    fx?.sfx("kiraan", s.x, s.y + 26, { size: 64 });
  },
  /** The mic goes quiet with a snap. */
  mute: (s: Spot) => fx?.sfx("pachin", s.x, s.y - 14, { size: 44 }),
  /** A seek lands: a gust of wind. */
  seek: (s: Spot) => fx?.windRibbon(s.x, s.y, { len: 70, thick: 6 }),
  /** Play: a soft pop. */
  play: (s: Spot) => {
    fx?.kira(s.x, s.y, { r: 9 });
    fx?.sfx("pon", s.x + 16, s.y - 14, { size: 42 });
  },
  /** Pause: a hush. */
  pause: (s: Spot) => fx?.sfx("shu", s.x + 16, s.y - 14, { size: 40 }),
  /** Next track: a streak to the right. */
  next: (s: Spot) => {
    fx?.afterimageDash(s.x - 30, s.x + 10, s.y, { w: 22, h: 22, r: 11 });
    fx?.sfx("byun", s.x + 14, s.y - 16, { size: 40 });
  },
  /** Previous track: a streak to the left. */
  previous: (s: Spot) => {
    fx?.afterimageDash(s.x + 30, s.x - 10, s.y, { w: 22, h: 22, r: 11 });
    fx?.sfx("byun", s.x - 14, s.y - 16, { size: 40 });
  },
  /** A file leaves the shelf in a puff. */
  remove: (s: Spot) => fx?.puff(s.x, s.y, { n: 5, size: 8 }),
  /** A volume step: a spark at the level, a roar at full and a hush at silence. */
  volume: (s: Spot) => fx?.kira(s.x, s.y, { r: 5 }),
  loud: (s: Spot) => {
    fx?.burst(s.x, s.y, { r: 22 });
    fx?.sfx("buon", s.x, s.y - 18, { size: 48 });
  },
  silent: (s: Spot) => {
    fx?.smokeRingWisp(s.x, s.y, { r: 18 });
    fx?.sfx("shu", s.x, s.y - 16, { size: 40 });
  },
} satisfies Record<string, (spot: Spot) => void>;

export type Reaction = keyof typeof REACTIONS;

/** Plays a reaction unless the companion runs with reduced motion (the core also skips under the system setting). */
export function react(reaction: Reaction, spot: Spot, host: Element): void {
  if (!fx || host.closest(".reduced-motion")) return;
  REACTIONS[reaction](spot);
}

/** A tab switch: the highlight flash-steps across with afterimages and skids to a stop. */
export function dash(from: Spot, to: Spot, host: Element): void {
  if (!fx || host.closest(".reduced-motion") || Math.abs(to.x - from.x) < 4) return;
  fx.afterimageDash(from.x, to.x, to.y, { w: 44, h: 22, r: 11 });
  fx.brakeDust(to.x, to.y + 8, { dir: Math.sign(to.x - from.x), scale: 0.5 });
  fx.sfx("shun", to.x, to.y - 18, { size: 40 });
}

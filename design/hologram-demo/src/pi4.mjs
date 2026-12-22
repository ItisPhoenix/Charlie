export const BOARD = Object.freeze({
  width: 85,
  depth: 56,
  thickness: 1.4,
  cornerRadius: 3,
  holeDrill: 2.7,
  holeRing: 6.0,
  holes: Object.freeze([
    Object.freeze({ x: 3.5, y: 3.5 }),
    Object.freeze({ x: 61.5, y: 3.5 }),
    Object.freeze({ x: 3.5, y: 52.5 }),
    Object.freeze({ x: 61.5, y: 52.5 }),
  ]),
});

export const DEFAULT_LABELS = Object.freeze([
  'soc',
  'ram',
  'gpio',
  'usb3',
  'ethernet',
  'usbc',
]);

// All dimensions are millimetres; origin is the bottom-left board corner seen from above.
export const PARTS = Object.freeze([
  Object.freeze({
    id: 'gpio',
    name: 'GPIO header',
    x: 32.5,
    y: 52.5,
    w: 50.8,
    d: 5.0,
    h: 8.5,
    side: 'top',
    explode: 19,
    info: '40 pins to connect sensors, lights and motors.',
    say: 'Along the top edge sits the 40-pin GPIO header for connecting sensors, lights and motors.',
    view: Object.freeze({ yaw: -16, pitch: 38, zoom: 1.25 }),
  }),
  Object.freeze({
    id: 'soc',
    name: 'Processor',
    x: 29.25,
    y: 32.5,
    w: 15,
    d: 15,
    h: 2.4,
    side: 'top',
    explode: 12,
    info: 'BCM2711, four cores at up to 1.8 GHz.',
    say: 'At the centre is the BCM2711 processor, with four cores running at up to 1.8 GHz.',
    view: Object.freeze({ yaw: -22, pitch: 44, zoom: 1.38 }),
  }),
  Object.freeze({
    id: 'ram',
    name: 'Memory',
    x: 45,
    y: 32.5,
    w: 11.7,
    d: 14.8,
    h: 1.0,
    side: 'top',
    explode: 9,
    info: '1, 2, 4 or 8 GB depending on the model.',
    say: 'Right beside it is the memory chip, 1, 2, 4 or 8 gigabytes depending on the model.',
    view: Object.freeze({ yaw: 14, pitch: 46, zoom: 1.4 }),
  }),
  Object.freeze({
    id: 'wifi',
    name: 'Wi-Fi and Bluetooth',
    x: 12.1,
    y: 42.6,
    w: 10.6,
    d: 12.8,
    h: 1.6,
    side: 'top',
    explode: 10.5,
    info: 'Dual-band Wi-Fi and Bluetooth 5.0.',
    say: 'Under this stamped metal shield sit dual-band Wi-Fi and Bluetooth 5.0.',
    view: Object.freeze({ yaw: -42, pitch: 42, zoom: 1.36 }),
  }),
  Object.freeze({
    id: 'usbctl',
    name: 'USB controller',
    x: 59.6,
    y: 24,
    w: 8,
    d: 8,
    h: 0.9,
    side: 'top',
    explode: 8,
    info: 'PCIe controller chip driving the four USB ports.',
    say: 'This controller chip drives all four USB ports on the right edge.',
    view: Object.freeze({ yaw: 24, pitch: 46, zoom: 1.45 }),
  }),
  Object.freeze({
    id: 'ethphy',
    name: 'Ethernet chip',
    x: 58.6,
    y: 37.9,
    w: 6,
    d: 6,
    h: 0.9,
    side: 'top',
    explode: 8.5,
    info: 'Network transceiver linked to the Gigabit port.',
    say: 'The Ethernet transceiver connects the processor to the Gigabit jack.',
    view: Object.freeze({ yaw: 26, pitch: 48, zoom: 1.45 }),
  }),
  Object.freeze({
    id: 'pmic',
    name: 'Power chip',
    x: 9.95,
    y: 12,
    w: 5.1,
    d: 5.1,
    h: 0.9,
    side: 'top',
    explode: 7.5,
    info: 'Regulates power rails for the processor and board.',
    say: 'This power management chip regulates the voltage rails across the board.',
    view: Object.freeze({ yaw: -38, pitch: 46, zoom: 1.45 }),
  }),
  Object.freeze({
    id: 'ethernet',
    name: 'Ethernet port',
    x: 77.4,
    y: 45.75,
    w: 21.4,
    d: 15.7,
    h: 13.5,
    side: 'top',
    explode: 24,
    info: 'Gigabit Ethernet.',
    say: 'At the top right is the Gigabit Ethernet port, with eight gold contacts inside.',
    view: Object.freeze({ yaw: 64, pitch: 22, zoom: 1.32 }),
  }),
  Object.freeze({
    id: 'usb3',
    name: 'USB 3.0 ports',
    x: 79.25,
    y: 27,
    w: 17.7,
    d: 13.1,
    h: 16,
    side: 'top',
    explode: 26,
    info: 'Two stacked high-speed USB 3.0 sockets.',
    say: 'The blue-tongued stack holds two faster USB 3.0 ports.',
    view: Object.freeze({ yaw: 68, pitch: 18, zoom: 1.34 }),
  }),
  Object.freeze({
    id: 'usb2',
    name: 'USB 2.0 ports',
    x: 79.25,
    y: 9,
    w: 17.7,
    d: 13.1,
    h: 16,
    side: 'top',
    explode: 22,
    info: 'Two stacked USB 2.0 sockets for peripherals.',
    say: 'Beside them are two USB 2.0 ports for a keyboard, mouse or accessories.',
    view: Object.freeze({ yaw: 68, pitch: 20, zoom: 1.34 }),
  }),
  Object.freeze({
    id: 'usbc',
    name: 'USB-C power',
    x: 11.2,
    y: 2.6,
    w: 8.9,
    d: 7.4,
    h: 3.2,
    side: 'top',
    explode: 11,
    info: '5 volts, 3 amps.',
    say: 'Power enters through this USB-C port, rated for 5 volts and 3 amps.',
    view: Object.freeze({ yaw: -24, pitch: 18, zoom: 1.48 }),
  }),
  Object.freeze({
    id: 'hdmi0',
    name: 'Micro HDMI 0',
    x: 26.0,
    y: 2.6,
    w: 6.5,
    d: 7.6,
    h: 3.0,
    side: 'top',
    explode: 12.5,
    info: 'Two screens, up to 4K.',
    say: 'These two micro HDMI ports drive two screens, up to 4K.',
    view: Object.freeze({ yaw: -8, pitch: 20, zoom: 1.44 }),
  }),
  Object.freeze({
    id: 'hdmi1',
    name: 'Micro HDMI 1',
    x: 39.5,
    y: 2.6,
    w: 6.5,
    d: 7.6,
    h: 3.0,
    side: 'top',
    explode: 12.5,
    info: 'Two screens, up to 4K.',
    say: 'The second micro HDMI port pairs with the first for dual displays.',
    view: Object.freeze({ yaw: 8, pitch: 20, zoom: 1.44 }),
  }),
  Object.freeze({
    id: 'audio',
    name: 'Audio and video jack',
    x: 54.0,
    y: 5,
    w: 7,
    d: 15,
    h: 6.0,
    side: 'top',
    explode: 15,
    info: '3.5 mm stereo audio and composite video socket.',
    say: 'A 3.5 millimetre jack handles stereo audio and composite video.',
    view: Object.freeze({ yaw: 20, pitch: 20, zoom: 1.38 }),
  }),
  Object.freeze({
    id: 'camera',
    name: 'Camera connector',
    x: 46.5,
    y: 11.5,
    w: 3,
    d: 22,
    h: 5.5,
    side: 'top',
    explode: 16,
    info: 'Flat-cable CSI connector for a camera module.',
    say: 'This flat-cable slot takes a camera module.',
    view: Object.freeze({ yaw: 28, pitch: 38, zoom: 1.34 }),
  }),
  Object.freeze({
    id: 'display',
    name: 'Display connector',
    x: 4,
    y: 28,
    w: 3,
    d: 22,
    h: 5.5,
    side: 'top',
    explode: 16,
    info: 'Flat-cable DSI connector for a touchscreen display.',
    say: 'On the left edge is the flat-cable connector for a display.',
    view: Object.freeze({ yaw: -54, pitch: 36, zoom: 1.34 }),
  }),
  Object.freeze({
    id: 'poe',
    name: 'PoE pins',
    x: 61.5,
    y: 46.36,
    w: 5,
    d: 5,
    h: 8.5,
    side: 'top',
    explode: 19,
    info: '4-pin header for a Power over Ethernet add-on.',
    say: 'These four pins accept a Power over Ethernet add-on board.',
    view: Object.freeze({ yaw: 28, pitch: 38, zoom: 1.4 }),
  }),
  Object.freeze({
    id: 'sd',
    name: 'microSD slot',
    x: 7.5,
    y: 28,
    w: 15,
    d: 14,
    h: 1.5,
    side: 'bottom',
    explode: -18,
    info: 'Holds the operating system and your files.',
    say: 'Flip underneath and you find the microSD slot, which holds the operating system and your files.',
    view: Object.freeze({ yaw: -145, pitch: -42, zoom: 1.36 }),
  }),
]);

export const PART_BY_ID = Object.freeze(
  Object.fromEntries(PARTS.map((p) => [p.id, p])),
);

export const TOUR_BEATS = Object.freeze([
  Object.freeze({ ids: Object.freeze(['soc']), flip: false, say: PART_BY_ID.soc.say }),
  Object.freeze({ ids: Object.freeze(['ram']), flip: false, say: PART_BY_ID.ram.say }),
  Object.freeze({ ids: Object.freeze(['gpio']), flip: false, say: PART_BY_ID.gpio.say }),
  Object.freeze({ ids: Object.freeze(['usb3']), flip: false, say: PART_BY_ID.usb3.say }),
  Object.freeze({ ids: Object.freeze(['ethernet']), flip: false, say: PART_BY_ID.ethernet.say }),
  Object.freeze({ ids: Object.freeze(['hdmi0', 'hdmi1']), flip: false, say: PART_BY_ID.hdmi0.say }),
  Object.freeze({ ids: Object.freeze(['usbc']), flip: false, say: PART_BY_ID.usbc.say }),
  Object.freeze({ ids: Object.freeze(['wifi']), flip: false, say: PART_BY_ID.wifi.say }),
  Object.freeze({ ids: Object.freeze(['sd']), flip: true, say: PART_BY_ID.sd.say }),
  Object.freeze({
    ids: Object.freeze([]),
    flip: false,
    say: 'That is the Raspberry Pi 4, a complete computer on one credit-card-sized board.',
  }),
]);

export function boardToWorld(x, y, z = 0) {
  return { x: x - BOARD.width / 2, y: z, z: BOARD.depth / 2 - y };
}

export function partBounds(part) {
  return {
    minX: part.x - part.w / 2,
    maxX: part.x + part.w / 2,
    minY: part.y - part.d / 2,
    maxY: part.y + part.d / 2,
  };
}

export function rectsOverlap(a, b, pad = 0) {
  return (
    a.minX - pad < b.maxX &&
    a.maxX + pad > b.minX &&
    a.minY - pad < b.maxY &&
    a.maxY + pad > b.minY
  );
}

function mulberry32(seed) {
  let a = seed >>> 0;
  return function next() {
    a |= 0;
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function isInsideBoardWithMargin(x, y, halfW, halfD, margin) {
  const minX = x - halfW;
  const maxX = x + halfW;
  const minY = y - halfD;
  const maxY = y + halfD;
  if (
    minX < margin ||
    maxX > BOARD.width - margin ||
    minY < margin ||
    maxY > BOARD.depth - margin
  ) {
    return false;
  }
  // Keep clear of rounded corner arcs.
  const r = BOARD.cornerRadius;
  const corners = [
    [r, r],
    [BOARD.width - r, r],
    [r, BOARD.depth - r],
    [BOARD.width - r, BOARD.depth - r],
  ];
  for (const [cx, cy] of corners) {
    const dx = Math.max(0, Math.abs(x - cx) - (r - margin));
    const dy = Math.max(0, Math.abs(y - cy) - (r - margin));
    if (
      (x < r || x > BOARD.width - r) &&
      (y < r || y > BOARD.depth - r) &&
      dx * dx + dy * dy > 0.001
    ) {
      return false;
    }
  }
  return true;
}

function hitsHole(rect, pad = 0.5) {
  const r = BOARD.holeRing / 2 + pad;
  for (const h of BOARD.holes) {
    const nx = Math.max(rect.minX, Math.min(h.x, rect.maxX));
    const ny = Math.max(rect.minY, Math.min(h.y, rect.maxY));
    const dx = h.x - nx;
    const dy = h.y - ny;
    if (dx * dx + dy * dy < r * r) return true;
  }
  return false;
}

export function generatePassives(seed = 40421) {
  const rand = mulberry32(seed);
  const topParts = PARTS.filter((p) => p.side === 'top').map((p) => partBounds(p));
  const items = [];
  const placedRects = [];

  function tryPlace(kind, x, y, w, d, h, rot = 0) {
    const hw = (rot % 2 === 0 ? w : d) / 2;
    const hd = (rot % 2 === 0 ? d : w) / 2;
    const rect = { minX: x - hw, maxX: x + hw, minY: y - hd, maxY: y + hd };
    if (!isInsideBoardWithMargin(x, y, hw, hd, 1.0)) return false;
    if (hitsHole(rect, 0.45)) return false;
    for (const pr of topParts) {
      if (rectsOverlap(rect, pr, 0.65)) return false;
    }
    for (const ir of placedRects) {
      if (rectsOverlap(rect, ir, 0.45)) return false;
    }
    placedRects.push(rect);
    items.push({ kind, x, y, w, d, h, rot });
    return true;
  }

  // Place a pair of power inductors near the PMIC and a crystal oscillator near the USB controller.
  tryPlace('inductor', 18.2, 13.0, 4.0, 4.0, 1.9, 0);
  tryPlace('inductor', 18.2, 18.5, 3.6, 3.6, 1.7, 0);
  tryPlace('crystal', 52.8, 22.8, 3.2, 2.5, 0.85, 0);
  tryPlace('crystal', 21.0, 43.2, 2.6, 2.0, 0.75, 0);

  // Curated decoupling rows near the SoC, RAM, PMIC, and Ethernet PHY.
  const clusterSeeds = [
    { x: 29.2, y: 22.5, count: 6, dx: 2.0, dy: 0, kind: 'cap', rot: 1 },
    { x: 29.2, y: 42.2, count: 6, dx: 2.0, dy: 0, kind: 'cap', rot: 1 },
    { x: 45.0, y: 42.4, count: 5, dx: 2.1, dy: 0, kind: 'cap', rot: 1 },
    { x: 11.2, y: 18.8, count: 4, dx: 2.1, dy: 0, kind: 'cap', rot: 0 },
    { x: 64.5, y: 31.8, count: 4, dx: 0, dy: 2.0, kind: 'res', rot: 0 },
    { x: 64.5, y: 20.5, count: 4, dx: 0, dy: 1.9, kind: 'cap', rot: 0 },
    { x: 18.0, y: 27.5, count: 5, dx: 0, dy: 2.1, kind: 'res', rot: 1 },
  ];

  for (const c of clusterSeeds) {
    for (let i = 0; i < c.count; i++) {
      const offset = i - (c.count - 1) / 2;
      const w = c.kind === 'cap' ? 1.55 : 1.35;
      const d = c.kind === 'cap' ? 0.82 : 0.72;
      const h = c.kind === 'cap' ? 0.65 : 0.42;
      tryPlace(c.kind, c.x + offset * c.dx, c.y + offset * c.dy, w, d, h, c.rot);
    }
  }

  // Deterministic fill in open areas until we reach ~88 passives.
  const target = 88;
  for (let attempt = 0; attempt < 900 && items.length < target; attempt++) {
    const kind = rand() < 0.54 ? 'cap' : 'res';
    const isLarge = kind === 'cap' && rand() < 0.2;
    const w = isLarge ? 2.0 : kind === 'cap' ? 1.5 : 1.3;
    const d = isLarge ? 1.2 : kind === 'cap' ? 0.8 : 0.7;
    const h = isLarge ? 0.9 : kind === 'cap' ? 0.6 : 0.42;
    const rot = rand() < 0.5 ? 0 : 1;
    const x = 6 + rand() * 64;
    const y = 7 + rand() * 44;
    tryPlace(kind, Number(x.toFixed(2)), Number(y.toFixed(2)), w, d, h, rot);
  }

  return items;
}

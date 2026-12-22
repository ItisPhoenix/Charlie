import test from 'node:test';
import assert from 'node:assert/strict';
import {
  BOARD,
  PARTS,
  PART_BY_ID,
  TOUR_BEATS,
  generatePassives,
  partBounds,
  rectsOverlap,
} from '../src/pi4.mjs';

const EXPECTED_IDS = [
  'gpio',
  'soc',
  'ram',
  'wifi',
  'usbctl',
  'ethphy',
  'pmic',
  'ethernet',
  'usb3',
  'usb2',
  'usbc',
  'hdmi0',
  'hdmi1',
  'audio',
  'camera',
  'display',
  'poe',
  'sd',
];

test('part ids are unique and match the 18 specified parts', () => {
  const ids = PARTS.map((p) => p.id);
  assert.equal(ids.length, 18);
  assert.equal(new Set(ids).size, 18);
  assert.deepEqual([...ids].sort(), [...EXPECTED_IDS].sort());
});

test('mounting hole spacing is 58 x 49 mm', () => {
  const xs = [...new Set(BOARD.holes.map((h) => h.x))].sort((a, b) => a - b);
  const ys = [...new Set(BOARD.holes.map((h) => h.y))].sort((a, b) => a - b);
  assert.equal(xs.length, 2);
  assert.equal(ys.length, 2);
  assert.equal(xs[1] - xs[0], 58);
  assert.equal(ys[1] - ys[0], 49);
});

test('every part centre sits on the board', () => {
  for (const part of PARTS) {
    assert.ok(part.x >= 0 && part.x <= BOARD.width, `${part.id} x out of bounds: ${part.x}`);
    assert.ok(part.y >= 0 && part.y <= BOARD.depth, `${part.id} y out of bounds: ${part.y}`);
  }
});

test('top-side part footprints never overlap each other', () => {
  const tops = PARTS.filter((p) => p.side === 'top');
  for (let i = 0; i < tops.length; i++) {
    for (let j = i + 1; j < tops.length; j++) {
      const a = partBounds(tops[i]);
      const b = partBounds(tops[j]);
      assert.equal(
        rectsOverlap(a, b, 0),
        false,
        `overlap between ${tops[i].id} and ${tops[j].id}`,
      );
    }
  }
});

test('right-edge ports overhang past x = 85 mm', () => {
  for (const id of ['ethernet', 'usb3', 'usb2']) {
    const b = partBounds(PART_BY_ID[id]);
    assert.ok(b.maxX > BOARD.width, `${id} should overhang right edge (maxX=${b.maxX})`);
  }
});

test('every info string is 110 characters or fewer', () => {
  for (const part of PARTS) {
    assert.ok(part.info.length > 0, `${part.id} info is empty`);
    assert.ok(
      part.info.length <= 110,
      `${part.id} info too long (${part.info.length}): ${part.info}`,
    );
  }
});

test('all tour beat ids exist in PARTS', () => {
  for (const beat of TOUR_BEATS) {
    for (const id of beat.ids) {
      assert.ok(PART_BY_ID[id], `unknown tour id: ${id}`);
    }
  }
});

test('passive placement is deterministic and avoids parts, holes and edges', () => {
  const a = generatePassives();
  const b = generatePassives();
  assert.deepEqual(a, b);
  assert.ok(a.length >= 60 && a.length <= 100, `unexpected passive count: ${a.length}`);

  const topParts = PARTS.filter((p) => p.side === 'top').map((p) => partBounds(p));
  for (let i = 0; i < a.length; i++) {
    const p = a[i];
    const hw = (p.rot % 2 === 0 ? p.w : p.d) / 2;
    const hd = (p.rot % 2 === 0 ? p.d : p.w) / 2;
    const rect = { minX: p.x - hw, maxX: p.x + hw, minY: p.y - hd, maxY: p.y + hd };

    assert.ok(rect.minX >= 0 && rect.maxX <= BOARD.width, `passive ${i} x out of board`);
    assert.ok(rect.minY >= 0 && rect.maxY <= BOARD.depth, `passive ${i} y out of board`);

    for (const pr of topParts) {
      assert.equal(rectsOverlap(rect, pr, 0), false, `passive ${i} overlaps a part`);
    }
    for (const h of BOARD.holes) {
      const nx = Math.max(rect.minX, Math.min(h.x, rect.maxX));
      const ny = Math.max(rect.minY, Math.min(h.y, rect.maxY));
      const dist = Math.hypot(h.x - nx, h.y - ny);
      assert.ok(dist >= BOARD.holeRing / 2, `passive ${i} overlaps mounting hole`);
    }
  }
});

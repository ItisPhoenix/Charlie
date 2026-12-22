import * as THREE from 'three';
import { RoundedBoxGeometry } from 'three/examples/jsm/geometries/RoundedBoxGeometry.js';
import { BOARD, PARTS, boardToWorld, generatePassives } from './pi4.mjs';

const LAVENDER = new THREE.Color(0xc4b5fd);
const MINT = new THREE.Color(0xa5f3d0);

function roundedRectShape(w, h, r) {
  const s = new THREE.Shape();
  const hw = w / 2;
  const hh = h / 2;
  const cr = Math.min(r, hw, hh);
  s.moveTo(-hw + cr, -hh);
  s.lineTo(hw - cr, -hh);
  s.quadraticCurveTo(hw, -hh, hw, -hh + cr);
  s.lineTo(hw, hh - cr);
  s.quadraticCurveTo(hw, hh, hw - cr, hh);
  s.lineTo(-hw + cr, hh);
  s.quadraticCurveTo(-hw, hh, -hw, hh - cr);
  s.lineTo(-hw, -hh + cr);
  s.quadraticCurveTo(-hw, -hh, -hw + cr, -hh);
  return s;
}

function stadiumPath(w, h) {
  const r = h / 2;
  const hw = Math.max(0.01, w / 2 - r);
  const p = new THREE.Path();
  p.absarc(hw, 0, r, -Math.PI / 2, Math.PI / 2, false);
  p.absarc(-hw, 0, r, Math.PI / 2, (Math.PI * 3) / 2, false);
  p.closePath();
  return p;
}

function microHdmiPath(w, h, inset = 0) {
  const hw = w / 2 - inset;
  const hh = h / 2 - inset;
  const b = Math.min(hw * 0.34, hh * 0.56);
  const p = new THREE.Path();
  p.moveTo(-hw, hh);
  p.lineTo(hw, hh);
  p.lineTo(hw, -hh + b);
  p.lineTo(hw - b, -hh);
  p.lineTo(-hw + b, -hh);
  p.lineTo(-hw, -hh + b);
  p.closePath();
  return p;
}

function makeCanvasTexture(w, h, drawFn, maxAniso = 8) {
  const canvas = document.createElement('canvas');
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext('2d');
  drawFn(ctx, w, h);
  const tex = new THREE.CanvasTexture(canvas);
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.anisotropy = maxAniso;
  tex.needsUpdate = true;
  return tex;
}

function mmToPx(x, y, w, h, flipY = false) {
  const px = (x / BOARD.width) * w;
  const py = flipY ? (y / BOARD.depth) * h : h - (y / BOARD.depth) * h;
  return [px, py];
}

function drawTrace45(ctx, pts, width, w, h, color, flipY = false) {
  if (pts.length < 2) return;
  ctx.strokeStyle = color;
  ctx.lineWidth = width;
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  ctx.beginPath();
  const [sx, sy] = mmToPx(pts[0][0], pts[0][1], w, h, flipY);
  ctx.moveTo(sx, sy);
  for (let i = 1; i < pts.length; i++) {
    const [px, py] = mmToPx(pts[i][0], pts[i][1], w, h, flipY);
    ctx.lineTo(px, py);
  }
  ctx.stroke();
}

function drawVia(ctx, x, y, rMm, w, h, flipY = false) {
  const [px, py] = mmToPx(x, y, w, h, flipY);
  const r = (rMm / BOARD.width) * w;
  ctx.fillStyle = '#c9a659';
  ctx.beginPath();
  ctx.arc(px, py, r, 0, Math.PI * 2);
  ctx.fill();
  ctx.fillStyle = '#0c2317';
  ctx.beginPath();
  ctx.arc(px, py, r * 0.45, 0, Math.PI * 2);
  ctx.fill();
}

function makePcbTexture(isBottom, maxAniso) {
  const w = 2048;
  const h = Math.round((BOARD.depth / BOARD.width) * w);
  return makeCanvasTexture(
    w,
    h,
    (ctx) => {
      const grad = ctx.createLinearGradient(0, 0, w, h);
      grad.addColorStop(0, '#0f5e35');
      grad.addColorStop(0.5, '#0c522e');
      grad.addColorStop(1, '#094425');
      ctx.fillStyle = grad;
      ctx.fillRect(0, 0, w, h);

      // Subtle FR4 fiberglass weave pattern.
      ctx.strokeStyle = 'rgba(255,255,255,0.025)';
      ctx.lineWidth = 1;
      for (let x = 0; x < w; x += 14) {
        ctx.beginPath();
        ctx.moveTo(x, 0);
        ctx.lineTo(x, h);
        ctx.stroke();
      }
      for (let y = 0; y < h; y += 14) {
        ctx.beginPath();
        ctx.moveTo(0, y);
        ctx.lineTo(w, y);
        ctx.stroke();
      }

      // Ground pour regions slightly lighter green.
      ctx.fillStyle = 'rgba(34, 152, 84, 0.22)';
      const regions = isBottom
        ? [
            [8, 6, 68, 42],
            [18, 16, 40, 26],
          ]
        : [
            [18, 21, 36, 23],
            [52, 16, 17, 28],
            [6, 6, 40, 14],
          ];
      for (const [rx, ry, rw, rh] of regions) {
        const [px, py] = mmToPx(rx, ry + rh, w, h, isBottom);
        const pw = (rw / BOARD.width) * w;
        const ph = (rh / BOARD.depth) * h;
        ctx.fillRect(px, py, pw, ph);
      }

      const traceColor = 'rgba(66, 186, 108, 0.42)';
      const busColor = 'rgba(92, 206, 130, 0.34)';

      // 45-degree routed buses.
      if (!isBottom) {
        // SoC <-> RAM high-speed bus.
        for (let i = -5; i <= 5; i++) {
          const y = 32.5 + i * 0.95;
          drawTrace45(ctx, [[36.8, y], [39.2, y]], 2.2, w, h, busColor);
        }
        // SoC <-> GPIO header fans.
        for (let i = 0; i < 14; i++) {
          const sx = 23.5 + i * 1.0;
          const gx = 12 + i * 3.1;
          const midY = 44.5 + (i % 3) * 0.9;
          drawTrace45(ctx, [[sx, 40.1], [sx, midY], [gx, midY + 4.2], [gx, 50.0]], 1.8, w, h, traceColor);
        }
        // SoC <-> USB controller & Ethernet PHY.
        for (let i = 0; i < 7; i++) {
          const sy = 27.5 + i * 1.3;
          const dy = 21 + i * 0.95;
          drawTrace45(ctx, [[51.0, sy], [53.2, sy], [55.2, dy], [56.2, dy]], 1.7, w, h, traceColor);
        }
        // USB controller -> USB3 / USB2.
        for (let i = 0; i < 6; i++) {
          const y = 21.5 + i * 0.95;
          drawTrace45(ctx, [[63.6, y], [67.0, y], [69.5, y + 3.0], [71.5, y + 3.0]], 1.9, w, h, traceColor);
          drawTrace45(ctx, [[63.6, y - 0.3], [66.0, y - 0.3], [68.8, 12.5 - i * 1.1], [71.5, 12.5 - i * 1.1]], 1.7, w, h, traceColor);
        }
        // Ethernet PHY -> RJ45 magnetics.
        for (let i = 0; i < 6; i++) {
          const y = 35.8 + i * 0.85;
          drawTrace45(ctx, [[61.6, y], [64.5, y], [66.8, y + 4.5], [68.8, y + 4.5]], 1.9, w, h, traceColor);
        }
        // SoC -> HDMI0 / HDMI1.
        for (let i = 0; i < 6; i++) {
          const x0 = 24.4 + i * 0.65;
          drawTrace45(ctx, [[x0, 24.8], [x0, 14.0], [26.0 + (i - 2.5) * 0.6, 11.4], [26.0 + (i - 2.5) * 0.6, 6.4]], 1.5, w, h, traceColor);
          const x1 = 31.8 + i * 0.7;
          drawTrace45(ctx, [[x1, 24.8], [x1, 15.5], [39.5 + (i - 2.5) * 0.6, 11.0], [39.5 + (i - 2.5) * 0.6, 6.4]], 1.5, w, h, traceColor);
        }
        // PMIC power rail distribution.
        drawTrace45(ctx, [[12.5, 12.0], [18.0, 12.0], [22.5, 16.5], [22.5, 25.0]], 4.0, w, h, 'rgba(92, 206, 130, 0.36)');
        drawTrace45(ctx, [[11.2, 6.3], [11.2, 9.5]], 4.4, w, h, 'rgba(92, 206, 130, 0.36)');
      } else {
        // Underside differential trace bundles.
        for (let i = 0; i < 16; i++) {
          const y = 14 + i * 1.9;
          drawTrace45(ctx, [[15.5, y], [24.0, y], [28.0, y + 3.0], [49.0, y + 3.0], [54.0, y], [68.0, y]], 2.0, w, h, traceColor, true);
        }
        for (let i = 0; i < 10; i++) {
          const x = 18 + i * 4.2;
          drawTrace45(ctx, [[x, 6], [x, 21], [x + 4, 25], [x + 4, 49]], 1.8, w, h, busColor, true);
        }
        // Gold test pads on the underside.
        const pads = [
          [24, 10], [27, 10], [30, 10], [33, 10],
          [42, 46], [45, 46], [48, 46], [51, 46],
          [66, 20], [66, 24], [66, 28], [66, 32],
        ];
        for (const [px, py] of pads) {
          const [cx, cy] = mmToPx(px, py, w, h, true);
          ctx.fillStyle = '#d1ae58';
          ctx.beginPath();
          ctx.arc(cx, cy, 9, 0, Math.PI * 2);
          ctx.fill();
        }
      }

      // Scattered micro-vias.
      const viaCoords = [
        [20, 22], [22, 22], [38, 22], [40, 22], [53, 28], [53, 33], [53, 38],
        [20, 44], [24, 44], [28, 44], [34, 44], [42, 44], [48, 44], [52, 44],
        [15, 31], [17, 31], [19, 31], [16, 17], [20, 17], [34, 17], [38, 17],
        [64, 16], [64, 26], [64, 34], [64, 42], [19, 7], [33, 7], [43, 7],
        [25, 32], [32, 32], [44, 32], [46, 32], [58, 19], [60, 19], [62, 19],
      ];
      for (const [vx, vy] of viaCoords) {
        drawVia(ctx, vx, vy, 0.34, w, h, isBottom);
      }

      // Silkscreen outlines and plain-text legends.
      ctx.strokeStyle = 'rgba(244, 241, 234, 0.8)';
      ctx.fillStyle = 'rgba(244, 241, 234, 0.88)';
      ctx.lineWidth = 2.6;

      if (!isBottom) {
        for (const p of PARTS) {
          if (p.side !== 'top') continue;
          const [cx, cy] = mmToPx(p.x, p.y, w, h, false);
          const pw = (p.w / BOARD.width) * w;
          const ph = (p.d / BOARD.depth) * h;
          ctx.strokeRect(cx - pw / 2 - 4, cy - ph / 2 - 4, pw + 8, ph + 8);
        }

        const label = (txt, x, y, size = 26, align = 'left', bold = false) => {
          const [px, py] = mmToPx(x, y, w, h, false);
          ctx.font = `${bold ? '700 ' : '600 '}${size}px "Geist", system-ui, sans-serif`;
          ctx.textAlign = align;
          ctx.textBaseline = 'middle';
          ctx.fillText(txt, px, py);
        };

        label('Raspberry Pi 4 Model B', 20.5, 19.6, 30, 'left', true);
        label('GPIO', 32.5, 48.8, 22, 'center', true);
        label('U1', 21.8, 41.2, 19);
        label('U2', 39.2, 41.2, 19);
        label('J8', 6.5, 52.5, 20, 'right');
        label('J12', 59.0, 46.3, 18, 'right');
        label('PoE', 61.5, 42.3, 19, 'center');
        label('PWR IN', 11.2, 7.6, 18, 'center');
        label('HDMI0', 26.0, 7.6, 18, 'center');
        label('HDMI1', 39.5, 7.6, 18, 'center');
        label('A/V', 54.0, 14.0, 18, 'center');
        label('CAMERA', 44.3, 11.5, 17, 'right');
        label('DISPLAY', 6.7, 28.0, 17, 'left');
        label('U13', 59.6, 18.6, 18, 'center');
        label('U20', 58.6, 33.4, 18, 'center');
        label('U5', 9.95, 16.0, 18, 'center');
        label('J1', 67.2, 36.2, 19);
        label('J3', 68.5, 19.1, 19);
        label('J2', 68.5, 1.5, 19);

        // Pin-1 silkscreen dots.
        const pin1s = [
          [22.4, 39.2],
          [39.8, 39.1],
          [56.2, 27.3],
          [56.2, 40.3],
          [8.1, 13.9],
          [8.0, 54.0],
        ];
        for (const [px, py] of pin1s) {
          const [cx, cy] = mmToPx(px, py, w, h, false);
          ctx.beginPath();
          ctx.arc(cx, cy, 5.5, 0, Math.PI * 2);
          ctx.fill();
        }
      } else {
        const label = (txt, x, y, size = 28, align = 'center') => {
          const [px, py] = mmToPx(x, y, w, h, true);
          ctx.font = `600 ${size}px "Geist Mono", monospace`;
          ctx.textAlign = align;
          ctx.textBaseline = 'middle';
          ctx.fillText(txt, px, py);
        };
        label('microSD', 19.0, 28.0, 26, 'left');
        label('Raspberry Pi 4 Model B  •  Rev 1.4', 44.0, 48.0, 24, 'center');
        label('TP1  TP2  TP3  TP4', 28.5, 6.8, 18, 'center');
        // microSD silkscreen outline.
        const [sx, sy] = mmToPx(0.0, 21.0, w, h, true);
        const sw = (15.0 / BOARD.width) * w;
        const sh = (14.0 / BOARD.depth) * h;
        ctx.strokeRect(sx, sy, sw, sh);
      }
    },
    maxAniso,
  );
}

function makeEtchedChipTexture(lines, maxAniso, bg = '#1e2024', fg = '#d6d4cd') {
  return makeCanvasTexture(
    512,
    512,
    (ctx, w, h) => {
      ctx.fillStyle = bg;
      ctx.fillRect(0, 0, w, h);

      // Fine matte grain.
      ctx.fillStyle = 'rgba(255,255,255,0.03)';
      for (let i = 0; i < 650; i++) {
        const x = (i * 97) % w;
        const y = (i * 193) % h;
        ctx.fillRect(x, y, 2, 2);
      }

      // Pin-1 dot.
      ctx.fillStyle = 'rgba(235, 232, 224, 0.72)';
      ctx.beginPath();
      ctx.arc(68, 68, 18, 0, Math.PI * 2);
      ctx.fill();

      // Laser-etched markings.
      ctx.fillStyle = fg;
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      const startY = h / 2 - ((lines.length - 1) * 58) / 2;
      lines.forEach((line, idx) => {
        ctx.font = line.font || '600 44px "Geist Mono", monospace';
        ctx.fillText(line.text, w / 2, startY + idx * 58);
      });
    },
    maxAniso,
  );
}

function makeBrushedMetalTexture(lines, maxAniso) {
  return makeCanvasTexture(
    512,
    512,
    (ctx, w, h) => {
      const grad = ctx.createLinearGradient(0, 0, w, h);
      grad.addColorStop(0, '#cfd4da');
      grad.addColorStop(0.5, '#b6bcc4');
      grad.addColorStop(1, '#c7ccd2');
      ctx.fillStyle = grad;
      ctx.fillRect(0, 0, w, h);

      // Subtle brushed lines.
      for (let y = 0; y < h; y += 3) {
        const a = 0.03 + ((y * 17) % 7) * 0.008;
        ctx.fillStyle = y % 6 === 0 ? `rgba(255,255,255,${a})` : `rgba(30,36,44,${a})`;
        ctx.fillRect(0, y, w, 1.4);
      }

      if (lines && lines.length) {
        ctx.fillStyle = 'rgba(54, 59, 66, 0.75)';
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        const startY = h / 2 - ((lines.length - 1) * 52) / 2;
        lines.forEach((line, idx) => {
          ctx.font = line.font || '600 38px "Geist Mono", monospace';
          ctx.fillText(line.text, w / 2, startY + idx * 52);
        });
      }
    },
    maxAniso,
  );
}

function createMaterials(clipPlane, maxAniso) {
  const baseProps = { clippingPlanes: [clipPlane], clipShadows: true };

  return {
    pcbTop: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      map: makePcbTexture(false, maxAniso),
      roughness: 0.44,
      metalness: 0.08,
      clearcoat: 0.62,
      clearcoatRoughness: 0.28,
    }),
    pcbBottom: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      map: makePcbTexture(true, maxAniso),
      roughness: 0.46,
      metalness: 0.08,
      clearcoat: 0.56,
      clearcoatRoughness: 0.32,
    }),
    pcbEdge: new THREE.MeshStandardMaterial({
      ...baseProps,
      color: 0xb69a63,
      roughness: 0.82,
      metalness: 0.05,
    }),
    pcbCore: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      color: 0x0c522e,
      roughness: 0.45,
      metalness: 0.08,
      clearcoat: 0.55,
      clearcoatRoughness: 0.3,
    }),
    steel: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      color: 0xcbd1d8,
      metalness: 1.0,
      roughness: 0.27,
      clearcoat: 0.15,
    }),
    steelDark: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      color: 0x8e96a0,
      metalness: 1.0,
      roughness: 0.34,
    }),
    gold: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      color: 0xe3b856,
      metalness: 1.0,
      roughness: 0.22,
    }),
    blackPlastic: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      color: 0x1a1c20,
      roughness: 0.52,
      metalness: 0.04,
      clearcoat: 0.1,
    }),
    creamPlastic: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      color: 0xe8e1cf,
      roughness: 0.48,
      metalness: 0.02,
    }),
    cavity: new THREE.MeshStandardMaterial({
      ...baseProps,
      color: 0x08090c,
      roughness: 0.94,
      metalness: 0.02,
    }),
    usb3Blue: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      color: 0x1d68e2,
      roughness: 0.38,
      metalness: 0.05,
      clearcoat: 0.25,
    }),
    chipSubstrate: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      color: 0x155d36,
      roughness: 0.52,
      metalness: 0.06,
      clearcoat: 0.35,
    }),
    ledAmber: new THREE.MeshStandardMaterial({
      ...baseProps,
      color: 0xf4b63e,
      emissive: 0xd98a12,
      emissiveIntensity: 0.55,
      roughness: 0.22,
      metalness: 0.0,
    }),
    ledGreen: new THREE.MeshStandardMaterial({
      ...baseProps,
      color: 0x45d67c,
      emissive: 0x18a34f,
      emissiveIntensity: 0.55,
      roughness: 0.22,
      metalness: 0.0,
    }),
    capTan: new THREE.MeshStandardMaterial({
      ...baseProps,
      color: 0xb08452,
      roughness: 0.55,
      metalness: 0.1,
    }),
    resBlack: new THREE.MeshStandardMaterial({
      ...baseProps,
      color: 0x1c1e22,
      roughness: 0.6,
      metalness: 0.15,
    }),
    inductorBody: new THREE.MeshStandardMaterial({
      ...baseProps,
      color: 0x3b3e45,
      roughness: 0.65,
      metalness: 0.25,
    }),
    silverPad: new THREE.MeshStandardMaterial({
      ...baseProps,
      color: 0xd4d8de,
      metalness: 0.95,
      roughness: 0.25,
    }),
    socLid: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      map: makeBrushedMetalTexture(
        [
          { text: 'BROADCOM', font: '700 48px "Geist", sans-serif' },
          { text: 'BCM2711ZPKFSB', font: '600 32px "Geist Mono", monospace' },
          { text: 'TT1947 P12', font: '500 28px "Geist Mono", monospace' },
        ],
        maxAniso,
      ),
      metalness: 0.94,
      roughness: 0.26,
    }),
    ramTop: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      map: makeEtchedChipTexture(
        [
          { text: 'LPDDR4', font: '700 54px "Geist", sans-serif' },
          { text: 'D9ZCL', font: '600 38px "Geist Mono", monospace' },
          { text: '4GB • 3200', font: '500 30px "Geist Mono", monospace' },
        ],
        maxAniso,
      ),
      roughness: 0.55,
      metalness: 0.08,
    }),
    wifiLid: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      map: makeBrushedMetalTexture(
        [
          { text: 'CYW43455', font: '700 40px "Geist Mono", monospace' },
          { text: '2ABCB-RPI4B', font: '500 28px "Geist Mono", monospace' },
        ],
        maxAniso,
      ),
      metalness: 0.96,
      roughness: 0.28,
    }),
    usbCtlTop: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      map: makeEtchedChipTexture(
        [
          { text: 'VIA', font: '700 62px "Geist", sans-serif' },
          { text: 'VL805', font: '600 46px "Geist Mono", monospace' },
        ],
        maxAniso,
      ),
      roughness: 0.56,
      metalness: 0.08,
    }),
    ethPhyTop: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      map: makeEtchedChipTexture(
        [
          { text: 'BCM', font: '700 56px "Geist", sans-serif' },
          { text: '54213', font: '600 46px "Geist Mono", monospace' },
        ],
        maxAniso,
      ),
      roughness: 0.56,
      metalness: 0.08,
    }),
    pmicTop: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      map: makeEtchedChipTexture(
        [
          { text: 'MXL', font: '700 58px "Geist", sans-serif' },
          { text: '7704', font: '600 48px "Geist Mono", monospace' },
        ],
        maxAniso,
      ),
      roughness: 0.56,
      metalness: 0.08,
    }),
    sdCard: new THREE.MeshPhysicalMaterial({
      ...baseProps,
      map: makeEtchedChipTexture(
        [
          { text: 'microSD', font: '700 54px "Geist", sans-serif' },
          { text: '32 GB', font: '600 42px "Geist Mono", monospace' },
        ],
        maxAniso,
        '#1b1d22',
        '#d9d7d0',
      ),
      roughness: 0.45,
      metalness: 0.05,
    }),
  };
}

function addMesh(parent, geo, mat, x = 0, y = 0, z = 0, cast = true, receive = true) {
  const m = new THREE.Mesh(geo, mat);
  m.position.set(x, y, z);
  m.castShadow = cast;
  m.receiveShadow = receive;
  parent.add(m);
  return m;
}

function buildPcbGroup(mats) {
  const g = new THREE.Group();
  g.name = 'pcb';

  const shape = roundedRectShape(BOARD.width, BOARD.depth, BOARD.cornerRadius);
  for (const h of BOARD.holes) {
    const holePath = new THREE.Path();
    const sx = h.x - BOARD.width / 2;
    const sy = h.y - BOARD.depth / 2;
    holePath.absarc(sx, sy, BOARD.holeDrill / 2, 0, Math.PI * 2, true);
    shape.holes.push(holePath);
  }

  const extrudeGeo = new THREE.ExtrudeGeometry(shape, {
    depth: BOARD.thickness,
    bevelEnabled: false,
    curveSegments: 24,
  });
  // Rotate so the shape lies in X/Z and extrudes downward from y=0 to y=-thickness.
  extrudeGeo.rotateX(-Math.PI / 2);
  extrudeGeo.translate(0, -BOARD.thickness, 0);
  const pcbMesh = new THREE.Mesh(extrudeGeo, [mats.pcbCore, mats.pcbEdge]);
  pcbMesh.castShadow = true;
  pcbMesh.receiveShadow = true;
  g.add(pcbMesh);

  // Planar top & bottom textured faces with exact 0..1 UVs mapped to mm.
  const capGeo = new THREE.ShapeGeometry(shape, 24);
  const pos = capGeo.attributes.position;
  const uvs = capGeo.attributes.uv;
  for (let i = 0; i < pos.count; i++) {
    const px = pos.getX(i);
    const py = pos.getY(i);
    uvs.setXY(i, (px + BOARD.width / 2) / BOARD.width, (py + BOARD.depth / 2) / BOARD.depth);
  }
  uvs.needsUpdate = true;

  const topCap = new THREE.Mesh(capGeo, mats.pcbTop);
  topCap.rotation.x = -Math.PI / 2;
  topCap.position.y = 0.004;
  topCap.receiveShadow = true;
  g.add(topCap);

  const botCapGeo = capGeo.clone();
  const botUv = botCapGeo.attributes.uv;
  for (let i = 0; i < botUv.count; i++) {
    botUv.setY(i, 1 - botUv.getY(i));
  }
  botUv.needsUpdate = true;
  const botCap = new THREE.Mesh(botCapGeo, mats.pcbBottom);
  botCap.rotation.x = Math.PI / 2;
  botCap.position.y = -BOARD.thickness - 0.004;
  botCap.receiveShadow = true;
  g.add(botCap);

  // Plated gold rings and dark bore walls around each mounting hole.
  const ringGeo = new THREE.RingGeometry(BOARD.holeDrill / 2, BOARD.holeRing / 2, 32);
  const boreGeo = new THREE.CylinderGeometry(
    BOARD.holeDrill / 2 + 0.01,
    BOARD.holeDrill / 2 + 0.01,
    BOARD.thickness + 0.015,
    24,
    1,
    true,
  );
  for (const h of BOARD.holes) {
    const wpos = boardToWorld(h.x, h.y, 0);
    const topRing = new THREE.Mesh(ringGeo, mats.gold);
    topRing.rotation.x = -Math.PI / 2;
    topRing.position.set(wpos.x, 0.012, wpos.z);
    topRing.receiveShadow = true;
    g.add(topRing);

    const botRing = new THREE.Mesh(ringGeo, mats.gold);
    botRing.rotation.x = Math.PI / 2;
    botRing.position.set(wpos.x, -BOARD.thickness - 0.012, wpos.z);
    g.add(botRing);

    const bore = new THREE.Mesh(boreGeo, mats.gold);
    bore.position.set(wpos.x, -BOARD.thickness / 2, wpos.z);
    g.add(bore);
  }

  return g;
}

function buildPassivesInstanced(mats) {
  const items = generatePassives();
  const caps = items.filter((i) => i.kind === 'cap');
  const res = items.filter((i) => i.kind === 'res');
  const inds = items.filter((i) => i.kind === 'inductor');
  const crys = items.filter((i) => i.kind === 'crystal');

  const group = new THREE.Group();
  group.name = 'passives';
  const dummy = new THREE.Object3D();

  const addSmdBatch = (list, bodyMat) => {
    if (!list.length) return;
    const bodyGeo = new THREE.BoxGeometry(0.68, 1, 1);
    const capGeo = new THREE.BoxGeometry(0.18, 1.02, 1.02);
    const bodies = new THREE.InstancedMesh(bodyGeo, bodyMat, list.length);
    const ends = new THREE.InstancedMesh(capGeo, mats.silverPad, list.length * 2);
    bodies.castShadow = true;
    bodies.receiveShadow = true;
    ends.receiveShadow = true;

    list.forEach((it, idx) => {
      const p = boardToWorld(it.x, it.y, it.h / 2);
      const yaw = it.rot ? Math.PI / 2 : 0;
      dummy.position.set(p.x, p.y, p.z);
      dummy.rotation.set(0, yaw, 0);
      dummy.scale.set(it.w, it.h, it.d);
      dummy.updateMatrix();
      bodies.setMatrixAt(idx, dummy.matrix);

      for (let s = 0; s < 2; s++) {
        const sign = s === 0 ? -1 : 1;
        const offX = sign * it.w * 0.41;
        dummy.position.set(
          p.x + (it.rot ? 0 : offX),
          p.y,
          p.z + (it.rot ? -offX : 0),
        );
        dummy.rotation.set(0, yaw, 0);
        dummy.scale.set(it.w, it.h, it.d);
        dummy.updateMatrix();
        ends.setMatrixAt(idx * 2 + s, dummy.matrix);
      }
    });
    bodies.instanceMatrix.needsUpdate = true;
    ends.instanceMatrix.needsUpdate = true;
    group.add(bodies, ends);
  };

  addSmdBatch(caps, mats.capTan);
  addSmdBatch(res, mats.resBlack);

  for (const ind of inds) {
    const p = boardToWorld(ind.x, ind.y, ind.h / 2);
    addMesh(group, new RoundedBoxGeometry(ind.w, ind.h, ind.d, 2, 0.25), mats.inductorBody, p.x, p.y, p.z);
    addMesh(group, new THREE.CylinderGeometry(ind.w * 0.28, ind.w * 0.28, ind.h + 0.04, 16), mats.steelDark, p.x, p.y, p.z);
  }
  for (const cr of crys) {
    const p = boardToWorld(cr.x, cr.y, cr.h / 2);
    addMesh(group, new RoundedBoxGeometry(cr.w, cr.h, cr.d, 2, 0.16), mats.steel, p.x, p.y, p.z);
  }

  return group;
}

function buildPinHeader(part, cols, rows, mats) {
  const g = new THREE.Group();
  const baseH = 2.5;
  addMesh(g, new RoundedBoxGeometry(part.w, baseH, part.d, 2, 0.18), mats.blackPlastic, 0, baseH / 2, 0);

  const pitch = 2.54;
  const shaftH = part.h - baseH - 0.55;
  const shaftGeo = new THREE.BoxGeometry(0.62, shaftH, 0.62);
  const tipGeo = new THREE.ConeGeometry(0.42, 0.58, 4);
  tipGeo.rotateY(Math.PI / 4);

  const count = cols * rows;
  const shafts = new THREE.InstancedMesh(shaftGeo, mats.gold, count);
  const tips = new THREE.InstancedMesh(tipGeo, mats.gold, count);
  shafts.castShadow = true;
  tips.castShadow = true;

  const dummy = new THREE.Object3D();
  let i = 0;
  for (let c = 0; c < cols; c++) {
    for (let r = 0; r < rows; r++) {
      const px = (c - (cols - 1) / 2) * pitch;
      const pz = (r - (rows - 1) / 2) * pitch;
      dummy.position.set(px, baseH + shaftH / 2, pz);
      dummy.rotation.set(0, 0, 0);
      dummy.updateMatrix();
      shafts.setMatrixAt(i, dummy.matrix);

      dummy.position.set(px, baseH + shaftH + 0.28, pz);
      dummy.updateMatrix();
      tips.setMatrixAt(i, dummy.matrix);
      i++;
    }
  }
  shafts.instanceMatrix.needsUpdate = true;
  tips.instanceMatrix.needsUpdate = true;
  g.add(shafts, tips);
  return g;
}

function buildQfn(part, topMat, mats, leadPerSide = 8) {
  const g = new THREE.Group();
  const bodyH = part.h - 0.04;
  addMesh(g, new RoundedBoxGeometry(part.w, bodyH, part.d, 2, 0.14), mats.blackPlastic, 0, bodyH / 2, 0);
  const topPlate = new THREE.Mesh(new THREE.PlaneGeometry(part.w - 0.4, part.d - 0.4), topMat);
  topPlate.rotation.x = -Math.PI / 2;
  topPlate.position.y = bodyH + 0.015;
  topPlate.receiveShadow = true;
  g.add(topPlate);

  // Silver perimeter solder pads.
  const padCount = leadPerSide * 4;
  const padGeo = new THREE.BoxGeometry(0.4, 0.16, 0.28);
  const pads = new THREE.InstancedMesh(padGeo, mats.silverPad, padCount);
  const dummy = new THREE.Object3D();
  let idx = 0;
  const spanX = part.w * 0.78;
  const spanZ = part.d * 0.78;
  for (let i = 0; i < leadPerSide; i++) {
    const t = leadPerSide === 1 ? 0 : i / (leadPerSide - 1) - 0.5;
    for (const side of [-1, 1]) {
      dummy.position.set(t * spanX, 0.08, side * (part.d / 2 + 0.02));
      dummy.rotation.set(0, Math.PI / 2, 0);
      dummy.updateMatrix();
      pads.setMatrixAt(idx++, dummy.matrix);

      dummy.position.set(side * (part.w / 2 + 0.02), 0.08, t * spanZ);
      dummy.rotation.set(0, 0, 0);
      dummy.updateMatrix();
      pads.setMatrixAt(idx++, dummy.matrix);
    }
  }
  pads.instanceMatrix.needsUpdate = true;
  g.add(pads);
  return g;
}

function buildSoc(part, mats) {
  const g = new THREE.Group();
  addMesh(g, new RoundedBoxGeometry(part.w, 0.85, part.d, 2, 0.18), mats.chipSubstrate, 0, 0.425, 0);
  const lidW = part.w - 1.2;
  const lidD = part.d - 1.2;
  const lidH = part.h - 0.85;
  addMesh(g, new RoundedBoxGeometry(lidW, lidH, lidD, 3, 0.26), mats.socLid, 0, 0.85 + lidH / 2, 0);
  // Subtle recessed border around the heat spreader top.
  const cap = new THREE.Mesh(new THREE.PlaneGeometry(lidW - 0.55, lidD - 0.55), mats.socLid);
  cap.rotation.x = -Math.PI / 2;
  cap.position.y = part.h + 0.015;
  cap.receiveShadow = true;
  g.add(cap);
  return g;
}

function buildRam(part, mats) {
  const g = new THREE.Group();
  addMesh(g, new RoundedBoxGeometry(part.w, part.h, part.d, 2, 0.15), mats.blackPlastic, 0, part.h / 2, 0);
  const cap = new THREE.Mesh(new THREE.PlaneGeometry(part.w - 0.45, part.d - 0.45), mats.ramTop);
  cap.rotation.x = -Math.PI / 2;
  cap.position.y = part.h + 0.015;
  cap.receiveShadow = true;
  g.add(cap);
  return g;
}

function buildWifi(part, mats) {
  const g = new THREE.Group();
  addMesh(g, new RoundedBoxGeometry(part.w, part.h - 0.22, part.d, 2, 0.22), mats.steel, 0, (part.h - 0.22) / 2, 0);
  // Embossed raised centre plate.
  addMesh(g, new RoundedBoxGeometry(part.w - 1.6, 0.28, part.d - 1.8, 2, 0.12), mats.steelDark, 0, part.h - 0.14, 0);
  const cap = new THREE.Mesh(new THREE.PlaneGeometry(part.w - 2.1, part.d - 2.3), mats.wifiLid);
  cap.rotation.x = -Math.PI / 2;
  cap.position.y = part.h + 0.015;
  cap.receiveShadow = true;
  g.add(cap);

  // Side crimp grounding tabs along the PCB seam.
  for (const s of [-1, 1]) {
    for (const tz of [-3.6, 0, 3.6]) {
      addMesh(g, new THREE.BoxGeometry(0.28, 0.45, 1.15), mats.steelDark, s * (part.w / 2 + 0.05), 0.22, tz);
    }
  }
  return g;
}

function buildEthernet(part, mats) {
  const g = new THREE.Group();
  const len = part.w; // x (depth from back to +x opening)
  const wid = part.d; // z (width)
  const hgt = part.h; // y (height)
  const wall = 0.72;
  const frontX = len / 2;

  // Hollow shell built from separate walls around a dark interior opening facing +x.
  addMesh(g, new THREE.BoxGeometry(len - 0.6, wall, wid), mats.steel, -0.3, hgt - wall / 2, 0);
  addMesh(g, new THREE.BoxGeometry(len - 0.6, wall, wid), mats.steel, -0.3, wall / 2, 0);
  addMesh(g, new THREE.BoxGeometry(len - 0.6, hgt, wall), mats.steel, -0.3, hgt / 2, -wid / 2 + wall / 2);
  addMesh(g, new THREE.BoxGeometry(len - 0.6, hgt, wall), mats.steel, -0.3, hgt / 2, wid / 2 - wall / 2);
  addMesh(g, new THREE.BoxGeometry(1.1, hgt, wid), mats.steelDark, -len / 2 + 0.55, hgt / 2, 0);

  // Dark inner cavity back & liner.
  addMesh(g, new THREE.BoxGeometry(0.4, hgt - 2.0, wid - 2.2), mats.cavity, -len / 2 + 3.4, hgt / 2, 0, false, false);
  addMesh(g, new THREE.BoxGeometry(len - 4.0, 0.3, wid - 2.0), mats.cavity, 0.2, wall + 0.15, 0, false, false);
  addMesh(g, new THREE.BoxGeometry(len - 4.0, 0.3, wid - 2.0), mats.cavity, 0.2, hgt - wall - 0.15, 0, false, false);

  // Extruded front bezel with real stepped RJ45 latch notch opening.
  const faceShape = roundedRectShape(wid, hgt, 0.65);
  const opening = new THREE.Path();
  // Opening centered horizontally, shifted slightly down for the LEDs near top or bottom.
  const oy = -0.35;
  opening.moveTo(-6.0, oy - 3.6);
  opening.lineTo(6.0, oy - 3.6);
  opening.lineTo(6.0, oy + 2.3);
  opening.lineTo(3.2, oy + 2.3);
  opening.lineTo(3.2, oy + 3.6);
  opening.lineTo(2.0, oy + 3.6);
  opening.lineTo(2.0, oy + 4.9);
  opening.lineTo(-2.0, oy + 4.9);
  opening.lineTo(-2.0, oy + 3.6);
  opening.lineTo(-3.2, oy + 3.6);
  opening.lineTo(-3.2, oy + 2.3);
  opening.lineTo(-6.0, oy + 2.3);
  opening.closePath();
  faceShape.holes.push(opening);

  const bezelGeo = new THREE.ExtrudeGeometry(faceShape, {
    depth: 0.9,
    bevelEnabled: true,
    bevelThickness: 0.18,
    bevelSize: 0.18,
    bevelSegments: 2,
    curveSegments: 10,
  });
  bezelGeo.rotateY(Math.PI / 2);
  const bezel = new THREE.Mesh(bezelGeo, mats.steel);
  bezel.position.set(frontX - 0.9, hgt / 2, 0);
  bezel.castShadow = true;
  bezel.receiveShadow = true;
  g.add(bezel);

  // Angled contact block & 8 gold RJ45 spring contacts inside the opening.
  addMesh(g, new THREE.BoxGeometry(3.4, 2.2, 10.6), mats.blackPlastic, frontX - 5.2, 2.4, 0, false, false);
  for (let i = 0; i < 8; i++) {
    const cz = (i - 3.5) * 1.1;
    const pin = new THREE.Mesh(new THREE.BoxGeometry(5.2, 0.24, 0.42), mats.gold);
    pin.position.set(frontX - 3.4, 3.6, cz);
    pin.rotation.z = 0.28;
    g.add(pin);
  }

  // Two LED windows (amber left, green right) on the front face.
  const makeLedWindow = (zPos, ledMat) => {
    addMesh(g, new THREE.BoxGeometry(0.45, 1.55, 2.3), mats.cavity, frontX + 0.08, hgt - 1.5, zPos, false, false);
    addMesh(g, new THREE.BoxGeometry(0.35, 1.1, 1.85), ledMat, frontX + 0.16, hgt - 1.5, zPos, false, false);
  };
  makeLedWindow(-wid / 2 + 2.55, mats.ledAmber);
  makeLedWindow(wid / 2 - 2.55, mats.ledGreen);

  // Side spring retention tabs.
  for (const s of [-1, 1]) {
    addMesh(g, new THREE.BoxGeometry(4.0, 1.6, 0.22), mats.steelDark, 1.5, hgt - 1.2, s * (wid / 2 + 0.08));
  }
  return g;
}

function buildUsbStack(part, tongueMat, isUsb3, mats) {
  const g = new THREE.Group();
  const len = part.w; // x
  const wid = part.d; // z
  const hgt = part.h; // y
  const wall = 0.55;
  const frontX = len / 2;

  // Hollow folded steel shell walls.
  addMesh(g, new THREE.BoxGeometry(len - 0.5, wall, wid), mats.steel, -0.25, hgt - wall / 2, 0);
  addMesh(g, new THREE.BoxGeometry(len - 0.5, wall, wid), mats.steel, -0.25, wall / 2, 0);
  addMesh(g, new THREE.BoxGeometry(len - 0.5, hgt, wall), mats.steel, -0.25, hgt / 2, -wid / 2 + wall / 2);
  addMesh(g, new THREE.BoxGeometry(len - 0.5, hgt, wall), mats.steel, -0.25, hgt / 2, wid / 2 - wall / 2);
  addMesh(g, new THREE.BoxGeometry(0.8, hgt, wid), mats.steelDark, -len / 2 + 0.4, hgt / 2, 0);

  // Inner dark cavity walls behind both ports.
  addMesh(g, new THREE.BoxGeometry(0.4, hgt - 1.4, wid - 1.4), mats.cavity, -len / 2 + 2.0, hgt / 2, 0, false, false);

  // Extruded front face with two stacked rectangular USB-A openings + flared lip.
  const faceShape = roundedRectShape(wid + 0.45, hgt + 0.45, 0.5);
  const slotW = wid - 1.65;
  const slotH = 5.1;
  const slotYs = [-3.6, 3.6];
  for (const sy of slotYs) {
    const hole = new THREE.Path();
    const hw = slotW / 2;
    const hh = slotH / 2;
    hole.moveTo(-hw, sy - hh);
    hole.lineTo(hw, sy - hh);
    hole.lineTo(hw, sy + hh);
    hole.lineTo(-hw, sy + hh);
    hole.closePath();
    faceShape.holes.push(hole);
  }
  const bezelGeo = new THREE.ExtrudeGeometry(faceShape, {
    depth: 0.75,
    bevelEnabled: true,
    bevelThickness: 0.22,
    bevelSize: 0.22,
    bevelSegments: 2,
    curveSegments: 8,
  });
  bezelGeo.rotateY(Math.PI / 2);
  const bezel = new THREE.Mesh(bezelGeo, mats.steel);
  bezel.position.set(frontX - 0.65, hgt / 2, 0);
  bezel.castShadow = true;
  bezel.receiveShadow = true;
  g.add(bezel);

  // Inner tongues (blue for USB 3.0, black for USB 2.0) + gold contacts + spring tabs.
  for (const sy of slotYs) {
    const portY = hgt / 2 + sy;
    // Inner dark side sleeve liner so the slot reads as deep and hollow from every angle.
    addMesh(g, new THREE.BoxGeometry(len - 2.6, 0.22, slotW), mats.cavity, 0.1, portY - slotH / 2 + 0.12, 0, false, false);
    addMesh(g, new THREE.BoxGeometry(len - 2.6, 0.22, slotW), mats.cavity, 0.1, portY + slotH / 2 - 0.12, 0, false, false);

    // Moulded tongue.
    addMesh(g, new THREE.BoxGeometry(len - 3.2, 1.35, slotW - 0.9), tongueMat, 0.25, portY - 0.85, 0, false, true);

    // 4 main gold contact strips on top of the tongue.
    for (let c = 0; c < 4; c++) {
      const cz = (c - 1.5) * 2.15;
      addMesh(g, new THREE.BoxGeometry(len - 4.6, 0.14, 0.6), mats.gold, 0.95, portY - 0.12, cz, false, false);
    }
    // 5 extra SuperSpeed front contacts for USB 3.0.
    if (isUsb3) {
      for (let c = 0; c < 5; c++) {
        const cz = (c - 2) * 1.45;
        addMesh(g, new THREE.BoxGeometry(3.4, 0.12, 0.36), mats.gold, frontX - 3.2, portY - 0.12, cz, false, false);
      }
    }

    // Stamped spring retention fingers on upper & lower lips.
    for (const tz of [-3.0, 3.0]) {
      const tabTop = new THREE.Mesh(new THREE.BoxGeometry(2.6, 0.16, 1.1), mats.steelDark);
      tabTop.position.set(frontX - 2.4, portY + slotH / 2 - 0.24, tz);
      tabTop.rotation.z = -0.18;
      g.add(tabTop);
    }
  }

  return g;
}

function buildUsbc(part, mats) {
  const g = new THREE.Group();
  const outer = new THREE.Shape();
  const r = part.h / 2;
  const hw = Math.max(0.01, part.w / 2 - r);
  outer.absarc(hw, 0, r, -Math.PI / 2, Math.PI / 2, false);
  outer.absarc(-hw, 0, r, Math.PI / 2, (Math.PI * 3) / 2, false);
  outer.closePath();

  const hole = stadiumPath(part.w - 0.72, part.h - 0.72);
  outer.holes.push(hole);

  const shellGeo = new THREE.ExtrudeGeometry(outer, {
    depth: part.d - 0.3,
    bevelEnabled: true,
    bevelThickness: 0.16,
    bevelSize: 0.08,
    bevelSegments: 2,
    curveSegments: 20,
  });
  shellGeo.translate(0, 0, -part.d / 2 + 0.15);
  const shell = new THREE.Mesh(shellGeo, mats.steel);
  shell.position.y = part.h / 2;
  shell.castShadow = true;
  shell.receiveShadow = true;
  g.add(shell);

  // Dark interior back wall.
  addMesh(g, new THREE.BoxGeometry(part.w - 1.4, part.h - 1.0, 0.5), mats.cavity, 0, part.h / 2, -part.d / 2 + 0.65, false, false);
  // Central USB-C tongue with gold contact strip.
  addMesh(g, new THREE.BoxGeometry(part.w - 2.2, 0.36, part.d - 1.4), mats.blackPlastic, 0, part.h / 2, 0.25, false, false);
  addMesh(g, new THREE.BoxGeometry(part.w - 2.9, 0.1, part.d - 2.2), mats.gold, 0, part.h / 2 + 0.18, 0.5, false, false);
  addMesh(g, new THREE.BoxGeometry(part.w - 2.9, 0.1, part.d - 2.2), mats.gold, 0, part.h / 2 - 0.18, 0.5, false, false);
  return g;
}

function buildMicroHdmi(part, mats) {
  const g = new THREE.Group();
  const outer = new THREE.Shape(microHdmiPath(part.w, part.h, 0).getPoints());
  const hole = microHdmiPath(part.w, part.h, 0.38);
  outer.holes.push(hole);

  const shellGeo = new THREE.ExtrudeGeometry(outer, {
    depth: part.d - 0.3,
    bevelEnabled: true,
    bevelThickness: 0.15,
    bevelSize: 0.08,
    bevelSegments: 2,
  });
  shellGeo.translate(0, 0, -part.d / 2 + 0.15);
  const shell = new THREE.Mesh(shellGeo, mats.steel);
  shell.position.y = part.h / 2;
  shell.castShadow = true;
  shell.receiveShadow = true;
  g.add(shell);

  addMesh(g, new THREE.BoxGeometry(part.w - 1.1, part.h - 0.9, 0.5), mats.cavity, 0, part.h / 2, -part.d / 2 + 0.65, false, false);
  addMesh(g, new THREE.BoxGeometry(part.w - 1.8, 0.42, part.d - 1.4), mats.blackPlastic, 0, part.h / 2 + 0.15, 0.2, false, false);
  for (let i = 0; i < 6; i++) {
    const cx = (i - 2.5) * 0.58;
    addMesh(g, new THREE.BoxGeometry(0.24, 0.12, part.d - 2.1), mats.gold, cx, part.h / 2 - 0.08, 0.5, false, false);
  }
  return g;
}

function buildAudioJack(part, mats) {
  const g = new THREE.Group();
  const bodyLen = part.d - 3.0;
  // Black rectangular rear housing.
  addMesh(g, new RoundedBoxGeometry(part.w, part.h, bodyLen, 2, 0.35), mats.blackPlastic, 0, part.h / 2, -1.5);

  // Hollow cylindrical barrel protruding out to +z (board y = -2.5).
  const barrelShape = new THREE.Shape();
  barrelShape.absarc(0, 0, 2.85, 0, Math.PI * 2, false);
  const bore = new THREE.Path();
  bore.absarc(0, 0, 1.82, 0, Math.PI * 2, true);
  barrelShape.holes.push(bore);

  const barrelGeo = new THREE.ExtrudeGeometry(barrelShape, {
    depth: 3.1,
    bevelEnabled: true,
    bevelThickness: 0.18,
    bevelSize: 0.14,
    bevelSegments: 2,
    curveSegments: 28,
  });
  const barrel = new THREE.Mesh(barrelGeo, mats.blackPlastic);
  barrel.position.set(0, part.h / 2, part.d / 2 - 3.1);
  barrel.castShadow = true;
  barrel.receiveShadow = true;
  g.add(barrel);

  // Inner metallic sleeve ring & deep dark bore plug.
  const sleeveGeo = new THREE.RingGeometry(1.82, 2.25, 28);
  const sleeve = new THREE.Mesh(sleeveGeo, mats.silverPad);
  sleeve.position.set(0, part.h / 2, part.d / 2 + 0.02);
  g.add(sleeve);

  const innerRing = new THREE.Mesh(
    new THREE.TorusGeometry(1.76, 0.12, 8, 24),
    mats.gold,
  );
  innerRing.position.set(0, part.h / 2, part.d / 2 - 1.3);
  g.add(innerRing);

  const backPlug = new THREE.Mesh(new THREE.CircleGeometry(1.84, 24), mats.cavity);
  backPlug.position.set(0, part.h / 2, part.d / 2 - 2.6);
  g.add(backPlug);
  return g;
}

function buildFpcConnector(part, mats) {
  const g = new THREE.Group();
  const baseH = 3.6;
  // Cream body with side walls and a real recessed ribbon-cable slot on top.
  addMesh(g, new RoundedBoxGeometry(part.w, baseH, part.d, 2, 0.14), mats.creamPlastic, 0, baseH / 2, 0);
  addMesh(g, new THREE.BoxGeometry(0.9, 1.15, part.d - 1.2), mats.cavity, 0, baseH + 0.08, 0, false, false);

  // 15 tiny gold ribbon contacts along the slot.
  const count = 15;
  const pinGeo = new THREE.BoxGeometry(0.28, 0.4, 0.35);
  const pins = new THREE.InstancedMesh(pinGeo, mats.gold, count);
  const dummy = new THREE.Object3D();
  for (let i = 0; i < count; i++) {
    const pz = (i - (count - 1) / 2) * 1.18;
    dummy.position.set(-0.42, baseH + 0.25, pz);
    dummy.updateMatrix();
    pins.setMatrixAt(i, dummy.matrix);
  }
  pins.instanceMatrix.needsUpdate = true;
  g.add(pins);

  // Black hinged locking latch + side ear tabs.
  addMesh(g, new RoundedBoxGeometry(part.w + 0.6, 1.5, part.d - 1.8, 2, 0.14), mats.blackPlastic, 0.15, part.h - 0.78, 0);
  for (const s of [-1, 1]) {
    addMesh(g, new RoundedBoxGeometry(part.w + 1.1, 2.0, 1.4, 2, 0.12), mats.blackPlastic, 0.1, part.h - 1.0, s * (part.d / 2 - 0.45));
  }
  return g;
}

function buildSdSlot(part, mats) {
  const g = new THREE.Group();
  const h = part.h;
  const wall = 0.25;
  // Low-profile hollow stainless steel cage hanging UNDER the board (local y = -h..0).
  addMesh(g, new THREE.BoxGeometry(part.w, wall, part.d), mats.steel, 0, -h + wall / 2, 0);
  addMesh(g, new THREE.BoxGeometry(part.w, h, wall), mats.steel, 0, -h / 2, -part.d / 2 + wall / 2);
  addMesh(g, new THREE.BoxGeometry(part.w, h, wall), mats.steel, 0, -h / 2, part.d / 2 - wall / 2);
  addMesh(g, new THREE.BoxGeometry(wall, h, part.d), mats.steelDark, part.w / 2 - wall / 2, -h / 2, 0);
  // Subtle dark opening liner facing -x.
  addMesh(g, new THREE.BoxGeometry(0.4, h - 0.35, part.d - 0.9), mats.cavity, -part.w / 2 + 0.6, -h / 2, 0, false, false);
  // Stamped spring clip strips on bottom face.
  addMesh(g, new THREE.BoxGeometry(4.4, 0.08, 1.4), mats.steelDark, 2.2, -h - 0.02, -3.1);
  addMesh(g, new THREE.BoxGeometry(4.4, 0.08, 1.4), mats.steelDark, 2.2, -h - 0.02, 3.1);

  // Black microSD card sticking out ~2 mm past the left board edge (x = 0).
  const card = new THREE.Mesh(
    new RoundedBoxGeometry(11.4, 0.68, 10.6, 2, 0.14),
    mats.sdCard,
  );
  card.position.set(-part.w / 2 + 3.7, -h / 2, 0);
  card.castShadow = true;
  card.receiveShadow = true;
  g.add(card);
  return g;
}

function buildPartMesh(part, mats) {
  switch (part.id) {
    case 'gpio': return buildPinHeader(part, 20, 2, mats);
    case 'poe': return buildPinHeader(part, 2, 2, mats);
    case 'soc': return buildSoc(part, mats);
    case 'ram': return buildRam(part, mats);
    case 'wifi': return buildWifi(part, mats);
    case 'usbctl': return buildQfn(part, mats.usbCtlTop, mats, 10);
    case 'ethphy': return buildQfn(part, mats.ethPhyTop, mats, 8);
    case 'pmic': return buildQfn(part, mats.pmicTop, mats, 7);
    case 'ethernet': return buildEthernet(part, mats);
    case 'usb3': return buildUsbStack(part, mats.usb3Blue, true, mats);
    case 'usb2': return buildUsbStack(part, mats.blackPlastic, false, mats);
    case 'usbc': return buildUsbc(part, mats);
    case 'hdmi0':
    case 'hdmi1': return buildMicroHdmi(part, mats);
    case 'audio': return buildAudioJack(part, mats);
    case 'camera':
    case 'display': return buildFpcConnector(part, mats);
    case 'sd': return buildSdSlot(part, mats);
    default: return new THREE.Group();
  }
}

function attachEdgeLines(group, baseOpacity = 0.24) {
  const lines = [];
  const tmpColor = new THREE.Color();
  const minX = -BOARD.width / 2;
  const maxX = BOARD.width / 2 + 4;
  group.updateMatrixWorld(true);
  const invRoot = new THREE.Matrix4().copy(group.matrixWorld).invert();

  const meshes = [];
  group.traverse((obj) => {
    if (obj.isMesh && !obj.isInstancedMesh && obj.geometry) {
      meshes.push(obj);
    }
  });

  for (const mesh of meshes) {
    const edges = new THREE.EdgesGeometry(mesh.geometry, 30);
    const pos = edges.attributes.position;
    if (!pos || pos.count === 0) continue;
    const colors = new Float32Array(pos.count * 3);
    const v = new THREE.Vector3();
    for (let i = 0; i < pos.count; i++) {
      v.fromBufferAttribute(pos, i).applyMatrix4(mesh.matrixWorld).applyMatrix4(invRoot);
      const t = Math.max(0, Math.min(1, (v.x - minX) / (maxX - minX)));
      tmpColor.lerpColors(LAVENDER, MINT, t);
      colors[i * 3] = tmpColor.r;
      colors[i * 3 + 1] = tmpColor.g;
      colors[i * 3 + 2] = tmpColor.b;
    }
    edges.setAttribute('color', new THREE.BufferAttribute(colors, 3));
    const mat = new THREE.LineBasicMaterial({
      vertexColors: true,
      transparent: true,
      opacity: baseOpacity,
      depthWrite: false,
    });
    const seg = new THREE.LineSegments(edges, mat);
    seg.raycast = () => {};
    mesh.add(seg);
    lines.push(mat);
  }
  return lines;
}

function cloneMaterialsForPart(group) {
  const map = new Map();
  const solids = [];
  group.traverse((obj) => {
    if (!obj.isMesh) return;
    const list = Array.isArray(obj.material) ? obj.material : [obj.material];
    const cloned = list.map((m) => {
      if (!map.has(m)) {
        const c = m.clone();
        c.userData.baseOpacity = c.opacity ?? 1;
        c.userData.baseTransparent = c.transparent;
        map.set(m, c);
        solids.push(c);
      }
      return map.get(m);
    });
    obj.material = Array.isArray(obj.material) ? cloned : cloned[0];
  });
  return solids;
}

export function buildPi4Board(clipPlane, maxAniso = 8) {
  const mats = createMaterials(clipPlane, maxAniso);
  const root = new THREE.Group();
  root.name = 'pi4-root';

  const pcbGroup = buildPcbGroup(mats);
  const passivesGroup = buildPassivesInstanced(mats);
  root.add(pcbGroup, passivesGroup);

  const pcbSolids = cloneMaterialsForPart(pcbGroup);
  const passiveSolids = cloneMaterialsForPart(passivesGroup);
  const pcbEdges = attachEdgeLines(pcbGroup, 0.22);

  const partRecords = [];
  const pickTargets = [];

  for (const part of PARTS) {
    const holder = buildPartMesh(part, mats);
    holder.name = part.id;
    const baseY = part.side === 'bottom' ? -BOARD.thickness : 0;
    const wp = boardToWorld(part.x, part.y, baseY);
    holder.position.set(wp.x, wp.y, wp.z);
    holder.userData.partId = part.id;
    holder.userData.baseY = wp.y;

    const solidMaterials = cloneMaterialsForPart(holder);
    const edgeMaterials = attachEdgeLines(holder, 0.24);

    // Dotted vertical guide line shown when exploded.
    const guideGeo = new THREE.BufferGeometry().setFromPoints([
      new THREE.Vector3(wp.x, wp.y, wp.z),
      new THREE.Vector3(wp.x, wp.y + part.explode, wp.z),
    ]);
    const guideMat = new THREE.LineDashedMaterial({
      color: part.side === 'bottom' ? 0xa5f3d0 : 0xc4b5fd,
      dashSize: 1.1,
      gapSize: 0.9,
      transparent: true,
      opacity: 0,
      depthWrite: false,
    });
    const guideLine = new THREE.Line(guideGeo, guideMat);
    guideLine.computeLineDistances();
    guideLine.visible = false;
    root.add(guideLine);

    holder.traverse((obj) => {
      if (obj.isMesh) {
        obj.userData.partId = part.id;
        pickTargets.push(obj);
      }
    });

    root.add(holder);

    const anchorLocal = new THREE.Vector3(
      0,
      part.side === 'bottom' ? -part.h * 0.65 : part.h * 0.72,
      0,
    );
    const normalLocal = new THREE.Vector3(
      part.id === 'ethernet' || part.id === 'usb3' || part.id === 'usb2' ? 0.65 : part.id === 'sd' ? -0.4 : 0,
      part.side === 'bottom' ? -1 : 0.75,
      part.id === 'usbc' || part.id === 'hdmi0' || part.id === 'hdmi1' || part.id === 'audio' ? 0.7 : 0,
    ).normalize();

    partRecords.push({
      part,
      group: holder,
      baseY: wp.y,
      solidMaterials,
      edgeMaterials,
      guideLine,
      guideMat,
      anchorLocal,
      normalLocal,
    });
  }

  return {
    root,
    pcbGroup,
    pcbSolids,
    passiveSolids,
    pcbEdges,
    partRecords,
    pickTargets,
  };
}

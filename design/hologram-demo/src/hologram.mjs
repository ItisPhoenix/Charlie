import * as THREE from 'three';
import { RoomEnvironment } from 'three/examples/jsm/environments/RoomEnvironment.js';
import { BOARD, DEFAULT_LABELS, PARTS, PART_BY_ID, TOUR_BEATS } from './pi4.mjs';
import { buildPi4Board } from './board.mjs';

const DEG = Math.PI / 180;
const BASE_DIST = 148;
const DEFAULT_VIEW = { yaw: -26, pitch: 31, zoom: 1.0 };
const FLIP_VIEW = { yaw: -145, pitch: -44, zoom: 1.06 };
const MIN_LABEL_GAP = 26;

function clamp(v, lo, hi) {
  return Math.max(lo, Math.min(hi, v));
}

function easeOutCubic(t) {
  return 1 - Math.pow(1 - t, 3);
}

function easeInOutCubic(t) {
  return t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2;
}

function makeSoftConeTexture() {
  const c = document.createElement('canvas');
  c.width = 128;
  c.height = 256;
  const ctx = c.getContext('2d');
  const g = ctx.createLinearGradient(0, 0, 0, 256);
  g.addColorStop(0, 'rgba(165, 243, 208, 0.0)');
  g.addColorStop(0.55, 'rgba(196, 181, 253, 0.06)');
  g.addColorStop(1, 'rgba(196, 181, 253, 0.19)');
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, 128, 256);
  const tex = new THREE.CanvasTexture(c);
  tex.colorSpace = THREE.SRGBColorSpace;
  return tex;
}

function makeMoteTexture() {
  const c = document.createElement('canvas');
  c.width = 64;
  c.height = 64;
  const ctx = c.getContext('2d');
  const g = ctx.createRadialGradient(32, 32, 0, 32, 32, 32);
  g.addColorStop(0, 'rgba(255,255,255,1)');
  g.addColorStop(0.35, 'rgba(196,181,253,0.6)');
  g.addColorStop(1, 'rgba(165,243,208,0)');
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, 64, 64);
  return new THREE.CanvasTexture(c);
}

function buildProjectorRing() {
  const g = new THREE.Group();
  g.position.y = -21;

  // Main thin outer ring.
  const outer = new THREE.Mesh(
    new THREE.RingGeometry(49.2, 50.0, 128),
    new THREE.MeshBasicMaterial({
      color: 0xc4b5fd,
      transparent: true,
      opacity: 0.34,
      side: THREE.DoubleSide,
      depthWrite: false,
      blending: THREE.AdditiveBlending,
    }),
  );
  outer.rotation.x = -Math.PI / 2;
  g.add(outer);

  // Inner mint ring.
  const inner = new THREE.Mesh(
    new THREE.RingGeometry(44.2, 44.65, 128),
    new THREE.MeshBasicMaterial({
      color: 0xa5f3d0,
      transparent: true,
      opacity: 0.22,
      side: THREE.DoubleSide,
      depthWrite: false,
      blending: THREE.AdditiveBlending,
    }),
  );
  inner.rotation.x = -Math.PI / 2;
  g.add(inner);

  // Fine radial tick marks around the projector ring.
  const tickPts = [];
  const tickColors = [];
  const lav = new THREE.Color(0xc4b5fd);
  const mint = new THREE.Color(0xa5f3d0);
  const tmp = new THREE.Color();
  const count = 72;
  for (let i = 0; i < count; i++) {
    const a = (i / count) * Math.PI * 2;
    const major = i % 6 === 0;
    const r0 = major ? 45.2 : 46.8;
    const r1 = 49.0;
    tickPts.push(Math.cos(a) * r0, 0.04, Math.sin(a) * r0);
    tickPts.push(Math.cos(a) * r1, 0.04, Math.sin(a) * r1);
    tmp.lerpColors(lav, mint, (Math.sin(a) + 1) / 2);
    tickColors.push(tmp.r, tmp.g, tmp.b, tmp.r, tmp.g, tmp.b);
  }
  const tickGeo = new THREE.BufferGeometry();
  tickGeo.setAttribute('position', new THREE.Float32BufferAttribute(tickPts, 3));
  tickGeo.setAttribute('color', new THREE.Float32BufferAttribute(tickColors, 3));
  g.add(
    new THREE.LineSegments(
      tickGeo,
      new THREE.LineBasicMaterial({
        vertexColors: true,
        transparent: true,
        opacity: 0.36,
        depthWrite: false,
        blending: THREE.AdditiveBlending,
      }),
    ),
  );

  // Very soft rising projection cone fade.
  const cone = new THREE.Mesh(
    new THREE.CylinderGeometry(54, 49.5, 22, 64, 1, true),
    new THREE.MeshBasicMaterial({
      map: makeSoftConeTexture(),
      transparent: true,
      opacity: 0.42,
      side: THREE.DoubleSide,
      depthWrite: false,
      blending: THREE.AdditiveBlending,
    }),
  );
  cone.position.y = 11;
  g.add(cone);

  return g;
}

function buildMotes(count = 28) {
  const pos = new Float32Array(count * 3);
  const base = [];
  for (let i = 0; i < count; i++) {
    const a = (i / count) * Math.PI * 2 + (i % 5) * 0.37;
    const r = 18 + ((i * 19) % 36);
    const y = -16 + ((i * 13) % 44);
    pos[i * 3] = Math.cos(a) * r;
    pos[i * 3 + 1] = y;
    pos[i * 3 + 2] = Math.sin(a) * r;
    base.push({ a, r, y, spd: 0.16 + (i % 7) * 0.035, phase: i * 1.17 });
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.BufferAttribute(pos, 3));
  const mat = new THREE.PointsMaterial({
    map: makeMoteTexture(),
    color: 0xd9d2ff,
    size: 2.2,
    transparent: true,
    opacity: 0.45,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
  });
  const pts = new THREE.Points(geo, mat);
  pts.raycast = () => {};
  return { pts, base };
}

function buildSweepPlane() {
  const ringGeo = new THREE.RingGeometry(49.5, 51.0, 96);
  const ringMat = new THREE.MeshBasicMaterial({
    color: 0xc4b5fd,
    transparent: true,
    opacity: 0.0,
    side: THREE.DoubleSide,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
  });
  const ring = new THREE.Mesh(ringGeo, ringMat);
  ring.rotation.x = -Math.PI / 2;
  ring.visible = false;
  return { ring, ringMat };
}

export function createHologram({
  canvas,
  labelsLayer,
  leadersSvg,
  onCaption,
  onStateChange,
  onStats,
  onFallback,
}) {
  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;

  let renderer;
  try {
    renderer = new THREE.WebGLRenderer({
      canvas,
      alpha: true,
      antialias: true,
      powerPreference: 'high-performance',
    });
  } catch {
    onFallback?.('WebGL is unavailable on this browser.');
    return null;
  }

  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 1.08;
  renderer.outputColorSpace = THREE.SRGBColorSpace;
  renderer.shadowMap.enabled = true;
  renderer.shadowMap.type = THREE.PCFSoftShadowMap;
  renderer.localClippingEnabled = true;

  const scene = new THREE.Scene();
  const pmrem = new THREE.PMREMGenerator(renderer);
  scene.environment = pmrem.fromScene(new RoomEnvironment(), 0.04).texture;

  const camera = new THREE.PerspectiveCamera(34, 760 / 560, 1, 900);

  // Lighting: warm-neutral key with soft shadow, lavender & mint rear rim lights.
  scene.add(new THREE.HemisphereLight(0xf6f3ee, 0x262934, 0.55));

  const keyLight = new THREE.DirectionalLight(0xfff4e4, 2.15);
  keyLight.position.set(60, 110, 75);
  keyLight.castShadow = true;
  keyLight.shadow.mapSize.set(1024, 1024);
  keyLight.shadow.camera.near = 20;
  keyLight.shadow.camera.far = 260;
  const s = 68;
  keyLight.shadow.camera.left = -s;
  keyLight.shadow.camera.right = s;
  keyLight.shadow.camera.top = s;
  keyLight.shadow.camera.bottom = -s;
  keyLight.shadow.bias = -0.0005;
  scene.add(keyLight);

  const rimLeft = new THREE.DirectionalLight(0xc4b5fd, 1.35);
  rimLeft.position.set(-90, 48, -72);
  scene.add(rimLeft);

  const rimRight = new THREE.DirectionalLight(0xa5f3d0, 1.15);
  rimRight.position.set(85, 36, -68);
  scene.add(rimRight);

  const underFill = new THREE.DirectionalLight(0xd9e8ff, 0.95);
  underFill.position.set(-30, -85, 45);
  scene.add(underFill);

  const shadowPlane = new THREE.Mesh(
    new THREE.PlaneGeometry(180, 180),
    new THREE.ShadowMaterial({ opacity: 0.16 }),
  );
  shadowPlane.rotation.x = -Math.PI / 2;
  shadowPlane.position.y = -20.8;
  shadowPlane.receiveShadow = true;
  scene.add(shadowPlane);

  // Horizontal build-in sweep clipping plane (normal points -y so y <= constant is visible).
  const clipPlane = new THREE.Plane(new THREE.Vector3(0, -1, 0), reducedMotion ? 40 : -24);
  const maxAniso = Math.min(8, renderer.capabilities.getMaxAnisotropy());
  const board = buildPi4Board(clipPlane, maxAniso);
  scene.add(board.root);

  const projector = buildProjectorRing();
  scene.add(projector);

  const motes = reducedMotion ? null : buildMotes(26);
  if (motes) scene.add(motes.pts);

  const sweep = buildSweepPlane();
  scene.add(sweep.ring);

  // Orbit & animation state.
  let view = { ...DEFAULT_VIEW };
  let targetView = null;
  let velYaw = 0;
  let velPitch = 0;
  let idleActive = !reducedMotion;
  let userTouched = false;
  let idleClock = 0;

  let exploded = false;
  let explodeStart = 0;
  let explodeFrom = 0;
  let explodeTo = 0;
  let explodeProgress = 0;

  let flipped = false;
  let focusedIds = new Set();
  let isActing = false;
  let hiddenByUser = false;
  let contextLost = false;

  let buildInStart = performance.now();
  let buildInDone = reducedMotion;

  // Tour & speech state.
  let tourActive = false;
  let tourIndex = 0;
  let voiceOn = true;
  let tourTimer = 0;
  let typeTimer = 0;
  let captionText = '';

  // Frame loop & telemetry.
  let rafId = 0;
  let lastTs = 0;
  let lastStatsTs = 0;
  const frameTimes = [];
  const labelNodes = new Map();
  const leaderNodes = new Map();

  let readyResolve;
  const ready = new Promise((res) => {
    readyResolve = res;
  });

  // Pre-build HTML label buttons & SVG leader lines.
  function initLabels() {
    labelsLayer.innerHTML = '';
    leadersSvg.innerHTML = '';
    const ns = 'http://www.w3.org/2000/svg';
    for (const part of PARTS) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'holo-label';
      btn.dataset.id = part.id;
      const dot = document.createElement('span');
      dot.className = 'holo-dot';
      const txt = document.createElement('span');
      txt.textContent = part.name;
      btn.append(dot, txt);
      btn.addEventListener('click', (e) => {
        e.stopPropagation();
        stopTour();
        if (focusedIds.size === 1 && focusedIds.has(part.id)) {
          focus(null);
        } else {
          focus(part.id);
        }
      });
      labelsLayer.appendChild(btn);
      labelNodes.set(part.id, btn);

      const line = document.createElementNS(ns, 'polyline');
      line.setAttribute('class', 'holo-leader');
      leadersSvg.appendChild(line);

      const anchor = document.createElementNS(ns, 'circle');
      anchor.setAttribute('class', 'holo-anchor');
      anchor.setAttribute('r', '2.6');
      leadersSvg.appendChild(anchor);

      leaderNodes.set(part.id, { line, anchor });
    }
  }
  initLabels();

  function setMaterialDim(solids, factor) {
    for (const m of solids) {
      const base = m.userData.baseOpacity ?? 1;
      if (factor >= 0.99) {
        m.opacity = base;
        m.transparent = Boolean(m.userData.baseTransparent);
      } else {
        m.transparent = true;
        m.opacity = base * factor;
      }
    }
  }

  function applyFocusVisuals() {
    const hasFocus = focusedIds.size > 0;
    const dim = hasFocus ? 0.25 : 1.0;

    setMaterialDim(board.pcbSolids, hasFocus ? 0.36 : 1.0);
    setMaterialDim(board.passiveSolids, hasFocus ? 0.28 : 1.0);
    for (const em of board.pcbEdges) em.opacity = hasFocus ? 0.14 : 0.22;

    for (const rec of board.partRecords) {
      const isFocused = focusedIds.has(rec.part.id);
      setMaterialDim(rec.solidMaterials, !hasFocus || isFocused ? 1.0 : dim);
      for (const em of rec.edgeMaterials) {
        em.opacity = isFocused ? 0.94 : hasFocus ? 0.14 : 0.24;
      }
      const btn = labelNodes.get(rec.part.id);
      if (btn) btn.classList.toggle('is-focused', isFocused);
    }
  }

  function emitCaption(text, typewriter = false) {
    clearInterval(typeTimer);
    captionText = text || '';
    if (!text || !typewriter || reducedMotion) {
      onCaption?.(captionText);
      return;
    }
    let idx = 0;
    onCaption?.('');
    typeTimer = window.setInterval(() => {
      idx += 2;
      if (idx >= captionText.length) {
        onCaption?.(captionText);
        clearInterval(typeTimer);
      } else {
        onCaption?.(captionText.slice(0, idx));
      }
    }, 24);
  }

  function emitState() {
    onStateChange?.({
      exploded,
      flipped,
      tourActive,
      voiceOn,
      focusedId: focusedIds.size ? [...focusedIds][0] : null,
      acting: isActing,
    });
  }

  function applyCamera() {
    const dist = BASE_DIST / clamp(view.zoom, 0.65, 2.4);
    const yawRad = view.yaw * DEG;
    const pitchRad = clamp(view.pitch, -80, 80) * DEG;
    const cp = Math.cos(pitchRad);
    camera.position.set(
      Math.sin(yawRad) * cp * dist,
      Math.sin(pitchRad) * dist,
      Math.cos(yawRad) * cp * dist,
    );
    camera.lookAt(0, 1.5, 0);
  }

  function updateExplode(now) {
    if (explodeProgress === explodeTo) return false;
    const dur = reducedMotion ? 160 : 900;
    const t = clamp((now - explodeStart) / dur, 0, 1);
    const eased = easeInOutCubic(t);
    explodeProgress = explodeFrom + (explodeTo - explodeFrom) * eased;

    const total = board.partRecords.length;
    board.partRecords.forEach((rec, i) => {
      const stagger = (i / total) * 0.24;
      const localT = clamp((t - stagger * 0.6) / (1 - stagger * 0.6), 0, 1);
      const localE = easeInOutCubic(localT);
      const frac = explodeFrom + (explodeTo - explodeFrom) * localE;
      rec.group.position.y = rec.baseY + rec.part.explode * frac;
      rec.guideLine.visible = frac > 0.02;
      rec.guideMat.opacity = frac * 0.52;
    });

    if (t >= 1) {
      explodeProgress = explodeTo;
      return false;
    }
    return true;
  }

  const tmpVec = new THREE.Vector3();
  const tmpNorm = new THREE.Vector3();
  const camDir = new THREE.Vector3();

  function updateLabels() {
    const width = canvas.clientWidth || 760;
    const height = canvas.clientHeight || 560;
    const showAll = exploded || explodeProgress > 0.35;
    camera.getWorldDirection(camDir);
    camDir.negate(); // toward camera

    const leftCol = [];
    const rightCol = [];

    for (const rec of board.partRecords) {
      const id = rec.part.id;
      const visible = showAll || DEFAULT_LABELS.includes(id) || focusedIds.has(id);
      const btn = labelNodes.get(id);
      const leader = leaderNodes.get(id);
      if (!visible || !buildInDone) {
        btn.style.display = 'none';
        leader.line.style.display = 'none';
        leader.anchor.style.display = 'none';
        continue;
      }

      tmpVec.copy(rec.anchorLocal).applyMatrix4(rec.group.matrixWorld);
      const sx = ((tmpVec.project(camera).x + 1) * 0.5) * width;
      const sy = ((-tmpVec.y + 1) * 0.5) * height;

      tmpNorm.copy(rec.normalLocal).transformDirection(rec.group.matrixWorld);
      const facing = tmpNorm.dot(camDir);
      const isBack = facing < -0.18;

      const entry = {
        rec,
        btn,
        leader,
        sx,
        sy,
        targetY: clamp(sy, 24, height - 92),
        isBack,
      };
      if (sx < width * 0.5) leftCol.push(entry);
      else rightCol.push(entry);
    }

    const resolveColumn = (col, isLeft) => {
      col.sort((a, b) => a.sy - b.sy);
      // Forward pass: push down if overlapping.
      for (let i = 1; i < col.length; i++) {
        if (col[i].targetY - col[i - 1].targetY < MIN_LABEL_GAP) {
          col[i].targetY = col[i - 1].targetY + MIN_LABEL_GAP;
        }
      }
      // Backward pass: pull back inside bottom margin.
      const maxBottom = height - 88;
      if (col.length && col[col.length - 1].targetY > maxBottom) {
        col[col.length - 1].targetY = maxBottom;
        for (let i = col.length - 2; i >= 0; i--) {
          if (col[i + 1].targetY - col[i].targetY < MIN_LABEL_GAP) {
            col[i].targetY = col[i + 1].targetY - MIN_LABEL_GAP;
          }
        }
      }

      const xEdge = isLeft ? 10 : width - 10;
      const elbowOffset = isLeft ? 18 : -18;
      for (const item of col) {
        const isFocused = focusedIds.has(item.rec.part.id);
        const alpha = isFocused ? 1 : item.isBack ? 0.34 : 0.94;
        item.btn.style.display = 'inline-flex';
        item.btn.style.opacity = String(alpha);
        item.btn.style.top = `${item.targetY}px`;
        if (isLeft) {
          item.btn.style.left = `${xEdge}px`;
          item.btn.style.right = 'auto';
          item.btn.classList.add('is-left');
          item.btn.classList.remove('is-right');
        } else {
          item.btn.style.right = `${width - xEdge}px`;
          item.btn.style.left = 'auto';
          item.btn.classList.add('is-right');
          item.btn.classList.remove('is-left');
        }

        const labelX = isLeft ? xEdge + Math.min(126, item.btn.offsetWidth || 100) : xEdge - Math.min(126, item.btn.offsetWidth || 100);
        const elbowX = labelX + elbowOffset * 0.55;
        item.leader.line.style.display = 'block';
        item.leader.line.setAttribute('points', `${labelX},${item.targetY} ${elbowX},${item.targetY} ${item.sx},${item.sy}`);
        item.leader.line.style.opacity = String(isFocused ? 0.9 : item.isBack ? 0.2 : 0.42);

        item.leader.anchor.style.display = 'block';
        item.leader.anchor.setAttribute('cx', String(item.sx));
        item.leader.anchor.setAttribute('cy', String(item.sy));
        item.leader.anchor.style.opacity = String(isFocused ? 1 : item.isBack ? 0.24 : 0.78);
      }
    };

    resolveColumn(leftCol, true);
    resolveColumn(rightCol, false);
  }

  function resize() {
    const w = canvas.clientWidth || 760;
    const h = canvas.clientHeight || 560;
    renderer.setSize(w, h, false);
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
    leadersSvg.setAttribute('viewBox', `0 0 ${w} ${h}`);
    requestRender();
  }

  function stopLoop() {
    if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    }
  }

  function shouldStayRunning() {
    if (isActing || hiddenByUser || document.hidden || contextLost) return false;
    if (!buildInDone) return true;
    if (targetView) return true;
    if (Math.abs(velYaw) > 0.015 || Math.abs(velPitch) > 0.015) return true;
    if (explodeProgress !== explodeTo) return true;
    if (idleActive && !userTouched && !focusedIds.size && !tourActive) return true;
    if (!reducedMotion && (motes || projector)) {
      // Only run ambient projector/motes while visible in normal active mode;
      // pause when user has settled after focusing a static inspection view.
      return idleActive && !userTouched;
    }
    return false;
  }

  function renderOnce(now = performance.now()) {
    if (isActing || hiddenByUser || document.hidden || contextLost) return;
    const t0 = performance.now();
    const dt = lastTs ? Math.min(0.05, (now - lastTs) / 1000) : 0.016;
    lastTs = now;

    // Build-in sweep plane (1.8 s).
    if (!buildInDone) {
      const bt = clamp((now - buildInStart) / 1800, 0, 1);
      const y = -22 + easeOutCubic(bt) * 52;
      clipPlane.constant = y;
      sweep.ring.visible = true;
      sweep.ring.position.y = y;
      sweep.ringMat.opacity = bt < 0.9 ? 0.55 * (1 - bt * 0.45) : (1 - bt) * 3.0;
      if (bt >= 1) {
        buildInDone = true;
        clipPlane.constant = 80;
        sweep.ring.visible = false;
      }
    }

    // Idle swing (±25 deg, ~6 deg/s).
    if (idleActive && !userTouched && !targetView && !focusedIds.size && !tourActive) {
      idleClock += dt;
      view.yaw = DEFAULT_VIEW.yaw + Math.sin(idleClock * 0.24) * 25;
    }

    // Smooth camera easing.
    if (targetView) {
      const k = reducedMotion ? 0.42 : 1 - Math.exp(-7.5 * dt);
      view.yaw += (targetView.yaw - view.yaw) * k;
      view.pitch += (targetView.pitch - view.pitch) * k;
      view.zoom += (targetView.zoom - view.zoom) * k;
      if (
        Math.abs(targetView.yaw - view.yaw) < 0.08 &&
        Math.abs(targetView.pitch - view.pitch) < 0.08 &&
        Math.abs(targetView.zoom - view.zoom) < 0.002
      ) {
        view = { ...targetView };
        targetView = null;
      }
    } else {
      view.yaw += velYaw;
      view.pitch = clamp(view.pitch + velPitch, -80, 80);
      const damp = Math.pow(0.88, dt * 60);
      velYaw *= damp;
      velPitch *= damp;
      if (Math.abs(velYaw) < 0.015) velYaw = 0;
      if (Math.abs(velPitch) < 0.015) velPitch = 0;
    }

    updateExplode(now);

    if (!reducedMotion && (idleActive || !buildInDone)) {
      projector.rotation.y += dt * 0.14;
      if (motes) {
        const pos = motes.pts.geometry.attributes.position;
        for (let i = 0; i < motes.base.length; i++) {
          const b = motes.base[i];
          const t = now * 0.001 * b.spd + b.phase;
          pos.setXYZ(
            i,
            Math.cos(b.a + t * 0.4) * b.r,
            b.y + Math.sin(t * 1.4) * 1.6,
            Math.sin(b.a + t * 0.4) * b.r,
          );
        }
        pos.needsUpdate = true;
      }
    }

    applyCamera();
    board.root.updateMatrixWorld(true);
    renderer.render(scene, camera);
    updateLabels();

    const ms = performance.now() - t0;
    frameTimes.push(ms);
    if (frameTimes.length > 60) frameTimes.shift();
    if (now - lastStatsTs > 260) {
      lastStatsTs = now;
      onStats?.(getStats());
    }
  }

  function tick(now) {
    rafId = 0;
    renderOnce(now);
    if (shouldStayRunning()) {
      rafId = requestAnimationFrame(tick);
    }
  }

  function requestRender() {
    if (isActing || hiddenByUser || document.hidden || contextLost) return;
    if (!rafId) {
      rafId = requestAnimationFrame(tick);
    }
  }

  function getStats() {
    const sorted = [...frameTimes].sort((a, b) => a - b);
    const p95 = sorted.length ? sorted[Math.floor(sorted.length * 0.95)] : 0;
    const avg = sorted.length ? sorted.reduce((a, b) => a + b, 0) / sorted.length : 0;
    const fps = avg > 0.1 ? Math.round(1000 / Math.max(16.6, avg)) : 0;
    return {
      fps,
      frameMsP95: Number(p95.toFixed(2)),
      triangles: renderer.info.render.triangles,
      drawCalls: renderer.info.render.calls,
    };
  }

  function stopSpeech() {
    clearTimeout(tourTimer);
    if (typeof window.speechSynthesis !== 'undefined') {
      try {
        window.speechSynthesis.cancel();
      } catch {
        // Ignore browser speech synthesis cancel errors.
      }
    }
  }

  function stopTour() {
    if (!tourActive) return;
    tourActive = false;
    stopSpeech();
    emitState();
  }

  function focusIdsList(ids, { withCaption = true, ease = true } = {}) {
    focusedIds = new Set(ids.filter((id) => PART_BY_ID[id]));
    applyFocusVisuals();

    if (focusedIds.size === 0) {
      if (withCaption) emitCaption('');
    } else {
      const first = PART_BY_ID[[...focusedIds][0]];
      if (withCaption) {
        emitCaption(
          focusedIds.size > 1
            ? `Micro HDMI 0 & 1 — ${first.info}`
            : `${first.name} — ${first.info}`,
        );
      }
      if (ease) {
        targetView = { ...first.view };
      }
    }
    emitState();
    requestRender();
  }

  function focus(id) {
    if (id === null || id === undefined) {
      focusIdsList([]);
      return;
    }
    if (!PART_BY_ID[id]) return;
    userTouched = true;
    focusIdsList([id]);
  }

  function setExplode(on) {
    const next = Boolean(on);
    if (exploded === next && explodeTo === (next ? 1 : 0)) return;
    exploded = next;
    explodeFrom = explodeProgress;
    explodeTo = next ? 1 : 0;
    explodeStart = performance.now();
    emitState();
    requestRender();
  }

  function setFlip(on) {
    flipped = Boolean(on);
    userTouched = true;
    targetView = flipped ? { ...FLIP_VIEW } : { ...DEFAULT_VIEW };
    emitState();
    requestRender();
  }

  function reset() {
    stopTour();
    focusedIds.clear();
    applyFocusVisuals();
    exploded = false;
    explodeFrom = explodeProgress;
    explodeTo = 0;
    explodeStart = performance.now();
    flipped = false;
    userTouched = false;
    idleActive = !reducedMotion;
    velYaw = 0;
    velPitch = 0;
    targetView = { ...DEFAULT_VIEW };
    emitCaption('');
    emitState();
    requestRender();
  }

  function runTourBeat(idx) {
    if (!tourActive) return;
    if (idx >= TOUR_BEATS.length) {
      tourActive = false;
      emitState();
      return;
    }
    tourIndex = idx;
    const beat = TOUR_BEATS[idx];
    const applyBeatVisuals = () => {
      if (!tourActive) return;
      emitCaption(beat.say, true);
      if (beat.ids.length === 0) {
        focusedIds.clear();
        applyFocusVisuals();
        flipped = false;
        targetView = { ...DEFAULT_VIEW };
      } else {
        flipped = Boolean(beat.flip);
        focusIdsList(beat.ids, { withCaption: false, ease: true });
      }
      emitState();
      requestRender();
    };

    const words = beat.say.trim().split(/\s+/).length;
    const fallbackMs = Math.round((words / 2.6 + 0.6) * 1000);

    const canSpeak = voiceOn && typeof window.speechSynthesis !== 'undefined' && typeof SpeechSynthesisUtterance !== 'undefined';
    if (!canSpeak) {
      applyBeatVisuals();
      tourTimer = window.setTimeout(() => runTourBeat(idx + 1), fallbackMs);
      return;
    }

    stopSpeech();
    let started = false;
    const utt = new SpeechSynthesisUtterance(beat.say);
    utt.rate = 1.0;
    const startGuard = window.setTimeout(() => {
      if (!started && tourActive) {
        started = true;
        applyBeatVisuals();
        tourTimer = window.setTimeout(() => runTourBeat(idx + 1), fallbackMs);
      }
    }, 1200);

    utt.onstart = () => {
      if (started || !tourActive) return;
      started = true;
      clearTimeout(startGuard);
      applyBeatVisuals();
    };
    utt.onend = () => {
      clearTimeout(startGuard);
      if (tourActive) {
        tourTimer = window.setTimeout(() => runTourBeat(idx + 1), 220);
      }
    };
    utt.onerror = () => {
      clearTimeout(startGuard);
      if (!started && tourActive) {
        started = true;
        applyBeatVisuals();
      }
      if (tourActive) {
        tourTimer = window.setTimeout(() => runTourBeat(idx + 1), fallbackMs);
      }
    };

    try {
      window.speechSynthesis.speak(utt);
    } catch {
      clearTimeout(startGuard);
      applyBeatVisuals();
      tourTimer = window.setTimeout(() => runTourBeat(idx + 1), fallbackMs);
    }
  }

  function setTour(on) {
    const next = Boolean(on);
    if (next === tourActive) return;
    if (!next) {
      stopTour();
      return;
    }
    userTouched = true;
    tourActive = true;
    tourIndex = 0;
    emitState();
    runTourBeat(0);
  }

  function setVoice(on) {
    voiceOn = Boolean(on);
    if (!voiceOn) stopSpeech();
    emitState();
  }

  function setAct(on) {
    isActing = Boolean(on);
    if (isActing) {
      stopLoop();
      stopTour();
    } else {
      lastTs = 0;
      requestRender();
    }
    emitState();
  }

  function setHidden(hidden) {
    hiddenByUser = Boolean(hidden);
    if (hiddenByUser) {
      stopLoop();
      stopTour();
    } else {
      lastTs = 0;
      requestRender();
    }
  }

  function setView(yawDeg, pitchDeg, zoom = view.zoom) {
    userTouched = true;
    targetView = null;
    velYaw = 0;
    velPitch = 0;
    view = {
      yaw: Number(yawDeg),
      pitch: clamp(Number(pitchDeg), -80, 80),
      zoom: clamp(Number(zoom), 0.65, 2.4),
    };
    buildInDone = true;
    clipPlane.constant = 80;
    sweep.ring.visible = false;
    renderOnce();
  }

  // Pointer interaction on canvas: drag to orbit, click (<5 px) to focus, wheel to zoom, dblclick to reset.
  const raycaster = new THREE.Raycaster();
  const pointerNdc = new THREE.Vector2();
  let dragging = false;
  let downX = 0;
  let downY = 0;
  let prevX = 0;
  let prevY = 0;
  let moved = 0;

  canvas.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 || isActing) return;
    dragging = true;
    downX = prevX = e.clientX;
    downY = prevY = e.clientY;
    moved = 0;
    userTouched = true;
    targetView = null;
    velYaw = 0;
    velPitch = 0;
    stopTour();
    canvas.setPointerCapture(e.pointerId);
  });

  canvas.addEventListener('pointermove', (e) => {
    if (!dragging) return;
    const dx = e.clientX - prevX;
    const dy = e.clientY - prevY;
    prevX = e.clientX;
    prevY = e.clientY;
    moved += Math.hypot(dx, dy);
    velYaw = -dx * 0.34;
    velPitch = dy * 0.3;
    view.yaw += velYaw;
    view.pitch = clamp(view.pitch + velPitch, -80, 80);
    requestRender();
  });

  canvas.addEventListener('pointerup', (e) => {
    if (!dragging) return;
    dragging = false;
    if (moved < 5) {
      const rect = canvas.getBoundingClientRect();
      pointerNdc.x = ((e.clientX - rect.left) / rect.width) * 2 - 1;
      pointerNdc.y = -((e.clientY - rect.top) / rect.height) * 2 + 1;
      raycaster.setFromCamera(pointerNdc, camera);
      const hits = raycaster.intersectObjects(board.pickTargets, false);
      if (hits.length > 0) {
        const hitId = hits[0].object.userData.partId;
        if (hitId) focus(hitId);
      } else {
        focus(null);
      }
    }
    requestRender();
  });

  canvas.addEventListener('pointercancel', () => {
    dragging = false;
  });

  canvas.addEventListener(
    'wheel',
    (e) => {
      e.preventDefault();
      userTouched = true;
      targetView = null;
      const factor = e.deltaY > 0 ? 0.92 : 1.09;
      view.zoom = clamp(view.zoom * factor, 0.65, 2.4);
      requestRender();
    },
    { passive: false },
  );

  canvas.addEventListener('dblclick', () => {
    reset();
  });

  canvas.addEventListener('webglcontextlost', (e) => {
    e.preventDefault();
    contextLost = true;
    stopLoop();
    onFallback?.('Graphics context was lost. Reload the page to restore the hologram.');
  });

  document.addEventListener('visibilitychange', () => {
    if (document.hidden) stopLoop();
    else {
      lastTs = 0;
      requestRender();
    }
  });

  window.addEventListener('resize', resize);

  resize();
  applyFocusVisuals();
  renderOnce(performance.now());
  requestRender();
  readyResolve();

  return {
    focus,
    explode: setExplode,
    flip: setFlip,
    tour: setTour,
    voice: setVoice,
    reset,
    act: setAct,
    hide: setHidden,
    setView,
    stats: getStats,
    hasFocus: () => focusedIds.size > 0,
    isTouring: () => tourActive,
    ready,
    partIds: PARTS.map((p) => p.id),
  };
}

import { createHologram } from './hologram.mjs';

const stage = document.getElementById('holo-stage');
const grip = document.getElementById('holo-grip');
const closeBtn = document.getElementById('holo-close');
const showPill = document.getElementById('show-pill');
const captionEl = document.getElementById('holo-caption');
const fallbackEl = document.getElementById('holo-fallback');

const btnTour = document.getElementById('btn-tour');
const lblTour = document.getElementById('lbl-tour');
const iconTour = document.getElementById('icon-tour');
const btnVoice = document.getElementById('btn-voice');
const iconWave = document.getElementById('icon-wave');
const btnExplode = document.getElementById('btn-explode');
const lblExplode = document.getElementById('lbl-explode');
const btnFlip = document.getElementById('btn-flip');
const btnReset = document.getElementById('btn-reset');

const bgSwitch = document.getElementById('bg-switch');
const bgLabel = document.getElementById('bg-label');
const actSwitch = document.getElementById('act-switch');
const perfHud = document.getElementById('perf-hud');

const stFps = document.getElementById('st-fps');
const stMs = document.getElementById('st-ms');
const stTris = document.getElementById('st-tris');
const stCalls = document.getElementById('st-calls');

let exploded = false;
let flipped = false;
let touring = false;
let voiceOn = true;
let hidden = false;

const bgs = [
  { key: 'dark', label: 'Dark' },
  { key: 'light', label: 'Light' },
  { key: 'checker', label: 'Checker' },
];
let bgIdx = 0;

bgSwitch.addEventListener('click', () => {
  bgIdx = (bgIdx + 1) % bgs.length;
  document.body.dataset.bg = bgs[bgIdx].key;
  bgLabel.textContent = bgs[bgIdx].label;
});

function setStageHidden(next) {
  hidden = Boolean(next);
  stage.classList.toggle('is-hidden', hidden);
  showPill.hidden = !hidden;
  holo?.hide(hidden);
}

const holo = createHologram({
  canvas: document.getElementById('holo-canvas'),
  labelsLayer: document.getElementById('holo-labels'),
  leadersSvg: document.getElementById('holo-leaders'),
  onCaption(text) {
    captionEl.textContent = text;
  },
  onStateChange(st) {
    exploded = st.exploded;
    flipped = st.flipped;
    touring = st.tourActive;
    voiceOn = st.voiceOn;

    lblTour.textContent = touring ? 'Pause' : 'Tour';
    btnTour.classList.toggle('is-active', touring);
    iconTour.setAttribute(
      'd',
      touring ? 'M4 3h2.6v10H4zm5.4 0H12v10H9.4z' : 'M4.5 3.2l8 4.8-8 4.8z',
    );

    btnVoice.classList.toggle('is-muted', !voiceOn);
    iconWave.style.opacity = voiceOn ? '1' : '0.18';

    lblExplode.textContent = exploded ? 'Put together' : 'Pull apart';
    btnExplode.classList.toggle('is-active', exploded);
    btnFlip.classList.toggle('is-active', flipped);
    stage.classList.toggle('is-acting', st.acting);
    actSwitch.checked = st.acting;
  },
  onStats(st) {
    stFps.textContent = String(st.fps);
    stMs.textContent = `${st.frameMsP95.toFixed(1)} ms`;
    stTris.textContent = st.triangles.toLocaleString();
    stCalls.textContent = String(st.drawCalls);
  },
  onFallback(msg) {
    fallbackEl.textContent = msg;
    fallbackEl.hidden = false;
  },
});

if (holo) {
  btnTour.addEventListener('click', () => holo.tour(!touring));
  btnVoice.addEventListener('click', () => holo.voice(!voiceOn));
  btnExplode.addEventListener('click', () => holo.explode(!exploded));
  btnFlip.addEventListener('click', () => holo.flip(!flipped));
  btnReset.addEventListener('click', () => holo.reset());

  actSwitch.addEventListener('change', () => holo.act(actSwitch.checked));
  closeBtn.addEventListener('click', () => setStageHidden(true));
  showPill.addEventListener('click', () => setStageHidden(false));

  window.hologram = {
    focus: (id) => holo.focus(id),
    explode: (on) => holo.explode(on),
    flip: (on) => holo.flip(on),
    tour: (on) => holo.tour(on),
    reset: () => holo.reset(),
    act: (on) => holo.act(on),
    setView: (yaw, pitch, zoom) => holo.setView(yaw, pitch, zoom),
    stats: () => holo.stats(),
    ready: holo.ready,
    partIds: holo.partIds,
  };
}

// Drag the stage via the hover grip bar.
let dragStage = false;
let sx = 0;
let sy = 0;
let startLeft = 0;
let startTop = 0;

grip.addEventListener('pointerdown', (e) => {
  if (e.target.closest('button')) return;
  dragStage = true;
  const r = stage.getBoundingClientRect();
  sx = e.clientX;
  sy = e.clientY;
  startLeft = r.left;
  startTop = r.top;
  stage.style.right = 'auto';
  stage.style.left = `${startLeft}px`;
  stage.style.top = `${startTop}px`;
  grip.setPointerCapture(e.pointerId);
});

grip.addEventListener('pointermove', (e) => {
  if (!dragStage) return;
  const nx = Math.max(-240, Math.min(window.innerWidth - 180, startLeft + e.clientX - sx));
  const ny = Math.max(8, Math.min(window.innerHeight - 160, startTop + e.clientY - sy));
  stage.style.left = `${nx}px`;
  stage.style.top = `${ny}px`;
});

grip.addEventListener('pointerup', () => {
  dragStage = false;
});

// Keyboard shortcuts: P toggles perf readout, Esc clears focus/tour or hides stage.
window.addEventListener('keydown', (e) => {
  if (e.key === 'p' || e.key === 'P') {
    if (document.activeElement?.closest('pre, input, textarea')) return;
    perfHud.hidden = !perfHud.hidden;
    return;
  }
  if (e.key === 'Escape' && holo && !hidden) {
    if (holo.isTouring()) {
      holo.tour(false);
    } else if (holo.hasFocus()) {
      holo.focus(null);
    } else {
      setStageHidden(true);
    }
  }
});

// Quiet taskbar clock.
const clockEl = document.getElementById('clock');
function updateClock() {
  const d = new Date();
  clockEl.textContent = d.toTimeString().slice(0, 5);
}
updateClock();
setInterval(updateClock, 30000);

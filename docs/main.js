const $ = (s) => document.querySelector(s);
const reduced = matchMedia("(prefers-reduced-motion: reduce)");

// Hero: the still image is already there; the live glass replaces it when motion is welcome.
const canvas = $("#glass");
const motion = $("#motion");
let glass, paused = false, inView = true;
const update = () => {
  const on = !paused && !reduced.matches;
  glass?.set(on && inView);
  motion.textContent = on ? "Pause motion" : "Play motion";
};
async function loadGlass() {
  if (glass || reduced.matches || navigator.connection?.saveData) return;
  try {
    const { start } = await import("./assets/glass.min.js");
    glass = start(canvas);
    canvas.classList.add("on");
    motion.hidden = false;
    new IntersectionObserver(([e]) => { inView = e.isIntersecting; update(); }).observe(canvas);
    update();
  } catch (error) {
    console.warn("3D hero unavailable, showing the still image.", error);
  }
}
motion.addEventListener("click", () => { paused = !paused; update(); });
reduced.addEventListener("change", () => { motion.hidden = reduced.matches || !glass; loadGlass(); update(); });
loadGlass();

// Island tabs: click, or arrow keys, Home and End.
const tabs = [...document.querySelectorAll("[role=tab]")];
const image = $("#island-img");
const src = (tab) => `assets/island-${tab.id.slice(2)}.webp`;
function select(tab) {
  for (const t of tabs) {
    t.setAttribute("aria-selected", String(t === tab));
    t.tabIndex = t === tab ? 0 : -1;
  }
  image.src = src(tab);
  image.alt = `${tab.textContent} tab: ${tab.dataset.alt}`;
  $("#island-panel").setAttribute("aria-labelledby", tab.id);
}
tabs.forEach((tab, i) => {
  tab.addEventListener("click", () => select(tab));
  tab.addEventListener("keydown", (e) => {
    const to = { ArrowRight: i + 1, ArrowLeft: i - 1 + tabs.length, Home: 0, End: tabs.length - 1 }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    const next = tabs[to % tabs.length];
    select(next);
    next.focus();
  });
});
$(".island").addEventListener("pointerenter", () => tabs.forEach((t) => { new Image().src = src(t); }), { once: true });

// To-do pill: plays once when you reach it, and again on request.
const items = [...document.querySelectorAll("#pill li")];
let timer;
const show = (step) => items.forEach((li, i) => { li.className = i < step ? "done" : i === step ? "now" : ""; });
function play(step = 0) {
  clearTimeout(timer);
  show(step);
  if (step < items.length) timer = setTimeout(play, 1300, step + 1);
}
$("#replay").addEventListener("click", () => play());
show(1);
new IntersectionObserver(([e], seen) => {
  if (!e.isIntersecting) return;
  seen.disconnect();
  if (!reduced.matches) play();
}, { threshold: 0.6 }).observe($("#pill"));

// Copy buttons.
for (const button of document.querySelectorAll("[data-copy]")) {
  const text = $(`#${button.dataset.copy}`).textContent.trim();
  button.addEventListener("click", async () => {
    let result = "Copied";
    try { await navigator.clipboard.writeText(text); } catch { result = "Select the text to copy it"; }
    $("#status").textContent = result;
    button.textContent = result;
    setTimeout(() => { button.textContent = "Copy"; $("#status").textContent = ""; }, 2000);
  });
}

// Videos: a clean poster with one play button, then the browser's own controls. One plays at a time.
const videos = [...document.querySelectorAll("video")];
for (const v of videos) {
  v.controls = false;
  const frame = document.createElement("div");
  frame.className = "frame";
  v.replaceWith(frame);
  const button = document.createElement("button");
  button.type = "button";
  button.className = "play";
  button.setAttribute("aria-label", `Play: ${v.getAttribute("aria-label")}`);
  button.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 3v18l16-9z"/></svg>';
  frame.append(v, button);
  button.addEventListener("click", () => {
    button.remove();
    v.controls = true;
    v.focus();
    v.play();
  });
  v.addEventListener("play", () => videos.forEach((o) => o !== v && o.pause()));
}

// Mark the section you are reading in the notch.
const links = [...document.querySelectorAll(".notch nav a")];
const reading = new IntersectionObserver((entries) => {
  for (const e of entries) {
    const link = links.find((a) => a.hash === `#${e.target.id}`);
    if (e.isIntersecting) link.setAttribute("aria-current", "true");
    else link.removeAttribute("aria-current");
  }
}, { rootMargin: "-45% 0px -54%" });
links.forEach((a) => reading.observe($(a.hash)));

// The soft tail behind Charlie's pointer. The pointer itself is a CSS cursor.
const TRAIL_MS = 380;
const trail = document.createElement("canvas");
trail.className = "trail";
trail.setAttribute("aria-hidden", "true");
document.body.append(trail);
const g = trail.getContext("2d");
let points = [], frame = 0;
function fit() {
  const scale = devicePixelRatio;
  trail.width = innerWidth * scale;
  trail.height = innerHeight * scale;
  g.setTransform(scale, 0, 0, scale, 0, 0);
  g.strokeStyle = "#c4b5fd";
}
function drawTrail() {
  const now = performance.now();
  points = points.filter((p) => now - p.t < TRAIL_MS);
  g.clearRect(0, 0, innerWidth, innerHeight);
  for (let i = 1; i < points.length; i++) {
    const life = Math.max(0, 1 - (now - points[i].t) / TRAIL_MS);
    g.globalAlpha = life * life * 0.4;
    g.lineWidth = 3.5 * life;
    g.beginPath();
    g.moveTo(points[i - 1].x, points[i - 1].y);
    g.lineTo(points[i].x, points[i].y);
    g.stroke();
  }
  frame = points.length ? requestAnimationFrame(drawTrail) : 0;
}
addEventListener("resize", fit);
addEventListener("pointermove", (e) => {
  if (e.pointerType !== "mouse" || reduced.matches) return;
  points.push({ x: e.clientX, y: e.clientY, t: performance.now() });
  frame ||= requestAnimationFrame(drawTrail);
});
document.documentElement.addEventListener("pointerleave", () => { points = []; });
fit();

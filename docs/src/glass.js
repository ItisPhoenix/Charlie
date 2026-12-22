// The hero's glass pointer. Rebuild after editing, from this folder:
// npm install --no-save three@0.188.0 && npx esbuild glass.js --bundle --minify --format=esm --outfile=../assets/glass.min.js
import {
  ACESFilmicToneMapping, BufferGeometry, Color, DoubleSide, ExtrudeGeometry, Float32BufferAttribute, Group, LineBasicMaterial, LineSegments,
  Mesh, MeshBasicMaterial, MeshPhysicalMaterial, PerspectiveCamera, PlaneGeometry, PMREMGenerator, Scene, Shape, WebGLRenderer,
} from "three";
import { toCreasedNormals } from "three/examples/jsm/utils/BufferGeometryUtils.js";

const GROUND = "#0e0e11";

function pointerGeometry(options) {
  const s = new Shape();
  s.moveTo(6.2, -3.6);
  s.bezierCurveTo(6.2, -2.7, 7.2, -2.2, 7.9, -2.8);
  s.lineTo(18.9, -12.2);
  s.bezierCurveTo(19.6, -12.8, 19.2, -13.9, 18.3, -14);
  s.lineTo(13.7, -14.4);
  s.bezierCurveTo(13.3, -14.4, 13, -14.6, 12.8, -14.9);
  s.lineTo(10.2, -18.8);
  s.bezierCurveTo(9.7, -19.6, 8.5, -19.2, 8.4, -18.3);
  s.closePath();
  const g = new ExtrudeGeometry(s, { bevelEnabled: true, bevelSegments: 16, curveSegments: 24, ...options });
  g.center();
  return toCreasedNormals(g, 0.55);
}

// Studio lighting made of glowing panels, so the glass picks up Charlie's lavender and cyan.
function studio(renderer) {
  const room = new Scene();
  room.background = new Color("#050507");
  const panel = (color, power, w, h, x, y, z) => {
    const m = new Mesh(new PlaneGeometry(w, h), new MeshBasicMaterial({ color: new Color(color).multiplyScalar(power), side: 2 }));
    m.position.set(x, y, z);
    m.lookAt(0, 0, 0);
    room.add(m);
  };
  panel("#a78bfa", 9, 2, 12, -9, 1, 3);
  panel("#22d3ee", 8, 1.6, 12, 9, -1, 2);
  panel("#ffffff", 7, 10, 1, 0, 9, 3);
  panel("#c4b5fd", 3, 7, 3, -4, -8, -5);
  panel("#67e8f9", 3, 5, 5, 6, 5, -8);
  panel("#ffffff", 6, 0.5, 9, -4, 1, 10);
  panel("#8f7bff", 1.4, 9, 9, -8, 5, 11);
  panel("#1fa9c4", 0.9, 9, 9, 10, -5, 9);
  const pm = new PMREMGenerator(renderer);
  const env = pm.fromScene(room, 0.02).texture;
  pm.dispose();
  return env;
}

// A desktop drawn in thin lines for the glass to bend: a document, a video and the to-do pill.
function desktop() {
  const v = [];
  const path = (...p) => p.slice(1).forEach((b, i) => v.push(...p[i], 0, ...b, 0));
  const box = (x, y, w, h) => path([x, y], [x + w, y], [x + w, y - h], [x, y - h], [x, y]);
  const ring = (x, y, r) => path(...Array.from({ length: 41 }, (_, i) => [x + r * Math.cos(i * Math.PI / 20), y + r * Math.sin(i * Math.PI / 20)]));
  box(-20, 9.4, 17, 17.4);
  path([-20, 7.8], [-3, 7.8]);
  for (let i = 0; i < 3; i++) ring(-19 + i * 0.8, 8.6, 0.22);
  path([-18.6, 5.8], [-12, 5.8]);
  for (let i = 0; i < 8; i++) path([-18.6, 4.2 - i * 1.25], [i % 4 === 3 ? -11 : -4.6, 4.2 - i * 1.25]);
  box(6.5, 9.4, 13.5, 9.6);
  path([6.5, 7.8], [20, 7.8]);
  for (let i = 0; i < 3; i++) ring(7.5 + i * 0.8, 8.6, 0.22);
  ring(16.2, 5, 1.5);
  path([6.5, 2], [9.6, 4.4], [12.2, 2.4], [15, 3.4], [20, 1.2]);
  path([6.5, 0.9], [10.5, 2.1], [14, 0.9], [20, 2]);
  box(10, -3.4, 10, 1.7);
  path(...Array.from({ length: 33 }, (_, i) => [11 + i * 0.12, -4.25 + Math.sin(i * 0.9) * 0.42 * Math.sin((i * Math.PI) / 32)]));
  for (let i = 0; i < 3; i++) {
    const y = -6.4 - i * 1.3;
    path([10.4, y], [10.7, y - 0.3], [11.3, y + 0.35]);
    path([12.2, y], [[17, 16, 18.4][i], y]);
  }
  const g = new BufferGeometry();
  g.setAttribute("position", new Float32BufferAttribute(v, 3));
  return new LineSegments(g, new LineBasicMaterial({ color: "#3f3d4b" }));
}

export function start(canvas) {
  const renderer = new WebGLRenderer({ canvas, antialias: true, powerPreference: "high-performance" });
  renderer.toneMapping = ACESFilmicToneMapping;
  renderer.toneMappingExposure = 0.95;
  const scene = new Scene();
  scene.background = new Color(GROUND);
  scene.environment = studio(renderer);
  const camera = new PerspectiveCamera(28, 1, 0.1, 200);
  const back = desktop();
  back.position.z = -9;
  scene.add(back);
  const glass = new Mesh(pointerGeometry({ depth: 1, bevelThickness: 1.15, bevelSize: 1, bevelOffset: -0.65 }), new MeshPhysicalMaterial({
    color: "#ffffff", roughness: 0.06, transmission: 1, thickness: 2.4, ior: 1.38, dispersion: 6, side: DoubleSide,
    attenuationColor: new Color("#cfc6ff"), attenuationDistance: 40, iridescence: 0.25, iridescenceIOR: 1.3,
    specularIntensity: 1, envMapIntensity: 0.62,
  }));
  // The light inside: a smaller pointer running from lavender to cyan, seen only through the glass.
  const heart = pointerGeometry({ depth: 0.2, bevelThickness: 0.3, bevelSize: 0.3, bevelOffset: -0.3 });
  const at = heart.attributes.position, from = new Color("#5638c9"), to = new Color("#0a6f8c"), mix = new Color(), colors = [];
  for (let i = 0; i < at.count; i++) colors.push(...mix.lerpColors(from, to, Math.min(1, Math.max(0, (at.getX(i) - at.getY(i) + 9) / 18))).toArray());
  heart.setAttribute("color", new Float32BufferAttribute(colors, 3));
  const core = new Mesh(heart, new MeshBasicMaterial({ vertexColors: true }));
  core.scale.set(0.5, 0.5, 0.5);
  core.position.set(-0.9, 0.7, 0);
  const rig = new Group();
  rig.add(core, glass);
  scene.add(rig);

  let running = false, raf = 0, last = 0, turn = 0.35, tx = 0, ty = 0, mx = 0, my = 0;
  const draw = () => {
    // Turns all the way round, lingering where the pointer faces you.
    rig.rotation.set(0.12 + my * 0.28, turn - 0.62 * Math.sin(turn) - 0.38 + mx * 0.45, 0.06 - mx * 0.06);
    rig.position.y = 0.4 + Math.sin(turn * 2) * 0.18;
    back.position.x = -mx * 0.7;
    back.position.y = my * 0.5;
    renderer.render(scene, camera);
  };
  const frame = (now) => {
    const dt = Math.min(0.05, (now - last) / 1000);
    last = now;
    turn += dt * 0.24;
    const ease = 1 - Math.exp(-dt * 4);
    mx += (tx - mx) * ease;
    my += (ty - my) * ease;
    draw();
    raf = requestAnimationFrame(frame);
  };
  const resize = () => {
    const w = canvas.clientWidth, h = canvas.clientHeight;
    if (!w || !h) return;
    renderer.setPixelRatio(Math.min(devicePixelRatio, w < 700 ? 1.5 : 1.75));
    renderer.setSize(w, h, false);
    camera.aspect = w / h;
    camera.position.z = camera.aspect < 0.8 ? 62 : 47;
    camera.updateProjectionMatrix();
    draw();
  };
  new ResizeObserver(resize).observe(canvas);
  addEventListener("pointermove", (e) => {
    tx = (e.clientX / innerWidth) * 2 - 1;
    ty = (e.clientY / innerHeight) * 2 - 1;
  }, { passive: true });
  resize();
  return {
    set(on) {
      if (on === running) return;
      running = on;
      cancelAnimationFrame(raf);
      last = performance.now();
      if (on) raf = requestAnimationFrame(frame);
    },
  };
}

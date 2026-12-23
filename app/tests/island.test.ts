import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Island, type IslandInput } from "../src/island/island";
import { addSample, addToShelf, clock, clockText, dropAnnouncement, emptyHistory, emptyPerfScale, enabledTabs, fileName, fitOpenHeight, graphPoints, nextPerfScale, pickMode, playbackPosition, popupFor, showStartListening, sizeFor, sourceName, type SizeInput } from "../src/island/model";
import { ambienceLayers, idleView, meetingLine, liveView, openView, popupView, type OpenInput } from "../src/island/views";
import { islandWindowSize } from "../src/notch/model";

const quiet = { foreground: "normal", decisionPending: false, scene: false, popup: false, hover: false, visible: true, live: false } as const;
const noMedia = { available: false, title: null, artist: null, playing: null, positionMs: null, durationMs: null };

describe("island mode", () => {
  it("rests as the idle pill", () => {
    expect(pickMode(quiet)).toBe("idle");
  });

  it("hides in fullscreen unless a decision waits", () => {
    expect(pickMode({ ...quiet, foreground: "fullscreen" })).toBe("hidden");
    expect(pickMode({ ...quiet, foreground: "fullscreen", decisionPending: true })).toBe("idle");
  });

  it("stays a pill over a maximised window", () => {
    expect(pickMode({ ...quiet, foreground: "maximized" })).toBe("idle");
    expect(pickMode({ ...quiet, foreground: "maximized", hover: true })).toBe("open");
  });

  it("puts scenes above hover above popups", () => {
    expect(pickMode({ ...quiet, popup: true, hover: true })).toBe("open");
    expect(pickMode({ ...quiet, popup: true, hover: true, scene: true })).toBe("scene");
  });

  it("shows playing music when nothing else owns it", () => {
    expect(pickMode({ ...quiet, live: true })).toBe("live");
    expect(pickMode({ ...quiet, live: true, popup: true })).toBe("popup");
    expect(pickMode({ ...quiet, live: true, hover: true })).toBe("open");
  });

  it("is hidden when the behaviour setting says so, except for a scene", () => {
    expect(pickMode({ ...quiet, visible: false })).toBe("hidden");
    expect(pickMode({ ...quiet, visible: false, scene: true })).toBe("scene");
  });
});

describe("island size", () => {
  const at: SizeInput = { tab: "now", viewportWidth: 1920, scene: null, idle: "clock", level: false };

  it("rests as the clock or the thin minimized line", () => {
    expect(sizeFor("idle", at)).toEqual({ width: 176, height: 36 });
    expect(sizeFor("idle", { ...at, idle: "line" })).toEqual({ width: 112, height: 6 });
    expect(sizeFor("idle", { ...at, idle: "clock" })).toEqual({ width: 176, height: 36 });
    expect(sizeFor("live", at)).toEqual({ width: 300, height: 36 });
  });

  it("makes level popups smaller than text popups", () => {
    expect(sizeFor("popup", { ...at, level: true })).toEqual({ width: 236, height: 40 });
    expect(sizeFor("popup", at)).toEqual({ width: 316, height: 48 });
  });

  it("opens 480 wide, taller for lists, and never wider than the screen", () => {
    expect(sizeFor("open", at)).toEqual({ width: 480, height: 240 });
    expect(sizeFor("open", { ...at, tab: "tasks" }).height).toBeGreaterThan(sizeFor("open", at).height);
    expect(sizeFor("open", { ...at, viewportWidth: 400 }).width).toBe(384);
  });

  it("takes a scene's own size", () => {
    expect(sizeFor("scene", { ...at, scene: { width: 480, height: 54 } })).toEqual({ width: 480, height: 54 });
  });

  it("fits the open island to its measured content, capped to the room, with the tab height as fallback", () => {
    expect(fitOpenHeight(241.2, 240)).toBe(242);
    expect(fitOpenHeight(0, 240)).toBe(240);
    expect(fitOpenHeight(Number.NaN, 332)).toBe(332);
    expect(fitOpenHeight(900, 240, 700)).toBe(700);
  });
});

describe("island tabs", () => {
  it("always keeps Now and the enabled ones, in strip order", () => {
    expect(enabledTabs(["tasks", "dock"])).toEqual(["now", "dock", "tasks"]);
    expect(enabledTabs([])).toEqual(["now"]);
  });
});

describe("island data", () => {
  it("holds auto-scaled graph ceilings through noise and decays them only slowly", () => {
    const grow = addSample(addSample(emptyHistory(), { cpu: 0, ramUsedMb: 0, ramTotalMb: 1024, diskBps: 4 * 1024 * 1024, netDownBps: 0, netUpBps: 0, processes: 1, uptimeS: 1, gpu: null, top: [] }), { cpu: 0, ramUsedMb: 0, ramTotalMb: 1024, diskBps: 4 * 1024 * 1024, netDownBps: 0, netUpBps: 0, processes: 1, uptimeS: 1, gpu: null, top: [] });
    const high = nextPerfScale(emptyPerfScale(), grow);
    expect(high.disk).toBeGreaterThan(4 * 1024 * 1024);
    const quiet = addSample(emptyHistory(), { cpu: 0, ramUsedMb: 0, ramTotalMb: 1024, diskBps: 0, netDownBps: 0, netUpBps: 0, processes: 1, uptimeS: 1, gpu: null, top: [] });
    const next = nextPerfScale(high, quiet);
    expect(next.disk).toBeLessThan(high.disk);
    expect(next.disk).toBeGreaterThan(high.disk * 0.9);
    const points = graphPoints([0, 50, 100], 100);
    expect(points.points.split(" ")).toHaveLength(3);
    expect(points.points.split(" ").at(-1)).toBe("100.00,4.00");
  });

  it("builds one popup per kind and drops unusable values", () => {
    expect(popupFor("volume", { percent: 40, muted: false })).toEqual({ label: "Volume", value: "40%", progress: 0.4 });
    expect(popupFor("volume", { percent: 40, muted: true })?.value).toBe("Muted");
    expect(popupFor("brightness", 50)?.progress).toBe(0.5);
    expect(popupFor("audio-device", "Headphones")?.label).toBe("Headphones");
    expect(popupFor("caps-lock", true)?.value).toBe("On");
    expect(popupFor("mic", "ptt")?.value).toBe("Push to talk");
    expect(popupFor("volume", null)).toBeNull();
    expect(popupFor("mic", "nonsense")).toBeNull();
    expect(popupFor("battery", { percent: 9.6, charging: false })).toEqual({ label: "Battery", value: "10%", progress: 0.096 });
    expect(popupFor("battery", { percent: 50, charging: true })?.label).toBe("Charging");
    expect(popupFor("wifi", { connected: true, name: "Home" })?.value).toBe("Home");
    expect(popupFor("wifi", { connected: false, name: null })?.value).toBe("Disconnected");
    expect(meetingLine({ title: "Standup", startMs: 10 * 60_000, endMs: 40 * 60_000 }, 2 * 60_000)).toBe("Standup · 8 min");
    expect(meetingLine({ title: "Standup", startMs: 0, endMs: 60_000 }, 30_000)).toBe("Standup · now");
    expect(meetingLine({ title: "Later", startMs: 60 * 60_000, endMs: 90 * 60_000 }, 0)).toBeNull();
    const idle = idleView(new Date(2026, 0, 1, 9), "#fff", "clock", { timer: "4:59", mic: true });
    const date = new Date(2026, 0, 1, 9);
    expect(idle).not.toContain("isl-dot");
    expect(idle).not.toContain("isl-mark");
    expect(idle).not.toContain("<svg");
    expect(idle).not.toContain('data-act="mic-mute"');
    const wrapped = document.createElement("div");
    wrapped.innerHTML = idle;
    expect(wrapped.textContent).toBe(clockText(date));
    expect(idle).toContain("isl-time");
    expect(idle).toContain("isl-date");
    const low = popupView(popupFor("battery", { percent: 5, charging: false })!);
    expect(low).toContain("isl-popup");
    expect(low).toContain("5%");
    expect(low).toContain("M3 8h15v8H3z");
    expect(popupFor("other", 1)).toBeNull();
  });

  it("keeps the shelf newest first, without repeats, up to 10", () => {
    expect(addToShelf(["a", "b"], ["c", "a"])).toEqual(["c", "a", "b"]);
    expect(addToShelf([], Array.from({ length: 14 }, (_, i) => `f${i}`))).toHaveLength(10);
  });

  it("tells Charlie file names only, never paths", () => {
    expect(fileName(String.raw`C:\Users\me\Docs\plan.pdf`)).toBe("plan.pdf");
    const line = dropAnnouncement([String.raw`C:\secret\a.pdf`, "b.txt", "c", "d", "e"]);
    expect(line).toContain("a.pdf");
    expect(line).not.toContain("secret");
    expect(line).toContain("and 2 more");
  });

  it("extrapolates playback from the last reading while playing", () => {
    expect(playbackPosition(10_000, 200_000, true, 1000, 3000)).toBe(12_000);
    expect(playbackPosition(10_000, 200_000, false, 1000, 3000)).toBe(10_000);
    expect(playbackPosition(199_000, 200_000, true, 0, 9000)).toBe(200_000);
    expect(playbackPosition(null, null, true, 0, 0)).toBeNull();
  });

  it("shortens Windows source app ids for the player", () => {
    expect(sourceName(null)).toBeNull();
    expect(sourceName("  ")).toBeNull();
    expect(sourceName("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify")).toBe("Spotify");
    expect(sourceName("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic")).toBe("Zune Music");
    expect(sourceName("Microsoft.ZuneMusic_8wekyb3d8bbwe!App")).toBe("Zune Music");
    expect(sourceName(String.raw`C:\Program Files\iTunes\iTunes.exe`)).toBe("iTunes");
    expect(sourceName("AppleInc.iTunes_nzyj5cx40ttqa!iTunes")).toBe("iTunes");
    expect(sourceName("chrome.exe")).toBe("Chrome");
    expect(sourceName("MSEdge")).toBe("MS Edge");
  });
});

describe("island views", () => {
  const base: OpenInput = { tab: "now", tabs: ["now", "dock", "shelf", "tasks"], media: noMedia, cover: null, dock: [], icons: {}, shelf: [], clips: [], tasks: null, history: emptyHistory(), volume: null, seek: null, now: new Date(2026, 11, 13, 14, 5) };

  it("shows the classic centered clock with time and short date, and the quiet line", () => {
    const active = openView({ ...base, tab: "now" });
    expect(active).toContain('data-act="live-quiet-toggle"');
    expect(active).toContain('aria-label="Pause listening"');
    expect(active).toContain('data-act="listening-stop"');
    expect(active).toContain('aria-label="Stop listening"');
    expect(active).toContain('data-act="listen-mute"');
    const resumed = openView({ ...base, tab: "now", micPaused: true });
    expect(resumed).toContain('aria-label="Resume listening"');
    expect(resumed).toContain('data-act="listening-stop"');
    const date = new Date(2026, 11, 13, 14, 5);
    const html = idleView(date, "var(--ink-pFg)", "clock");
    expect(html).toContain("isl-idle");
    expect(html).toContain("isl-clock");
    expect(html).toContain("isl-time");
    expect(html).toContain("isl-date");
    expect(html).not.toContain("isl-dot");
    expect(html).not.toContain("isl-mark");
    expect(html).not.toContain("<svg");
    const wrapped = document.createElement("div");
    wrapped.innerHTML = html;
    expect(wrapped.textContent).toBe(`${clock(date).time} · ${clock(date).date}`);
    expect(idleView(new Date(), "var(--ink-pFg)", "line")).toBe("");
  });

  it("shows Start listening in the open Now tab only when always/wake listening is configured and stopped", () => {
    expect(showStartListening("always", true)).toBe(true);
    expect(showStartListening("wake", true)).toBe(true);
    expect(showStartListening("hold", true)).toBe(false);
    expect(showStartListening("always", false)).toBe(false);
    expect(showStartListening(undefined, true)).toBe(false);
    for (const configuredListen of ["always", "wake"] as const) {
      const html = openView({ ...base, tab: "now", configuredListen, listeningStopped: true });
      expect(html, configuredListen).toContain('data-act="listening-start"');
      expect(html).toContain("Start listening");
      expect(html).toContain('aria-label="Start Charlie listening"');
      expect(html).not.toContain('data-act="live-quiet-toggle"');
      expect(html).not.toContain('data-act="listening-stop"');
      expect(html).toContain("Listening stopped");
    }
    for (const patch of [
      { configuredListen: "hold" as const, listeningStopped: true },
      { configuredListen: "always" as const, listeningStopped: false },
      { configuredListen: "wake" as const, listeningStopped: false },
    ]) {
      const html = openView({ ...base, tab: "now", ...patch });
      expect(html, JSON.stringify(patch)).not.toContain('data-act="listening-start"');
      expect(html, JSON.stringify(patch)).not.toContain("Start listening");
    }
  });

  it("draws the volume icon by level and the lock and headphones by meaning", () => {
    expect(popupView({ label: "Volume", value: "20%", progress: 0.2 })).toContain("M4 9v6h4l5 4V5L8 9z");
    expect(popupView({ label: "Volume", value: "Muted", progress: 0 })).toContain("M16 9.5l5 5");
    expect(popupView({ label: "Caps Lock", value: "On", progress: null })).toContain("M12 4l7 8h-4v6H9v-6H5z");
    expect(popupView({ label: "Headphones (Arctis 7)", value: "Output", progress: null })).toContain("M4 15v-3a8 8 0 0 1 16 0v3");
    expect(popupView({ label: "Headphones (Arctis 7)", value: "Output", progress: null })).toContain("var(--ink-pFg)");
  });

  it("marks busy load and counts numbers from the last reading", () => {
    const tasks = { cpu: 90, ramUsedMb: 1024, ramTotalMb: 2048, diskBps: 0, netDownBps: 0, netUpBps: 0, processes: 214, uptimeS: 1, gpu: null, top: [] };
    const history = addSample(addSample(emptyHistory(), { ...tasks, cpu: 10 }), tasks);
    const html = openView({ ...base, tab: "tasks", tasks, history });
    expect(html).toContain("isl-perfs");
    expect(html).toContain("CPU");
    expect(html).toContain("90%");
    expect(html).toContain("214 processes");
    expect(html).toContain("1.0 of 2.0 GB");
    expect(html).toContain("No reading yet");
    expect(html).toContain("isl-perf cpu hot");
    expect(html).toContain("isl-graph");
  });

  it("puts the line progress and volume bar in the player once the level is known", () => {
    const playing = { ...noMedia, available: true, title: "Song", playing: true, positionMs: 1000, durationMs: 60_000 };
    const html = openView({ ...base, media: playing });
    expect(html).toContain('data-slider="seek"');
    expect(html).toContain('aria-label="Playback position"');
    expect(html).toContain("isl-seek");
    expect(html).not.toContain("wave");
    expect(html).toContain("width:1.67%");
    expect(html).toContain("--isl-seek-ms:60000ms");
    expect(html).toContain("--isl-seek-at:-1000ms");
    expect(html).toContain("--isl-seek-run:running");
    expect(html).toContain("<small>0:01</small>");
    expect(html).toContain(">1:00</small>");
    expect(html).not.toContain("-0:59");
    expect(html).not.toContain('data-slider="volume"');
    const withVolume = openView({ ...base, media: playing, volume: { percent: 30, muted: false } });
    expect(withVolume).toContain('data-slider="volume"');
    expect(withVolume).toContain('aria-valuetext="30%"');
    expect(withVolume).toContain("isl-vol-track");
    expect(withVolume).toContain("width:30%");
    const muted = openView({ ...base, media: playing, volume: { percent: 30, muted: true } });
    expect(muted).toContain('aria-valuetext="Muted"');
    expect(muted).toContain("m16 9.5 5 5M21 9.5l-5 5");
    const half = openView({ ...base, media: playing, seek: 0.5 });
    expect(half).toContain("width:50.00%");
    expect(half).toContain("isl-seek held");
    expect(half).not.toContain("wave");
    expect(half).toContain("<small>0:30</small>");
    expect(half).toContain(">1:00</small>");
  });

  it("shows the quiet vinyl and clock when nothing plays", () => {
    const html = openView({ ...base, tab: "now" });
    expect(html).toContain("isl-nothing");
    expect(html).toContain("isl-disc");
    expect(html).toContain("Nothing playing");
    expect(html).not.toContain('data-act="media-play"');
    expect(html).not.toContain("isl-player");
  });

  it("shows the playing title with art and bars, escaped", () => {
    const html = liveView({ ...noMedia, available: true, title: "<x>", playing: true }, null, new Date(2026, 11, 18, 14, 5));
    expect(html).toContain("isl-live-art");
    expect(html).toContain("isl-bars");
    expect(html).not.toContain("<x>");
  });

  it("escapes text from outside", () => {
    expect(openView({ ...base, tab: "dock", dock: ["<img onerror=x>"] })).not.toContain("<img");
    expect(popupView({ label: "<b>", value: "1", progress: 0.5 })).not.toContain("<b>&");
    const playing = { ...noMedia, available: true, title: "<b>", artist: "<i>", sourceApp: "<img onerror=x>", playing: true, positionMs: 1000, durationMs: 60_000 };
    const html = openView({ ...base, media: playing });
    expect(html).not.toContain("<img");
    expect(html).toContain("&lt;b&gt;");
    expect(html).toContain("&lt;i&gt;");
    expect(html).toContain("&lt;img onerror=x&gt;");
  });

  it("shows the track's art fallback, source app and accessible controls, and settles when paused", () => {
    const playing = { ...noMedia, available: true, title: "Song", artist: "Band", sourceApp: "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", playing: true, positionMs: 1000, durationMs: 60_000 };
    const html = openView({ ...base, media: playing });
    expect(html).toContain('class="isl-cover"');
    expect(html).toContain("--h:");
    expect(html).toContain("M9 18V5l10-2v13");
    expect(html).toContain('class="isl-artist" title="Band">Band</span>');
    expect(html).toContain('class="isl-source" title="SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify">Spotify</span>');
    expect(html).toContain('class="isl-title" title="Song"');
    expect(html).toContain('role="group" aria-label="Playback controls"');
    expect(html).toContain('aria-label="Previous track"');
    expect(html).toContain('aria-label="Pause"');
    expect(html).toContain('aria-label="Next track"');
    const paused = openView({ ...base, media: { ...playing, playing: false, sourceApp: "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic" } });
    expect(paused).toContain("isl-player paused");
    expect(paused).not.toContain("isl-cover-bars");
    expect(paused).not.toContain("wave");
    expect(paused).toContain("--isl-seek-run:paused");
    expect(paused).toContain('aria-label="Play"');
    expect(paused).not.toContain('aria-label="Pause"');
    expect(paused).toContain("Zune Music");
  });

  it("tints the whole island with one cover layer, with a cover glow inside the player card", () => {
    const cover = "data:image/png;base64,QQ==";
    const layers = ambienceLayers(cover);
    expect(layers.match(/class="isl-amb-scrim"/g)).toHaveLength(1);
    expect(layers.match(/class="isl-amb-art on"/g)).toHaveLength(1);
    expect(layers).toContain(cover);
    const playing = { ...noMedia, available: true, title: "Song", artist: "Band", playing: true, positionMs: 1000, durationMs: 60_000 };
    const html = openView({ ...base, media: playing, cover });
    expect(html).toContain("isl-cover has-cover");
    expect(html).not.toContain("isl-glow");
    expect(html).toContain("isl-cover-bars");
    expect(html).toContain('class="isl-ask-btn cbtn"');
  });

  it("lights the active tab and offers all four", () => {
    const html = openView({ ...base, tab: "shelf" });
    expect(html.match(/data-act="tab:/g)).toHaveLength(4);
    expect(html).toMatch(/isl-tab on" data-act="tab:shelf"/);
    expect(openView({ ...base, tabs: ["now", "tasks"] }).match(/data-act="tab:/g)).toHaveLength(2);
  });

  it("shows media controls only when something plays", () => {
    expect(openView(base)).not.toContain("media-play");
    const html = openView({ ...base, media: { ...noMedia, available: true, title: "Song", artist: "Band", playing: false, positionMs: 1000, durationMs: 60_000 } });
    expect(html).toContain("media-play");
    expect(html).toContain("Song");
  });

  it("shows CPU, GPU, memory, disk and network graphs and the top apps", () => {
    const tasks = { cpu: 12, ramUsedMb: 8192, ramTotalMb: 16384, diskBps: 2048, netDownBps: 3 * 1024 * 1024, netUpBps: 0, processes: 210, uptimeS: 60, gpu: 47, top: [{ name: "chrome", cpu: 9, ramMb: 2048, icon: null }] };
    const history = addSample(addSample(emptyHistory(), tasks), tasks);
    const html = openView({ ...base, tab: "tasks", tasks, history });
    expect(html.match(/class="isl-perf (?:cpu|gpu|ram|disk|net)/g)).toHaveLength(5);
    expect(html.match(/<polyline/g)).toHaveLength(5);
    expect(html).toContain("Top apps");
    expect(html).toContain("chrome");
    for (const label of ["CPU", "GPU", "Memory", "Disk", "Network"]) expect(html).toContain(label);
    expect(html).toContain("12%");
    expect(html).toContain("47%");
    expect(html).toContain("50%");
    expect(html).toContain("210 processes");
    expect(html).toContain("8.0 of 16.0 GB");
    expect(html).toContain("3.0 MB/s");
    expect(html).toContain("Busiest engine");
    expect(html).not.toContain("task-end");
  });

  it("uses the app's own icon and the track's own cover when Windows gives them", () => {
    const icon = "data:image/png;base64,AAAA";
    expect(openView({ ...base, tab: "dock", dock: ["Notepad", "Calc"], icons: { Notepad: icon } })).toContain(`src="${icon}"`);
    const playing = { ...noMedia, available: true, title: "Song", playing: true, positionMs: 1000, durationMs: 60_000 };
    const html = openView({ ...base, media: playing, cover: icon });
    expect(html).toContain("isl-cover has-cover");
    expect(html).toContain(icon);
    expect(openView({ ...base, media: { ...playing, playing: false } })).toContain("isl-play");
    expect(openView({ ...base, media: { ...playing, playing: false } })).not.toContain('aria-label="Pause"');
  });
});

describe("Island", () => {
  const input = (patch: Partial<IslandInput> = {}): IslandInput => ({
    viewportWidth: 1920,
    foreground: "normal",
    decisionPending: false,
    busy: false,
    visible: true,
    dotColor: "#8b93a1",
    media: noMedia,
    scene: null,
    idle: "clock",
    tabs: ["now", "dock", "shelf", "clip", "tasks"],
    surface: "solid",
    hideInFullscreen: true,
    openDelayMs: 250,
    closeDelayMs: 350,
    popupMs: 1800,
    popups: ["volume", "brightness", "audio-device", "caps-lock", "mic"],
    ...patch,
  });

  function make() {
    const parent = document.createElement("div");
    document.body.append(parent);
    const bridge = {
      dockGet: vi.fn(() => Promise.resolve(["Notepad"])),
      dockLaunch: vi.fn(() => Promise.resolve()),
      dockIcons: vi.fn(() => Promise.resolve([null])),
      mediaThumbnail: vi.fn((): Promise<string | null> => Promise.resolve(null)),
      mediaSeek: vi.fn(() => Promise.resolve()),
      volumeLevel: vi.fn((percent: number | null) => Promise.resolve({ percent: percent ?? 40, muted: false })),
      taskSnapshot: vi.fn(() => Promise.resolve({ cpu: 1, ramUsedMb: 1, ramTotalMb: 2, diskBps: 0, netDownBps: 0, netUpBps: 0, processes: 1, uptimeS: 1, gpu: null, top: [] })),
      clipboardHistory: vi.fn(() => Promise.resolve([{ id: 7, kind: "text" as const, text: "hello   world", preview: null, atMs: Date.now() }])),
      clipboardRestore: vi.fn(() => Promise.resolve()),
      onClipboardChange: vi.fn(() => () => undefined),
      shelfOpen: vi.fn(() => Promise.resolve()),
      shelfReveal: vi.fn(() => Promise.resolve()),
      shelfCopyPath: vi.fn(() => Promise.resolve()),
      shelfDragOut: vi.fn(() => Promise.resolve()),
      calendarNext: vi.fn(() => Promise.resolve(null)),
      micMute: vi.fn(() => Promise.resolve()),
    };
    const host = { bridge, onAction: vi.fn(), onChange: vi.fn() };
    const island = new Island(parent, host);
    island.update(input());
    return { island, host, bridge, el: parent.querySelector<HTMLElement>(".island")! };
  }

  beforeEach(() => vi.useFakeTimers());
  afterEach(() => {
    vi.useRealTimers();
    document.body.innerHTML = "";
  });

  it("rests flat and centred, including room for the curved shoulders", () => {
    const { island, el } = make();
    expect(el.dataset.mode).toBe("idle");
    expect(el.dataset.idle).toBe("clock");
    expect(island.rect()).toEqual({ x: 852, width: 216, height: 36 });
    island.update(input({ idle: "line" }));
    expect(el.dataset.mode).toBe("idle");
    expect(el.dataset.idle).toBe("line");
    expect(island.rect()).toEqual({ x: 894, width: 132, height: 12 });
  });

  it("sets the surface dataset for solid and glass", () => {
    const { island, el } = make();
    expect(el.dataset.surface).toBe("solid");
    island.update(input({ surface: "glass" }));
    expect(el.dataset.surface).toBe("glass");
  });

  it("opens on click, stays open when the pointer leaves, and closes only with the close cross", () => {
    const { island, el } = make();
    island.pointer(960, 10);
    vi.advanceTimersByTime(1000);
    island.update(input());
    expect(el.dataset.mode).toBe("idle");
    expect(island.click(960, 10)).toBe(true);
    island.update(input());
    expect(el.dataset.mode).toBe("open");
    island.pointer(100, 500);
    vi.advanceTimersByTime(2000);
    island.update(input());
    expect(el.dataset.mode).toBe("open");
    const close = el.querySelector<HTMLElement>('[data-act="close"]')!;
    expect(close).not.toBeNull();
    document.elementsFromPoint = () => [close];
    expect(island.click(0, 0)).toBe(true);
    island.update(input());
    expect(el.dataset.mode).toBe("idle");
  });

  it("does not open under a resting pointer; a click on a popup opens it", () => {
    const { island, el } = make();
    island.pointer(960, 50);
    island.notify({ kind: "caps-lock", value: true });
    island.update(input());
    island.pointer(960, 50);
    vi.advanceTimersByTime(500);
    island.update(input());
    expect(el.dataset.mode).toBe("popup");
    expect(island.click(960, 10)).toBe(true);
    island.update(input());
    expect(el.dataset.mode).toBe("open");
  });

  it("does not open while a scene owns it", () => {
    const { island, el } = make();
    const scene = { key: "k", html: "<div>caption</div>", width: 480, height: 54 };
    island.update(input({ scene }));
    expect(island.click(960, 10)).toBe(false);
    vi.advanceTimersByTime(1000);
    island.update(input({ scene }));
    expect(el.dataset.mode).toBe("scene");
  });

  it("shows a popup for 1800 ms, never over a busy island", () => {
    const { island, el } = make();
    island.notify({ kind: "volume", value: { percent: 30, muted: false } });
    island.update(input());
    expect(el.dataset.mode).toBe("popup");
    vi.advanceTimersByTime(1801);
    island.update(input());
    expect(el.dataset.mode).toBe("idle");
    island.update(input({ busy: true }));
    island.notify({ kind: "volume", value: { percent: 30, muted: false } });
    island.update(input({ busy: true }));
    expect(el.dataset.mode).toBe("idle");
  });

  it("shows only the popups switched on, for the set time", () => {
    const { island, el } = make();
    island.update(input({ popups: ["caps-lock"], popupMs: 3000 }));
    island.notify({ kind: "volume", value: { percent: 30, muted: false } });
    island.update(input({ popups: ["caps-lock"], popupMs: 3000 }));
    expect(el.dataset.mode).toBe("idle");
    island.notify({ kind: "caps-lock", value: true });
    vi.advanceTimersByTime(2500);
    island.update(input({ popups: ["caps-lock"], popupMs: 3000 }));
    expect(el.dataset.mode).toBe("popup");
  });

  it("stays over a fullscreen app when hiding is switched off", () => {
    const { island, el } = make();
    island.update(input({ foreground: "fullscreen" }));
    expect(el.dataset.mode).toBe("hidden");
    island.update(input({ foreground: "fullscreen", hideInFullscreen: false }));
    expect(el.dataset.mode).toBe("idle");
  });

  it("keeps every state hanging from the top edge with curved shoulders", () => {
    const { island, el } = make();
    island.update(input());
    expect([el.dataset.shape, island.rect()?.height]).toEqual(["hanging", 36]);
    island.click(960, 10);
    island.update(input());
    expect(el.dataset.mode).toBe("open");
    expect(el.dataset.shape).toBe("hanging");
    expect(island.rect()?.height).toBe(240);
  });

  it("renders the thin empty minimized line and opens on click", () => {
    const { island, el } = make();
    island.update(input({ idle: "line" }));
    expect(el.dataset.mode).toBe("idle");
    expect(el.dataset.idle).toBe("line");
    expect(el.textContent?.trim()).toBe("");
    expect(el.querySelector("button, svg")).toBeNull();
    expect(island.rect()).toMatchObject({ width: 112 + 20, height: 12 });
    island.click(960, 10);
    island.update(input({ idle: "line" }));
    expect(el.dataset.mode).toBe("open");
  });

  it("expands the Now player from Settings when media is active", () => {
    const { island, el } = make();
    const media = { ...noMedia, available: true, title: "Video", artist: "Site", playing: true, positionMs: 0, durationMs: 60_000, fetchedAtMs: 1 };
    island.update(input({ expandPlayer: true, media }));
    island.click(960, 10);
    island.update(input({ expandPlayer: true, media }));
    expect(el.dataset.mode).toBe("open");
    expect(el.dataset.expanded).toBe("true");
    expect(el.querySelector(".isl-panel")?.classList.contains("expanded")).toBe(true);
    expect(island.rect()?.height).toBe(332);
    island.update(input({ expandPlayer: false, media }));
    expect(el.dataset.expanded).toBe("false");
    expect(island.rect()?.height).toBe(240);
  });

  it("updates a changed track in the music pill without opening the island", () => {
    const { island, el } = make();
    const playing = { ...noMedia, available: true, title: "Song", artist: "Band", playing: true, positionMs: 0, durationMs: 1000, fetchedAtMs: 1 };
    island.update(input({ media: playing }));
    expect(el.dataset.mode).toBe("live");
    expect(el.textContent).toContain("Song");
    island.update(input({ media: { ...playing, title: "Next", fetchedAtMs: 2 } }));
    island.update(input({ media: { ...playing, title: "Next", fetchedAtMs: 2 } }));
    expect(el.dataset.mode).toBe("live");
    expect(el.textContent).toContain("Next");
  });

  it("runs its own buttons and passes the rest to the host", async () => {
    const { island, host, bridge, el } = make();
    island.click(960, 10);
    island.update(input());
    const click = (action: string) => {
      const button = el.querySelector<HTMLElement>(`[data-act="${action}"]`)!;
      document.elementsFromPoint = () => [button];
      return island.click(0, 0);
    };
    expect(click("tab:dock")).toBe(true);
    await vi.advanceTimersByTimeAsync(0);
    island.update(input());
    expect(bridge.dockGet).toHaveBeenCalled();
    expect(click("dock-launch:Notepad")).toBe(true);
    expect(bridge.dockLaunch).toHaveBeenCalledWith("Notepad");
    expect(click("tab:now")).toBe(true);
    island.update(input());
    expect(click("ask")).toBe(true);
    expect(host.onAction).toHaveBeenCalledWith("ask");
    el.insertAdjacentHTML("beforeend", '<button data-ap-action="decision-approve"></button>');
    document.elementsFromPoint = () => [el.querySelector<HTMLElement>('[data-ap-action="decision-approve"]')!];
    expect(island.click(0, 0)).toBe(true);
    expect(host.onAction).toHaveBeenCalledWith("decision-approve");
  });

  it("opens, reveals, copies and drags out shelf files, and restores clipboard copies", async () => {
    const { island, bridge, el } = make();
    island.click(960, 10);
    island.update(input());
    island.drop([String.raw`C:\a\report.pdf`]);
    island.update(input());
    const press = (action: string, x = 0, y = 0) => {
      document.elementsFromPoint = () => [el.querySelector<HTMLElement>(`[data-act="${action}"]`)!];
      return island.click(x, y);
    };
    expect(press("shelf-open:0")).toBe(true);
    island.release();
    expect(bridge.shelfOpen).toHaveBeenCalledWith(String.raw`C:\a\report.pdf`);
    press("shelf-open:0", 950, 10);
    island.pointer(970, 10);
    island.release();
    expect(bridge.shelfDragOut).toHaveBeenCalledWith([String.raw`C:\a\report.pdf`]);
    expect(bridge.shelfOpen).toHaveBeenCalledOnce();
    press("shelf-reveal:0");
    press("shelf-copy:0");
    expect(bridge.shelfReveal).toHaveBeenCalledWith(String.raw`C:\a\report.pdf`);
    expect(bridge.shelfCopyPath).toHaveBeenCalledWith(String.raw`C:\a\report.pdf`);
    expect(press("tab:clip")).toBe(true);
    await vi.advanceTimersByTimeAsync(0);
    island.update(input());
    expect(el.textContent).toContain("hello world");
    press("clip:7");
    expect(bridge.clipboardRestore).toHaveBeenCalledWith(7);
  });

  it("steps the volume with the wheel on the closed island and shows it at once", async () => {
    const { island, bridge, el } = make();
    island.notify({ kind: "volume", value: { percent: 50, muted: false } });
    vi.advanceTimersByTime(2000);
    expect(island.wheel(-100, 960, 10)).toBe(true);
    island.update(input());
    expect(el.dataset.mode).toBe("popup");
    expect(el.textContent).toContain("52%");
    await vi.advanceTimersByTimeAsync(0);
    expect(bridge.volumeLevel).toHaveBeenCalledWith(52);
    expect(island.wheel(-100, 10, 500)).toBe(false);
  });

  it("scrolls the dock list under the wheel instead of changing the volume", async () => {
    const { island, bridge, el } = make();
    island.click(960, 10);
    island.update(input());
    (island as unknown as { act(a: string): void }).act("tab:dock");
    await vi.advanceTimersByTimeAsync(0);
    island.update(input());
    const deck = el.querySelector<HTMLElement>(".isl-deck")!;
    document.elementsFromPoint = () => [deck];
    expect(island.wheel(120, 960, 100)).toBe(true);
    expect(deck.scrollTop).toBe(120);
    expect(bridge.volumeLevel).not.toHaveBeenCalledWith(expect.any(Number));
  });

  it("asks again for a cover that comes after the title", async () => {
    const { island, bridge } = make();
    const covers = [null, null, "data:image/png;base64,QQ=="];
    bridge.mediaThumbnail.mockImplementation(() => Promise.resolve(covers.shift() ?? null));
    island.update(input({ media: { ...noMedia, available: true, title: "Video", playing: true, fetchedAtMs: 1 } }));
    await vi.advanceTimersByTimeAsync(3000);
    expect(bridge.mediaThumbnail).toHaveBeenCalledTimes(3);
    expect((island as unknown as { cover: string | null }).cover).toBe("data:image/png;base64,QQ==");
  });

  it("seeks where the bar is released", () => {
    const { island, bridge, el } = make();
    const playing = { ...noMedia, available: true, title: "Song", playing: true, positionMs: 0, durationMs: 100_000, fetchedAtMs: 0 };
    island.update(input({ media: playing }));
    island.click(960, 10);
    island.update(input({ media: playing }));
    const bar = el.querySelector<HTMLElement>('[data-slider="seek"]')!;
    bar.getBoundingClientRect = () => ({ left: 800, width: 400 }) as DOMRect;
    document.elementsFromPoint = () => [bar];
    expect(island.click(900, 100)).toBe(true);
    island.pointer(1100, 100);
    island.release();
    expect(bridge.mediaSeek).toHaveBeenCalledWith(75_000);
  });

  it("drags the player's volume track and writes the level", async () => {
    const { island, bridge, el } = make();
    const playing = { ...noMedia, available: true, title: "Song", artist: "Band", playing: true, positionMs: 0, durationMs: 60_000, fetchedAtMs: 0 };
    island.update(input({ media: playing }));
    island.click(960, 10);
    island.update(input({ media: playing }));
    await vi.advanceTimersByTimeAsync(0);
    island.update(input({ media: playing }));
    const slider = el.querySelector<HTMLElement>('[data-slider="volume"]')!;
    const track = el.querySelector<HTMLElement>(".isl-vol-track")!;
    expect(slider).not.toBeNull();
    slider.getBoundingClientRect = () => ({ left: 0, width: 200 }) as DOMRect;
    track.getBoundingClientRect = () => ({ left: 100, width: 100 }) as DOMRect;
    document.elementsFromPoint = () => [track];
    expect(island.click(125, 100)).toBe(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(bridge.volumeLevel).toHaveBeenLastCalledWith(25);
    island.pointer(200, 100);
    await vi.advanceTimersByTimeAsync(0);
    expect(bridge.volumeLevel).toHaveBeenLastCalledWith(100);
    island.release();
  });

  it("marquees a long player title when it overflows", () => {
    const { island, el } = make();
    const playing = { ...noMedia, available: true, title: "A Very Long Song Title That Keeps Going Until It Finally Stops", artist: "Band", playing: true, positionMs: 0, durationMs: 60_000, fetchedAtMs: 0 };
    island.update(input({ media: playing }));
    island.click(960, 10);
    island.update(input({ media: playing }));
    const title = el.querySelector<HTMLElement>(".isl-title")!;
    Object.defineProperty(title, "scrollWidth", { value: 320, configurable: true });
    Object.defineProperty(title, "clientWidth", { value: 150, configurable: true });
    (island as unknown as { decorateTitle(): void }).decorateTitle();
    expect(title.classList.contains("scroll")).toBe(true);
    const text = title.querySelector<HTMLElement>("b")!;
    expect(text.style.getPropertyValue("--isl-shift")).toBe("-170px");
    expect(text.style.animationDuration).toMatch(/s$/);
  });

  it("opens on the shelf while files are dragged over it", () => {
    const { island, el } = make();
    island.dragOver(true);
    island.update(input());
    expect(el.dataset.mode).toBe("open");
    expect(el.querySelector(".isl-tab.on")?.getAttribute("data-act")).toBe("tab:shelf");
    island.drop(["C:/a.txt"]);
    island.update(input());
    expect(el.textContent).toContain("a.txt");
  });

  it("samples the meters from launch so Tasks is ready the moment it opens", async () => {
    const { island, bridge, el } = make();
    await vi.advanceTimersByTimeAsync(0);
    expect(bridge.taskSnapshot).toHaveBeenCalledTimes(1);
    island.click(960, 10);
    island.update(input());
    const button = el.querySelector<HTMLElement>('[data-act="tab:tasks"]')!;
    document.elementsFromPoint = () => [button];
    island.click(0, 0);
    island.update(input());
    expect(bridge.taskSnapshot).toHaveBeenCalledTimes(1);
    expect(el.querySelectorAll(".isl-perf")).toHaveLength(5);
    island.pointer(-1, -1);
    vi.advanceTimersByTime(1000);
    island.update(input());
    await vi.advanceTimersByTimeAsync(4100);
    expect(bridge.taskSnapshot).toHaveBeenCalledTimes(3);
  });

  it("sizes the open island rect from its measured content height", () => {
    const spy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const height = this.classList.contains("isl-panel") ? 197.2 : 0;
      return { x: 0, y: 0, width: 0, height, top: 0, right: 0, bottom: height, left: 0, toJSON: () => ({}) };
    });
    try {
      const { island, el } = make();
      island.click(960, 10);
      island.update(input());
      expect(el.dataset.mode).toBe("open");
      expect(island.rect()?.height).toBe(198);
      expect(islandWindowSize(island.rect()!)).toEqual({ width: 520, height: 198 });
      expect(el.style.height).toBe("198px");
    } finally {
      spy.mockRestore();
    }
  });

  it("tints the island with the cover and cross-fades when the track changes", async () => {
    const { island, bridge, el } = make();
    const covers = ["data:image/png;base64,QQ==", "data:image/png;base64,Qg=="];
    bridge.mediaThumbnail.mockImplementation(() => Promise.resolve(covers.shift() ?? null));
    const playing = { ...noMedia, available: true, title: "Song", artist: "Band", playing: true, positionMs: 0, durationMs: 1000, fetchedAtMs: 1 };
    island.update(input({ media: playing }));
    await vi.advanceTimersByTimeAsync(0);
    island.update(input({ media: playing }));
    expect(el.dataset.mode).toBe("live");
    expect(el.dataset.ambient).toBe("on");
    const amb = el.querySelector<HTMLElement>(".isl-amb")!;
    expect(amb.classList.contains("on")).toBe(true);
    const art = (slot: string) => Array.from(el.querySelectorAll<HTMLElement>(`.isl-amb-art[data-art="${slot}"]`));
    expect(art("0")).toHaveLength(1);
    expect(art("0").every((item) => item.classList.contains("on"))).toBe(true);
    expect(art("0")[0]?.style.backgroundImage).toContain("QQ==");
    island.click(960, 10);
    island.update(input({ media: playing }));
    expect(el.dataset.mode).toBe("open");
    const next = { ...playing, title: "Next", fetchedAtMs: 2 };
    island.update(input({ media: next }));
    await vi.advanceTimersByTimeAsync(0);
    island.update(input({ media: next }));
    expect(art("0").some((item) => item.classList.contains("on"))).toBe(false);
    expect(art("1").every((item) => item.classList.contains("on"))).toBe(true);
    expect(art("1")[0]?.style.backgroundImage).toContain("Qg==");
    expect(art("0")[0]?.style.backgroundImage).toContain("QQ==");
    island.update(input({ media: { ...next, playing: false, fetchedAtMs: 3 } }));
    expect(el.dataset.ambient).toBe("off");
    expect(amb.classList.contains("on")).toBe(false);
  });
});

describe("island pop-in", () => {
  it("keeps the shift that centres the island, so its right half stays in the window", () => {
    const css = readFileSync(resolve(process.cwd(), "src/island/island.css"), "utf8");
    const name = /\[data-mode="popup"\] \{ animation: (\S+)/.exec(css)?.[1];
    const frames = css.slice(css.indexOf(`@keyframes ${name} `)).split("\n")[0];
    expect(css).toContain(`@keyframes ${name} `);
    for (const [, transform] of frames.matchAll(/transform: ([^;]+);/g)) expect(transform).toMatch(/^translateX\(-50%\)/);
  });
});

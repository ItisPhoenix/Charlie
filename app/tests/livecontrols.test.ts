import { beforeEach, describe, expect, it, vi } from "vitest";
import type { LiveControlsHost, LiveControlsView } from "../src/notch/liveControls";
import type { NotchState } from "../src/notch/model";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { createLiveControls } from "../src/notch/liveControls";

function make(paused = false, screenPaused = false) {
  let state: NotchState = { kind: "listen", continuous: true, style: "always", cloud_audio: true, paused, screen_paused: screenPaused };
  let view: LiveControlsView = { paused, screenPaused };
  const renders = { count: 0 };
  const host: LiveControlsHost = {
    state: () => state,
    setState: (next) => {
      state = next;
    },
    view: () => view,
    setView: (next) => {
      view = next;
    },
    render: () => {
      renders.count += 1;
    },
  };
  return { host, controls: createLiveControls(host), state: () => state, view: () => view, renders };
}

const flush = async (): Promise<void> => {
  await Promise.resolve();
  await Promise.resolve();
};

describe("live controls", () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockImplementation((command: string, args?: { paused?: boolean }) =>
      Promise.resolve(command === "live_set_paused" || command === "live_set_screen_paused" ? Boolean(args?.paused) : true),
    );
  });

  it("quiet pause stops speech/acting and freezes mic and screen; the same button resumes both", async () => {
    const { controls, state, view, renders } = make();
    expect(controls.handle("live-quiet-toggle")).toBe(true);
    expect(invoke).toHaveBeenCalledWith("live_stop_now");
    expect(state()).toMatchObject({ paused: true, screen_paused: true });
    expect(view()).toEqual({ paused: true, screenPaused: true });
    expect(renders.count).toBeGreaterThan(0);

    invoke.mockClear();
    expect(controls.handle("live-quiet-toggle")).toBe(true);
    expect(invoke).toHaveBeenCalledWith("live_set_paused", { paused: false });
    expect(invoke).toHaveBeenCalledWith("live_set_screen_paused", { paused: false });
    await flush();
    expect(state()).toMatchObject({ paused: false, screen_paused: false });
    expect(view()).toEqual({ paused: false, screenPaused: false });
  });

  it("the Stop listening button invokes the real stop command, not the quiet pause", () => {
    const { controls } = make();
    expect(controls.handle("listening-stop")).toBe(true);
    expect(invoke).toHaveBeenCalledWith("listening_stop");
    expect(invoke).not.toHaveBeenCalledWith("live_stop_now");
  });

  it("Start listening invokes listening_start", () => {
    const { controls } = make();
    expect(controls.handle("listening-start")).toBe(true);
    expect(invoke).toHaveBeenCalledWith("listening_start");
  });

  it("keeps microphone-only and screen-only toggles", () => {
    const { controls } = make();
    expect(controls.handle("live-pause")).toBe(true);
    expect(invoke).toHaveBeenCalledWith("live_set_paused", { paused: true });
    invoke.mockClear();
    expect(controls.handle("live-screen")).toBe(true);
    expect(invoke).toHaveBeenCalledWith("live_set_screen_paused", { paused: true });
  });
});

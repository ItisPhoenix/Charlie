import { invoke } from "@tauri-apps/api/core";
import type { NotchState } from "./model";

export interface LiveControlsView {
  paused: boolean;
  screenPaused: boolean;
}

export interface LiveControlsHost {
  state(): NotchState;
  setState(next: NotchState): void;
  view(): LiveControlsView;
  setView(next: LiveControlsView): void;
  render(): void;
}

export interface LiveControls {
  /** Runs one live control action by its `data-action` name; false when the action belongs elsewhere. */
  handle(action: string): boolean;
}

/** Shared handlers for the float pill and the floating Live controls window; both call the same Tauri commands. */
export function createLiveControls(host: LiveControlsHost): LiveControls {
  const setPaused = (paused: boolean): void => {
    const state = host.state();
    if (state.kind === "listen") host.setState({ ...state, paused });
    host.setView({ ...host.view(), paused });
  };
  const setScreenPaused = (screenPaused: boolean): void => {
    const state = host.state();
    if (state.kind === "listen") host.setState({ ...state, screen_paused: screenPaused });
    host.setView({ ...host.view(), screenPaused });
  };
  const togglePause = (): void => {
    const state = host.state();
    const view = host.view();
    const next = !(state.kind === "listen" ? Boolean(state.paused ?? view.paused) : view.paused);
    setPaused(next);
    host.render();
    void invoke<boolean>("live_set_paused", { paused: next }).then(
      (paused) => {
        setPaused(paused);
        host.render();
      },
      () => {
        setPaused(!next);
        host.render();
      },
    );
  };
  const toggleScreen = (): void => {
    const state = host.state();
    const view = host.view();
    const next = !(state.kind === "listen" ? Boolean(state.screen_paused ?? view.screenPaused) : view.screenPaused);
    setScreenPaused(next);
    host.render();
    void invoke<boolean>("live_set_screen_paused", { paused: next }).then(
      (paused) => {
        setScreenPaused(paused);
        host.render();
      },
      () => {
        setScreenPaused(!next);
        host.render();
      },
    );
  };
  const resume = (): void => {
    const previous = host.view();
    setPaused(false);
    setScreenPaused(false);
    host.render();
    void invoke<boolean>("live_set_paused", { paused: false }).then(
      (paused) => {
        setPaused(paused);
        host.render();
      },
      () => {
        setPaused(previous.paused);
        host.render();
      },
    );
    void invoke<boolean>("live_set_screen_paused", { paused: false }).then(
      (screenPaused) => {
        setScreenPaused(screenPaused);
        host.render();
      },
      () => {
        setScreenPaused(previous.screenPaused);
        host.render();
      },
    );
  };
  const quietToggle = (): void => {
    const state = host.state();
    const view = host.view();
    const paused = Boolean(state.kind === "listen" && state.paused) || view.paused;
    if (paused) {
      resume();
      return;
    }
    // Quiet pause stops speech and acting and pauses the mic and screen; the session stays warm.
    setPaused(true);
    setScreenPaused(true);
    host.render();
    void invoke("live_stop_now").catch(() => {
      setPaused(false);
      setScreenPaused(false);
      host.render();
    });
  };
  const stop = (): void => {
    void invoke("listening_stop").catch(() => undefined);
  };
  const startListening = (): void => {
    void invoke("listening_start").catch(() => undefined);
  };
  const handle = (action: string): boolean => {
    switch (action) {
      case "live-pause":
      case "listen-mute":
        togglePause();
        return true;
      case "live-screen":
      case "screen-pause":
        toggleScreen();
        return true;
      case "live-quiet-toggle":
      case "live-pause-all":
        quietToggle();
        return true;
      case "live-resume":
        resume();
        return true;
      case "live-stop":
      case "listening-stop":
        stop();
        return true;
      case "listening-start":
        startListening();
        return true;
      case "act-stop":
        void invoke("live_stop_now").catch(() => undefined);
        return true;
      default:
        return false;
    }
  };
  return { handle };
}

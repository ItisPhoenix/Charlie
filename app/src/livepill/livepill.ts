import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import type { UiPrefs } from "../notch/model";
import { createLiveControls } from "../notch/liveControls";
import { applyAmbient, applyGlass, applyTheme } from "../ui/themeMode";
import "../ui/theme.css";
import "../notch/notch.css";
import "./livepill.css";
import { jobElapsed, livePillHtml, visibleJob, type Job, type LiveListenState, type LivePillSnapshot, type LivePillState, type LivePillStatus } from "./model";

const JOB_POLL_MS = 1000;
const MOVE_SAVE_MS = 250;

export function startLivePill(): void {
  const self = getCurrentWebviewWindow();
  const root = Object.assign(document.createElement("div"), { className: "livepill" });
  root.dataset.surface = "solid";
  root.setAttribute("data-tauri-drag-region", "deep");
  document.body.append(root);

  let liveState: LiveListenState | null = null;
  let statusState: LivePillStatus | null = null;
  let statusOpen = false;
  let job: Job | null = null;
  let jobsBusy = false;
  let pollTimer = 0;
  let ambientCover: string | null = null;
  let ambientPref = true;
  let ambientPlaying = false;
  let shownKey = "";

  const isAmbientOn = (): boolean => ambientPref && ambientPlaying && Boolean(ambientCover);

  const syncAmbient = (): void => {
    const on = isAmbientOn();
    root.dataset.ambient = on ? "on" : "off";
    applyAmbient(on, ambientCover);
  };

  const statusKey = (status: LivePillStatus | null): string => (status ? JSON.stringify(status) : "");

  const render = (): void => {
    const ambientOn = isAmbientOn();
    const key = `${ambientOn ? "1" : "0"}\n${JSON.stringify(liveState)}\n${statusKey(statusState)}\n${statusOpen ? "1" : "0"}\n${job ? `${job.id}\n${job.task}\n${job.status}\n${job.output ?? ""}\n${job.runner ?? ""}\n${job.updated_at ?? ""}\n${job.progress ?? ""}\n${job.pending_question ?? ""}` : ""}`;
    if (key === shownKey) {
      const elapsed = root.querySelector<HTMLElement>(".pill-job-elapsed");
      if (elapsed && job?.status === "running") elapsed.textContent = jobElapsed(job, Date.now());
      return;
    }
    shownKey = key;
    root.innerHTML = livePillHtml(liveState, job, Date.now(), statusState, statusOpen, ambientOn);
    fit();
  };

  /** Shrinks the window to the pill itself, so the empty area around it never takes a click. */
  let fitted = "";
  const fit = (): void => {
    const box = root.getBoundingClientRect();
    const size = { width: Math.ceil(box.width), height: Math.ceil(box.height) };
    const next = `${size.width}x${size.height}`;
    if (next === fitted || size.width < 1 || size.height < 1) return;
    fitted = next;
    void invoke("live_pill_fit", size).catch(() => {
      fitted = "";
    });
  };

  const controls = createLiveControls({
    state: () => liveState ?? { kind: "idle" },
    setState: (next) => {
      if (next.kind === "listen") liveState = next;
    },
    view: () => ({ paused: Boolean(liveState?.paused), screenPaused: Boolean(liveState?.screen_paused) }),
    setView: (next) => {
      if (liveState) liveState = { ...liveState, paused: next.paused, screen_paused: next.screenPaused };
    },
    render,
  });

  const refreshJobs = (): void => {
    if (jobsBusy) return;
    jobsBusy = true;
    void invoke<Job[]>("jobs_list")
      .then(
        (jobs) => {
          job = visibleJob(jobs, Date.now());
          render();
        },
        () => undefined,
      )
      .finally(() => {
        jobsBusy = false;
      });
  };

  const stopPolling = (): void => {
    if (pollTimer) window.clearInterval(pollTimer);
    pollTimer = 0;
  };

  const startPolling = (): void => {
    if (pollTimer) return;
    refreshJobs();
    pollTimer = window.setInterval(() => {
      render();
      refreshJobs();
    }, JOB_POLL_MS);
  };

  const setVisible = (next: boolean): void => {
    if (next) {
      startPolling();
    } else {
      stopPolling();
      job = null;
      statusState = null;
      statusOpen = false;
      render();
    }
  };

  const applyPrefs = (next: UiPrefs): void => {
    root.dataset.surface = next.glassNotch ? "glass" : "solid";
    ambientPref = next.ambientArt !== false;
    applyGlass(next.glassNotch);
    applyTheme(next.theme);
    syncAmbient();
    render();
  };
  void invoke<UiPrefs>("ui_prefs").then(applyPrefs);
  void listen<UiPrefs>("ui://prefs", ({ payload }) => applyPrefs(payload));
  void listen<{ playing: boolean; cover: string | null }>("ui://ambient", ({ payload }) => {
    ambientPlaying = Boolean(payload?.playing);
    ambientCover = payload?.cover ?? null;
    syncAmbient();
    render();
  });

  const applyPillState = (next: LivePillState): void => {
    if (statusKey(next.status) !== statusKey(statusState)) statusOpen = false;
    liveState = next.listen;
    statusState = next.status;
    render();
  };

  void listen<LivePillState>("livepill://state", ({ payload }) => applyPillState(payload));
  void listen<boolean>("livepill://visibility", ({ payload }) => setVisible(payload));
  void listen("livepill://jobs", () => refreshJobs());
  void invoke<LivePillSnapshot>("live_pill_state").then(
    (snapshot) => {
      if (statusKey(snapshot.status) !== statusKey(statusState)) statusOpen = false;
      liveState = snapshot.listen;
      statusState = snapshot.status;
      setVisible(snapshot.visible);
      render();
    },
    () => undefined,
  );

  root.addEventListener("click", (event) => {
    const target = event.target as Element | null;
    if (target?.closest<HTMLElement>('[data-action="status-detail"]')) {
      event.stopPropagation();
      statusOpen = !statusOpen;
      render();
      return;
    }
    const cancel = target?.closest<HTMLElement>('[data-action="job-cancel"]');
    if (cancel) {
      event.stopPropagation();
      const id = cancel.dataset.jobId;
      if (id) {
        void invoke<Job[]>("jobs_cancel", { id }).then(
          (jobs) => {
            job = visibleJob(jobs, Date.now());
            render();
          },
          () => undefined,
        );
      }
      return;
    }
    const action = target?.closest<HTMLElement>("[data-action]")?.dataset.action;
    if (!action) return;
    event.stopPropagation();
    controls.handle(action);
  });

  let dragActive = false;
  root.addEventListener("mousedown", (event) => {
    const target = event.target as Element | null;
    if (target?.closest("button, [role='button'], input, select, textarea, a, label, [data-action]")) return;
    dragActive = true;
  });

  let moveTimer = 0;
  void self.onMoved(({ payload }) => {
    if (!dragActive) return;
    window.clearTimeout(moveTimer);
    moveTimer = window.setTimeout(() => {
      void invoke("live_pill_moved", { x: payload.x, y: payload.y }).catch(() => undefined);
    }, MOVE_SAVE_MS);
  });

  render();
}

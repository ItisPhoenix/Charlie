import { mmss } from "../island/model";
import { liveButtonsHtml, pillView } from "../notch/pills";
import { listeningStatusSummary, type LiveStatusState, type NotchState } from "../notch/model";
import { ambientTintHtml } from "../ui/themeMode";

export type LiveListenState = Extract<NotchState, { kind: "listen" }> & { goal?: GoalView };
export type LivePillStatus = LiveStatusState;

/** The multi-part to-do list a Live goal carries, as `listen_state` serializes it. */
export interface GoalView {
  items: string[];
  /** Indices of finished items. */
  done: number[];
  /** Index of the item being worked on; equals items.length when everything is done. */
  current: number;
  paused?: boolean;
}

/** One jobs.rs job as `jobs_list` serializes it. */
export interface Job {
  id: string;
  task: string;
  status: string;
  output?: string;
  created_at: number;
  updated_at?: number;
  runner?: string;
  delivered?: boolean;
  pending_question?: string;
  progress?: string;
}

/** How long a finished job's result stays on the floating pill job row. */
export const JOB_RESULT_MS = 8000;

export interface LivePillState {
  listen: LiveListenState | null;
  status: LivePillStatus | null;
}

export interface LivePillSnapshot {
  visible: boolean;
  listen: LiveListenState | null;
  status: LivePillStatus | null;
}

const esc = (text: string) => text.replaceAll(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c] ?? c);
const attr = (text: string) => text.replaceAll(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c] ?? c);

const spinnerIcon = `<svg class="cspin pill-job-spin" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" aria-hidden="true"><path d="M12 3a9 9 0 1 0 9 9"></path></svg>`;
const statusSpinIcon = `<svg class="cspin pill-spinner pill-status-icon" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" aria-hidden="true"><path d="M12 3a9 9 0 1 0 9 9"></path></svg>`;
const statusAlertIcon = `<svg class="pill-status-icon" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3l9 16H3zM12 9v5M12 17h.01"></path></svg>`;
const cancelIcon = `<svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18"></path></svg>`;
const resultIcon = (failed: boolean) => `<svg class="pill-job-check" viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${failed ? "M6 6l12 12M18 6L6 18" : "M5 12l4 4 10-10"}"></path></svg>`;

/** Pure: only the newest running job is shown; queued and finished jobs are ignored. */
export function activeJob(jobs: readonly Job[]): Job | null {
  return jobs.filter((job) => job.status === "running").sort((a, b) => (b.created_at ?? 0) - (a.created_at ?? 0)).at(0) ?? null;
}

/** Pure: the newest running job, else the newest finished job whose result notice is still fresh. */
export function visibleJob(jobs: readonly Job[], nowMs: number): Job | null {
  const running = activeJob(jobs);
  if (running) return running;
  return jobs
    .filter((job) => (job.status === "done" || job.status === "failed" || job.status === "cancelled") && Boolean(job.output?.trim()) && (job.updated_at ?? 0) > 0 && nowMs - (job.updated_at ?? 0) <= JOB_RESULT_MS)
    .sort((a, b) => (b.updated_at ?? 0) - (a.updated_at ?? 0))[0] ?? null;
}

/** Pure: elapsed task time as m:ss since the job was created. */
export function jobElapsed(job: Job, nowMs: number): string {
  return mmss(Math.max(0, nowMs - (job.created_at ?? 0)));
}

/** The long-task row: spinner, task text, runner, elapsed and cancel, or the finished job's result. */
function jobRowView(job: Job, nowMs: number): string {
  if (job.status !== "running") {
    const result = job.output?.trim() || job.status;
    const failed = job.status !== "done";
    const aria = `Task result ${job.task}, ${result}`;
    return (
      `<div class="pill-job pill-job-result${failed ? " is-failed" : ""}" role="status" aria-label="${attr(aria)}">` +
      resultIcon(failed) +
      `<span class="pill-job-task" title="${attr(`${job.task}: ${result}`)}">${esc(result)}</span>` +
      `<span class="pill-job-runner">${esc(job.status)}</span>` +
      `</div>`
    );
  }
  const elapsed = jobElapsed(job, nowMs);
  const runner = job.runner ?? "";
  const progress = job.progress?.trim() ?? "";
  const question = job.pending_question?.trim() ?? "";
  const shown = question || job.task;
  const aria = `Running task ${job.task}, ${runner || "brain"}, ${progress ? `${progress}, ` : ""}${elapsed}`;
  return (
    `<div class="pill-job" role="status" aria-label="${attr(aria)}">` +
    spinnerIcon +
    `<span class="pill-job-task${question ? " pill-job-question" : ""}" title="${attr(question || job.task)}">${esc(shown)}</span>` +
    (progress ? `<span class="pill-job-progress">${esc(progress)}</span>` : "") +
    `<span class="pill-job-runner" title="${attr(runner)}">${esc(runner)}</span>` +
    `<span class="pill-job-elapsed">${esc(elapsed)}</span>` +
    `<button type="button" class="pill-job-cancel cbtn" data-action="job-cancel" data-job-id="${attr(job.id)}" aria-label="Cancel task" title="Cancel task">${cancelIcon}</button>` +
    `</div>`
  );
}

/** The pill's listening status row: amber while connecting/retrying, red on failure, with the same Pause/Stop controls. */
function statusRowView(listen: LiveListenState | null, status: LivePillStatus, expanded: boolean): string {
  const summary = listeningStatusSummary(status);
  const tone = summary.tone === "failed" ? "pill-failed" : "pill-amber";
  const icon = summary.tone === "failed" ? statusAlertIcon : statusSpinIcon;
  const buttons = listen ? liveButtonsHtml(listen) : "";
  return (
    `<div class="pill-card pill-live pill-status ${tone}" role="status" aria-label="${attr(summary.full)}">` +
    `<div class="pill-row">${icon}` +
    `<button type="button" class="pill-status-text pill-label" data-action="status-detail" title="${attr(summary.full)}" aria-label="${attr(summary.full)}" aria-expanded="${expanded}">${esc(summary.short)}</button>` +
    buttons +
    `</div></div>`
  );
}

/** The full reason shown under the pill after tapping the status text; hover shows the same title. */
function statusDetailView(status: LivePillStatus, ambient = false): string {
  const summary = listeningStatusSummary(status);
  return `<div class="livepill-status-detail" role="note" data-tauri-drag-region="deep">${ambientTintHtml(ambient)}<span>${esc(summary.full)}</span></div>`;
}

/** The multi-part to-do list: done items ticked, the current one highlighted, the rest dimmed; paused keeps it. */
function goalListHtml(goal: GoalView): string {
  if (!goal.items.length) return "";
  const done = new Set(goal.done);
  const current = goal.paused ? -1 : goal.current;
  const rows = goal.items
    .map((item, index) => {
      const state = done.has(index) ? "is-done" : index === current ? "is-current" : "is-todo";
      const mark = done.has(index) ? "✓" : index === current ? "▸" : "";
      return `<li class="pill-goal-item ${state}"><span class="pill-goal-mark" aria-hidden="true">${mark}</span><span class="pill-goal-text" title="${attr(item)}">${esc(item)}</span></li>`;
    })
    .join("");
  const label = goal.paused ? `Goal paused, ${done.size} of ${goal.items.length} done` : `Goal ${done.size} of ${goal.items.length} done`;
  return `<ol class="pill-goal${goal.paused ? " is-paused" : ""}" aria-label="${attr(label)}">${rows}</ol>`;
}

/** The pill's HTML: live listening controls (or a listening status row) when active, then the goal list, then the newest running job. */
export function livePillHtml(listen: LiveListenState | null, job: Job | null, nowMs: number, status: LivePillStatus | null = null, statusExpanded = false, ambient = false): string {
  const tint = ambientTintHtml(ambient);
  const controls = status ? statusRowView(listen, status, statusExpanded) : listen ? (pillView(listen)?.html ?? "") : "";
  const controlsHtml = controls ? `<div class="livepill-controls" data-tauri-drag-region="deep">${tint}${controls}</div>` : "";
  const goalHtml = listen?.goal ? `<div class="livepill-goal" data-tauri-drag-region="deep">${tint}${goalListHtml(listen.goal)}</div>` : "";
  const detailHtml = status && statusExpanded ? statusDetailView(status, ambient) : "";
  const jobHtml = job ? `<div class="livepill-job" data-tauri-drag-region="deep">${tint}${jobRowView(job, nowMs)}</div>` : "";
  return controlsHtml + goalHtml + detailHtml + jobHtml;
}

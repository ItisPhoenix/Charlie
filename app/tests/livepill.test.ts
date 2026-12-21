import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { activeJob, jobElapsed, JOB_RESULT_MS, livePillHtml, visibleJob, type Job, type LiveListenState, type LivePillStatus } from "../src/livepill/model";

const running = (id: string, createdAt: number): Job => ({ id, task: `task ${id}`, status: "running", created_at: createdAt, runner: "brain" });
const listen: LiveListenState = { kind: "listen", continuous: true, style: "always", cloud_audio: true, paused: false, screen_paused: false, output: "Earphones" };

describe("livepill view", () => {
  it("shows only the most recent running job", () => {
    const jobs: Job[] = [
      { id: "old", task: "old task", status: "running", created_at: 1_000, runner: "brain" },
      { id: "done", task: "done task", status: "done", created_at: 9_000, runner: "brain" },
      { id: "new", task: "new task", status: "running", created_at: 5_000, runner: "hermes" },
      { id: "queued", task: "queued task", status: "queued", created_at: 8_000, runner: "brain" },
    ];
    expect(activeJob(jobs)?.id).toBe("new");
    expect(activeJob([{ id: "done", task: "done task", status: "done", created_at: 9_000, runner: "brain" }])).toBeNull();
  });

  it("renders the job row with task text, runner and elapsed m:ss, and omits it when no job", () => {
    const job: Job = { id: "j1", task: "Summarize the open tabs", status: "running", created_at: 1_000, runner: "brain" };
    expect(jobElapsed(job, 66_000)).toBe("1:05");
    const html = livePillHtml(listen, job, 66_000);
    expect(html).toContain("Summarize the open tabs");
    expect(html).toContain("brain");
    expect(html).toContain("1:05");
    expect(html).toContain('data-action="job-cancel"');
    expect(html).toContain('data-job-id="j1"');
    expect(html).toContain('data-tauri-drag-region="deep"');
    expect(html).toContain("pill-dot");
    const noJob = livePillHtml(listen, null, 66_000);
    expect(noJob).not.toContain("pill-job");
    expect(noJob).not.toContain("Summarize the open tabs");
    expect(noJob).toContain("pill-dot");
  });

  it("shows only the job row when Live controls are off", () => {
    const job: Job = { id: "j1", task: "Run the report", status: "running", created_at: 0, runner: "hermes" };
    const html = livePillHtml(null, job, 5_000);
    expect(html).toContain("pill-job");
    expect(html).toContain("Run the report");
    expect(html).toContain("hermes");
    expect(html).toContain("0:05");
    expect(html).not.toContain("pill-dot");
    expect(livePillHtml(null, null, 5_000)).toBe("");
  });

  it("renders Pause with a pause icon and toggles to Resume with a play icon, while Stop listening stays separate", () => {
    const active = livePillHtml(listen, null, 0);
    expect(active).toContain(">Listening<");
    expect(active).toContain('data-action="live-quiet-toggle"');
    expect(active).toContain('aria-label="Pause listening"');
    expect(active).toContain(">Pause</span>");
    expect(active).toContain("M7 5h3v14H7zM14 5h3v14h-3z");
    expect(active).toContain('data-action="listening-stop"');
    expect(active).toContain('aria-label="Stop listening"');
    expect(active).toContain("stop-mark");
    expect(active).toContain(">Stop<");
    const paused = livePillHtml({ ...listen, paused: true }, null, 0);
    expect(paused).toContain(">Paused<");
    expect(paused).toContain('aria-label="Resume listening"');
    expect(paused).toContain(">Resume</span>");
    expect(paused).toContain("M8 5v14l11-7z");
    expect(paused).toContain('data-action="listening-stop"');
    expect(paused).toContain('aria-label="Stop listening"');
  });

  it("shows the same listening controls for a local or wake always-listening loop with a job row", () => {
    const local: LiveListenState = { kind: "listen", continuous: true, style: "wake", cloud_audio: false, paused: false, screen_paused: false };
    const job: Job = { id: "j2", task: "Local task", status: "running", created_at: 0, runner: "brain" };
    const html = livePillHtml(local, job, 2_000);
    expect(html).toContain("pill-live");
    expect(html).toContain('aria-label="Pause listening"');
    expect(html).toContain('aria-label="Stop listening"');
    expect(html).toContain('data-action="live-pause"');
    expect(html).not.toContain('data-action="live-screen"');
    expect(html).not.toContain("To Gemini");
    expect(html).toContain("pill-job");
    expect(html).toContain("Local task");
    expect(livePillHtml(local, null, 0)).not.toContain("pill-job");
  });

  it("escapes task and runner text from jobs", () => {
    const job: Job = { id: 'a"b', task: "<b>do</b>", status: "running", created_at: 0, runner: "<i>" };
    const html = livePillHtml(null, job, 0);
    expect(html).not.toContain("<b>do</b>");
    expect(html).not.toContain("<i>");
    expect(html).toContain("&lt;b&gt;do&lt;/b&gt;");
  });

  it("falls back to no job when none is running", () => {
    expect(activeJob([running("a", 1), running("b", 2)])?.id).toBe("b");
    expect(activeJob([])).toBeNull();
    expect(activeJob([{ id: "queued", task: "q", status: "queued", created_at: 0 }])).toBeNull();
  });

  it("handles missing timestamps, clocks before creation and attribute escaping", () => {
    const noTime = { id: "j", task: "T", status: "running" } as Job;
    expect(jobElapsed(noTime, 65_000)).toBe("1:05");
    expect(jobElapsed({ ...noTime, created_at: 10_000 }, 5_000)).toBe("0:00");
    const tricky: Job = { id: 'id" onmouseover="x', task: '<b>"quoted"</b>', status: "running", created_at: 1_000, runner: '{"r"}' };
    const html = livePillHtml(null, tricky, 2_000);
    expect(html).not.toContain('id" onmouseover');
    expect(html).not.toContain("<b>");
    expect(html).toContain("&quot;quoted&quot;");
    expect(html).toContain("data-job-id=\"id&quot; onmouseover=&quot;x\"");
    expect(html).toContain('role="status"');
    expect(html).toContain('aria-label="Running task &lt;b&gt;&quot;quoted&quot;&lt;/b&gt;, {&quot;r&quot;}, 0:01"');
  });

  it("renders a running task's n/m progress and a pending data question", () => {
    const job: Job = { id: "j3", task: "Fill the form", status: "running", created_at: 0, runner: "local", progress: "2/4", pending_question: "Please provide: Phone" };
    const html = livePillHtml(null, job, 3_000);
    expect(html).toContain("2/4");
    expect(html).toContain("pill-job-progress");
    expect(html).toContain("Please provide: Phone");
    expect(html).toContain('aria-label="Running task Fill the form, local, 2/4, 0:03"');
  });

  it("uses brain as the fallback runner label and hides controls for an inactive listen payload", () => {
    const job: Job = { id: "j", task: "Work", status: "running", created_at: 0 };
    const html = livePillHtml(null, job, 1_000);
    expect(html).toContain('aria-label="Running task Work, brain, 0:01"');
    expect(html).not.toContain("pill-dot");
    const idle = { kind: "idle" } as unknown as LiveListenState;
    const controls = livePillHtml(idle, null, 0);
    expect(controls).toBe("");
  });

  it("renders reconnecting status in amber with the listening controls and full reason", () => {
    const reconnecting: LivePillStatus = { kind: "status", caption: "Gemini Live: reconnecting in 2 s", reconnecting: true, retry_in_s: 2, style: "always", cloud_audio: true, output: "Earphones", from: "live" } as LivePillStatus;
    const html = livePillHtml(listen, null, 0, reconnecting);
    expect(html).toContain("Reconnecting in 2 s");
    expect(html).toContain("pill-amber");
    expect(html).not.toContain("pill-failed");
    expect(html).toContain('title="Gemini Live: reconnecting in 2 s"');
    expect(html).toContain('data-action="status-detail"');
    expect(html).toContain('data-action="live-pause"');
    expect(html).toContain('data-action="live-quiet-toggle"');
    expect(html).toContain('data-action="listening-stop"');
    expect(html).not.toContain("pill-dot");
    const expanded = livePillHtml(listen, null, 0, reconnecting, true);
    expect(expanded).toContain("livepill-status-detail");
    expect(expanded).toContain("Gemini Live: reconnecting in 2 s");
    expect(expanded).toContain('aria-expanded="true"');
  });

  it("renders failed listening status in red with a short reason and full reason on hover or tap", () => {
    const refused: LivePillStatus = { kind: "status", caption: "Gemini Live: Gemini Live refused (1008): Requested entity was not found.", error: true, retry_in_s: 2, style: "always", cloud_audio: true, output: "Earphones", from: "live" } as LivePillStatus;
    const html = livePillHtml(listen, null, 0, refused);
    expect(html).toContain("Gemini Live refused");
    expect(html).toContain("pill-failed");
    expect(html).not.toContain("pill-amber");
    expect(html).toContain('title="Gemini Live: Gemini Live refused (1008): Requested entity was not found."');
    expect(html).toContain('aria-label="Gemini Live: Gemini Live refused (1008): Requested entity was not found."');
    expect(html).toContain('data-action="live-quiet-toggle"');
    expect(html).toContain('data-action="listening-stop"');
    const expanded = livePillHtml(listen, null, 0, refused, true);
    expect(expanded).toContain('class="livepill-status-detail" role="note"');
    expect(expanded).toContain("Requested entity was not found.");
    expect(expanded).toContain('aria-expanded="true"');

    const connecting: LivePillStatus = { kind: "status", caption: "Gemini Live: connecting", connecting: true, from: "live" } as LivePillStatus;
    const connectingHtml = livePillHtml(listen, null, 0, connecting);
    expect(connectingHtml).toContain("Connecting…");
    expect(connectingHtml).toContain("pill-amber");

    const timedOut: LivePillStatus = { kind: "status", caption: "Gemini Live: Gemini Live send timed out.", error: true, from: "live" } as LivePillStatus;
    expect(livePillHtml(listen, null, 0, timedOut)).toContain("Send timed out");

    const localMic: LivePillStatus = { kind: "status", caption: "Listening unavailable: The microphone is unavailable: no device", error: true, from: "listen" } as LivePillStatus;
    const localHtml = livePillHtml({ ...listen, cloud_audio: false }, null, 0, localMic);
    expect(localHtml).toContain("Microphone unavailable");
    expect(localHtml).toContain("pill-failed");
    expect(localHtml).toContain('data-action="live-pause"');
    expect(localHtml).toContain('data-action="listening-stop"');
  });

  it("keeps the job row below a listening status row", () => {
    const job: Job = { id: "j1", task: "Summarize the open tabs", status: "running", created_at: 1_000, runner: "brain" };
    const status: LivePillStatus = { kind: "status", caption: "Gemini Live: reconnecting in 2 s", retry_in_s: 2, from: "live" } as LivePillStatus;
    const html = livePillHtml(listen, job, 66_000, status);
    expect(html).toContain("Reconnecting in 2 s");
    expect(html).toContain("Summarize the open tabs");
    expect(html.indexOf("livepill-controls")).toBeLessThan(html.indexOf("livepill-job"));
  });

  it("shows a finished job's result briefly on the job row", () => {
    const finished: Job = { id: "j1", task: "Research the report", status: "done", output: "The report is ready.", created_at: 1_000, updated_at: 5_000, runner: "hermes" };
    expect(visibleJob([finished], 5_000 + JOB_RESULT_MS)?.id).toBe("j1");
    expect(visibleJob([finished], 5_000 + JOB_RESULT_MS + 1)).toBeNull();
    expect(visibleJob([finished, { ...finished, id: "again", status: "running", updated_at: 10_000 }], 10_000)?.id).toBe("again");
    const html = livePillHtml(null, finished, 6_000);
    expect(html).toContain("The report is ready.");
    expect(html).toContain('role="status"');
    expect(html).toContain('aria-label="Task result Research the report, The report is ready."');
    expect(html).not.toContain('data-action="job-cancel"');
    const failed = livePillHtml(null, { ...finished, status: "failed", output: "network down" }, 6_000);
    expect(failed).toContain("is-failed");
    expect(failed).toContain("network down");
  });

  it("keeps the pill's glass shadow inside its window so the rounded corners are not clipped", () => {
    const css = readFileSync("src/livepill/livepill.css", "utf8");
    const rule = css.slice(css.indexOf('.livepill[data-surface="glass"] .livepill-controls,'));
    const body = rule.slice(0, rule.indexOf("}"));
    expect(body).toContain("box-shadow: var(--ink-glassInner);");
    expect(body).not.toContain("--ink-glassSh");
  });

  it("floats the to-do list as bare text at the pill's own width", () => {
    const css = readFileSync("src/livepill/livepill.css", "utf8");
    const rule = css.slice(css.indexOf('.livepill[data-surface="glass"] .livepill-goal {'));
    const body = rule.slice(0, rule.indexOf("}"));
    expect(body).toContain("background: none");
    expect(body).toContain("border: none");
    expect(body).toContain("width: 0");
    expect(body).toContain("min-width: 100%");
  });

  it("wraps a long to-do step at the pill's width instead of cutting it off", () => {
    const css = readFileSync("src/livepill/livepill.css", "utf8");
    const rule = css.slice(css.indexOf(".pill-goal-text {"));
    const body = rule.slice(0, rule.indexOf("}"));
    expect(body).toContain("overflow-wrap: anywhere");
    expect(body).not.toContain("nowrap");
    expect(body).not.toContain("ellipsis");
  });

  it("renders the multi-part goal list with done, current, waiting and paused states", () => {
    const goal = { items: ["open YouTube", "play the launch video", "pause it"], done: [0], current: 1, paused: false };
    const html = livePillHtml({ ...listen, goal }, null, 0);
    expect(html).toContain("livepill-goal");
    expect(html).toContain("pill-goal");
    expect(html).toContain("is-done");
    expect(html).toContain("is-current");
    expect(html).toContain("is-todo");
    expect(html).toContain("open YouTube");
    expect(html).toContain("play the launch video");
    expect(html).toContain('aria-label="Goal 1 of 3 done"');
    const paused = livePillHtml({ ...listen, goal: { ...goal, paused: true } }, null, 0);
    expect(paused).toContain("is-paused");
    expect(paused).toContain('aria-label="Goal paused, 1 of 3 done"');
    expect(paused).not.toContain("is-current");
    expect(livePillHtml(listen, null, 0)).not.toContain("pill-goal");
    const escaped = livePillHtml({ ...listen, goal: { ...goal, items: ["<b>click</b>"] } }, null, 0);
    expect(escaped).not.toContain("<b>click</b>");
    expect(escaped).toContain("&lt;b&gt;click&lt;/b&gt;");
  });

  it("keeps the goal list below the controls and above the job row", () => {
    const goal = { items: ["one", "two"], done: [], current: 0 };
    const job: Job = { id: "j1", task: "Work", status: "running", created_at: 0, runner: "brain" };
    const html = livePillHtml({ ...listen, goal }, job, 1_000);
    expect(html.indexOf("livepill-controls")).toBeLessThan(html.indexOf("livepill-goal"));
    expect(html.indexOf("livepill-goal")).toBeLessThan(html.indexOf("livepill-job"));
  });
});

//! Production task runtime: observes the real screen, acts through the act seam and reports to jobs/Live.

use super::model::*;
use super::run::{run_task, TaskIo, TaskResult};
use crate::act::Step;
use crate::memory::agent::SkillView;
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;

/// The single acting gate priority used for every executor step: background jobs re-queue between steps so a quick user action runs next.
pub(super) const TASK_PRIORITY: crate::act::ActingPriority = crate::act::ActingPriority::Background;
const SETTLE_MS: u64 = 120;

#[cfg(test)]
pub(crate) fn task_step_priority() -> crate::act::ActingPriority {
    TASK_PRIORITY
}

#[cfg(windows)]
fn cursor_position() -> Option<(i32, i32)> {
    crate::act::input::windows_cursor_position()
}

#[cfg(not(windows))]
fn cursor_position() -> Option<(i32, i32)> {
    use crate::platform::traits::{backend, Clicking};
    Clicking::cursor_position(backend())
}

struct LocalTaskIo {
    app: tauri::AppHandle,
    job_id: String,
    session: Option<u64>,
    monitor: (i32, i32, u32, u32),
    cursor_baseline: Option<(i32, i32)>,
}

impl LocalTaskIo {
    fn new(app: tauri::AppHandle, job_id: String, session: Option<u64>) -> Self {
        let monitor = crate::platform::monitors::active_monitor_rect().unwrap_or((0, 0, 1920, 1080));
        let cursor_baseline = if crate::behavior::load().mode == crate::behavior::ControlMode::Drive { cursor_position() } else { None };
        Self { app, job_id, session, monitor, cursor_baseline }
    }

    fn drive_mode() -> bool {
        crate::behavior::load().mode == crate::behavior::ControlMode::Drive
    }

    fn observe_now(&mut self) -> Result<Observation, String> {
        let frame = crate::platform::screen_capture::capture_monitor_observation(self.monitor);
        let items = crate::act::screen_items(self.monitor, frame.as_ref(), &crate::act::Focus::default());
        let (_, summary) = crate::act::use_items_with_summary(Some(items));
        let summary = summary.ok_or_else(|| "the screen list could not be read".to_string())?;
        let observed_items = summary
            .items
            .iter()
            .map(|item| ObservedItem {
                id: item.id,
                source: item.source.to_string(),
                role: item.role.to_string(),
                name: item.name.clone(),
                value: item.value.clone(),
                rect: item.rect,
                state: None,
            })
            .collect();
        let focused_value = crate::act::desktop::focused_value_text();
        let window_title = crate::act::desktop::current_window_title();
        Ok(Observation {
            items: observed_items,
            focused: summary.focused,
            focused_value,
            foreground: summary.foreground,
            window_title,
            generation: summary.generation,
        })
    }

    fn sleep_settle(&self) {
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_millis(SETTLE_MS) {
            if crate::jobs::cancelled_flag(&self.job_id) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl TaskIo for LocalTaskIo {
    fn now_ms(&self) -> u64 {
        now_ms()
    }

    fn stop_reason(&self) -> Option<String> {
        if crate::jobs::cancelled_flag(&self.job_id) {
            return Some("Cancelled.".into());
        }
        if Self::drive_mode() {
            if let (Some(baseline), Some(now)) = (self.cursor_baseline, cursor_position()) {
                if crate::act::take_back::moved(baseline, now) {
                    return Some("You moved the mouse, so Charlie stopped.".into());
                }
            }
        }
        None
    }

    fn observe(&mut self) -> Result<Observation, String> {
        self.observe_now()
    }

    fn target_state(&mut self, step: &Step, obs: &Observation) -> Option<ElementState> {
        let item = obs.target_for_step(step)?;
        let state = crate::act::desktop::item_uia_state(item.id)?;
        Some(ElementState { value: Some(state.value), selected: state.selected, toggled: state.toggled, focused: state.focused })
    }

    fn act(&mut self, planned: &PlannedStep) -> StepReport {
        if let Some(reason) = self.stop_reason() {
            return StepReport { report: reason, cancelled: true, ..Default::default() };
        }
        let monitor = self.monitor;
        let generation = crate::companion::current_generation();
        let status = crate::companion::status_reporter(self.app.clone(), "job", None, Some(monitor));
        let hands = crate::act::Hands {
            monitor,
            generation,
            status,
            capture_photo: false,
            priority: TASK_PRIORITY,
        };
        let stop_id = self.job_id.clone();
        let live = move || !crate::jobs::cancelled_flag(&stop_id);
        let steps = Value::Array(vec![planned.value.clone()]);
        let result = tauri::async_runtime::block_on(crate::act::call_uncached_with_progress(&steps, "", live, &hands, |_| {}));
        let report = result.report;
        let cancelled = report.trim() == "Stopped." || report.starts_with("Not done: stopped") || self.stop_reason().is_some();
        let failed = report_looks_failed(&report);
        let hard_stop = report_is_hard_stop(&report);
        if !cancelled && !failed {
            self.sleep_settle();
        }
        if Self::drive_mode() {
            self.cursor_baseline = cursor_position();
        }
        StepReport { report, failed, cancelled, hard_stop }
    }

    fn plan(&mut self, request: &PlanRequest) -> Result<BrainPlan, String> {
        if let Some(reason) = self.stop_reason() {
            return Err(reason);
        }
        let prompt = plan_prompt_text(request);
        let raw = tauri::async_runtime::block_on(crate::brain::complete_task_plan(&self.app, &prompt))?;
        if let Some(reason) = self.stop_reason() {
            return Err(reason);
        }
        parse_plan_reply(&raw)
    }

    fn explore(&mut self, scope: &str, goal: &str) -> Result<String, String> {
        Ok(tauri::async_runtime::block_on(crate::explore::run(scope, goal)))
    }

    fn recall(&mut self, field: &str) -> Vec<String> {
        let text = tauri::async_runtime::block_on(crate::memory::recall_tool(field));
        text.lines().map(str::to_string).take(40).collect()
    }

    fn ask_data(&mut self, question: &str, fields: &[String]) -> Option<HashMap<String, String>> {
        let rx = crate::jobs::begin_task_question(&self.app, &self.job_id, question);
        if let Some(session) = self.session {
            let _ = crate::live::send_task_question(session, &self.job_id, question);
        } else {
            let _ = crate::live::send_task_question_current(&self.job_id, question);
        }
        let answer = crate::jobs::wait_task_answer(&self.job_id, rx, Duration::from_secs(IDLE_GUARD_MS / 1000), || self.stop_reason().is_some());
        crate::jobs::end_task_question(&self.app, &self.job_id);
        let answer = answer?;
        Some(parse_data_answer(fields, &answer))
    }

    fn scope(&mut self) -> String {
        crate::learning::current_scope()
    }

    fn skills(&mut self, scope: &str) -> Vec<SkillView> {
        crate::memory::agent::skills_list(Some(scope)).unwrap_or_default()
    }

    fn progress(&mut self, done: usize, total: usize, current: &str) {
        crate::jobs::task_progress(&self.app, &self.job_id, done, total, current);
    }

    fn save_skill(&mut self, scope: &str, goal: &str, steps: &[Value], report: &str) {
        if !steps.is_empty() {
            crate::learning::record_act_result(scope, goal, steps, Some(crate::act::VerifyOutcome::Changed), false, report);
        }
    }
}

/// Entry point for jobs.rs runner "local": runs the executor on a blocking worker and returns the output or handback reason.
pub(crate) async fn run_job_task(app: tauri::AppHandle, job_id: String, spec: TaskSpec, session: Option<u64>) -> Result<String, String> {
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let mut io = LocalTaskIo::new(app, job_id, session);
        run_task(&spec, &mut io)
    })
    .await
    .map_err(|error| format!("Local task stopped unexpectedly: {error}"))?;
    match outcome {
        TaskResult::Done { output, .. } => Ok(output),
        TaskResult::Cancelled(reason) | TaskResult::Handback(reason) => Err(reason),
    }
}

//! Task loop: observe, pick one validated step, verify on screen, detect stuck and escalate.

use super::model::*;
use crate::act::Step;
use crate::memory::agent::SkillView;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};

/// The executor's seam: production talks to the screen and act seam; tests use fakes.
pub(crate) trait TaskIo {
    fn now_ms(&self) -> u64;
    fn stop_reason(&self) -> Option<String>;
    fn observe(&mut self) -> Result<Observation, String>;
    fn target_state(&mut self, _step: &Step, _obs: &Observation) -> Option<ElementState> {
        None
    }
    fn act(&mut self, planned: &PlannedStep) -> StepReport;
    fn plan(&mut self, request: &PlanRequest) -> Result<BrainPlan, String>;
    fn explore(&mut self, scope: &str, goal: &str) -> Result<String, String>;
    fn recall(&mut self, field: &str) -> Vec<String>;
    fn ask_data(&mut self, question: &str, fields: &[String]) -> Option<HashMap<String, String>>;
    fn scope(&mut self) -> String;
    fn skills(&mut self, scope: &str) -> Vec<SkillView>;
    fn progress(&mut self, done: usize, total: usize, current: &str);
    fn save_skill(&mut self, scope: &str, goal: &str, steps: &[Value], report: &str);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TaskResult {
    Done { output: String, verified_steps: Vec<Value> },
    Cancelled(String),
    Handback(String),
}

struct Attempt {
    report: StepReport,
    before: Observation,
    verify: VerifyResult,
    before_sig: u64,
    after_sig: u64,
    changed_screen: bool,
    cancelled: bool,
    hard_stop: Option<String>,
}

enum Escalation {
    Progressed,
    Replanned,
    Handback(String),
    Cancelled(String),
}

struct TaskRun<'a, I: TaskIo> {
    spec: &'a TaskSpec,
    io: &'a mut I,
    checklist: Vec<String>,
    done: usize,
    verified: Vec<Value>,
    last_results: VecDeque<String>,
    queue: VecDeque<PlannedStep>,
    data: TaskData,
    scope: String,
    last_progress_at: u64,
    verify_fail: u32,
    repeat_key: Option<(u64, String)>,
    repeat_count: u32,
    replanned: bool,
    idle_guard_fired: bool,
    replaying_skill: bool,
    initial_plan_called: bool,
    last_problem: Option<(PlannedStep, Observation)>,
}

impl<'a, I: TaskIo> TaskRun<'a, I> {
    fn new(spec: &'a TaskSpec, io: &'a mut I) -> Self {
        let checklist = spec.effective_checklist();
        let total = checklist.len();
        let first = checklist.first().cloned().unwrap_or_default();
        let scope = io.scope();
        let now = io.now_ms();
        io.progress(0, total, &first);
        Self {
            spec,
            io,
            checklist,
            done: 0,
            verified: Vec::new(),
            last_results: VecDeque::new(),
            queue: VecDeque::new(),
            data: TaskData::default(),
            scope,
            last_progress_at: now,
            verify_fail: 0,
            repeat_key: None,
            repeat_count: 0,
            replanned: false,
            idle_guard_fired: false,
            replaying_skill: false,
            initial_plan_called: false,
            last_problem: None,
        }
    }

    fn total(&self) -> usize {
        self.checklist.len().max(1)
    }

    fn current_subgoal(&self) -> String {
        self.checklist.get(self.done).cloned().unwrap_or_else(|| self.spec.goal.clone())
    }

    fn push_result(&mut self, line: String) {
        let line = one_line(&line, 220);
        if line.is_empty() {
            return;
        }
        self.last_results.push_back(line);
        while self.last_results.len() > 3 {
            self.last_results.pop_front();
        }
    }

    fn cancel_or_handback(&mut self, reason: String) -> TaskResult {
        if let Some(stop) = self.io.stop_reason() {
            TaskResult::Cancelled(stop)
        } else {
            TaskResult::Handback(one_line(&reason, 240))
        }
    }

    fn resolve_fields(&mut self, fields: &[String]) -> Result<(), TaskResult> {
        let fields: Vec<String> = fields.iter().map(|field| field.trim().to_string()).filter(|field| !field.is_empty()).collect();
        for field in &fields {
            if sensitive_field(field) {
                return Err(TaskResult::Handback(format!("That needs your {}, so it's your turn.", one_line(field, 60))));
            }
            if self.data.values.contains_key(&field_key(field)) {
                continue;
            }
            let lines = self.io.recall(field);
            if let Some(value) = lines.iter().find_map(|line| extract_fact_value(field, line)) {
                if !value.is_empty() && !crate::memory::looks_sensitive(&value) {
                    self.data.values.insert(field_key(field), value);
                }
            }
        }
        let mut missing: Vec<String> = Vec::new();
        for field in &fields {
            let key = field_key(field);
            if !self.data.values.contains_key(&key) && !missing.iter().any(|existing| field_key(existing) == key) {
                missing.push(field.clone());
            }
        }
        if missing.is_empty() {
            return Ok(());
        }
        if missing.iter().all(|field| self.data.asked.contains(&field_key(field))) {
            let names = missing.join(", ");
            return Err(TaskResult::Handback(format!("Still missing details: {}.", one_line(&names, 160))));
        }
        let ask: Vec<String> = missing.iter().filter(|field| !self.data.asked.contains(&field_key(field))).cloned().collect();
        let question = build_question(&self.spec.goal, &ask);
        let answer = self.io.ask_data(&question, &ask);
        for field in &ask {
            self.data.asked.insert(field_key(field));
        }
        if let Some(stop) = self.io.stop_reason() {
            return Err(TaskResult::Cancelled(stop));
        }
        if let Some(answer) = answer {
            for field in &ask {
                if let Some(value) = answer.get(&field_key(field)).map(|value| value.trim()).filter(|value| !value.is_empty()) {
                    if !sensitive_field(field) && !crate::memory::looks_sensitive(value) {
                        self.data.values.insert(field_key(field), value.to_string());
                    }
                }
            }
        }
        let still: Vec<String> = ask.iter().filter(|field| !self.data.values.contains_key(&field_key(field))).cloned().collect();
        if !still.is_empty() {
            return Err(self.cancel_or_handback(format!("Needs details: {}.", still.join(", "))));
        }
        Ok(())
    }

    fn plan_request(&mut self, observation: &Observation, reason: PlanReason, detail: &str, alternatives: &[String]) -> PlanRequest {
        PlanRequest {
            goal: self.spec.goal.clone(),
            checklist: self.checklist.iter().enumerate().map(|(index, text)| (text.clone(), index < self.done)).collect(),
            current: self.done,
            subgoal: self.current_subgoal(),
            reason,
            detail: detail.to_string(),
            items: observation
                .items
                .iter()
                .take(60)
                .map(|item| PlanItem { id: item.id, role: item.role.clone(), name: item.name.clone(), value: item.effective_value().to_string() })
                .collect(),
            last_results: self.last_results.iter().cloned().collect(),
            alternatives: alternatives.to_vec(),
        }
    }

    fn skill_queue(&mut self) -> Option<VecDeque<PlannedStep>> {
        let skills = self.io.skills(&self.scope);
        let ranked = crate::learning::rank_skills(&self.scope, Some(&self.spec.goal), skills, 1);
        let skill = ranked.first()?;
        let valid = crate::learning::valid_skill_steps(&skill.steps)?;
        let mut steps = VecDeque::new();
        for value in valid.into_iter().take(MAX_STEPS_STORED) {
            let planned = planned_from_value(value, None, false).ok()?;
            steps.push_back(planned);
        }
        (!steps.is_empty()).then_some(steps)
    }

    fn attempt(&mut self, planned: &PlannedStep) -> Result<Attempt, TaskResult> {
        let mut before = self.io.observe().map_err(|error| self.cancel_or_handback(format!("Could not read the screen: {error}")))?;
        if let Some(state) = self.io.target_state(&planned.step, &before) {
            before.set_step_state(&planned.step, state);
        }
        let before_sig = before.signature();
        let report = self.io.act(planned);
        let cancelled = report.cancelled;
        if cancelled {
            return Ok(Attempt {
                report,
                before,
                verify: VerifyResult::failed("stopped"),
                before_sig,
                after_sig: 0,
                changed_screen: false,
                cancelled: true,
                hard_stop: None,
            });
        }
        let mut after = self.io.observe().map_err(|error| self.cancel_or_handback(format!("Could not read the screen: {error}")))?;
        if let Some(state) = self.io.target_state(&planned.step, &after) {
            after.set_step_state(&planned.step, state);
        }
        let after_sig = after.signature();
        let verify = verify_step_effect(&planned.step, planned.expect.as_deref(), &before, &after, &report);
        let hard_stop = report.hard_stop.then(|| one_line(&report.report, 240)).filter(|line| !line.is_empty());
        Ok(Attempt { report, before, verify, before_sig, after_sig, changed_screen: before_sig != after_sig, cancelled, hard_stop })
    }

    fn escalate(&mut self, detail: &str) -> Escalation {
        let subgoal = one_line(&self.current_subgoal(), 120);
        if self.replanned {
            return Escalation::Handback(format!("Stuck on \"{subgoal}\": {detail} after a re-plan."));
        }
        let mut tried: Vec<String> = Vec::new();
        if let Some((original, observation)) = self.last_problem.clone() {
            for kind in [AlternativeKind::Keyboard, AlternativeKind::OtherElement, AlternativeKind::System] {
                let alternatives = alternative_planned_steps(kind, &original, &observation);
                if alternatives.is_empty() {
                    tried.push(format!("{}: none available", kind.label()));
                    continue;
                }
                let mut alt_values: Vec<Value> = Vec::new();
                let mut alt_changed = false;
                let mut alt_failed = false;
                for alt in &alternatives {
                    if let Some(reason) = self.io.stop_reason() {
                        return Escalation::Cancelled(reason);
                    }
                    let attempt = match self.attempt(alt) {
                        Ok(attempt) => attempt,
                        Err(TaskResult::Cancelled(reason)) => return Escalation::Cancelled(reason),
                        Err(TaskResult::Handback(reason)) => return Escalation::Handback(reason),
                        Err(TaskResult::Done { output, .. }) => return Escalation::Handback(output),
                    };
                    if attempt.cancelled {
                        return Escalation::Cancelled(self.io.stop_reason().unwrap_or_else(|| "Cancelled.".to_string()));
                    }
                    if let Some(reason) = attempt.hard_stop {
                        return Escalation::Handback(reason);
                    }
                    if !attempt.verify.verified {
                        self.push_result(format!("{} failed ({})", kind.label(), describe_step(&alt.step)));
                        alt_failed = true;
                        break;
                    }
                    alt_values.push(alt.value.clone());
                    alt_changed |= attempt.changed_screen;
                }
                if !alt_failed && !alt_values.is_empty() && (original.completes || alt_changed) {
                    self.verified.extend(alt_values);
                    if self.verified.len() > MAX_STEPS_STORED {
                        let drop = self.verified.len() - MAX_STEPS_STORED;
                        self.verified.drain(..drop);
                    }
                    self.push_result(format!("{} worked ({})", kind.label(), describe_step(&alternatives[alternatives.len() - 1].step)));
                    self.last_progress_at = self.io.now_ms();
                    self.verify_fail = 0;
                    self.repeat_count = 0;
                    self.repeat_key = None;
                    self.replanned = false;
                    self.idle_guard_fired = false;
                    if original.completes && self.done < self.total() {
                        self.done += 1;
                        self.queue.clear();
                        let current = if self.done < self.total() { self.current_subgoal() } else { String::new() };
                        self.io.progress(self.done, self.total(), &current);
                    }
                    self.last_problem = None;
                    return Escalation::Progressed;
                }
                self.push_result(format!("{} failed ({})", kind.label(), describe_step(&original.step)));
                tried.push(format!("{} failed", kind.label()));
            }
            tried.push("explore".into());
            if let Some(reason) = self.io.stop_reason() {
                return Escalation::Cancelled(reason);
            }
            match self.io.explore(&self.scope, &subgoal) {
                Ok(text) if !text.trim().is_empty() => self.push_result(format!("Explored: {}", one_line(&text, 240))),
                Ok(_) => self.push_result("Explored: no useful answer".into()),
                Err(error) => self.push_result(format!("Explored: {}", one_line(&error, 160))),
            }
        } else {
            tried.push("no failed step".into());
        }
        if !self.replanned {
            self.replanned = true;
            let observation = match self.io.observe() {
                Ok(observation) => observation,
                Err(error) => return Escalation::Handback(format!("Stuck on \"{subgoal}\": could not read the screen ({error}).")),
            };
            let request = self.plan_request(&observation, PlanReason::Stuck, detail, &tried);
            match self.io.plan(&request) {
                Ok(plan) => {
                    if !plan.need_data.is_empty() {
                        match self.resolve_fields(&plan.need_data) {
                            Ok(()) => {}
                            Err(TaskResult::Cancelled(reason)) => return Escalation::Cancelled(reason),
                            Err(TaskResult::Handback(reason)) => return Escalation::Handback(reason),
                            Err(TaskResult::Done { output, .. }) => return Escalation::Handback(output),
                        }
                    }
                    if plan.steps.is_empty() {
                        let reason = if plan.needs_manual {
                            if plan.note.trim().is_empty() { format!("Needs your input to finish \"{subgoal}\".") } else { plan.note.clone() }
                        } else {
                            format!("Stuck on \"{subgoal}\": the brain returned no new steps.")
                        };
                        return Escalation::Handback(one_line(&reason, 240));
                    }
                    self.queue = plan.steps.into();
                    self.verify_fail = 0;
                    self.repeat_count = 0;
                    self.repeat_key = None;
                    self.last_problem = None;
                    return Escalation::Replanned;
                }
                Err(error) => return Escalation::Handback(format!("Stuck on \"{subgoal}\": the brain could not replan ({error}).")),
            }
        }
        Escalation::Handback(format!("Stuck on \"{subgoal}\": {detail} after alternatives and a re-plan."))
    }

    fn run(mut self) -> TaskResult {
        if let Err(result) = self.resolve_fields(&self.spec.data_needed) {
            return result;
        }
        if let Some(steps) = self.skill_queue() {
            self.queue = steps;
            self.replaying_skill = true;
        }
        let total = self.total();
        loop {
            if let Some(reason) = self.io.stop_reason() {
                return TaskResult::Cancelled(reason);
            }
            if self.done >= total {
                let output = format!("Done ({total}/{total}): {}", one_line(&self.spec.goal, 180));
                self.io.save_skill(&self.scope, &self.spec.goal, &self.verified, &output);
                return TaskResult::Done { output, verified_steps: self.verified };
            }
            let now = self.io.now_ms();
            if now.saturating_sub(self.last_progress_at) >= IDLE_GUARD_MS && !self.idle_guard_fired {
                self.idle_guard_fired = true;
                self.last_problem = None;
                match self.escalate(&format!("no progress for {} s", IDLE_GUARD_MS / 1000)) {
                    Escalation::Progressed | Escalation::Replanned => continue,
                    Escalation::Handback(reason) => return TaskResult::Handback(reason),
                    Escalation::Cancelled(reason) => return TaskResult::Cancelled(reason),
                }
            }
            if self.queue.is_empty() {
                if self.replaying_skill {
                    self.replaying_skill = false;
                    if self.done < total {
                        self.done += 1;
                        self.last_progress_at = self.io.now_ms();
                        let current = if self.done < total { self.current_subgoal() } else { String::new() };
                        self.io.progress(self.done, total, &current);
                    }
                    continue;
                }
                let observation = match self.io.observe() {
                    Ok(observation) => observation,
                    Err(error) => return self.cancel_or_handback(format!("Could not read the screen: {error}")),
                };
                if let Some(planned) = deterministic_data_step(self.spec, &self.current_subgoal(), &self.data, &observation) {
                    self.queue.push_back(planned);
                } else {
                    let reason = if self.initial_plan_called { PlanReason::Unexpected } else { PlanReason::Start };
                    self.initial_plan_called = true;
                    let request = self.plan_request(&observation, reason, "", &[]);
                    match self.io.plan(&request) {
                        Ok(plan) => {
                            if let Some(reason) = self.io.stop_reason() {
                                return TaskResult::Cancelled(reason);
                            }
                            if !plan.need_data.is_empty() {
                                if let Err(result) = self.resolve_fields(&plan.need_data) {
                                    return result;
                                }
                            }
                            if plan.steps.is_empty() {
                                let reason = if plan.needs_manual {
                                    if plan.note.trim().is_empty() {
                                        format!("Needs your input to finish \"{}\".", one_line(&self.current_subgoal(), 80))
                                    } else {
                                        plan.note.clone()
                                    }
                                } else {
                                    format!("Stuck on \"{}\": the brain returned no new steps.", one_line(&self.current_subgoal(), 80))
                                };
                                return TaskResult::Handback(one_line(&reason, 240));
                            }
                            self.queue.extend(plan.steps);
                        }
                        Err(error) => {
                            if let Some(stop) = self.io.stop_reason() {
                                return TaskResult::Cancelled(stop);
                            }
                            let reason = if self.replaying_skill || !self.verified.is_empty() {
                                format!("Stuck on \"{}\": {error}", one_line(&self.current_subgoal(), 80))
                            } else {
                                error
                            };
                            return TaskResult::Handback(one_line(&reason, 240));
                        }
                    }
                }
            }
            let Some(planned) = self.queue.pop_front() else { continue };
            let attempt = match self.attempt(&planned) {
                Ok(attempt) => attempt,
                Err(result) => return result,
            };
            if attempt.cancelled || self.io.stop_reason().is_some() {
                return TaskResult::Cancelled(self.io.stop_reason().unwrap_or_else(|| "Cancelled.".to_string()));
            }
            if let Some(reason) = attempt.hard_stop {
                return TaskResult::Handback(one_line(&reason, 240));
            }
            let described = describe_step(&planned.step);
            if !attempt.report.report.trim().is_empty() {
                let first = attempt.report.report.lines().next().unwrap_or_default();
                if attempt.verify.verified {
                    self.push_result(format!("{described}: {}", attempt.verify.evidence));
                } else {
                    self.push_result(format!("Not verified {described}: {}", one_line(first, 120)));
                }
            }
            if attempt.verify.verified {
                self.verified.push(planned.value.clone());
                if self.verified.len() > MAX_STEPS_STORED {
                    self.verified.remove(0);
                }
                self.push_result(format!("OK {described} ({})", attempt.verify.evidence));
                self.last_progress_at = self.io.now_ms();
                self.idle_guard_fired = false;
                self.verify_fail = 0;
                self.repeat_count = 0;
                self.repeat_key = None;
                self.replanned = false;
                self.last_problem = None;
                if !self.replaying_skill && planned.completes && self.done < total {
                    self.done += 1;
                    self.queue.clear();
                    let current = if self.done < total { self.current_subgoal() } else { String::new() };
                    self.io.progress(self.done, total, &current);
                }
                continue;
            }
            self.verify_fail += 1;
            self.push_result(format!("Not verified {described}: {}", attempt.verify.evidence));
            if attempt.before_sig == attempt.after_sig {
                let key = (attempt.before_sig, planned.signature.clone());
                if self.repeat_key.as_ref() == Some(&key) {
                    self.repeat_count += 1;
                } else {
                    self.repeat_key = Some(key);
                    self.repeat_count = 1;
                }
            } else {
                self.repeat_key = Some((attempt.after_sig, planned.signature.clone()));
                self.repeat_count = 1;
            }
            let unexpected = ["target_lost", "target_not_in_list", "ambiguous"].iter().any(|needle| attempt.report.report.contains(needle));
            self.last_problem = Some((planned.clone(), attempt.before.clone()));
            if self.replaying_skill {
                self.replaying_skill = false;
                self.queue.clear();
            }
            let stuck = self.verify_fail >= VERIFY_FAIL_LIMIT || self.repeat_count >= STUCK_REPEAT_LIMIT;
            if stuck {
                let detail = if self.repeat_count >= STUCK_REPEAT_LIMIT {
                    format!("same screen and action repeated {STUCK_REPEAT_LIMIT} times")
                } else {
                    format!("{VERIFY_FAIL_LIMIT} checks failed")
                };
                match self.escalate(&detail) {
                    Escalation::Progressed | Escalation::Replanned => continue,
                    Escalation::Handback(reason) => return TaskResult::Handback(reason),
                    Escalation::Cancelled(reason) => return TaskResult::Cancelled(reason),
                }
            } else if unexpected {
                self.queue.clear();
            } else {
                self.queue.push_front(planned);
            }
        }
    }
}

/// Runs one long task through the injected seam (pure loop; production supplies `LocalTaskIo`).
pub(crate) fn run_task(spec: &TaskSpec, io: &mut impl TaskIo) -> TaskResult {
    TaskRun::new(spec, io).run()
}

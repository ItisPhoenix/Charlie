//! Executor pure and fake tests.

use super::model::*;
use super::run::*;
use super::runtime::task_step_priority;
use crate::act::Step;
use crate::memory::agent::SkillView;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};

struct FakeAction {
    report: StepReport,
    snapshot: Option<Observation>,
    stop: Option<String>,
    advance_ms: u64,
}

impl FakeAction {
    fn ok(snapshot: Option<Observation>) -> Self {
        Self { report: StepReport { report: "Changed.".into(), ..Default::default() }, snapshot, stop: None, advance_ms: 0 }
    }

    fn failed(snapshot: Option<Observation>) -> Self {
        Self { report: StepReport { report: "Not done: step failed.".into(), failed: true, ..Default::default() }, snapshot, stop: None, advance_ms: 0 }
    }
}

struct FakeIo {
    snapshot: Observation,
    actions: VecDeque<FakeAction>,
    plans: VecDeque<Result<BrainPlan, String>>,
    plan_requests: Vec<PlanRequest>,
    action_log: Vec<String>,
    act_counts: Vec<usize>,
    questions: Vec<(String, Vec<String>)>,
    answers: VecDeque<Option<HashMap<String, String>>>,
    recall: HashMap<String, Vec<String>>,
    skills: Vec<SkillView>,
    explored: Vec<(String, String)>,
    progress_log: Vec<(usize, usize)>,
    saved_skills: Vec<(String, String, Vec<Value>)>,
    stop: Option<String>,
    clock: u64,
    scope: String,
}

impl FakeIo {
    fn new(snapshot: Observation) -> Self {
        Self {
            snapshot,
            actions: VecDeque::new(),
            plans: VecDeque::new(),
            plan_requests: Vec::new(),
            action_log: Vec::new(),
            act_counts: Vec::new(),
            questions: Vec::new(),
            answers: VecDeque::new(),
            recall: HashMap::new(),
            skills: Vec::new(),
            explored: Vec::new(),
            progress_log: Vec::new(),
            saved_skills: Vec::new(),
            stop: None,
            clock: 1_000,
            scope: "demo.test".into(),
        }
    }
}

impl TaskIo for FakeIo {
    fn now_ms(&self) -> u64 {
        self.clock
    }

    fn stop_reason(&self) -> Option<String> {
        self.stop.clone()
    }

    fn observe(&mut self) -> Result<Observation, String> {
        Ok(self.snapshot.clone())
    }

    fn act(&mut self, planned: &PlannedStep) -> StepReport {
        self.act_counts.push(1);
        self.action_log.push(describe_step(&planned.step));
        let action = self.actions.pop_front().unwrap_or_else(|| FakeAction::ok(None));
        if let Some(snapshot) = action.snapshot {
            self.snapshot = snapshot;
        }
        self.clock = self.clock.saturating_add(action.advance_ms);
        if let Some(stop) = action.stop {
            self.stop = Some(stop);
        }
        action.report
    }

    fn plan(&mut self, request: &PlanRequest) -> Result<BrainPlan, String> {
        self.plan_requests.push(request.clone());
        match self.plans.pop_front() {
            Some(result) => result,
            None => Err("no fake plan left".into()),
        }
    }

    fn explore(&mut self, scope: &str, goal: &str) -> Result<String, String> {
        self.explored.push((scope.to_string(), goal.to_string()));
        Ok("Explored how to finish the step.".into())
    }

    fn recall(&mut self, field: &str) -> Vec<String> {
        self.recall.get(&field_key(field)).cloned().unwrap_or_default()
    }

    fn ask_data(&mut self, question: &str, fields: &[String]) -> Option<HashMap<String, String>> {
        self.questions.push((question.to_string(), fields.to_vec()));
        self.answers.pop_front().unwrap_or(None)
    }

    fn scope(&mut self) -> String {
        self.scope.clone()
    }

    fn skills(&mut self, _scope: &str) -> Vec<SkillView> {
        self.skills.clone()
    }

    fn progress(&mut self, done: usize, total: usize, _current: &str) {
        self.progress_log.push((done, total));
    }

    fn save_skill(&mut self, scope: &str, goal: &str, steps: &[Value], _report: &str) {
        self.saved_skills.push((scope.to_string(), goal.to_string(), steps.to_vec()));
    }
}

fn spec(goal: &str, checklist: &[&str], data_needed: &[&str]) -> TaskSpec {
    TaskSpec {
        goal: goal.into(),
        checklist: checklist.iter().map(|item| item.to_string()).collect(),
        data_needed: data_needed.iter().map(|item| item.to_string()).collect(),
    }
}

fn plan_from(value: Value) -> Result<BrainPlan, String> {
    parse_plan_reply(&value.to_string())
}

fn form_snapshot() -> Observation {
    Observation {
        items: vec![
            ObservedItem::new(1, "edit", "Email", ""),
            ObservedItem::new(2, "edit", "Phone", ""),
            ObservedItem::new(3, "edit", "City", ""),
            ObservedItem::new(4, "button", "Submit", ""),
        ],
        focused: String::new(),
        focused_value: String::new(),
        foreground: 7,
        window_title: "Form".into(),
        generation: 1,
    }
}

#[test]
fn task_spec_parses_goal_lists_and_rejects_bad_input() {
    let parsed = TaskSpec::parse(&json!({
        "goal": "Fill the form",
        "checklist": ["Enter name", "Submit"],
        "data_needed": ["email", "phone"]
    }))
    .unwrap();
    assert_eq!(parsed.goal, "Fill the form");
    assert_eq!(parsed.checklist, vec!["Enter name", "Submit"]);
    assert_eq!(parsed.data_needed, vec!["email", "phone"]);
    let minimal = TaskSpec::parse(&json!({ "goal": "Do it" })).unwrap();
    assert!(minimal.checklist.is_empty() && minimal.data_needed.is_empty());
    assert_eq!(minimal.effective_checklist(), vec!["Do it"]);
    assert!(TaskSpec::parse(&json!({ "goal": " " })).is_err());
    assert!(TaskSpec::parse(&json!({ "goal": "x", "checklist": "nope" })).is_err());
    assert!(TaskSpec::parse(&json!({ "goal": "x", "data_needed": [1] })).is_err());
    let mut bad = vec!["a".to_string(); MAX_CHECKLIST_ITEMS + 1];
    assert!(optional_text_list(Some(&json!(bad)), "checklist", MAX_CHECKLIST_ITEMS, MAX_CHECKLIST_CHARS).is_err());
    bad.clear();
    assert!(optional_text_list(Some(&json!(["a", "A"])), "checklist", 5, 10).unwrap().len() == 1);
}

#[test]
fn parse_plan_reply_extracts_validated_steps_expect_and_completes() {
    let plan = parse_plan_reply(
        r#"```json
{"steps":[{"action":"type","id":1,"name":"Email","text":"a@b.com","expect":"a@b.com"}],"completes":true}
```"#,
    )
    .unwrap();
    assert_eq!(plan.steps.len(), 1);
    assert_eq!(plan.steps[0].expect.as_deref(), Some("a@b.com"));
    assert!(plan.steps[0].completes);
    assert_eq!(plan.steps[0].value["text"], "a@b.com");
    let default_last = parse_plan_reply(r#"{"steps":[{"action":"click","name":"Save"},{"action":"click","name":"Ok"}]}"#).unwrap();
    assert!(!default_last.steps[0].completes && default_last.steps[1].completes);
    let manual = parse_plan_reply(r#"{"steps":[],"needs_manual":true,"note":"Password field"}"#).unwrap();
    assert!(manual.steps.is_empty() && manual.needs_manual);
    assert!(parse_plan_reply("not json").is_err());
    assert!(parse_plan_reply(r#"{"steps":[{"action":"click"}]}"#).is_err(), "click without target is invalid");
    let need = parse_plan_reply(r#"{"steps":[],"need_data":["email","phone"]}"#).unwrap();
    assert_eq!(need.need_data, vec!["email", "phone"]);
}

#[test]
fn checklist_advances_only_after_the_separate_check_verifies() {
    let mut io = FakeIo::new(form_snapshot());
    let mut spec = spec("Fill the email", &[], &[]);
    spec.goal = "Fill the email".into();
    io.plans.push_back(plan_from(json!({
        "steps": [{"action":"type","id":1,"name":"Email","text":"a@b.com"}],
        "completes": true
    })));
    // First attempt: the act seam claims success but the screen did not change -> verify fails, checklist stays 0/1.
    io.actions.push_back(FakeAction::ok(Some(form_snapshot())));
    let mut updated = form_snapshot();
    updated.items[0].value = "a@b.com".into();
    updated.items[0].state = Some(ElementState { value: Some("a@b.com".into()), ..Default::default() });
    io.plans.push_back(plan_from(json!({
        "steps": [{"action":"type","id":1,"name":"Email","text":"a@b.com"}],
        "completes": true
    })));
    io.actions.push_back(FakeAction::ok(Some(updated)));
    let result = run_task(&spec, &mut io);
    match result {
        TaskResult::Done { output, verified_steps } => {
            assert!(output.contains("Done (1/1)"));
            assert_eq!(verified_steps.len(), 1);
        }
        other => panic!("expected done, got {other:?}"),
    }
    assert!(io.progress_log.iter().any(|(done, total)| *done == 0 && *total == 1));
    assert!(io.progress_log.iter().any(|(done, total)| *done == 1 && *total == 1));
    assert!(!io.progress_log.iter().any(|(done, _)| *done == 1 && io.progress_log.iter().filter(|(d, _)| *d == 1).count() == 0));
    assert_eq!(io.plan_requests.len(), 1, "retrying the failed step needs no brain call");
    assert_eq!(io.saved_skills.len(), 1);
    assert_eq!(io.saved_skills[0].0, "demo.test", "runtime scope is used");
}

#[test]
fn verify_reads_back_text_and_element_state_not_the_claim() {
    let step: Step = serde_json::from_value(json!({"action":"type","id":1,"name":"Email","text":"a@b.com"})).unwrap();
    let before = form_snapshot();
    let mut after = form_snapshot();
    after.items[0].value = "a@b.com".into();
    let report = StepReport { report: "Typed.".into(), ..Default::default() };
    assert!(verify_step_effect(&step, None, &before, &after, &report).verified);
    let unchanged = verify_step_effect(&step, None, &before, &before, &StepReport { report: "Typed.".into(), ..Default::default() });
    assert!(!unchanged.verified, "the executor's claim never counts");
    let click: Step = serde_json::from_value(json!({"action":"click","name":"Submit"})).unwrap();
    let mut toggled = form_snapshot();
    toggled.items[3].state = Some(ElementState { selected: Some(true), ..Default::default() });
    assert_eq!(verify_step_effect(&click, None, &before, &toggled, &StepReport::default()).evidence, "element_state");
    let expect_click: Step = serde_json::from_value(json!({"action":"click","name":"Submit"})).unwrap();
    let mut thanked = form_snapshot();
    thanked.items.push(ObservedItem::new(9, "text", "Thank you!", ""));
    assert_eq!(verify_step_effect(&expect_click, Some("Thank you"), &before, &thanked, &StepReport::default()).evidence, "text_present");
    assert!(!verify_step_effect(&expect_click, Some("Thank you"), &before, &before, &StepReport::default()).verified);
}

#[test]
fn stuck_escalates_alternatives_then_one_replan_then_hands_back() {
    let mut io = FakeIo::new(form_snapshot());
    let mut spec = spec("Save the form", &["Save the form"], &[]);
    spec.goal = "Save the form".into();
    // A visible shortcut gives the keyboard-path alternative something real to try.
    io.snapshot.items.push(ObservedItem::new(5, "button", "Save Ctrl+S", ""));
    io.plans.push_back(plan_from(json!({
        "steps": [{"action":"click","id":5,"name":"Save Ctrl+S"}],
        "completes": true
    })));
    for _ in 0..3 {
        io.actions.push_back(FakeAction::failed(Some(io.snapshot.clone())));
    }
    // Keyboard alternative, other-element alternative; system has nothing for a click; explore then replan.
    io.actions.push_back(FakeAction::failed(Some(io.snapshot.clone())));
    io.actions.push_back(FakeAction::failed(Some(io.snapshot.clone())));
    io.plans.push_back(plan_from(json!({
        "steps": [{"action":"key","keys":["enter"]}],
        "completes": true
    })));
    for _ in 0..3 {
        io.actions.push_back(FakeAction::failed(Some(io.snapshot.clone())));
    }
    let result = run_task(&spec, &mut io);
    match result {
        TaskResult::Handback(reason) => assert!(reason.contains("Stuck on \"Save the form\""), "{reason}"),
        other => panic!("expected handback, got {other:?}"),
    }
    let actions = io.action_log.join(" | ");
    assert!(actions.contains("Click Save Ctrl+S"), "{actions}");
    assert!(actions.contains("Key ctrl+s"), "keyboard path tried: {actions}");
    assert!(actions.contains("Double click Save Ctrl+S"), "other op tried: {actions}");
    assert_eq!(io.explored.len(), 1, "explore tried before the one re-plan; a second stuck episode hands back");
    assert_eq!(io.plan_requests.len(), 2, "start plan plus one stuck replan");
    assert_eq!(io.plan_requests[1].reason, PlanReason::Stuck);
    assert!(!io.plan_requests[1].alternatives.is_empty());
}

#[test]
fn missing_form_data_is_collected_and_asked_once_then_filling_continues_without_brain_calls() {
    let mut io = FakeIo::new(form_snapshot());
    io.recall.insert("email".into(), vec!["- Fact #2: The user's email is a@b.com".into()]);
    io.answers.push_back(Some(HashMap::from([("phone".into(), "555-1234".into()), ("city".into(), "Kanpur".into())])));
    let mut spec = spec("Fill the form", &["Fill email", "Fill phone", "Fill city"], &["email", "phone", "city"]);
    // The site scope is runtime-derived, not hard-coded anywhere.
    io.scope = "forms.example.test".into();
    spec.goal = "Fill the form".into();
    // Each deterministic fill mutates the matching field in the snapshot, cumulatively.
    let mut current = io.snapshot.clone();
    for (field, value) in [("email", "a@b.com"), ("phone", "555-1234"), ("city", "Kanpur")] {
        if let Some(item) = current.items.iter_mut().find(|item| item.name.eq_ignore_ascii_case(field)) {
            item.value = value.into();
        }
        io.actions.push_back(FakeAction::ok(Some(current.clone())));
    }
    let result = run_task(&spec, &mut io);
    match result {
        TaskResult::Done { output, .. } => assert!(output.contains("Done (3/3)"), "{output}"),
        other => panic!("expected done, got {other:?}"),
    }
    assert_eq!(io.questions.len(), 1, "all missing fields are asked once");
    assert_eq!(io.questions[0].1, vec!["phone", "city"]);
    assert!(io.questions[0].0.contains("phone") && io.questions[0].0.contains("city"));
    assert!(io.plan_requests.is_empty(), "known fields fill in order with no brain call");
    assert_eq!(io.action_log, vec!["Type Email", "Type Phone", "Type City"]);
}

#[test]
fn missing_data_unanswered_hands_back_once_without_asking_again() {
    let mut io = FakeIo::new(form_snapshot());
    io.answers.push_back(None);
    let task_spec = spec("Fill the form", &["Fill phone", "Fill city"], &["phone", "city", "password"]);
    // A sensitive field is a hard stop and never asked.
    let result = run_task(&task_spec, &mut io);
    match result {
        TaskResult::Handback(reason) => assert!(reason.to_lowercase().contains("password"), "{reason}"),
        other => panic!("expected handback, got {other:?}"),
    }
    assert!(io.questions.is_empty(), "passwords are never asked as form data");

    let mut io = FakeIo::new(form_snapshot());
    io.answers.push_back(None);
    let task_spec = spec("Fill the form", &["Fill phone", "Fill city"], &["phone", "city"]);
    let result = run_task(&task_spec, &mut io);
    match result {
        TaskResult::Handback(reason) => assert!(reason.contains("phone") && reason.contains("city"), "{reason}"),
        other => panic!("expected handback, got {other:?}"),
    }
    assert_eq!(io.questions.len(), 1);
    assert_eq!(io.actions.len(), 0);
}

#[test]
fn matching_skill_replays_step_by_step_without_calling_the_planner() {
    let mut io = FakeIo::new(form_snapshot());
    io.scope = "forms.example.test".into();
    io.skills.push(SkillView {
        id: 7,
        scope: "forms.example.test".into(),
        goal: "submit the form".into(),
        steps: vec![json!({"action":"click","id":4,"name":"Submit"})],
        notes: String::new(),
        successes: 1,
        failures: 0,
        updated_ms: 10,
        version: 1,
        stale: false,
    });
    let mut after = form_snapshot();
    after.items.push(ObservedItem::new(5, "text", "Saved", ""));
    io.actions.push_back(FakeAction::ok(Some(after)));
    let spec = spec("Submit the form", &[], &[]);
    let result = run_task(&spec, &mut io);
    match result {
        TaskResult::Done { verified_steps, .. } => assert_eq!(verified_steps.len(), 1),
        other => panic!("expected done, got {other:?}"),
    }
    assert!(io.plan_requests.is_empty(), "the learned skill replays locally without a brain call");
    assert_eq!(io.action_log, vec!["Click Submit"]);
    assert_eq!(io.saved_skills.last().map(|saved| saved.0.as_str()), Some("forms.example.test"));
    // A skill for another runtime scope is ignored.
    let mut other_scope = FakeIo::new(form_snapshot());
    other_scope.skills = io.skills.clone();
    other_scope.scope = "other.example.test".into();
    other_scope.plans.push_back(Err("planner called".into()));
    let result = run_task(&spec, &mut other_scope);
    assert!(matches!(result, TaskResult::Handback(_)));
    assert_eq!(other_scope.plan_requests.len(), 1, "other-scope skills never replay");
}

#[test]
fn esc_or_mouse_stop_cancels_before_the_next_step() {
    let mut io = FakeIo::new(form_snapshot());
    io.stop = Some("Cancelled.".into());
    let spec = spec("Fill the form", &[], &[]);
    let result = run_task(&spec, &mut io);
    assert_eq!(result, TaskResult::Cancelled("Cancelled.".into()));
    assert!(io.action_log.is_empty());

    let mut io = FakeIo::new(form_snapshot());
    io.plans.push_back(plan_from(json!({"steps":[{"action":"click","name":"Submit"},{"action":"click","name":"Submit"}],"completes":true})));
    let mut action = FakeAction::ok(Some(form_snapshot()));
    action.stop = Some("You moved the mouse, so Charlie stopped.".into());
    io.actions.push_back(action);
    let result = run_task(&spec, &mut io);
    assert_eq!(result, TaskResult::Cancelled("You moved the mouse, so Charlie stopped.".into()));
    assert_eq!(io.act_counts.len(), 1, "no further step runs after the user takes back control");
}

#[test]
fn idle_guard_escalates_after_120s_without_progress() {
    let mut io = FakeIo::new(form_snapshot());
    io.plans.push_back(plan_from(json!({"steps":[{"action":"click","name":"Submit"}],"completes":true})));
    let mut slow = FakeAction::ok(Some(form_snapshot()));
    slow.advance_ms = IDLE_GUARD_MS;
    io.actions.push_back(slow);
    io.plans.push_back(Err("no replan".into()));
    let spec = spec("Submit", &[], &[]);
    let result = run_task(&spec, &mut io);
    assert!(matches!(result, TaskResult::Handback(_)), "{result:?}");
    assert_eq!(io.plan_requests.len(), 2);
    assert_eq!(io.plan_requests[1].reason, PlanReason::Stuck);
    assert!(io.plan_requests[1].detail.contains("120 s"), "{}", io.plan_requests[1].detail);
}

#[test]
fn step_runs_isolated_after_each_other_with_background_priority() {
    let plan = parse_plan_reply(r#"{"steps":[{"action":"type","id":1,"name":"Email","text":"a@b.com"},{"action":"type","id":2,"name":"Phone","text":"555"}],"completes":true}"#).unwrap();
    assert_eq!(plan.steps.len(), 2);
    let mut io = FakeIo::new(form_snapshot());
    let mut one = form_snapshot();
    one.items[0].value = "a@b.com".into();
    let mut two = one.clone();
    two.items[1].value = "555".into();
    io.actions.push_back(FakeAction::ok(Some(one)));
    io.actions.push_back(FakeAction::ok(Some(two)));
    io.plans.push_back(Ok(plan));
    let spec = spec("Fill both", &[], &[]);
    let result = run_task(&spec, &mut io);
    assert!(matches!(result, TaskResult::Done { .. }), "{result:?}");
    assert_eq!(io.act_counts, vec![1, 1], "the executor submits one validated step per acting-lock acquisition");
    assert_eq!(task_step_priority(), crate::act::ActingPriority::Background, "a quick user action runs next between steps");
}

#[test]
fn background_mode_steps_never_touch_real_input_or_hard_coded_names() {
    let source = concat!(include_str!("model.rs"), "
", include_str!("run.rs"), "
", include_str!("runtime.rs"));
    for forbidden in [
        concat!("mouse_", "click_pixels"),
        concat!("send_", "global_hotkey"),
        concat!("send_", "text_paced"),
        concat!("send_", "chord_native_windows"),
        concat!("send_", "mouse_native_windows"),
        concat!("mouse_", "drag_screen_checked"),
    ] {
        assert!(!source.contains(forbidden), "the executor must only act through the act seam: {forbidden}");
    }
    assert!(source.contains("crate::act::call_uncached_with_progress"), "executor acts through the existing act seam");
    assert!(source.contains("crate::act::Hands"), "executor uses the shared hands and single acting lock");
    assert!(source.contains("crate::act::ActingPriority::Background"));
}

#[test]
fn fact_values_and_unknown_data_parse() {
    assert_eq!(extract_fact_value("email", "- Fact #3: The user's email is a@b.com"), Some("a@b.com".into()));
    assert_eq!(extract_fact_value("email", "- Preference email: a@b.com"), Some("a@b.com".into()));
    assert_eq!(extract_fact_value("name", "The user's name is Jane Doe and email is j@x.com"), Some("Jane Doe".into()));
    assert_eq!(extract_fact_value("phone", "The user likes blue"), None);
    let fields = vec!["Phone".to_string(), "City".to_string()];
    let parsed = parse_data_answer(&fields, "phone: 555-1234\ncity: Kanpur");
    assert_eq!(parsed.get("phone").map(String::as_str), Some("555-1234"));
    assert_eq!(parsed.get("city").map(String::as_str), Some("Kanpur"));
    let json_answer = parse_data_answer(&fields, r#"{"phone":"555","city":"Kanpur"}"#);
    assert_eq!(json_answer.get("city").map(String::as_str), Some("Kanpur"));
    let one = parse_data_answer(&["Email".to_string()], "a@b.com");
    assert_eq!(one.get("email").map(String::as_str), Some("a@b.com"));
    assert!(sensitive_field("Password"));
    assert!(sensitive_field("Card number"));
    assert!(sensitive_field("CVV"));
    assert!(!sensitive_field("Email"));
}

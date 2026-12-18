//! Dry-run plans: phrase recognition, step previews, grounded point marks, and the pending plan a "go" runs.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use super::{describe, ItemSnapshot, Rect, Step};
use crate::behavior::Behavior;

static PENDING: Mutex<Option<PendingPlan>> = Mutex::new(None);
static PLAN_GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanStepView {
    pub text: String,
    pub risky: bool,
    pub note: Option<String>,
    pub rect: Option<Rect>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanView {
    pub steps: Vec<PlanStepView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanTarget {
    pub role: Option<String>,
    pub name: String,
    pub resolvable: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedStep {
    pub step: Step,
    pub target: Option<PlanTarget>,
    pub to_target: Option<PlanTarget>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PendingPlan {
    pub generation: u64,
    pub steps: Vec<PlannedStep>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlanPreview {
    pub view: PlanView,
    pub pending: PendingPlan,
}

fn normalized_phrase(text: &str) -> String {
    let lower = text.to_lowercase().replace(['’', '`'], "'");
    let expanded = lower
        .replace("you'd", "you would")
        .replace("you'll", "you will")
        .replace("what'd", "what would");
    let cleaned: String = expanded
        .chars()
        .map(|ch| if ch.is_alphanumeric() { ch } else { ' ' })
        .collect();
    let mut words: Vec<&str> = cleaned.split_whitespace().collect();
    while matches!(words.first(), Some(&w) if matches!(w, "hey" | "hi" | "charlie" | "please" | "just" | "can" | "could" | "would" | "will" | "you")) {
        words.remove(0);
    }
    words.join(" ")
}

/// Pure: whether the request asks for a dry run instead of acting.
pub(crate) fn is_dry_run_phrase(text: &str) -> bool {
    let phrase = normalized_phrase(text);
    if phrase.is_empty() {
        return false;
    }
    [
        "show me what you would do",
        "tell me what you would do",
        "show me what you will do",
        "show me the plan",
        "show me your plan",
        "show me a plan",
        "show the plan",
        "what is the plan",
        "what would you do",
        "dry run",
        "do a dry run",
        "a dry run",
        "plan it first",
        "plan first",
        "show me only",
        "preview it",
        "preview what you would do",
    ]
    .iter()
    .any(|pattern| phrase == *pattern || phrase.starts_with(&format!("{pattern} ")))
}

/// Pure: whether the user is telling Charlie to run the pending plan.
pub(crate) fn is_go_phrase(text: &str) -> bool {
    matches!(normalized_phrase(text).as_str(), "go" | "go ahead" | "run it" | "run the plan")
}

pub(crate) fn set_request(generation: u64, plan_only: bool) {
    if plan_only {
        PLAN_GENERATION.store(generation, Ordering::Release);
    } else if PLAN_GENERATION.load(Ordering::Acquire) == generation {
        PLAN_GENERATION.store(0, Ordering::Release);
    }
}

pub(crate) fn request_is_plan(generation: u64) -> bool {
    generation != 0 && PLAN_GENERATION.load(Ordering::Acquire) == generation
}

pub(crate) fn clear_request() {
    PLAN_GENERATION.store(0, Ordering::Release);
}

pub(crate) fn remember_pending(plan: PendingPlan) {
    *crate::lock_recovering(&PENDING) = Some(plan);
}

pub(crate) fn has_pending() -> bool {
    crate::lock_recovering(&PENDING).is_some()
}

pub(crate) fn take_pending() -> Option<PendingPlan> {
    crate::lock_recovering(&PENDING).take()
}

pub(crate) fn clear_pending() {
    crate::lock_recovering(&PENDING).take();
}

/// Pure: target rectangle already grounded in the current item list, if unique.
pub(crate) fn rect_from_items(step: &Step, items: &[ItemSnapshot]) -> Option<Rect> {
    if let Some(id) = step.id {
        return items.iter().find(|item| item.id == id).map(|item| item.rect);
    }
    let name = step.name.as_deref()?.trim();
    if name.is_empty() {
        return None;
    }
    let matches: Vec<&ItemSnapshot> = items
        .iter()
        .filter(|item| {
            item.name.trim().eq_ignore_ascii_case(name)
                && step.role.as_deref().is_none_or(|role| item.role.eq_ignore_ascii_case(role.trim()))
        })
        .collect();
    (matches.len() == 1).then(|| matches[0].rect)
}

fn uses_target(action: &str) -> bool {
    matches!(action, "click" | "double_click" | "right_click" | "type" | "scroll" | "drag")
}

fn plan_target_for(step: &Step, items: &[ItemSnapshot]) -> Option<PlanTarget> {
    if !uses_target(&step.action) {
        return None;
    }
    if let Some(id) = step.id {
        return Some(match items.iter().find(|item| item.id == id) {
            Some(item) => PlanTarget { role: Some(item.role.to_string()), name: item.name.clone(), resolvable: true },
            None => PlanTarget { role: None, name: format!("#{id}"), resolvable: false },
        });
    }
    step.name.as_deref().map(|name| PlanTarget {
        role: step.role.clone(),
        name: name.trim().to_string(),
        resolvable: true,
    })
}

fn plan_to_target_for(step: &Step, items: &[ItemSnapshot]) -> Option<PlanTarget> {
    if step.action != "drag" {
        return None;
    }
    let id = step.to_id?;
    Some(match items.iter().find(|item| item.id == id) {
        Some(item) => PlanTarget { role: Some(item.role.to_string()), name: item.name.clone(), resolvable: true },
        None => PlanTarget { role: None, name: format!("#{id}"), resolvable: false },
    })
}

fn plan_text(step: &Step, items: &[ItemSnapshot]) -> String {
    if step.name.is_none() && step.text.is_none() {
        if let Some(item) = step.id.and_then(|id| items.iter().find(|item| item.id == id)) {
            let verb = step.action.replace('_', " ");
            return format!("{} {}", verb[..1].to_uppercase() + &verb[1..], item.name);
        }
    }
    describe(step)
}

/// Pure: turns parsed act steps into the notch plan and the pending replayable plan.
pub(crate) fn build_plan(
    steps: &[Step],
    generation: u64,
    items: &[ItemSnapshot],
    resolve_rect: &dyn Fn(&Step, &[ItemSnapshot]) -> Option<Rect>,
    risky: &dyn Fn(&Step) -> bool,
) -> PlanPreview {
    let mut view_steps = Vec::with_capacity(steps.len());
    let mut planned = Vec::with_capacity(steps.len());
    for step in steps {
        let risky = risky(step);
        view_steps.push(PlanStepView {
            text: plan_text(step, items),
            risky,
            note: risky.then(|| "Asks you first".to_string()),
            rect: resolve_rect(step, items),
        });
        planned.push(PlannedStep {
            step: step.clone(),
            target: plan_target_for(step, items),
            to_target: plan_to_target_for(step, items),
        });
    }
    PlanPreview {
        view: PlanView { steps: view_steps },
        pending: PendingPlan { generation, steps: planned },
    }
}

pub(crate) fn report_for(view: &PlanView) -> String {
    let mut lines: Vec<String> = view
        .steps
        .iter()
        .map(|step| format!("Dry run, nothing touched: would {}.", step.text))
        .collect();
    lines.push("Plan shown on the notch; say go to run it or cancel.".into());
    lines.join("\n")
}

/// Builds, remembers, and emits the plan without any path that can touch the PC.
pub(crate) fn show_preview(
    steps: &[Step],
    generation: u64,
    items: &[ItemSnapshot],
    resolve_rect: &dyn Fn(&Step, &[ItemSnapshot]) -> Option<Rect>,
    risky: &dyn Fn(&Step) -> bool,
    mut emit: impl FnMut(super::Status),
) -> (PlanPreview, String) {
    let preview = build_plan(steps, generation, items, resolve_rect, risky);
    remember_pending(preview.pending.clone());
    emit(super::Status::Plan(preview.view.clone()));
    let report = report_for(&preview.view);
    (preview, report)
}

fn match_fresh(target: &PlanTarget, fresh: &[ItemSnapshot]) -> Result<usize, String> {
    if !target.resolvable {
        return Err(format!("target_lost: {} is no longer in the list; look again", target.name));
    }
    let matches: Vec<&ItemSnapshot> = fresh
        .iter()
        .filter(|item| {
            item.name.trim().eq_ignore_ascii_case(target.name.trim())
                && target.role.as_deref().is_none_or(|role| item.role.eq_ignore_ascii_case(role.trim()))
        })
        .collect();
    match matches.as_slice() {
        [item] => Ok(item.id),
        [] => Err(format!("target_lost: {} is no longer in the list; look again", target.name)),
        many => Err(format!(
            "ambiguous: {} items match {}; look again or use an id from the new list",
            many.len(),
            target.name
        )),
    }
}

fn remap_step(planned: &PlannedStep, fresh: &[ItemSnapshot]) -> Result<Step, String> {
    let mut step = planned.step.clone();
    if let Some(target) = &planned.target {
        step.id = Some(match_fresh(target, fresh)?);
        step.name = None;
        step.role = None;
        step.x = None;
        step.y = None;
    }
    if let Some(target) = &planned.to_target {
        step.to_id = Some(match_fresh(target, fresh)?);
        step.to_x = None;
        step.to_y = None;
    }
    Ok(step)
}

/// Pure: replays a pending plan only after a fresh list is read and every target is re-grounded against it.
pub(crate) fn execute_pending(
    plan: PendingPlan,
    resnapshot: impl FnOnce() -> Result<Vec<ItemSnapshot>, String>,
    run: impl FnOnce(&[Step]) -> Result<String, String>,
) -> Result<String, String> {
    let fresh = resnapshot()?;
    let steps = plan
        .steps
        .iter()
        .map(|planned| remap_step(planned, &fresh))
        .collect::<Result<Vec<_>, _>>()?;
    run(&steps)
}

/// Pure gate: settings dry-run on for either mode, or a dry-run phrase on this request.
pub(crate) fn plans_without_acting(behavior: &Behavior, generation: u64) -> bool {
    behavior.dry_run || behavior.mode == crate::behavior::ControlMode::DryRun || request_is_plan(generation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn item(id: usize, role: &'static str, name: &str, rect: Rect) -> ItemSnapshot {
        ItemSnapshot {
            id,
            source: "uia",
            role,
            name: name.into(),
            value: String::new(),
            rect,
        }
    }

    fn step(value: serde_json::Value) -> Step {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn dry_run_phrase_shows_plan_without_acting() {
        for phrase in ["just show me what you'd do", "show me what you'd do", "show me what you would do", "Charlie, show me the plan."] {
            assert!(is_dry_run_phrase(phrase), "{phrase}");
        }
        assert!(!is_dry_run_phrase("click Save"));
        assert!(!is_dry_run_phrase("what is on my screen?"));

        let steps = vec![
            step(json!({"action": "click", "id": 1})),
            step(json!({"action": "type", "id": 2, "text": "hello"})),
            step(json!({"action": "click", "name": "Pay now"})),
        ];
        let items = vec![
            item(1, "button", "Save", (10, 20, 90, 60)),
            item(2, "edit", "Message", (100, 20, 300, 60)),
        ];
        let mut emitted = Vec::new();
        let assessed = std::cell::Cell::new(0usize);
        let (preview, report) = show_preview(
            &steps,
            9,
            &items,
            &|step, items| rect_from_items(step, items),
            &|step| {
                assessed.set(assessed.get() + 1);
                step.name.as_deref() == Some("Pay now")
            },
            |status| emitted.push(status),
        );
        assert_eq!(assessed.get(), 3);
        assert_eq!(preview.view.steps.len(), 3);
        assert_eq!(preview.view.steps[0].text, "Click Save");
        assert_eq!(preview.view.steps[0].rect, Some((10, 20, 90, 60)));
        assert!(preview.view.steps[2].risky);
        assert_eq!(preview.view.steps[2].note.as_deref(), Some("Asks you first"));
        assert!(matches!(emitted.as_slice(), [super::super::Status::Plan(view)] if view.steps.len() == 3));
        assert!(report.contains("Dry run, nothing touched: would Click Save."), "{report}");
        assert!(!report.contains("Clicked"), "{report}");
        assert!(has_pending());
        clear_pending();

        set_request(11, true);
        assert!(plans_without_acting(&Behavior::default(), 11));
        assert!(!plans_without_acting(&Behavior::default(), 12));
        clear_request();
    }

    #[test]
    fn dry_run_go_resnapshots_first() {
        assert!(is_go_phrase("go"));
        assert!(is_go_phrase("Go."));
        assert!(!is_go_phrase("go on"));

        let steps = vec![step(json!({"action": "click", "id": 1}))];
        let old_items = vec![item(1, "button", "Save", (10, 20, 90, 60))];
        let preview = build_plan(
            &steps,
            5,
            &old_items,
            &|step, items| rect_from_items(step, items),
            &|_| false,
        );
        let fresh_items = vec![
            item(1, "button", "Other", (400, 400, 500, 440)),
            item(3, "button", "Save", (10, 20, 90, 60)),
        ];
        let events = std::cell::RefCell::new(Vec::new());
        let mut ran = Vec::new();
        let report = execute_pending(
            preview.pending,
            || {
                events.borrow_mut().push("snapshot");
                Ok(fresh_items.clone())
            },
            |steps| {
                events.borrow_mut().push("run");
                ran = steps.to_vec();
                Ok("done".into())
            },
        )
        .unwrap();
        assert_eq!(report, "done");
        assert_eq!(*events.borrow(), vec!["snapshot", "run"]);
        assert_eq!(ran[0].id, Some(3), "fresh snapshot id replaces the stale id");
        assert_eq!(ran[0].name, None);
    }
}

//! Background mode: grounds targets by snapshot id to a RuntimeId inside the target root window, then acts through UI Automation patterns without touching the user's mouse or keyboard.

use super::stops::{self, Front, Rect, Stop};
use super::typing::TypeMode;
use super::Step;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BgElement {
    pub role: String,
    pub name: String,
    pub value: String,
    pub runtime_id: Option<String>,
    pub rect: Rect,
    pub password: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SnapshotItem {
    pub id: usize,
    pub root: isize,
    pub role: String,
    pub name: String,
    pub runtime_id: Option<String>,
    pub rect: Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedTarget {
    pub root: isize,
    pub runtime_id: String,
    pub role: String,
    pub name: String,
    pub rect: Rect,
    pub password: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct TargetState {
    pub name: String,
    pub value: String,
    pub rect: Rect,
    pub selected: Option<bool>,
    pub toggled: Option<bool>,
    pub scroll_vertical: Option<f64>,
    pub scroll_horizontal: Option<f64>,
    pub focused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScrollAxis {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScrollAction {
    pub axis: ScrollAxis,
    pub large: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum BackgroundFailure {
    Stop { stop: Stop, at: Option<Rect> },
    Failed(String),
}

/// Injectable UI Automation seam used by Background mode so tests run without COM or real input.
pub(crate) trait Uia {
    fn read_root(&self, root: isize) -> Result<Vec<BgElement>, String>;
    fn front(&self, root: isize) -> Front;
    fn invoke_supported(&self, root: isize, runtime_id: &str) -> bool;
    fn invoke(&self, root: isize, runtime_id: &str) -> Result<String, String>;
    fn set_value(&self, root: isize, runtime_id: &str, text: &str) -> Result<(), String>;
    fn scroll_once(&self, root: isize, runtime_id: Option<&str>, action: ScrollAction) -> Result<String, String>;
    fn state(&self, root: isize, runtime_id: &str) -> Option<TargetState>;
}

fn resolved_from(element: &BgElement, root: isize) -> Result<ResolvedTarget, String> {
    let runtime_id = element
        .runtime_id
        .clone()
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| format!("{} \"{}\" cannot be targeted in the background; switch to Hands on.", element.role, element.name))?;
    Ok(ResolvedTarget {
        root,
        runtime_id,
        role: element.role.clone(),
        name: element.name.clone(),
        rect: element.rect,
        password: element.password,
    })
}

/// Re-reads an item's target root to confirm its RuntimeId is still there before resolving it.
fn resolve_snapshot_item(item: &SnapshotItem, uia: &dyn Uia) -> Result<ResolvedTarget, String> {
    let id = item.id;
    if item.root == 0 {
        return Err(format!("target_lost: element {id} has no target window; look again before acting"));
    }
    let fresh = uia
        .read_root(item.root)
        .map_err(|error| format!("target_lost: could not re-read the target window for element {id}: {error}"))?;
    let matches: Vec<&BgElement> = if let Some(runtime_id) = item.runtime_id.as_deref().filter(|id| !id.trim().is_empty()) {
        fresh.iter().filter(|element| element.runtime_id.as_deref() == Some(runtime_id)).collect()
    } else {
        fresh
            .iter()
            .filter(|element| element.role.eq_ignore_ascii_case(&item.role) && element.name.trim().eq_ignore_ascii_case(item.name.trim()))
            .collect()
    };
    match matches.as_slice() {
        [element] => resolved_from(element, item.root),
        [] => Err(format!("target_lost: element {id} \"{}\" is no longer on screen; look again before acting", item.name)),
        many => Err(format!(
            "ambiguous: {} elements match element {id} \"{}\" in the target window; look again before acting",
            many.len(),
            item.name
        )),
    }
}

/// Pure/injectable: resolves an act step's target against the fresh list of its target root window.
pub(crate) fn resolve_target(step: &Step, snapshot: &[SnapshotItem], foreground_root: isize, uia: &dyn Uia) -> Result<ResolvedTarget, String> {
    if let Some(id) = step.id {
        let item = snapshot
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| format!("target_lost: element {id} is not in the last list; look again before acting"))?;
        return resolve_snapshot_item(item, uia);
    }
    if let Some(name) = step.name.as_deref().map(str::trim).filter(|name| !name.is_empty()) {
        if !snapshot.is_empty() {
            let snapshot_matches: Vec<&SnapshotItem> = snapshot
                .iter()
                .filter(|item| {
                    item.name.trim().eq_ignore_ascii_case(name)
                        && step.role.as_deref().is_none_or(|role| item.role.eq_ignore_ascii_case(role.trim()))
                })
                .collect();
            return match snapshot_matches.as_slice() {
                [item] => resolve_snapshot_item(item, uia),
                [] => Err(format!(
                    "target_not_in_list: no element named \"{name}\" in the current list; look again or switch to Hands on"
                )),
                many => Err(format!(
                    "ambiguous: {} elements match \"{name}\" in the current list; look again or use an id",
                    many.len()
                )),
            };
        }
        if foreground_root == 0 {
            return Err("target_lost: there is no front window to target in the background; look again before acting".into());
        }
        let fresh = uia
            .read_root(foreground_root)
            .map_err(|error| format!("target_lost: could not re-read the front window: {error}"))?;
        let matches: Vec<&BgElement> = fresh
            .iter()
            .filter(|element| {
                element.name.trim().eq_ignore_ascii_case(name)
                    && step.role.as_deref().is_none_or(|role| element.role.eq_ignore_ascii_case(role.trim()))
            })
            .collect();
        return match matches.as_slice() {
            [element] => resolved_from(element, foreground_root),
            [] => Err(format!(
                "target_not_in_list: no element named \"{name}\" in the target window; look again or switch to Hands on"
            )),
            many => Err(format!(
                "ambiguous: {} elements match \"{name}\" in the target window; use an id or narrow with role",
                many.len()
            )),
        };
    }
    Err("Background mode needs an id or exact name for its target; switch to Hands on for pointer steps.".into())
}

pub(crate) fn resolve_scroll_target(step: &Step, snapshot: &[SnapshotItem], foreground_root: isize, uia: &dyn Uia) -> Result<Option<ResolvedTarget>, String> {
    if step.id.is_some() || step.name.is_some() {
        resolve_target(step, snapshot, foreground_root, uia).map(Some)
    } else {
        Ok(None)
    }
}

pub(crate) fn invoke_target(target: &ResolvedTarget, uia: &dyn Uia) -> Result<String, String> {
    uia.invoke(target.root, &target.runtime_id)
}

fn credential_field(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    [
        "password",
        "passcode",
        "passkey",
        "secret",
        "api key",
        "api token",
        "token",
        "card number",
        "cvv",
        "cvc",
        "security code",
        "recovery code",
        "credential",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

/// Pure: password or credential fields always hand control back for typing.
pub(crate) fn type_stop(target: &ResolvedTarget, front: &Front) -> Option<Stop> {
    if target.password || credential_field(&target.name) {
        return Some(Stop::Password);
    }
    stops::classify(front, "type", Some(&target.name))
}

pub(crate) fn set_value_target(step: &Step, target: &ResolvedTarget, uia: &dyn Uia) -> Result<String, BackgroundFailure> {
    let front = uia.front(target.root);
    if let Some(stop) = type_stop(target, &front) {
        let at = stops::target(&front, stop, "type", Some(&target.name)).or(Some(target.rect));
        return Err(BackgroundFailure::Stop { stop, at });
    }
    let text = step.text.as_deref().unwrap_or_default();
    let mode = TypeMode::of(step);
    let before = match mode {
        TypeMode::Replace => String::new(),
        TypeMode::Append => uia
            .state(target.root, &target.runtime_id)
            .ok_or_else(|| BackgroundFailure::Failed(format!("\"{}\" text could not be read to append; switch to Hands on.", target.name)))?
            .value,
    };
    let value = super::typing::target_value(mode, &before, text);
    uia.set_value(target.root, &target.runtime_id, &value).map_err(BackgroundFailure::Failed)?;
    let label = if target.name.trim().is_empty() { target.runtime_id.clone() } else { target.name.clone() };
    let line = format!("Typed {} characters into {label}.", text.chars().count());
    match uia.state(target.root, &target.runtime_id) {
        Some(after) if super::typing::readback_matches(&before, &after.value, text, mode) => Ok(line),
        Some(_) => Err(BackgroundFailure::Failed(format!("{line} The field did not read back with the exact text; check it before typing again."))),
        None => Err(BackgroundFailure::Failed(format!("{line} The field could not be read back; check it before typing again."))),
    }
}

/// Pure: scroll direction and amount become bounded ScrollPattern actions.
pub(crate) fn scroll_actions(direction: &str, amount: Option<u32>) -> Result<Vec<ScrollAction>, String> {
    let axis = match direction {
        "up" => ScrollAxis::Up,
        "down" => ScrollAxis::Down,
        "left" => ScrollAxis::Left,
        "right" => ScrollAxis::Right,
        _ => return Err("scroll needs direction up, down, left or right".into()),
    };
    let amount = amount.unwrap_or(5).clamp(1, 30);
    let large = amount > 3;
    let count = if large { 1 } else { amount as usize };
    Ok(vec![ScrollAction { axis, large }; count])
}

pub(crate) fn scroll_label(axis: ScrollAxis) -> &'static str {
    match axis {
        ScrollAxis::Up => "up",
        ScrollAxis::Down => "down",
        ScrollAxis::Left => "left",
        ScrollAxis::Right => "right",
    }
}

pub(crate) fn perform_scroll(
    uia: &dyn Uia,
    target: Option<&ResolvedTarget>,
    foreground_root: isize,
    actions: &[ScrollAction],
    stop: &dyn Fn() -> bool,
) -> Result<String, String> {
    let root = target.map_or(foreground_root, |target| target.root);
    if root == 0 {
        return Err("no window to scroll in the background; switch to Hands on.".into());
    }
    let runtime_id = target.map(|target| target.runtime_id.as_str());
    let mut line = String::new();
    for action in actions {
        if stop() {
            return Err("stopped".into());
        }
        line = uia.scroll_once(root, runtime_id, *action)?;
    }
    if line.is_empty() {
        let direction = actions.first().map_or("down", |action| scroll_label(action.axis));
        line = format!("Scrolled {direction}.");
    }
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    struct FakeUia {
        elements: Vec<BgElement>,
        front: Front,
        current_value: RefCell<String>,
        reads: RefCell<Vec<isize>>,
        fronts: RefCell<Vec<isize>>,
        invocations: RefCell<Vec<(isize, String)>>,
        set_values: RefCell<Vec<(isize, String, String)>>,
        scrolls: RefCell<Vec<(isize, Option<String>, ScrollAction)>>,
    }

    impl FakeUia {
        fn new(elements: Vec<BgElement>) -> Self {
            Self {
                elements,
                front: Front::default(),
                current_value: RefCell::new(String::new()),
                reads: RefCell::new(Vec::new()),
                fronts: RefCell::new(Vec::new()),
                invocations: RefCell::new(Vec::new()),
                set_values: RefCell::new(Vec::new()),
                scrolls: RefCell::new(Vec::new()),
            }
        }
    }

    impl Uia for FakeUia {
        fn read_root(&self, root: isize) -> Result<Vec<BgElement>, String> {
            self.reads.borrow_mut().push(root);
            Ok(self.elements.clone())
        }

        fn front(&self, root: isize) -> Front {
            self.fronts.borrow_mut().push(root);
            self.front.clone()
        }

        fn invoke_supported(&self, _root: isize, _runtime_id: &str) -> bool {
            true
        }

        fn invoke(&self, root: isize, runtime_id: &str) -> Result<String, String> {
            self.invocations.borrow_mut().push((root, runtime_id.to_string()));
            Ok(format!("Activated {runtime_id}."))
        }

        fn set_value(&self, root: isize, runtime_id: &str, text: &str) -> Result<(), String> {
            self.set_values.borrow_mut().push((root, runtime_id.to_string(), text.to_string()));
            *self.current_value.borrow_mut() = text.to_string();
            Ok(())
        }

        fn scroll_once(&self, root: isize, runtime_id: Option<&str>, action: ScrollAction) -> Result<String, String> {
            self.scrolls.borrow_mut().push((root, runtime_id.map(str::to_string), action));
            Ok(format!("Scrolled {}.", scroll_label(action.axis)))
        }

        fn state(&self, _root: isize, _runtime_id: &str) -> Option<TargetState> {
            Some(TargetState {
                value: self.current_value.borrow().clone(),
                ..Default::default()
            })
        }
    }

    fn bg(role: &str, name: &str, runtime_id: &str, rect: Rect) -> BgElement {
        BgElement {
            role: role.into(),
            name: name.into(),
            value: String::new(),
            runtime_id: Some(runtime_id.into()),
            rect,
            password: false,
        }
    }

    fn snapshot(id: usize, root: isize, role: &str, name: &str, runtime_id: &str, rect: Rect) -> SnapshotItem {
        SnapshotItem {
            id,
            root,
            role: role.into(),
            name: name.into(),
            runtime_id: Some(runtime_id.into()),
            rect,
        }
    }

    fn parse_step(value: serde_json::Value) -> Step {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn background_duplicate_names_refused() {
        let fake = FakeUia::new(vec![
            bg("button", "Save", "7,1", (10, 10, 90, 50)),
            bg("button", "Save", "7,2", (100, 10, 180, 50)),
        ]);
        let step = parse_step(json!({"action": "click", "name": "Save"}));
        let error = resolve_target(&step, &[], 7, &fake).unwrap_err();
        assert!(error.contains("ambiguous"), "{error}");
        assert_eq!(error.matches("ambiguous").count(), 1);
        assert!(error.contains("Save"), "{error}");
        assert!(fake.invocations.borrow().is_empty());
        assert_eq!(fake.reads.borrow().as_slice(), [7]);
    }

    #[test]
    fn background_uses_runtime_id() {
        let snapshot_items = vec![snapshot(1, 7, "button", "Save", "7,42", (10, 10, 90, 50))];
        let fake = FakeUia::new(vec![
            bg("button", "Save", "7,42", (10, 10, 90, 50)),
            bg("button", "Save", "7,99", (100, 10, 180, 50)),
        ]);
        let step = parse_step(json!({"action": "click", "id": 1, "name": "Save"}));
        let target = resolve_target(&step, &snapshot_items, 7, &fake).expect("runtime id target");
        assert_eq!(target.runtime_id, "7,42");
        assert_eq!(target.root, 7);
        let line = invoke_target(&target, &fake).expect("invoked");
        assert!(line.contains("7,42"), "{line}");
        assert_eq!(fake.invocations.borrow().as_slice(), [(7, "7,42".to_string())]);
        assert_eq!(fake.reads.borrow().as_slice(), [7], "only the target root window is read");
    }

    #[test]
    fn background_type_uses_value_pattern() {
        let snapshot_items = vec![snapshot(2, 7, "edit", "Message", "7,9", (100, 100, 300, 140))];
        let fake = FakeUia::new(vec![bg("edit", "Message", "7,9", (100, 100, 300, 140))]);
        *fake.current_value.borrow_mut() = "old answer".into();
        let step = parse_step(json!({"action": "type", "id": 2, "name": "Message", "text": "hello"}));
        let target = resolve_target(&step, &snapshot_items, 7, &fake).expect("edit target");
        let line = set_value_target(&step, &target, &fake).expect("typed");
        assert!(line.contains("Typed 5 characters"), "{line}");
        assert_eq!(fake.set_values.borrow().as_slice(), [(7, "7,9".to_string(), "hello".to_string())], "replace drops the old text");
        assert_eq!(fake.fronts.borrow().as_slice(), [7], "safety checks read the real target root window");
        assert!(fake.invocations.borrow().is_empty());
    }

    #[test]
    fn background_append_keeps_existing_text() {
        let snapshot_items = vec![snapshot(4, 7, "edit", "Message", "7,9", (100, 100, 300, 140))];
        let fake = FakeUia::new(vec![bg("edit", "Message", "7,9", (100, 100, 300, 140))]);
        *fake.current_value.borrow_mut() = "old".into();
        let step = parse_step(json!({"action": "type", "id": 4, "name": "Message", "text": " and new", "state": "append"}));
        let target = resolve_target(&step, &snapshot_items, 7, &fake).expect("edit target");
        let line = set_value_target(&step, &target, &fake).expect("appended");
        assert!(line.contains("Typed 8 characters"), "{line}");
        assert_eq!(fake.set_values.borrow().as_slice(), [(7, "7,9".to_string(), "old and new".to_string())]);
    }

    #[test]
    fn background_password_refused() {
        let mut element = bg("edit", "Password", "7,11", (50, 60, 250, 100));
        element.password = true;
        let snapshot_items = vec![snapshot(3, 7, "edit", "Password", "7,11", (50, 60, 250, 100))];
        let fake = FakeUia::new(vec![element]);
        let step = parse_step(json!({"action": "type", "id": 3, "name": "Password", "text": "hunter2"}));
        let target = resolve_target(&step, &snapshot_items, 7, &fake).expect("password target");
        let error = set_value_target(&step, &target, &fake).unwrap_err();
        match error {
            BackgroundFailure::Stop { stop, at } => {
                assert_eq!(stop, Stop::Password);
                assert_eq!(at, Some((50, 60, 250, 100)));
            }
            BackgroundFailure::Failed(message) => panic!("expected password refusal, got {message}"),
        }
        assert!(fake.set_values.borrow().is_empty(), "a password field is never filled");
        assert_eq!(fake.fronts.borrow().as_slice(), [7]);

        let named = ResolvedTarget {
            root: 7,
            runtime_id: "7,12".into(),
            role: "edit".into(),
            name: "Password".into(),
            rect: (0, 0, 10, 10),
            password: false,
        };
        assert_eq!(type_stop(&named, &Front::default()), Some(Stop::Password));
    }
}

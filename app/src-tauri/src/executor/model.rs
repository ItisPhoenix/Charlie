//! Pure task model and verification policy: spec parsing, observations, plans, data extraction,
//! screen-result verification and alternatives.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::act::typing::{readback_matches, TypeMode};
use crate::act::Step;

/// No progress for this long triggers the same escalation as being stuck.
pub(crate) const IDLE_GUARD_MS: u64 = 120_000;
/// The same observation+action without a change this many times is stuck.
pub(crate) const STUCK_REPEAT_LIMIT: u32 = 3;
/// Failed verifications on one sub-goal trigger the escalation ladder.
pub(crate) const VERIFY_FAIL_LIMIT: u32 = 3;
/// Most steps one brain plan may return.
pub(crate) const MAX_PLAN_STEPS: usize = 8;
pub(super) const MAX_STEPS_STORED: usize = 120;
const MAX_TEXT_CHARS: usize = 4000;
pub(super) const MAX_CHECKLIST_ITEMS: usize = 30;
pub(super) const MAX_CHECKLIST_CHARS: usize = 240;
const MAX_DATA_FIELDS: usize = 20;
const MAX_DATA_CHARS: usize = 120;

/// One long-task request: the goal, optional ordered sub-goals and optional form data field names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub(crate) struct TaskSpec {
    pub goal: String,
    #[serde(default)]
    pub checklist: Vec<String>,
    #[serde(default)]
    pub data_needed: Vec<String>,
}

impl TaskSpec {
    pub(crate) fn parse(args: &Value) -> Result<Self, String> {
        let object = args.as_object().ok_or_else(|| "task needs an object with goal.".to_string())?;
        let goal = object.get("goal").and_then(Value::as_str).map(str::trim).unwrap_or_default();
        if goal.is_empty() || goal.chars().count() > MAX_TEXT_CHARS || goal.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\t')) {
            return Err(format!("task needs goal of 1 to {MAX_TEXT_CHARS} characters."));
        }
        let checklist = optional_text_list(object.get("checklist"), "checklist", MAX_CHECKLIST_ITEMS, MAX_CHECKLIST_CHARS)?;
        let data_needed = optional_text_list(object.get("data_needed"), "data_needed", MAX_DATA_FIELDS, MAX_DATA_CHARS)?;
        Ok(Self { goal: goal.to_string(), checklist, data_needed })
    }

    pub(crate) fn effective_checklist(&self) -> Vec<String> {
        if self.checklist.is_empty() {
            vec![self.goal.clone()]
        } else {
            self.checklist.clone()
        }
    }
}

pub(super) fn optional_text_list(value: Option<&Value>, what: &str, max_items: usize, max_chars: usize) -> Result<Vec<String>, String> {
    let Some(value) = value.filter(|value| !value.is_null()) else { return Ok(Vec::new()) };
    let array = value.as_array().ok_or_else(|| format!("task {what} must be a list of text."))?;
    if array.len() > max_items {
        return Err(format!("task {what} has too many items (max {max_items})."));
    }
    let mut out: Vec<String> = Vec::new();
    for item in array {
        let text = item.as_str().map(str::trim).ok_or_else(|| format!("task {what} must be a list of text."))?;
        if text.is_empty() || text.chars().count() > max_chars || text.contains(['\n', '\r']) {
            return Err(format!("each task {what} item must be one line of 1 to {max_chars} characters."));
        }
        let lowered = text.to_ascii_lowercase();
        if !out.iter().any(|existing| existing.to_ascii_lowercase() == lowered) {
            out.push(text.to_string());
        }
    }
    Ok(out)
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as u64)
}

pub(super) fn one_line(text: &str, max: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        line
    } else {
        format!("{}…", line.chars().take(max.saturating_sub(1)).collect::<String>())
    }
}

fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        text.to_string()
    } else {
        format!("{}…", text.chars().take(max.saturating_sub(1)).collect::<String>())
    }
}

/// UIA state read for one target item, used by the executor's separate verification check.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ElementState {
    pub value: Option<String>,
    pub selected: Option<bool>,
    pub toggled: Option<bool>,
    pub focused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObservedItem {
    pub id: usize,
    pub source: String,
    pub role: String,
    pub name: String,
    pub value: String,
    pub rect: (i32, i32, i32, i32),
    pub state: Option<ElementState>,
}

impl ObservedItem {
    #[cfg(test)]
    pub(crate) fn new(id: usize, role: &str, name: &str, value: &str) -> Self {
        Self { id, source: "uia".into(), role: role.into(), name: name.into(), value: value.into(), rect: (0, 0, 10, 10), state: None }
    }

    pub(super) fn effective_value(&self) -> &str {
        self.state.as_ref().and_then(|state| state.value.as_deref()).unwrap_or(&self.value)
    }

    fn state_flag(&self, pick: impl Fn(&ElementState) -> Option<bool>) -> Option<bool> {
        self.state.as_ref().and_then(pick)
    }
}

/// A fresh screen reading: UIA controls plus local OCR and icon/ground boxes as pseudo-elements.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Observation {
    pub items: Vec<ObservedItem>,
    pub focused: String,
    pub focused_value: String,
    pub foreground: isize,
    pub window_title: String,
    pub generation: u64,
}

struct Fnv64(u64);

impl Fnv64 {
    fn new() -> Self {
        Self(0xcbf29ce484222325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }

    fn field(&mut self, text: &str) {
        self.write(text.as_bytes());
        self.write(&[0]);
    }
}

fn rounded_rect(rect: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
    (rect.0 / 8, rect.1 / 8, rect.2 / 8, rect.3 / 8)
}

impl Observation {
    /// Stable hash of the visible items, focus, window and foreground; ids are left out because they renumber.
    pub(crate) fn signature(&self) -> u64 {
        let mut hash = Fnv64::new();
        hash.field(&self.focused);
        hash.field(&self.focused_value);
        hash.field(&self.window_title);
        hash.field(&self.foreground.to_string());
        for item in &self.items {
            hash.field(&item.source);
            hash.field(&item.role);
            hash.field(&item.name);
            hash.field(item.effective_value());
            let rect = rounded_rect(item.rect);
            hash.field(&format!("{},{}", rect.0, rect.1));
            if let Some(state) = &item.state {
                hash.field(&format!("{:?}", state.selected));
                hash.field(&format!("{:?}", state.toggled));
                hash.field(&format!("{}", state.focused));
            }
        }
        hash.0
    }

    pub(crate) fn text_contains(&self, needle: &str) -> bool {
        let needle = needle.trim().to_lowercase();
        if needle.is_empty() {
            return false;
        }
        self.focused_value.to_lowercase().contains(&needle)
            || self.window_title.to_lowercase().contains(&needle)
            || self.items.iter().any(|item| {
                item.name.to_lowercase().contains(&needle)
                    || item.value.to_lowercase().contains(&needle)
                    || item.effective_value().to_lowercase().contains(&needle)
            })
    }

    fn matching_indices(&self, step: &Step) -> Vec<usize> {
        let name = step.name.as_deref().map(str::trim).filter(|name| !name.is_empty());
        let role_ok = |item: &ObservedItem| step.role.as_deref().is_none_or(|role| item.role.eq_ignore_ascii_case(role.trim()));
        if let Some(id) = step.id {
            if let Some(index) = self.items.iter().position(|item| item.id == id && role_ok(item) && name.is_none_or(|name| item.name.trim().eq_ignore_ascii_case(name))) {
                return vec![index];
            }
        }
        if let Some(name) = name {
            let exact: Vec<usize> = self
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| role_ok(item) && item.name.trim().eq_ignore_ascii_case(name))
                .map(|(index, _)| index)
                .collect();
            if !exact.is_empty() {
                return exact;
            }
            let wanted = name.to_lowercase();
            let partial: Vec<usize> = self
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| role_ok(item) && item.name.to_lowercase().contains(&wanted))
                .map(|(index, _)| index)
                .collect();
            if partial.len() == 1 {
                return partial;
            }
        }
        Vec::new()
    }

    pub(super) fn target_for_step(&self, step: &Step) -> Option<&ObservedItem> {
        let matches = self.matching_indices(step);
        matches.first().and_then(|index| self.items.get(*index))
    }

    pub(super) fn set_step_state(&mut self, step: &Step, state: ElementState) {
        let matches = self.matching_indices(step);
        for index in matches.into_iter().take(1) {
            if let Some(item) = self.items.get_mut(index) {
                item.state = Some(state.clone());
            }
        }
    }
}

/// One validated step from a brain plan, deterministic data fill, or a learned skill.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedStep {
    pub step: Step,
    /// The validated act-step JSON sent through the act seam.
    pub value: Value,
    pub expect: Option<String>,
    pub completes: bool,
    pub signature: String,
}

fn step_signature(value: &Value) -> String {
    crate::act::normalized_steps(&Value::Array(vec![value.clone()])).unwrap_or_else(|| value.to_string())
}

pub(super) fn planned_from_value(value: Value, expect: Option<String>, completes: bool) -> Result<PlannedStep, String> {
    let valid = crate::act::validate_step_values(std::slice::from_ref(&value))?;
    let first = valid.first().cloned().ok_or_else(|| "A step was empty.".to_string())?;
    let step: Step = serde_json::from_value(first).map_err(|error| format!("a step was malformed: {error}"))?;
    let signature = step_signature(&value);
    Ok(PlannedStep { step, value, expect, completes, signature })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct BrainPlan {
    pub steps: Vec<PlannedStep>,
    pub need_data: Vec<String>,
    pub needs_manual: bool,
    pub note: String,
}

fn json_slice(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    let text = trimmed.strip_prefix("```json").or_else(|| trimmed.strip_prefix("```")).unwrap_or(trimmed);
    let text = text.strip_suffix("```").unwrap_or(text).trim();
    if text.starts_with('{') || text.starts_with('[') {
        let end = text.rfind(if text.starts_with('{') { '}' } else { ']' })?;
        return text.get(..=end);
    }
    let start = text.find(['{', '['])?;
    let open = text.as_bytes()[start] as char;
    let close = if open == '{' { '}' } else { ']' };
    let end = text.rfind(close)?;
    text.get(start..=end)
}

/// Pure: parse a brain's JSON plan `{steps:[...], completes?, need_data?, needs_manual?}` into validated act steps.
pub(crate) fn parse_plan_reply(raw: &str) -> Result<BrainPlan, String> {
    let json_text = json_slice(raw).ok_or_else(|| "The brain did not return a JSON plan.".to_string())?;
    let value: Value = serde_json::from_str(json_text).map_err(|error| format!("The brain's plan was not valid JSON ({error})."))?;
    let (items, outer_completes, need_data, needs_manual, note) = if let Some(object) = value.as_object() {
        let items = object.get("steps").and_then(Value::as_array).cloned().unwrap_or_default();
        let completes = object.get("completes").and_then(Value::as_bool);
        let need_data = object
            .get("need_data")
            .and_then(Value::as_array)
            .map(|fields| fields.iter().filter_map(Value::as_str).map(str::trim).filter(|field| !field.is_empty()).map(str::to_string).take(MAX_DATA_FIELDS).collect())
            .unwrap_or_default();
        let manual = object.get("needs_manual").and_then(Value::as_bool).unwrap_or(false);
        let note = object.get("note").or_else(|| object.get("say")).and_then(Value::as_str).map(|text| one_line(text, 200)).unwrap_or_default();
        (items, completes, need_data, manual, note)
    } else if let Some(array) = value.as_array() {
        (array.clone(), None, Vec::new(), false, String::new())
    } else {
        return Err("The brain's plan was not an object or list of steps.".into());
    };
    let mut steps = Vec::new();
    let mut explicit_any = outer_completes.is_some();
    for item in items.iter().take(MAX_PLAN_STEPS) {
        let (mut step_value, expect, completes) = split_plan_item(item)?;
        if completes.is_some() {
            explicit_any = true;
        }
        if let Some(object) = step_value.as_object_mut() {
            object.remove("expect");
            object.remove("completes");
        }
        let planned = planned_from_value(step_value, expect, completes.unwrap_or(false))?;
        steps.push(planned);
    }
    if let Some(completes) = outer_completes {
        if let Some(last) = steps.last_mut() {
            last.completes = completes;
        }
    } else if !explicit_any {
        if let Some(last) = steps.last_mut() {
            last.completes = true;
        }
    }
    if steps.is_empty() && !needs_manual && need_data.is_empty() {
        return Err("The brain returned no steps.".into());
    }
    Ok(BrainPlan { steps, need_data, needs_manual, note })
}

fn split_plan_item(item: &Value) -> Result<(Value, Option<String>, Option<bool>), String> {
    let object = item.as_object().ok_or_else(|| "Each planned step must be an object.".to_string())?;
    let (step_value, outer) = if let Some(inner) = object.get("step") {
        (inner.clone(), Some(object))
    } else {
        (item.clone(), None)
    };
    let source = outer.unwrap_or(object);
    let expect = source
        .get("expect")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| text.chars().take(200).collect::<String>());
    let completes = source.get("completes").and_then(Value::as_bool);
    if !step_value.is_object() {
        return Err("Each planned step must be an act step object.".into());
    }
    Ok((step_value, expect, completes))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlanReason {
    Start,
    Unexpected,
    Stuck,
}

impl PlanReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Unexpected => "unexpected screen or failed check",
            Self::Stuck => "stuck after alternatives",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanItem {
    pub id: usize,
    pub role: String,
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanRequest {
    pub goal: String,
    pub checklist: Vec<(String, bool)>,
    pub current: usize,
    pub subgoal: String,
    pub reason: PlanReason,
    pub detail: String,
    pub items: Vec<PlanItem>,
    pub last_results: Vec<String>,
    pub alternatives: Vec<String>,
}

/// Pure: the compact planner context: goal, checklist state, current element list and the last 3 results.
pub(crate) fn plan_prompt_text(request: &PlanRequest) -> String {
    let mut out = String::new();
    out.push_str(&format!("Goal: {}\n", one_line(&request.goal, 400)));
    out.push_str("Checklist:\n");
    for (index, (text, done)) in request.checklist.iter().enumerate() {
        let mark = if *done { "x" } else { " " };
        let current = if index == request.current && !*done { " <- current sub-goal" } else { "" };
        out.push_str(&format!("- [{mark}] {}. {}{current}\n", index + 1, one_line(text, 200)));
    }
    out.push_str(&format!("Current sub-goal: {}\n", one_line(&request.subgoal, 200)));
    let detail = if request.detail.trim().is_empty() { String::new() } else { format!(" ({})", one_line(&request.detail, 160)) };
    out.push_str(&format!("Why planning now: {}{detail}\n", request.reason.as_str()));
    out.push_str("Current screen items (id, role, name, value):\n");
    for item in request.items.iter().take(60) {
        let name = clip(&item.name, 100);
        let value = clip(&item.value, 60);
        if value.is_empty() {
            out.push_str(&format!("[{}] {} \"{}\"\n", item.id, item.role, name));
        } else {
            out.push_str(&format!("[{}] {} \"{}\" = \"{}\"\n", item.id, item.role, name, value));
        }
    }
    if request.items.is_empty() {
        out.push_str("(no readable items; use only keyboard or local steps)\n");
    }
    if !request.last_results.is_empty() {
        out.push_str("Last results (newest last):\n");
        for result in request.last_results.iter().take(3) {
            out.push_str(&format!("- {}\n", one_line(result, 220)));
        }
    }
    if !request.alternatives.is_empty() {
        out.push_str(&format!("Alternatives already tried: {}\n", one_line(&request.alternatives.join("; "), 300)));
    }
    out.push_str(
        "Reply with one JSON object only: {\"steps\":[act step objects],\"completes\":true}. \
Use only ids and exact names from this list; never invent coordinates for named controls. \
Each step may carry \"expect\": \"text that should appear or read back\" for verification. \
\"completes\": true means the steps finish the current sub-goal. \
Add \"need_data\":[\"field\"] when form values are needed. Keep to 1 to 8 steps for the current sub-goal. \
If a password, card or CAPTCHA entry is needed, return {\"steps\":[],\"needs_manual\":true}.",
    );
    out
}

/// Data values already known or asked for, keyed by field text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TaskData {
    pub values: BTreeMap<String, String>,
    pub asked: BTreeSet<String>,
}

pub(super) fn field_key(field: &str) -> String {
    field.trim().to_ascii_lowercase()
}

/// Pure: fields that must never be filled automatically: passwords, cards and CAPTCHA-like secrets.
pub(crate) fn sensitive_field(field: &str) -> bool {
    let lower = field.trim().to_ascii_lowercase();
    let contains_word = |word: &str| lower.split(|c: char| !c.is_alphanumeric()).any(|token| token == word);
    [
        "password",
        "passcode",
        "passkey",
        "credential",
        "credentials",
        "captcha",
        "cvv",
        "cvc",
        "pin",
    ]
    .iter()
    .any(|word| contains_word(word))
        || ["card number", "credit card", "debit card", "card details", "card expiry", "expiration", "security code", "payment details", "recovery code", "api key", "secret key"]
            .iter()
            .any(|phrase| lower.contains(phrase))
}

/// Pure: pull the value of `field` out of one remembered fact/preference line.
pub(crate) fn extract_fact_value(field: &str, line: &str) -> Option<String> {
    let field = field.trim();
    if field.is_empty() {
        return None;
    }
    let lower = line.to_lowercase();
    let needle = field.to_lowercase();
    let bytes = lower.as_bytes();
    let mut search = 0usize;
    while let Some(found) = lower[search..].find(&needle) {
        let start = search + found;
        let end = start + needle.len();
        search = end;
        let previous_word = start > 0 && bytes.get(start - 1).is_some_and(|byte| byte.is_ascii_alphanumeric());
        let next_word = bytes.get(end).is_some_and(|byte| byte.is_ascii_alphanumeric());
        if previous_word || next_word {
            continue;
        }
        let rest = line[end..].trim_start_matches([' ', '\t', '\'', 's', '\'', '’']);
        let rest = rest.trim_start();
        let lower_rest = rest.to_ascii_lowercase();
        let value = if let Some(after) = lower_rest.strip_prefix("is ").or_else(|| lower_rest.strip_prefix("is:")).map(|_| rest.get(2..).unwrap_or(rest).trim_start()) {
            after
        } else if let Some(after) = lower_rest.strip_prefix("are ").map(|_| rest.get(3..).unwrap_or(rest).trim_start()) {
            after
        } else if let Some(after) = rest.strip_prefix(':').or_else(|| rest.strip_prefix('=')).or_else(|| rest.strip_prefix('-')) {
            after.trim_start()
        } else {
            continue;
        };
        let value = cut_value(value);
        if !value.is_empty() {
            return Some(value);
        }
    }
    None
}

fn cut_value(value: &str) -> String {
    let mut out = value.trim();
    if let Some((left, right)) = out.split_once(" and ") {
        if right.contains(" is ") || right.contains(':') || right.contains('=') {
            out = left;
        }
    }
    if let Some((left, right)) = out.split_once(". ") {
        if right.contains(" is ") || right.contains(':') {
            out = left;
        }
    }
    let trimmed = out.trim().trim_end_matches(['.', ',', ';', '!']).trim();
    let trimmed = trimmed.trim_matches(['"', '\'', '`']).trim();
    trimmed.chars().take(300).collect()
}

/// Pure: split the single user answer into field values (JSON object, `field: value` lines, or one value for one field).
pub(crate) fn parse_data_answer(fields: &[String], answer: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let answer = answer.trim();
    if answer.is_empty() || fields.is_empty() {
        return out;
    }
    if let Ok(Value::Object(object)) = serde_json::from_str::<Value>(answer) {
        for field in fields {
            let key = field_key(field);
            if let Some((_, value)) = object.iter().find(|(name, _)| field_key(name) == key) {
                let text = value.as_str().map(str::to_string).or_else(|| value.as_i64().map(|n| n.to_string()));
                if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
                    out.insert(key, text.trim().to_string());
                }
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    let lines: Vec<&str> = answer.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    for field in fields {
        let key = field_key(field);
        if let Some(value) = lines.iter().find_map(|line| extract_fact_value(field, line)) {
            if !value.is_empty() {
                out.insert(key, value);
            }
        }
    }
    if out.is_empty() && fields.len() == 1 && answer.chars().count() <= 500 && !answer.contains('\n') {
        out.insert(field_key(&fields[0]), answer.to_string());
    } else if out.is_empty() && lines.len() == fields.len() && lines.iter().all(|line| !line.contains(':') && !line.contains('=')) {
        for (field, line) in fields.iter().zip(lines.iter()) {
            out.insert(field_key(field), (*line).to_string());
        }
    }
    out
}

pub(super) fn build_question(goal: &str, fields: &[String]) -> String {
    format!("To continue \"{}\", please provide: {}.", one_line(goal, 80), fields.join(", "))
}

/// What one executed step reported from the act seam (never treated as verification by itself).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct StepReport {
    pub report: String,
    pub failed: bool,
    pub cancelled: bool,
    pub hard_stop: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VerifyResult {
    pub verified: bool,
    pub evidence: String,
}

impl VerifyResult {
    fn ok(evidence: &str) -> Self {
        Self { verified: true, evidence: evidence.to_string() }
    }

    pub(super) fn failed(evidence: &str) -> Self {
        Self { verified: false, evidence: evidence.to_string() }
    }
}

fn target_value(obs: &Observation, step: &Step) -> String {
    obs.target_for_step(step).map(|item| item.effective_value().to_string()).unwrap_or_default()
}

/// Pure: a separate screen check reading the result (value read-back, element state, text present).
/// The executor's own step report never counts on its own; a local tool result is used only for assist/system steps.
pub(crate) fn verify_step_effect(step: &Step, expect: Option<&str>, before: &Observation, after: &Observation, report: &StepReport) -> VerifyResult {
    if report.cancelled {
        return VerifyResult::failed("stopped");
    }
    let expect_present = expect.map(str::trim).filter(|text| !text.is_empty()).is_some_and(|text| after.text_contains(text));
    match step.action.as_str() {
        "type" => {
            let typed = step.text.as_deref().unwrap_or_default();
            if typed.is_empty() {
                return VerifyResult::failed("no_text");
            }
            let mode = TypeMode::of(step);
            let before_value = target_value(before, step);
            let after_value = target_value(after, step);
            if readback_matches(&before_value, &after_value, typed, mode) || after_value == typed {
                return VerifyResult::ok("value_read_back");
            }
            if readback_matches(&before.focused_value, &after.focused_value, typed, mode) {
                return VerifyResult::ok("value_read_back");
            }
            if expect_present {
                return VerifyResult::ok("text_present");
            }
            if typed.chars().count() >= 2 && after.text_contains(typed) {
                return VerifyResult::ok("text_present");
            }
            VerifyResult::failed("no_read_back")
        }
        "click" | "double_click" | "right_click" => {
            if expect_present {
                return VerifyResult::ok("text_present");
            }
            if report.failed {
                return VerifyResult::failed("action_failed");
            }
            let before_item = before.target_for_step(step);
            let after_item = after.target_for_step(step);
            let state_changed = match (before_item, after_item) {
                (Some(old), Some(new)) => {
                    old.effective_value() != new.effective_value()
                        || old.name != new.name
                        || old.rect != new.rect
                        || old.state_flag(|state| state.selected) != new.state_flag(|state| state.selected)
                        || old.state_flag(|state| state.toggled) != new.state_flag(|state| state.toggled)
                        || old.state_flag(|state| Some(state.focused)) != new.state_flag(|state| Some(state.focused))
                }
                (Some(_), None) | (None, Some(_)) => true,
                (None, None) => false,
            };
            if state_changed {
                return VerifyResult::ok("element_state");
            }
            if before.signature() != after.signature() {
                return VerifyResult::ok("screen_changed");
            }
            VerifyResult::failed("no_change")
        }
        "wait" => {
            if expect_present {
                return VerifyResult::ok("text_present");
            }
            if step.state.as_deref() == Some("appear") {
                if step.text.as_deref().is_some_and(|text| after.text_contains(text)) {
                    return VerifyResult::ok("text_present");
                }
                return VerifyResult::failed("text_absent");
            }
            if step.state.as_deref() == Some("disappear") {
                if step.text.as_deref().is_some_and(|text| !after.text_contains(text)) {
                    return VerifyResult::ok("text_absent");
                }
                return VerifyResult::failed("text_present");
            }
            if step.state.is_none() && step.color.is_none() && step.tolerance.is_none() {
                return if report.failed { VerifyResult::failed("wait_failed") } else { VerifyResult::ok("waited") };
            }
            if before.signature() != after.signature() {
                return VerifyResult::ok("screen_changed");
            }
            if report.failed {
                VerifyResult::failed("condition_not_met")
            } else {
                VerifyResult::ok("condition")
            }
        }
        "assist" | "system" | "repeat" | "track" | "learn" => {
            if report.failed {
                VerifyResult::failed("tool_failed")
            } else {
                VerifyResult::ok(if step.action == "assist" || step.action == "system" { "tool_result" } else { "local_result" })
            }
        }
        "look" | "photo" => VerifyResult::ok("observed"),
        _ => {
            if expect_present {
                return VerifyResult::ok("text_present");
            }
            if report.failed {
                return VerifyResult::failed("action_failed");
            }
            if before.signature() != after.signature() {
                return VerifyResult::ok("screen_changed");
            }
            VerifyResult::failed("no_change")
        }
    }
}

pub(super) fn report_looks_failed(report: &str) -> bool {
    let lower = report.trim().to_ascii_lowercase();
    lower.is_empty()
        || lower.starts_with("not done")
        || lower.starts_with("stopped")
        || lower.contains("was not done")
        || lower.contains("is blocked")
        || lower.contains("needs the owner")
        || lower.contains("timed out")
        || lower.contains("your turn")
        || lower.contains("\"ok\":false")
        || lower.contains("not found")
        || lower.contains("could not")
        || lower.contains("unknown system op")
        || lower.contains("unknown action")
        || lower.contains(" is required")
        || lower.lines().any(|line| line.starts_with("step ") && line.contains("failed"))
}

pub(super) fn report_is_hard_stop(report: &str) -> bool {
    let lower = report.to_lowercase();
    [
        "your turn",
        "that's a password field",
        "human check",
        "captcha",
        "administrator",
        "payment",
        "is blocked",
        "needs the owner",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub(super) fn describe_step(step: &Step) -> String {
    crate::act::describe(step)
}

/// Pure: the deterministic form-fill step from known data and the current observation, if one is ready.
pub(crate) fn deterministic_data_step(spec: &TaskSpec, subgoal: &str, data: &TaskData, observation: &Observation) -> Option<PlannedStep> {
    let subgoal_lower = subgoal.to_lowercase();
    for field in &spec.data_needed {
        if sensitive_field(field) {
            continue;
        }
        let Some(stored) = data.values.get(&field_key(field)) else { continue };
        let value = stored.trim().to_string();
        if value.is_empty() {
            continue;
        }
        let field_lower = field.to_lowercase();
        let Some(item) = observation.items.iter().find(|item| {
            matches!(item.role.as_str(), "edit" | "combobox" | "document")
                && item.name.trim().to_lowercase().contains(&field_lower)
                && item.effective_value().trim() != value
        }) else {
            continue;
        };
        let raw = json!({
            "action": "type",
            "id": item.id,
            "name": item.name,
            "text": value,
        });
        let completes = subgoal_lower.contains(&field_lower);
        let planned = planned_from_value(raw, Some(value), completes).ok()?;
        return Some(planned);
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AlternativeKind {
    Keyboard,
    OtherElement,
    System,
}

impl AlternativeKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Keyboard => "keyboard path",
            Self::OtherElement => "other element or operation",
            Self::System => "system op",
        }
    }
}

/// Pure: alternatives tried in order before one brain re-plan.
pub(crate) fn alternative_planned_steps(kind: AlternativeKind, original: &PlannedStep, observation: &Observation) -> Vec<PlannedStep> {
    let step = &original.step;
    let mut out = Vec::new();
    match kind {
        AlternativeKind::Keyboard => {
            if let Some(name) = step.name.as_deref() {
                let snapshots: Vec<crate::act::ItemSnapshot> = observation
                    .items
                    .iter()
                    .map(|item| crate::act::ItemSnapshot {
                        id: item.id,
                        source: match item.source.as_str() {
                            "ocr" => "ocr",
                            "icon" => "icon",
                            "ground" => "ground",
                            _ => "uia",
                        },
                        role: match item.role.as_str() {
                            "button" => "button",
                            "edit" => "edit",
                            "link" => "link",
                            "checkbox" => "checkbox",
                            "tab" => "tab",
                            "listitem" => "listitem",
                            "menuitem" => "menuitem",
                            "combobox" => "combobox",
                            "radio" => "radio",
                            "text" => "text",
                            "document" => "document",
                            "image" => "image",
                            "group" => "group",
                            _ => "item",
                        },
                        name: item.name.clone(),
                        value: item.effective_value().to_string(),
                        rect: item.rect,
                    })
                    .collect();
                if let Some(route) = crate::act::desktop::keyboard_route(name, &snapshots) {
                    let raw = json!({ "action": "key", "keys": route.keys });
                    if let Ok(planned) = planned_from_value(raw, original.expect.clone(), original.completes) {
                        out.push(planned);
                    }
                }
            }
        }
        AlternativeKind::OtherElement => {
            let name = step.name.clone().or_else(|| step.id.and_then(|id| observation.items.iter().find(|item| item.id == id).map(|item| item.name.clone())));
            if matches!(step.action.as_str(), "click" | "double_click" | "right_click") {
                if let Some(name) = name.filter(|name| !name.trim().is_empty()) {
                    if let Some(other) = observation.items.iter().find(|item| item.name.trim().eq_ignore_ascii_case(name.trim()) && Some(item.id) != step.id) {
                        let raw = json!({ "action": step.action, "id": other.id, "name": other.name });
                        if let Ok(planned) = planned_from_value(raw, original.expect.clone(), original.completes) {
                            out.push(planned);
                        }
                    }
                    let other_action = match step.action.as_str() {
                        "click" => Some("double_click"),
                        "double_click" => Some("click"),
                        _ => None,
                    };
                    if let (Some(action), Some(item)) = (other_action, observation.items.iter().find(|item| item.name.trim().eq_ignore_ascii_case(name.trim()))) {
                        let raw = json!({ "action": action, "id": item.id, "name": item.name });
                        if let Ok(planned) = planned_from_value(raw, original.expect.clone(), original.completes) {
                            if !out.iter().any(|existing| existing.value == planned.value) {
                                out.push(planned);
                            }
                        }
                    }
                }
            } else if step.action == "type" {
                if let Some(item) = observation.target_for_step(step) {
                    let mut raw = json!({ "action": "type", "name": item.name, "text": step.text.clone().unwrap_or_default() });
                    if step.id.is_none() {
                        raw["id"] = json!(item.id);
                    }
                    if step.state.as_deref() == Some("append") {
                        // Retry as replace.
                    } else {
                        raw["state"] = json!("append");
                    }
                    if let Ok(planned) = planned_from_value(raw, original.expect.clone(), original.completes) {
                        if planned.signature != original.signature {
                            out.push(planned);
                        }
                    }
                }
            } else if step.action == "scroll" {
                let opposite = match step.direction.as_deref() {
                    Some("up") => "down",
                    Some("down") => "up",
                    Some("left") => "right",
                    Some("right") => "left",
                    _ => "",
                };
                if !opposite.is_empty() {
                    let mut raw = json!({ "action": "scroll", "direction": opposite });
                    if let Some(amount) = step.amount {
                        raw["amount"] = json!(amount);
                    }
                    if let Some(name) = &step.name {
                        raw["name"] = json!(name);
                    }
                    if let Some(id) = step.id {
                        raw["id"] = json!(id);
                    }
                    if let Ok(planned) = planned_from_value(raw, original.expect.clone(), original.completes) {
                        out.push(planned);
                    }
                }
            } else if step.action == "key" && !step.keys.is_empty() {
                let raw = json!({ "action": "press", "keys": step.keys });
                if let Ok(planned) = planned_from_value(raw, original.expect.clone(), original.completes) {
                    out.push(planned);
                }
            }
        }
        AlternativeKind::System => {
            if step.action == "type" && step.text.as_deref().is_some_and(|text| !text.trim().is_empty()) {
                let text = step.text.clone().unwrap_or_default();
                let write = json!({ "action": "system", "args": { "op": "clipboard_write", "text": text } });
                if let Ok(planned) = planned_from_value(write, None, false) {
                    out.push(planned);
                }
                let expect = original.expect.clone().or_else(|| Some(text.clone()));
                let paste = json!({ "action": "key", "keys": ["ctrl", "v"] });
                if let Ok(planned) = planned_from_value(paste, expect, original.completes) {
                    out.push(planned);
                }
            } else if matches!(step.action.as_str(), "open" | "focus") {
                let label = step
                    .app
                    .clone()
                    .or_else(|| step.window.clone())
                    .or_else(|| step.name.clone())
                    .filter(|label| !label.trim().is_empty());
                if let Some(label) = label {
                    let action = if step.action == "open" { "open" } else { "focus" };
                    let raw = json!({ "action": "system", "args": { "op": "app", "action": action, "app": label } });
                    let expect = original.expect.clone().or_else(|| Some(label.clone()));
                    if let Ok(planned) = planned_from_value(raw, expect, original.completes) {
                        out.push(planned);
                    }
                }
            }
        }
    }
    out
}

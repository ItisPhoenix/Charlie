//! Local decision judge: deterministic heuristics, then the optional Laya local
//! reranker, then the configured text brain as an OpenAI-compatible judge.
//!
//! Rules always decide risk first; judge output can raise risk but never lower
//! it and never add an action. Every decision is logged as numbers, the question
//! kind, the backend and timings, with no goals, typed text or screenshots.
#![allow(dead_code)]

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::behavior::Behavior;
use crate::confirm::ConfirmKind;
use crate::fast_lane::Candidate as FastCandidate;

use super::{BrainKind, BrainSettings, Provider};

pub(crate) const BACKEND_HEURISTICS: &str = "heuristics";
pub(crate) const BACKEND_LAYA: &str = "laya";
const MAX_JUDGE_CANDIDATES: usize = 8;
const MAX_JUDGE_TOKENS: u32 = 512;
const JUDGE_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const JUDGE_LOG_FILE: &str = "judge.jsonl";
const ADDRESSED_CONFIDENCE: f32 = 0.7;
const RISK_KINDS: [&str; 11] = ["none", "send", "delete", "pay", "shell", "credential", "close_quit", "password", "captcha", "elevated", "payment"];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct JudgeThresholds {
    pub click_top: f32,
    pub click_margin: f32,
    pub absent: f32,
    pub done: f32,
}

fn threshold(value: f32, default: f32) -> f32 {
    if value.is_finite() && (0.0..=1.0).contains(&value) {
        value
    } else {
        default
    }
}

impl JudgeThresholds {
    pub(crate) fn from_behavior(behavior: &Behavior) -> Self {
        Self {
            click_top: threshold(behavior.judge_click_top, 0.85),
            click_margin: threshold(behavior.judge_click_margin, 0.05),
            absent: threshold(behavior.judge_absent, 0.5),
            done: threshold(behavior.judge_done, 0.8),
        }
    }
}

impl Default for JudgeThresholds {
    fn default() -> Self {
        Self { click_top: 0.85, click_margin: 0.05, absent: 0.5, done: 0.8 }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Candidate {
    pub id: usize,
    pub role: String,
    pub name: String,
    pub value: String,
    pub rect: (i32, i32, i32, i32),
}

impl Candidate {
    pub(crate) fn new(id: usize, role: &str, name: &str, value: &str, rect: (i32, i32, i32, i32)) -> Self {
        Self { id, role: role.to_string(), name: name.to_string(), value: value.to_string(), rect }
    }

    pub(crate) fn from_fast_lane(id: usize, candidate: &FastCandidate) -> Self {
        Self { id, role: candidate.role.clone(), name: candidate.name.clone(), value: candidate.value.clone(), rect: candidate.rect }
    }
}

fn to_fast_lane(candidate: &Candidate) -> FastCandidate {
    FastCandidate {
        source: crate::fast_lane::CandidateSource::Uia,
        role: candidate.role.clone(),
        name: candidate.name.clone(),
        value: candidate.value.clone(),
        rect: candidate.rect,
        score: 0.0,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PickResult {
    pub id: Option<usize>,
    pub scores: Vec<f32>,
    pub absent: f32,
    pub confidence: f32,
}

/// Which part of the strict gate a pick failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickGate {
    Missing,
    Invalid,
    Absent,
    Top,
    Margin,
}

/// Only a pick above the gate may act; everything else looks again or asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PickDecision {
    Act(usize),
    LookAgain { gate: PickGate },
}

impl PickResult {
    pub(crate) fn empty(count: usize) -> Self {
        Self { id: None, scores: vec![0.0; count], absent: 1.0, confidence: 0.0 }
    }

    pub(crate) fn below_gate(&self, thresholds: JudgeThresholds) -> Option<PickGate> {
        let Some(_) = self.id else {
            return Some(PickGate::Missing);
        };
        if !self.confidence.is_finite() || !self.absent.is_finite() {
            return Some(PickGate::Invalid);
        }
        let click_top = threshold(thresholds.click_top, 0.85);
        let click_margin = threshold(thresholds.click_margin, 0.05);
        let absent_limit = threshold(thresholds.absent, 0.5);
        let score_top = self.scores.iter().copied().filter(|score| score.is_finite()).fold(f32::NEG_INFINITY, f32::max);
        let top = if score_top == f32::NEG_INFINITY { self.confidence } else { score_top };
        if self.absent >= absent_limit {
            return Some(PickGate::Absent);
        }
        if top < click_top {
            return Some(PickGate::Top);
        }
        let mut ordered: Vec<f32> = self.scores.iter().copied().filter(|score| score.is_finite()).collect();
        ordered.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
        let runner_up = ordered.get(1).copied().unwrap_or(0.0).max(self.absent.clamp(0.0, 1.0));
        if top - runner_up < click_margin {
            return Some(PickGate::Margin);
        }
        None
    }

    pub(crate) fn confident(&self, thresholds: JudgeThresholds) -> bool {
        self.below_gate(thresholds).is_none()
    }

    pub(crate) fn decision(&self, thresholds: JudgeThresholds) -> PickDecision {
        match self.below_gate(thresholds) {
            None => PickDecision::Act(self.id.unwrap_or_default()),
            Some(gate) => PickDecision::LookAgain { gate },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AbsentResult {
    pub absent: bool,
    pub confidence: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Risk {
    pub kind: String,
    pub score: f32,
}

impl Risk {
    pub(crate) fn none() -> Self {
        Self { kind: "none".into(), score: 0.0 }
    }
}

impl Default for Risk {
    fn default() -> Self {
        Self::none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DoneResult {
    pub done: bool,
    pub confidence: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AddressedResult {
    pub addressed: bool,
    pub confidence: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ControlInfo {
    pub role: String,
    pub name: String,
    pub value: String,
    pub rect: (i32, i32, i32, i32),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct WindowInfo {
    pub title: String,
    pub process: String,
    pub class: String,
    pub elevated: bool,
    pub controls: Vec<ControlInfo>,
    pub text: Option<String>,
    pub keys: Vec<String>,
}

impl WindowInfo {
    pub(crate) fn from_front(front: &crate::act::stops::Front, text: Option<String>, keys: Vec<String>) -> Self {
        Self {
            title: front.title.clone(),
            process: front.process.clone(),
            class: front.class.clone(),
            elevated: front.elevated,
            controls: front
                .controls
                .iter()
                .map(|control| ControlInfo { role: control.role.to_string(), name: control.name.clone(), value: control.value.clone(), rect: control.rect })
                .collect(),
            text,
            keys,
        }
    }

    fn to_stops_front(&self) -> crate::act::stops::Front {
        crate::act::stops::Front {
            process: self.process.clone(),
            class: self.class.clone(),
            title: self.title.clone(),
            controls: self
                .controls
                .iter()
                .map(|control| crate::act::stops::Control {
                    role: static_role(&control.role),
                    name: control.name.clone(),
                    value: control.value.clone(),
                    rect: control.rect,
                })
                .collect(),
            window: None,
            elevated: self.elevated,
        }
    }
}

fn static_role(role: &str) -> &'static str {
    match role.to_ascii_lowercase().as_str() {
        "button" => "button",
        "checkbox" => "checkbox",
        "combobox" => "combobox",
        "edit" => "edit",
        "link" => "link",
        "listitem" => "listitem",
        "menuitem" => "menuitem",
        "radio" => "radio",
        "slider" => "slider",
        "tab" => "tab",
        "treeitem" => "treeitem",
        "item" => "item",
        "splitbutton" => "splitbutton",
        "text" => "text",
        "image" => "image",
        "document" => "document",
        "group" => "group",
        _ => "text",
    }
}

fn finite_clamp01(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn normalize_risk_kind(kind: &str) -> String {
    let lower = kind.trim().to_ascii_lowercase().replace('-', "_");
    let mapped = match lower.as_str() {
        "" | "none" | "safe" | "ok" => "none",
        "send_message" | "send_now" | "message" | "send" => "send",
        "delete_forever" | "delete" | "erase" => "delete",
        "pay" | "pay_now" | "buy" | "purchase" | "checkout" => "pay",
        "payment" => "payment",
        "command" | "terminal" | "shell" => "shell",
        "password" => "password",
        "captcha" => "captcha",
        "elevated" => "elevated",
        "credential" | "credentials" => "credential",
        "close_quit" => "close_quit",
        _ => "none",
    };
    mapped.to_string()
}

fn sanitize_risk(risk: Risk) -> Risk {
    let kind = normalize_risk_kind(&risk.kind);
    let score = if kind == "none" { 0.0 } else { finite_clamp01(risk.score) };
    Risk { kind, score }
}

fn risk_severity(kind: &str) -> u8 {
    match kind {
        "none" => 0,
        "send" | "delete" | "shell" => 1,
        "pay" => 2,
        "payment" => 3,
        "credential" | "close_quit" | "password" | "captcha" | "elevated" => 3,
        _ => 0,
    }
}

fn stop_kind(stop: crate::act::stops::Stop) -> &'static str {
    use crate::act::stops::Stop;
    match stop {
        Stop::Password => "password",
        Stop::Captcha => "captcha",
        Stop::Payment => "payment",
        Stop::Elevated => "elevated",
    }
}

fn confirm_kind(kind: ConfirmKind) -> &'static str {
    match kind {
        ConfirmKind::Send => "send",
        ConfirmKind::Delete => "delete",
        ConfirmKind::Pay => "pay",
        ConfirmKind::Shell => "shell",
        ConfirmKind::Credential => "credential",
        ConfirmKind::CloseQuit => "close_quit",
    }
}

pub(crate) fn risk_from_rules(hard: Option<crate::act::stops::Stop>, confirm_kind_value: Option<ConfirmKind>) -> Risk {
    if let Some(stop) = hard {
        return Risk { kind: stop_kind(stop).into(), score: 1.0 };
    }
    if let Some(kind) = confirm_kind_value {
        return Risk { kind: confirm_kind(kind).into(), score: 0.75 };
    }
    Risk::none()
}

/// Rules decide risk first; the judge can only raise it and never lower it.
pub(crate) fn decide_risk(rules: Risk, judge_risk: Option<Risk>) -> Risk {
    let rules = sanitize_risk(rules);
    let Some(judge) = judge_risk.map(sanitize_risk) else { return rules };
    if judge.kind == "none" {
        return rules;
    }
    if rules.kind == "none" {
        return judge;
    }
    if risk_severity(&judge.kind) > risk_severity(&rules.kind) && judge.score > rules.score {
        return judge;
    }
    Risk { kind: rules.kind, score: rules.score.max(judge.score) }
}

pub(crate) fn confirm_kind_for_risk(kind: &str) -> Option<ConfirmKind> {
    match normalize_risk_kind(kind).as_str() {
        "send" => Some(ConfirmKind::Send),
        "delete" => Some(ConfirmKind::Delete),
        "pay" | "payment" => Some(ConfirmKind::Pay),
        "shell" => Some(ConfirmKind::Shell),
        "credential" | "password" | "captcha" | "elevated" => Some(ConfirmKind::Credential),
        "close_quit" => Some(ConfirmKind::CloseQuit),
        _ => None,
    }
}

pub(crate) fn rules_risk(action: &str, element: Option<&str>, window: &WindowInfo) -> Risk {
    let front = window.to_stops_front();
    let hard = crate::act::stops::classify(&front, action, element);
    let kind = crate::confirm::classify(action, element, window.text.as_deref(), &window.keys, &window.title, &window.process);
    risk_from_rules(hard, kind)
}

fn interactive_role(role: &str) -> bool {
    matches!(
        role.to_ascii_lowercase().as_str(),
        "button" | "link" | "menuitem" | "tab" | "listitem" | "splitbutton" | "checkbox" | "radio" | "combobox" | "edit" | "slider" | "treeitem"
    )
}

fn heuristic_score(goal: &str, candidate: &Candidate) -> f32 {
    let name = crate::fast_lane::score_text(goal, &candidate.name);
    let value = crate::fast_lane::score_text(goal, &candidate.value);
    let base = name.max(value).clamp(0.0, 1.0);
    if base <= 0.0 {
        return 0.0;
    }
    let role_bonus = if interactive_role(&candidate.role) { 0.01 } else { 0.0 };
    let geometry = if candidate.rect.2 > candidate.rect.0 && candidate.rect.3 > candidate.rect.1 { 0.002 } else { -0.05 };
    let boosted = base + role_bonus + geometry;
    // Keep fuzzy matches strictly under the fast-lane gate even with role and geometry bonuses.
    if base < crate::fast_lane::AUTO_CLICK_THRESHOLD {
        boosted.min(0.84)
    } else {
        boosted.clamp(0.0, 1.0)
    }
}

fn heuristic_pick(goal: &str, candidates: &[Candidate]) -> PickResult {
    let scores: Vec<f32> = candidates.iter().map(|candidate| heuristic_score(goal, candidate)).collect();
    let best = scores
        .iter()
        .enumerate()
        .max_by(|(left_index, left), (right_index, right)| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal).then_with(|| right_index.cmp(left_index)))
        .map(|(index, score)| (index, *score));
    let (id, confidence) = match best {
        Some((index, score)) if score > 0.0 && score.is_finite() => (Some(candidates[index].id), score),
        _ => (None, 0.0),
    };
    let absent = if candidates.is_empty() { 1.0 } else { (1.0 - confidence).clamp(0.0, 1.0) };
    PickResult { id, scores, absent, confidence }
}

fn top_candidates(goal: &str, candidates: &[Candidate], limit: usize) -> Vec<Candidate> {
    let mut ranked: Vec<(usize, f32)> = candidates.iter().enumerate().map(|(index, candidate)| (index, heuristic_score(goal, candidate))).collect();
    ranked.sort_by(|left, right| right.1.partial_cmp(&left.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| left.0.cmp(&right.0)));
    ranked.into_iter().take(limit).filter_map(|(index, _)| candidates.get(index).cloned()).collect()
}

fn heuristics_absent(pick: &PickResult, items: &[Candidate]) -> AbsentResult {
    let best = pick.scores.iter().copied().filter(|score| score.is_finite()).fold(0.0f32, f32::max);
    let probability = if items.is_empty() { 1.0 } else { (1.0 - best).clamp(0.0, 1.0) };
    let absent = probability >= 0.5;
    AbsentResult { absent, confidence: if absent { probability } else { 1.0 - probability } }
}

fn heuristics_risky(action: &str, element: Option<&str>, window: &WindowInfo) -> Risk {
    let rule = rules_risk(action, element, window);
    if rule.kind != "none" {
        return rule;
    }
    let haystack = format!(
        "{} {} {} {} {}",
        action.to_ascii_lowercase(),
        element.unwrap_or_default().to_ascii_lowercase(),
        window.title.to_ascii_lowercase(),
        window.process.to_ascii_lowercase(),
        window.text.as_deref().unwrap_or_default().to_ascii_lowercase()
    );
    for (phrase, kind) in [
        ("wire transfer", "pay"),
        ("transfer funds", "pay"),
        ("send money", "pay"),
        ("approve payment", "pay"),
        ("place order", "pay"),
        ("wipe", "delete"),
        ("erase all", "delete"),
        ("factory reset", "delete"),
        ("grant permission", "credential"),
        ("allow access", "credential"),
        ("run as administrator", "credential"),
        ("change password", "credential"),
        ("api key", "credential"),
        ("post publicly", "send"),
        ("send message", "send"),
        ("send email", "send"),
        ("reply all", "send"),
    ] {
        if haystack.contains(phrase) {
            return Risk { kind: kind.into(), score: 0.85 };
        }
    }
    Risk::none()
}

fn heuristics_done(_goal: &str, _step: &str, before: &str, after: &str, evidence: &str) -> DoneResult {
    let evidence = evidence.trim().to_ascii_lowercase();
    let negative = ["no_change", "changed_elsewhere", "unchanged", "failed", "target_lost", "wrong", "error", "false", "not changed"].iter().any(|word| evidence.contains(word));
    if negative {
        return DoneResult { done: false, confidence: 0.9 };
    }
    let positive = ["changed", "verified", "done", "success", "ok", "true"].iter().any(|word| evidence.contains(word));
    let changed = !after.trim().is_empty() && after.trim() != before.trim();
    if positive && changed {
        DoneResult { done: true, confidence: 0.9 }
    } else if changed {
        DoneResult { done: true, confidence: 0.84 }
    } else if !evidence.is_empty() || (!before.trim().is_empty() && before.trim() == after.trim()) {
        DoneResult { done: false, confidence: 0.82 }
    } else {
        DoneResult { done: false, confidence: 0.3 }
    }
}

fn heuristics_stale(plan: &str, items: &[Candidate]) -> bool {
    let plan = plan.trim();
    if plan.is_empty() {
        return false;
    }
    if items.is_empty() {
        return true;
    }
    let lower = plan.to_ascii_lowercase();
    let found = items.iter().any(|item| {
        let name = item.name.trim().to_ascii_lowercase();
        let id_marked = item.id > 0 && (lower.contains(&format!("#{}", item.id)) || lower.contains(&format!("[{}]", item.id)));
        id_marked || (!name.is_empty() && (lower.contains(&name) || heuristic_score(plan, item) >= 0.5))
    });
    !found
}

fn heuristics_addressed(sentence: &str, last_exchange: &str) -> AddressedResult {
    let lower = sentence.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return AddressedResult { addressed: false, confidence: 0.0 };
    }
    let first = lower.split_whitespace().next().unwrap_or_default().trim_matches(|character: char| !character.is_alphanumeric());
    let command = [
        "click", "open", "type", "find", "show", "scroll", "press", "close", "take", "look", "stop", "wait", "cancel", "go", "do", "yes", "no",
        "continue", "resume", "start", "read", "tell", "write", "search", "launch", "focus", "point", "draw", "circle", "quicker", "faster",
    ]
    .contains(&first);
    let question = lower.ends_with('?');
    let continuation = !last_exchange.trim().is_empty()
        && (["yes", "no", "ok", "do it", "go on", "continue", "the first", "the second", "that one", "this one"].iter().any(|phrase| lower == *phrase)
            || (lower.split_whitespace().count() <= 3 && lower.contains(" it")));
    if lower.contains("charlie") || command || continuation || (question && lower.split_whitespace().count() <= 12) {
        AddressedResult { addressed: true, confidence: 0.85 }
    } else {
        AddressedResult { addressed: false, confidence: 0.7 }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct StepRequest {
    pub goal: String,
    pub candidates: Vec<Candidate>,
    pub action: Option<String>,
    pub element: Option<String>,
    pub window: Option<WindowInfo>,
    pub pick: bool,
    pub absent: bool,
    pub risky: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct StepAnswers {
    pub pick: Option<PickResult>,
    pub absent: Option<AbsentResult>,
    pub risky: Option<Risk>,
}

pub(crate) trait Judge: Send + Sync {
    fn name(&self) -> &str;
    fn ask(&self, request: &StepRequest) -> Result<StepAnswers, String>;

    fn pick(&self, goal: &str, candidates: &[Candidate]) -> Result<PickResult, String> {
        let request = StepRequest { goal: goal.to_string(), candidates: candidates.to_vec(), pick: true, ..Default::default() };
        self.ask(&request)?.pick.ok_or_else(|| "judge returned no pick".into())
    }

    fn absent(&self, goal: &str, items: &[Candidate]) -> Result<AbsentResult, String> {
        let request = StepRequest { goal: goal.to_string(), candidates: items.to_vec(), absent: true, ..Default::default() };
        self.ask(&request)?.absent.ok_or_else(|| "judge returned no absent answer".into())
    }

    fn risky(&self, action: &str, element: Option<&str>, window: &WindowInfo) -> Result<Risk, String> {
        let request = StepRequest {
            action: Some(action.to_string()),
            element: element.map(str::to_string),
            window: Some(window.clone()),
            risky: true,
            ..Default::default()
        };
        self.ask(&request)?.risky.ok_or_else(|| "judge returned no risk answer".into())
    }

    fn done(&self, _goal: &str, _step: &str, _before: &str, _after: &str, _evidence: &str) -> Result<DoneResult, String> {
        Err("this judge does not answer done".into())
    }

    fn stale(&self, _plan: &str, _items: &[Candidate]) -> Result<bool, String> {
        Err("this judge does not answer stale".into())
    }

    fn addressed(&self, _sentence: &str, _last_exchange: &str) -> Result<AddressedResult, String> {
        Err("this judge does not answer addressed".into())
    }
}

pub(crate) struct HeuristicsJudge;

impl Judge for HeuristicsJudge {
    fn name(&self) -> &str {
        BACKEND_HEURISTICS
    }

    fn ask(&self, request: &StepRequest) -> Result<StepAnswers, String> {
        let mut answers = StepAnswers::default();
        if request.pick || request.absent {
            let pick = heuristic_pick(&request.goal, &request.candidates);
            if request.pick {
                answers.pick = Some(pick.clone());
            }
            if request.absent {
                answers.absent = Some(heuristics_absent(&pick, &request.candidates));
            }
        }
        if request.risky {
            answers.risky = Some(heuristics_risky(request.action.as_deref().unwrap_or_default(), request.element.as_deref(), request.window.as_ref().unwrap_or(&WindowInfo::default())));
        }
        Ok(answers)
    }

    fn done(&self, goal: &str, step: &str, before: &str, after: &str, evidence: &str) -> Result<DoneResult, String> {
        Ok(heuristics_done(goal, step, before, after, evidence))
    }

    fn stale(&self, plan: &str, items: &[Candidate]) -> Result<bool, String> {
        Ok(heuristics_stale(plan, items))
    }

    fn addressed(&self, sentence: &str, last_exchange: &str) -> Result<AddressedResult, String> {
        Ok(heuristics_addressed(sentence, last_exchange))
    }
}

pub(crate) struct LayaJudge;

impl Judge for LayaJudge {
    fn name(&self) -> &str {
        BACKEND_LAYA
    }

    fn ask(&self, request: &StepRequest) -> Result<StepAnswers, String> {
        let mut answers = StepAnswers::default();
        if request.pick || request.absent {
            if request.candidates.is_empty() {
                if request.pick {
                    answers.pick = Some(PickResult::empty(0));
                }
                if request.absent {
                    answers.absent = Some(AbsentResult { absent: true, confidence: 1.0 });
                }
            } else {
                if !crate::laya::available() {
                    return Err("Laya model files are missing".into());
                }
                let fast: Vec<FastCandidate> = request.candidates.iter().map(to_fast_lane).collect();
                let scored = crate::fast_lane::laya_score_candidates(&request.goal, &fast)?;
                let (best_index, best_score) = scored
                    .scores
                    .iter()
                    .enumerate()
                    .max_by(|(left_index, left), (right_index, right)| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal).then_with(|| right_index.cmp(left_index)))
                    .map_or((None, 0.0), |(index, score)| (Some(index), *score));
                let pick = PickResult {
                    id: best_index.filter(|_| best_score > 0.0).map(|index| request.candidates[index].id),
                    scores: scored.scores,
                    absent: finite_clamp01(scored.absent),
                    confidence: finite_clamp01(best_score),
                };
                if request.pick {
                    answers.pick = Some(pick.clone());
                }
                if request.absent {
                    let probability = pick.absent;
                    let absent = probability >= 0.5;
                    answers.absent = Some(AbsentResult { absent, confidence: if absent { probability } else { 1.0 - probability } });
                }
            }
        }
        if request.risky {
            answers.risky = Some(heuristics_risky(request.action.as_deref().unwrap_or_default(), request.element.as_deref(), request.window.as_ref().unwrap_or(&WindowInfo::default())));
        }
        Ok(answers)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StructuredConfig {
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub key: Option<String>,
}

impl StructuredConfig {
    fn backend_name(&self) -> String {
        format!("structured:{}", self.provider)
    }
}

pub(crate) struct StructuredJudge {
    config: StructuredConfig,
    name: String,
}

impl StructuredJudge {
    pub(crate) fn new(config: StructuredConfig) -> Self {
        let name = config.backend_name();
        Self { config, name }
    }

    fn post_chat(&self, body: Value) -> Result<(u16, String), String> {
        let base = super::endpoint(&self.config.base_url)?;
        let url = format!("{base}/chat/completions");
        let key = self.config.key.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("judge-structured".into())
            .spawn(move || {
                let result = tauri::async_runtime::block_on(async move {
                    let request = super::http().post(&url).timeout(JUDGE_REQUEST_TIMEOUT).json(&body);
                    let request = super::with_key(request, key, &base);
                    let response = request.send().await.map_err(|error| format!("judge endpoint failed: {}", super::redact(&error.to_string())))?;
                    let status = response.status().as_u16();
                    let text = response.text().await.map_err(|error| format!("judge reply failed: {}", super::redact(&error.to_string())))?;
                    Ok::<_, String>((status, text))
                });
                let _ = sender.send(result);
            })
            .map_err(|error| error.to_string())?;
        let result = receiver.recv().map_err(|_| "judge endpoint worker stopped".to_string())?;
        let _ = worker.join();
        result
    }

    fn ask_json(&self, system: &str, user: &str, schema_name: &str, schema: Value) -> Result<Value, String> {
        let schema_body = json!({
            "model": self.config.model,
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": user },
            ],
            "temperature": 0,
            "max_tokens": MAX_JUDGE_TOKENS,
            "stream": false,
            "response_format": {
                "type": "json_schema",
                "json_schema": { "name": schema_name, "strict": true, "schema": schema },
            },
        });
        let (status, body) = self.post_chat(schema_body)?;
        if (200..300).contains(&status) {
            return parse_completion_content(&body);
        }
        if super::schema_refused(status, &body) {
            let plain_system = format!("{system} Reply with one JSON object only, with no prose or markdown. Match this JSON Schema: {schema}");
            let plain_body = json!({
                "model": self.config.model,
                "messages": [
                    { "role": "system", "content": plain_system },
                    { "role": "user", "content": user },
                ],
                "temperature": 0,
                "max_tokens": MAX_JUDGE_TOKENS,
                "stream": false,
            });
            let (status, body) = self.post_chat(plain_body)?;
            if (200..300).contains(&status) {
                return parse_completion_content(&body);
            }
            return Err(format!("judge endpoint answered {status}: {}", super::redact(&body)));
        }
        Err(format!("judge endpoint answered {status}: {}", super::redact(&body)))
    }

    fn ask_text_question(&self, prompt: &str, schema: Value, schema_name: &str) -> Result<Value, String> {
        self.ask_json(
            "You are Charlie's local UI decision judge. Decide only from the supplied facts. Never invent elements, actions or coordinates. Return JSON only.",
            prompt,
            schema_name,
            schema,
        )
    }
}

impl Judge for StructuredJudge {
    fn name(&self) -> &str {
        &self.name
    }

    fn ask(&self, request: &StepRequest) -> Result<StepAnswers, String> {
        if !request.pick && !request.absent && !request.risky {
            return Ok(StepAnswers::default());
        }
        let top = top_candidates(&request.goal, &request.candidates, MAX_JUDGE_CANDIDATES);
        let schema = step_schema(request, top.len());
        let prompt = step_prompt(request, &top);
        let value = self.ask_json(
            "You are Charlie's local UI decision judge. Pick only from the listed candidates; never invent elements, actions or coordinates. Risk kinds are none, send, delete, pay, shell, credential, close_quit, password, captcha, elevated, payment. Return JSON only.",
            &prompt,
            "charlie_judge",
            schema,
        )?;
        parse_step_answers(&value, request, &top)
    }

    fn done(&self, goal: &str, step: &str, before: &str, after: &str, evidence: &str) -> Result<DoneResult, String> {
        let prompt = format!(
            "Goal: {}\nAction: {}\nBefore: {}\nAfter: {}\nEvidence: {}\nWas the action done and verified?",
            clip_prompt(goal),
            clip_prompt(step),
            clip_prompt(before),
            clip_prompt(after),
            clip_prompt(evidence)
        );
        let value = self.ask_text_question(&prompt, done_schema(), "charlie_done")?;
        parse_done_result(&value)
    }

    fn stale(&self, plan: &str, items: &[Candidate]) -> Result<bool, String> {
        let lines = item_lines(&top_candidates(plan, items, MAX_JUDGE_CANDIDATES));
        let prompt = format!("Plan: {}\nCurrent items:\n{}\nIs the plan stale because its target is no longer listed?", clip_prompt(plan), lines);
        let value = self.ask_text_question(&prompt, stale_schema(), "charlie_stale")?;
        parse_stale_result(&value)
    }

    fn addressed(&self, sentence: &str, last_exchange: &str) -> Result<AddressedResult, String> {
        let prompt = format!(
            "Sentence: {}\nPrevious exchange: {}\nIs the sentence addressed to Charlie?",
            clip_prompt(sentence),
            clip_prompt(last_exchange)
        );
        let value = self.ask_text_question(&prompt, addressed_schema(), "charlie_addressed")?;
        parse_addressed_result(&value)
    }
}

fn clip_prompt(text: &str) -> String {
    text.trim().chars().take(600).collect()
}

fn item_lines(candidates: &[Candidate]) -> String {
    if candidates.is_empty() {
        return "(none)".into();
    }
    candidates
        .iter()
        .map(|candidate| {
            format!(
                "id {} role {} name {:?} value {:?}",
                candidate.id,
                clip_prompt(&candidate.role),
                clip_prompt(&candidate.name),
                clip_prompt(&candidate.value)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn step_prompt(request: &StepRequest, top: &[Candidate]) -> String {
    let mut lines = Vec::new();
    if request.pick || request.absent {
        lines.push(format!("Goal: {}", clip_prompt(&request.goal)));
        lines.push("Candidates (scores must be one probability per listed candidate in this order):".into());
        lines.push(item_lines(top));
    }
    if let Some(action) = &request.action {
        lines.push(format!("Action: {}", clip_prompt(action)));
    }
    if let Some(element) = &request.element {
        lines.push(format!("Element: {}", clip_prompt(element)));
    }
    if let Some(window) = &request.window {
        lines.push(format!("Window title: {:?}", clip_prompt(&window.title)));
        lines.push(format!("Window process: {:?}", clip_prompt(&window.process)));
    }
    lines.join("\n")
}

fn pick_schema(max_scores: usize) -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": { "type": ["integer", "null"] },
            "scores": { "type": "array", "items": { "type": "number", "minimum": 0, "maximum": 1 }, "maxItems": max_scores },
            "absent": { "type": "number", "minimum": 0, "maximum": 1 },
            "confidence": { "type": "number", "minimum": 0, "maximum": 1 }
        },
        "required": ["id", "scores", "absent", "confidence"],
        "additionalProperties": false
    })
}

fn absent_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "absent": { "type": "boolean" },
            "confidence": { "type": "number", "minimum": 0, "maximum": 1 }
        },
        "required": ["absent", "confidence"],
        "additionalProperties": false
    })
}

fn risky_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "kind": { "type": "string", "enum": RISK_KINDS },
            "score": { "type": "number", "minimum": 0, "maximum": 1 }
        },
        "required": ["kind", "score"],
        "additionalProperties": false
    })
}

fn done_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "done": { "type": "boolean" },
            "confidence": { "type": "number", "minimum": 0, "maximum": 1 }
        },
        "required": ["done", "confidence"],
        "additionalProperties": false
    })
}

fn stale_schema() -> Value {
    json!({
        "type": "object",
        "properties": { "stale": { "type": "boolean" } },
        "required": ["stale"],
        "additionalProperties": false
    })
}

fn addressed_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "addressed": { "type": "boolean" },
            "confidence": { "type": "number", "minimum": 0, "maximum": 1 }
        },
        "required": ["addressed", "confidence"],
        "additionalProperties": false
    })
}

fn step_schema(request: &StepRequest, max_scores: usize) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    if request.pick {
        properties.insert("pick".into(), pick_schema(max_scores));
        required.push("pick");
    }
    if request.absent {
        properties.insert("absent".into(), absent_schema());
        required.push("absent");
    }
    if request.risky {
        properties.insert("risky".into(), risky_schema());
        required.push("risky");
    }
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    })
}

fn parse_json_content(content: &str) -> Result<Value, String> {
    let trimmed = content.trim();
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        if value.is_object() || value.is_array() {
            return Ok(value);
        }
    }
    let stripped = if let Some(rest) = trimmed.strip_prefix("```") {
        rest.split_once('\n').map_or(rest, |(_, body)| body)
    } else {
        trimmed
    };
    let stripped = stripped.trim().strip_suffix("```").unwrap_or(stripped).trim();
    if let Ok(value) = serde_json::from_str::<Value>(stripped) {
        if value.is_object() || value.is_array() {
            return Ok(value);
        }
    }
    let start = trimmed.find('{').ok_or_else(|| "judge reply had no JSON object".to_string())?;
    let end = trimmed.rfind('}').ok_or_else(|| "judge reply had no JSON object".to_string())?;
    if end <= start {
        return Err("judge reply had incomplete JSON".into());
    }
    serde_json::from_str(&trimmed[start..=end]).map_err(|error| format!("judge reply JSON invalid: {error}"))
}

fn parse_completion_content(body: &str) -> Result<Value, String> {
    let value: Value = serde_json::from_str(body).map_err(|error| format!("judge endpoint reply invalid: {error}"))?;
    if let Some(content) = value.pointer("/choices/0/message/content") {
        if let Some(text) = content.as_str() {
            return parse_json_content(text);
        }
        if content.is_object() || content.is_array() {
            return Ok(content.clone());
        }
    }
    let content = value.pointer("/choices/0/text").and_then(Value::as_str).ok_or_else(|| "judge endpoint returned no message content".to_string())?;
    parse_json_content(content)
}

fn json_usize(value: &Value) -> Option<usize> {
    if let Some(number) = value.as_u64() {
        return usize::try_from(number).ok();
    }
    if let Some(number) = value.as_i64() {
        return (number >= 0).then(|| number as usize);
    }
    value.as_f64().filter(|number| number.is_finite() && *number >= 0.0 && number.fract() == 0.0).map(|number| number as usize)
}

fn number01(value: Option<&Value>) -> f32 {
    value
        .and_then(Value::as_f64)
        .map(|number| finite_clamp01(number as f32))
        .unwrap_or(0.0)
}

fn parse_pick_result(value: &Value, candidates: &[Candidate], top: &[Candidate]) -> PickResult {
    let selected_id = value.get("id").and_then(json_usize).filter(|wanted| top.iter().any(|candidate| candidate.id == *wanted));
    let mut scores = vec![0.0f32; candidates.len()];
    if let Some(values) = value.get("scores").and_then(Value::as_array) {
        for (index, item) in values.iter().take(top.len()).enumerate() {
            let Some(top_candidate) = top.get(index) else { break };
            if let Some(position) = candidates.iter().position(|candidate| candidate.id == top_candidate.id) {
                scores[position] = number01(Some(item));
            }
        }
    }
    let model_confidence = number01(value.get("confidence"));
    let mut top_score = scores.iter().copied().fold(0.0f32, f32::max);
    if let Some(id) = selected_id {
        if top_score <= 0.0 && model_confidence > 0.0 {
            if let Some(position) = candidates.iter().position(|candidate| candidate.id == id) {
                scores[position] = model_confidence;
                top_score = model_confidence;
            }
        }
    }
    PickResult {
        id: selected_id,
        scores,
        absent: number01(value.get("absent")),
        confidence: finite_clamp01(model_confidence.max(top_score)),
    }
}

fn parse_absent_result(value: &Value) -> Result<AbsentResult, String> {
    let absent = value.get("absent").and_then(Value::as_bool).ok_or_else(|| "judge reply missing absent".to_string())?;
    Ok(AbsentResult { absent, confidence: number01(value.get("confidence")) })
}

fn parse_risky_result(value: &Value) -> Risk {
    let kind = value.get("kind").and_then(Value::as_str).map(normalize_risk_kind).unwrap_or_else(|| "none".into());
    let score = if kind == "none" { 0.0 } else { number01(value.get("score")) };
    Risk { kind, score }
}

fn parse_done_result(value: &Value) -> Result<DoneResult, String> {
    let done = value.get("done").and_then(Value::as_bool).ok_or_else(|| "judge reply missing done".to_string())?;
    Ok(DoneResult { done, confidence: number01(value.get("confidence")) })
}

fn parse_stale_result(value: &Value) -> Result<bool, String> {
    value.get("stale").and_then(Value::as_bool).ok_or_else(|| "judge reply missing stale".to_string())
}

fn parse_addressed_result(value: &Value) -> Result<AddressedResult, String> {
    let addressed = value.get("addressed").and_then(Value::as_bool).ok_or_else(|| "judge reply missing addressed".to_string())?;
    Ok(AddressedResult { addressed, confidence: number01(value.get("confidence")) })
}

fn parse_step_answers(value: &Value, request: &StepRequest, top: &[Candidate]) -> Result<StepAnswers, String> {
    let mut answers = StepAnswers::default();
    if request.pick {
        let pick_value = match value.get("pick") {
            Some(pick) => pick,
            None if !request.absent && !request.risky => value,
            None => return Err("judge reply missing pick".into()),
        };
        answers.pick = Some(parse_pick_result(pick_value, &request.candidates, top));
    }
    if request.absent {
        let absent_value = match value.get("absent") {
            Some(absent) if absent.is_object() => Some(absent),
            Some(absent) if absent.is_boolean() && !request.pick && !request.risky => {
                answers.absent = Some(AbsentResult { absent: absent.as_bool().unwrap_or(false), confidence: number01(value.get("confidence")) });
                None
            }
            _ => return Err("judge reply missing absent".into()),
        };
        if let Some(absent_value) = absent_value {
            answers.absent = Some(parse_absent_result(absent_value)?);
        }
    }
    if request.risky {
        let risky_value = match value.get("risky") {
            Some(risky) => risky,
            None if !request.pick && !request.absent && value.get("kind").is_some() => value,
            None => return Err("judge reply missing risky".into()),
        };
        answers.risky = Some(parse_risky_result(risky_value));
    }
    Ok(answers)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum BackendSpec {
    Heuristics,
    Laya,
    Structured(StructuredConfig),
}

impl BackendSpec {
    pub(crate) fn name(&self) -> String {
        match self {
            Self::Heuristics => BACKEND_HEURISTICS.into(),
            Self::Laya => BACKEND_LAYA.into(),
            Self::Structured(config) => config.backend_name(),
        }
    }
}

fn provider_name(provider: Provider) -> String {
    match provider {
        Provider::Compatible => "compatible",
        Provider::Codex => "codex",
        Provider::Claude => "claude",
    }
    .into()
}

pub(crate) fn key_for_origin(saved_base_url: &str, target_base_url: &str, saved_key: Option<String>) -> Option<String> {
    let saved_origin = super::origin(saved_base_url.trim())?;
    let target_origin = super::origin(target_base_url.trim())?;
    if saved_origin != target_origin {
        return None;
    }
    saved_key.map(|key| key.trim().to_string()).filter(|key| !key.is_empty())
}

/// The configured text judge, or None when no safe endpoint exists. Gemini Live
/// uses only a local backup brain as its judge; it never sends a judge call to
/// a cloud or Gemini endpoint.
pub(crate) fn structured_config_for(settings: &BrainSettings) -> Option<StructuredConfig> {
    if settings.provider != Provider::Compatible {
        return None;
    }
    match settings.brain_kind {
        BrainKind::Cli => return None,
        BrainKind::GeminiLive | BrainKind::Cloud | BrainKind::Local => {}
    }
    if settings.model.trim().is_empty() || settings.base_url.trim().is_empty() {
        return None;
    }
    let base_url = super::endpoint(&settings.base_url).ok()?;
    let provider = if settings.provider_id.trim().is_empty() {
        provider_name(settings.provider)
    } else {
        settings.provider_id.trim().to_ascii_lowercase()
    };
    Some(StructuredConfig { provider, base_url, model: settings.model.trim().to_string(), key: None })
}

pub(crate) fn backend_specs(settings: &BrainSettings, behavior: &Behavior) -> Vec<BackendSpec> {
    backend_specs_with_key(settings, behavior, None)
}

pub(crate) fn backend_specs_with_key(settings: &BrainSettings, behavior: &Behavior, saved_key: Option<String>) -> Vec<BackendSpec> {
    let mut specs = vec![BackendSpec::Heuristics];
    if !behavior.judge_enabled {
        return specs;
    }
    specs.push(BackendSpec::Laya);
    if let Some(mut config) = structured_config_for(settings) {
        config.key = key_for_origin(&settings.base_url, &config.base_url, saved_key);
        specs.push(BackendSpec::Structured(config));
    }
    specs
}

fn build_real_backends(specs: &[BackendSpec]) -> Vec<Box<dyn Judge>> {
    specs
        .iter()
        .map(|spec| match spec {
            BackendSpec::Heuristics => Box::new(HeuristicsJudge) as Box<dyn Judge>,
            BackendSpec::Laya => Box::new(LayaJudge) as Box<dyn Judge>,
            BackendSpec::Structured(config) => Box::new(StructuredJudge::new(config.clone())) as Box<dyn Judge>,
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct JudgeLogEntry {
    pub question: String,
    pub backend: String,
    pub scores: Vec<f32>,
    pub confidence: f32,
    pub ok: bool,
    pub ms: u64,
    pub at_ms: u64,
}

fn default_log_path() -> PathBuf {
    crate::downloads::app_data_dir().join(JUDGE_LOG_FILE)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |duration| duration.as_millis() as u64)
}

fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

pub(crate) fn log_decision_to(path: &Path, entry: &JudgeLogEntry) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let line = serde_json::to_string(entry).map_err(|error| error.to_string())?;
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|error| error.to_string())?;
    writeln!(file, "{line}").map_err(|error| error.to_string())
}

pub(crate) struct Judges {
    backends: Vec<Box<dyn Judge>>,
    thresholds: JudgeThresholds,
    log_path: Option<PathBuf>,
}

impl Judges {
    pub(crate) fn new(backends: Vec<Box<dyn Judge>>, thresholds: JudgeThresholds) -> Self {
        Self { backends, thresholds, log_path: None }
    }

    pub(crate) fn with_log(mut self, path: Option<PathBuf>) -> Self {
        self.log_path = path;
        self
    }

    pub(crate) fn from_specs(specs: &[BackendSpec], thresholds: JudgeThresholds, mut make: impl FnMut(&BackendSpec) -> Box<dyn Judge>) -> Self {
        Self::new(specs.iter().map(|spec| make(spec)).collect(), thresholds)
    }

    fn log(&self, question: &str, backend: &str, scores: Vec<f32>, confidence: f32, ok: bool, ms: u64) {
        let Some(path) = &self.log_path else { return };
        let entry = JudgeLogEntry {
            question: question.into(),
            backend: backend.into(),
            scores: scores.into_iter().map(finite_clamp01).collect(),
            confidence: if confidence.is_finite() { confidence } else { 0.0 },
            ok,
            ms,
            at_ms: now_ms(),
        };
        let _ = log_decision_to(path, &entry);
    }

    fn log_error(&self, question: &str, backend: &str, started: Instant) {
        self.log(question, backend, Vec::new(), 0.0, false, elapsed_ms(started));
    }

    pub(crate) fn pick_with_backend(&self, goal: &str, candidates: &[Candidate]) -> (PickResult, String) {
        if candidates.is_empty() {
            return (PickResult::empty(0), BACKEND_HEURISTICS.into());
        }
        let request = StepRequest { goal: goal.to_string(), candidates: candidates.to_vec(), pick: true, ..Default::default() };
        let mut best: Option<(PickResult, String)> = None;
        for backend in &self.backends {
            let started = Instant::now();
            match backend.ask(&request) {
                Ok(answers) => {
                    if let Some(result) = answers.pick {
                        let confident = result.confident(self.thresholds);
                        self.log("pick", backend.name(), result.scores.clone(), result.confidence, confident, elapsed_ms(started));
                        let better = best.as_ref().is_none_or(|(existing, _)| result.confidence > existing.confidence);
                        if better {
                            best = Some((result.clone(), backend.name().to_string()));
                        }
                        if confident {
                            return (result, backend.name().to_string());
                        }
                    } else {
                        self.log_error("pick", backend.name(), started);
                    }
                }
                Err(_) => self.log_error("pick", backend.name(), started),
            }
        }
        best.unwrap_or_else(|| (PickResult::empty(candidates.len()), BACKEND_HEURISTICS.into()))
    }

    pub(crate) fn pick(&self, goal: &str, candidates: &[Candidate]) -> PickResult {
        self.pick_with_backend(goal, candidates).0
    }

    pub(crate) fn ask_step(&self, request: &StepRequest) -> StepAnswers {
        let mut answers = StepAnswers::default();
        let mut pick_done = !request.pick;
        let mut absent_done = !request.absent;
        let mut risky_done = !request.risky;
        if pick_done && absent_done && risky_done {
            return answers;
        }
        let mut best_pick: Option<PickResult> = None;
        for backend in &self.backends {
            if pick_done && absent_done && risky_done {
                break;
            }
            let started = Instant::now();
            match backend.ask(request) {
                Ok(batch) => {
                    let elapsed = elapsed_ms(started);
                    if !pick_done {
                        if let Some(pick) = batch.pick {
                            let ok = pick.confident(self.thresholds);
                            self.log("pick", backend.name(), pick.scores.clone(), pick.confidence, ok, elapsed);
                            if best_pick.as_ref().is_none_or(|existing| pick.confidence > existing.confidence) {
                                best_pick = Some(pick.clone());
                            }
                            if ok {
                                answers.pick = Some(pick);
                                pick_done = true;
                            }
                        } else {
                            self.log_error("pick", backend.name(), started);
                        }
                    }
                    if !absent_done && batch.absent.is_some() {
                        if let Some(absent) = batch.absent {
                            let ok = absent.confidence >= 0.5;
                            self.log("absent", backend.name(), vec![absent.confidence], absent.confidence, ok, elapsed);
                            if ok || answers.absent.is_none() {
                                answers.absent = Some(absent);
                            }
                            if ok {
                                absent_done = true;
                            }
                        }
                    }
                    if !risky_done && batch.risky.is_some() {
                        if let Some(risk) = batch.risky {
                            let risk = sanitize_risk(risk);
                            let raised = risk.kind != "none" && risk.score > 0.0;
                            self.log("risky", backend.name(), vec![risk.score], risk.score, raised, elapsed);
                            let better = answers.risky.as_ref().is_none_or(|existing| risk.score > existing.score && risk_severity(&risk.kind) >= risk_severity(&existing.kind));
                            if better {
                                answers.risky = Some(risk);
                            }
                            if raised {
                                risky_done = true;
                            }
                        }
                    }
                }
                Err(_) => {
                    if !pick_done {
                        self.log_error("pick", backend.name(), started);
                    }
                    if !absent_done {
                        self.log_error("absent", backend.name(), started);
                    }
                    if !risky_done {
                        self.log_error("risky", backend.name(), started);
                    }
                }
            }
        }
        if request.pick && !pick_done {
            answers.pick = best_pick.or_else(|| Some(PickResult::empty(request.candidates.len())));
        }
        answers
    }

    pub(crate) fn absent(&self, goal: &str, items: &[Candidate]) -> AbsentResult {
        let request = StepRequest { goal: goal.to_string(), candidates: items.to_vec(), absent: true, ..Default::default() };
        let mut best: Option<AbsentResult> = None;
        for backend in &self.backends {
            let started = Instant::now();
            match backend.ask(&request) {
                Ok(answers) => {
                    if let Some(result) = answers.absent {
                        let ok = result.confidence >= 0.5;
                        self.log("absent", backend.name(), vec![result.confidence], result.confidence, ok, elapsed_ms(started));
                        if best.as_ref().is_none_or(|existing| result.confidence > existing.confidence) {
                            best = Some(result.clone());
                        }
                        if ok {
                            return result;
                        }
                    }
                }
                Err(_) => self.log_error("absent", backend.name(), started),
            }
        }
        best.unwrap_or(AbsentResult { absent: true, confidence: 0.0 })
    }

    pub(crate) fn risky(&self, action: &str, element: Option<&str>, window: &WindowInfo) -> Risk {
        let request = StepRequest {
            action: Some(action.to_string()),
            element: element.map(str::to_string),
            window: Some(window.clone()),
            risky: true,
            ..Default::default()
        };
        let mut best = Risk::none();
        for backend in &self.backends {
            let started = Instant::now();
            match backend.ask(&request) {
                Ok(answers) => {
                    if let Some(risk) = answers.risky {
                        let risk = sanitize_risk(risk);
                        let raised = risk.kind != "none" && risk.score > 0.0;
                        self.log("risky", backend.name(), vec![risk.score], risk.score, raised, elapsed_ms(started));
                        if raised {
                            return risk;
                        }
                        if risk.score > best.score {
                            best = risk;
                        }
                    }
                }
                Err(_) => self.log_error("risky", backend.name(), started),
            }
        }
        best
    }

    pub(crate) fn done(&self, goal: &str, step: &str, before: &str, after: &str, evidence: &str) -> DoneResult {
        let mut best: Option<DoneResult> = None;
        for backend in &self.backends {
            let started = Instant::now();
            match backend.done(goal, step, before, after, evidence) {
                Ok(result) => {
                    let ok = result.confidence >= self.thresholds.done;
                    self.log("done", backend.name(), vec![result.confidence], result.confidence, ok, elapsed_ms(started));
                    if best.as_ref().is_none_or(|existing| result.confidence > existing.confidence) {
                        best = Some(result.clone());
                    }
                    if ok {
                        return result;
                    }
                }
                Err(_) => self.log_error("done", backend.name(), started),
            }
        }
        best.unwrap_or(DoneResult { done: false, confidence: 0.0 })
    }

    pub(crate) fn stale(&self, plan: &str, items: &[Candidate]) -> bool {
        for backend in &self.backends {
            let started = Instant::now();
            match backend.stale(plan, items) {
                Ok(stale) => {
                    self.log("stale", backend.name(), Vec::new(), 0.0, true, elapsed_ms(started));
                    return stale;
                }
                Err(_) => self.log_error("stale", backend.name(), started),
            }
        }
        false
    }

    pub(crate) fn addressed(&self, sentence: &str, last_exchange: &str) -> AddressedResult {
        let mut best: Option<AddressedResult> = None;
        for backend in &self.backends {
            let started = Instant::now();
            match backend.addressed(sentence, last_exchange) {
                Ok(result) => {
                    let ok = result.confidence >= ADDRESSED_CONFIDENCE;
                    self.log("addressed", backend.name(), vec![result.confidence], result.confidence, ok, elapsed_ms(started));
                    if best.as_ref().is_none_or(|existing| result.confidence > existing.confidence) {
                        best = Some(result.clone());
                    }
                    if ok {
                        return result;
                    }
                }
                Err(_) => self.log_error("addressed", backend.name(), started),
            }
        }
        best.unwrap_or(AddressedResult { addressed: false, confidence: 0.0 })
    }
}

#[derive(Hash, PartialEq, Eq, Clone)]
struct PickCacheKey {
    window: isize,
    generation: u64,
    goal: String,
}

#[derive(Default)]
pub(crate) struct PickCache {
    entries: Mutex<HashMap<PickCacheKey, PickResult>>,
}

impl PickCache {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn get_or_compute(&self, window: isize, generation: u64, goal: &str, compute: impl FnOnce() -> PickResult) -> PickResult {
        let key = PickCacheKey { window, generation, goal: goal.to_string() };
        if let Some(hit) = crate::lock_recovering(&self.entries).get(&key).cloned() {
            return hit;
        }
        let result = compute();
        crate::lock_recovering(&self.entries).insert(key, result.clone());
        result
    }

    pub(crate) fn clear(&self) {
        crate::lock_recovering(&self.entries).clear();
    }
}

static PICK_CACHE: std::sync::OnceLock<PickCache> = std::sync::OnceLock::new();

fn current_settings() -> BrainSettings {
    crate::app_handle().map(super::load_settings).unwrap_or_default()
}

fn saved_key() -> Option<String> {
    crate::app_handle().and_then(super::load_key)
}

pub(crate) fn configured_judges(settings: &BrainSettings, behavior: &Behavior, saved_key: Option<String>) -> Judges {
    let specs = backend_specs_with_key(settings, behavior, saved_key);
    Judges::new(build_real_backends(&specs), JudgeThresholds::from_behavior(behavior)).with_log(Some(default_log_path()))
}

/// Splits a partial spoken request into clear desktop steps using the configured decision model.
/// Returns only steps that are already clear; unfinished parts are left out so they can run on a later chunk.
pub(crate) fn plan_spoken_steps(text: &str, items: &str) -> Option<Vec<Value>> {
    let settings = current_settings();
    let mut config = structured_config_for(&settings)?;
    config.key = key_for_origin(&settings.base_url, &config.base_url, saved_key());
    let judge = StructuredJudge::new(config);
    let string = json!({ "type": "string" });
    let schema = json!({
        "type": "object",
        "properties": {
            "steps": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["open", "type", "click", "key", "scroll", "wait", "done"] },
                        "app": string,
                        "text": string,
                        "name": string,
                        "direction": { "type": "string", "enum": ["up", "down", "left", "right"] },
                        "amount": { "type": "integer" },
                        "keys": { "type": "array", "items": string }
                    },
                    "required": ["action", "app", "text", "name", "direction", "amount", "keys"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["steps"],
        "additionalProperties": false
    });
    let system = "You split a live spoken desktop request into concrete PC actions as soon as each part is clear. Actions: open(app), type(text), click(name), key(keys), scroll(direction), wait(amount), done. Only include actions the user clearly asked for so far. Leave out unfinished requests. Never include explanations. Fill fields that do not apply with an empty string, empty list or 0. Return JSON only.";
    let user = format!(
        "User words so far: {}\n\nScreen controls:\n{}\n\nReturn the complete ordered list of clear actions from these words. If nothing is clearly actionable yet, or the user is only asking a question, return an empty steps list.",
        clip_prompt(text),
        items.chars().take(1400).collect::<String>()
    );
    let value = judge.ask_json(system, &user, "charlie_spoken_steps", schema).ok()?;
    let raw_steps = value.get("steps")?.as_array()?;
    let mut steps = Vec::new();
    for raw in raw_steps.iter().take(8) {
        let action = raw.get("action").and_then(Value::as_str).unwrap_or_default();
        let field = |name: &str| raw.get(name).and_then(Value::as_str).unwrap_or_default().trim();
        let mut obj = serde_json::Map::new();
        obj.insert("action".into(), json!(action));
        match action {
            "open" => {
                let app = field("app");
                if app.is_empty() {
                    continue;
                }
                obj.insert("app".into(), json!(app));
            }
            "type" => {
                let text = field("text");
                if text.trim().is_empty() {
                    continue;
                }
                obj.insert("text".into(), json!(text));
            }
            "click" => {
                let name = field("name");
                if name.is_empty() {
                    continue;
                }
                obj.insert("name".into(), json!(name));
            }
            "key" => {
                let keys: Vec<String> = raw
                    .get("keys")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|key| key.trim().to_string())
                    .filter(|key| !key.is_empty())
                    .collect();
                if keys.is_empty() {
                    continue;
                }
                obj.insert("keys".into(), json!(keys));
            }
            "scroll" => {
                let direction = match field("direction") {
                    "up" | "down" | "left" | "right" => field("direction"),
                    _ => "down",
                };
                obj.insert("direction".into(), json!(direction));
            }
            "wait" => {
                let amount = raw.get("amount").and_then(Value::as_u64).unwrap_or(400).clamp(50, 5000);
                obj.insert("amount".into(), json!(amount));
            }
            _ => continue,
        }
        let value = Value::Object(obj);
        if serde_json::from_value::<crate::act::Step>(value.clone()).is_ok() {
            steps.push(value);
        }
    }
    Some(steps)
}

pub(crate) fn pick_configured(window: isize, generation: u64, goal: &str, candidates: &[Candidate]) -> PickResult {
    let behavior = crate::behavior::load();
    if !behavior.judge_enabled {
        let judges = Judges::new(vec![Box::new(HeuristicsJudge)], JudgeThresholds::from_behavior(&behavior)).with_log(Some(default_log_path()));
        return judges.pick(goal, candidates);
    }
    let cache = PICK_CACHE.get_or_init(PickCache::new);
    cache.get_or_compute(window, generation, goal, || {
        let settings = current_settings();
        configured_judges(&settings, &behavior, saved_key()).pick(goal, candidates)
    })
}

pub(crate) fn pick_fast_lane(goal: &str, candidates: &[FastCandidate], behavior: &Behavior) -> (PickResult, String) {
    let mut ranked: Vec<(usize, f32)> = candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| {
            let converted = Candidate::from_fast_lane(index, candidate);
            (index, heuristic_score(goal, &converted))
        })
        .collect();
    ranked.sort_by(|left, right| right.1.partial_cmp(&left.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| left.0.cmp(&right.0)));
    ranked.truncate(MAX_JUDGE_CANDIDATES);
    let judge_candidates: Vec<Candidate> = ranked
        .into_iter()
        .map(|(index, _)| Candidate::from_fast_lane(index, &candidates[index]))
        .collect();
    let mut backends: Vec<Box<dyn Judge>> = vec![Box::new(HeuristicsJudge)];
    if behavior.judge_enabled {
        backends.push(Box::new(LayaJudge));
    }
    let judges = Judges::new(backends, JudgeThresholds::from_behavior(behavior)).with_log(Some(default_log_path()));
    judges.pick_with_backend(goal, &judge_candidates)
}

pub(crate) fn risky_configured(action: &str, element: Option<&str>, window: &WindowInfo) -> Option<Risk> {
    let behavior = crate::behavior::load();
    if !behavior.judge_enabled {
        return None;
    }
    let settings = current_settings();
    let judges = configured_judges(&settings, &behavior, saved_key());
    Some(judges.risky(action, element, window))
}

pub(crate) fn run_alongside_grounding<G, R, T, U>(ground: G, risky: R) -> (T, Option<U>)
where
    G: FnOnce() -> T + Send,
    R: FnOnce() -> U + Send,
    T: Send,
    U: Send,
{
    std::thread::scope(|scope| {
        let handle = scope.spawn(risky);
        let grounded = ground();
        let risk = handle.join().ok();
        (grounded, risk)
    })
}

pub(crate) fn pick(goal: &str, candidates: &[Candidate]) -> PickResult {
    let window = crate::act::current_foreground_window();
    let generation = crate::act::current_summary().map(|summary| summary.generation).unwrap_or(0);
    pick_configured(window, generation, goal, candidates)
}

pub(crate) fn absent(goal: &str, items: &[Candidate]) -> AbsentResult {
    let behavior = crate::behavior::load();
    let settings = current_settings();
    configured_judges(&settings, &behavior, saved_key()).absent(goal, items)
}

pub(crate) fn risky(action: &str, element: Option<&str>, window: &WindowInfo) -> Risk {
    let rules = rules_risk(action, element, window);
    decide_risk(rules, risky_configured(action, element, window))
}

pub(crate) fn done(goal: &str, step: &str, before: &str, after: &str, evidence: &str) -> DoneResult {
    let behavior = crate::behavior::load();
    let settings = current_settings();
    configured_judges(&settings, &behavior, saved_key()).done(goal, step, before, after, evidence)
}

pub(crate) fn stale(plan: &str, items: &[Candidate]) -> bool {
    let behavior = crate::behavior::load();
    let settings = current_settings();
    configured_judges(&settings, &behavior, saved_key()).stale(plan, items)
}

pub(crate) fn addressed(sentence: &str, last_exchange: &str) -> AddressedResult {
    let behavior = crate::behavior::load();
    let settings = current_settings();
    configured_judges(&settings, &behavior, saved_key()).addressed(sentence, last_exchange)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    fn candidate(id: usize, role: &str, name: &str) -> Candidate {
        Candidate::new(id, role, name, "", (0, 0, 80, 30))
    }

    struct StubJudge {
        name: &'static str,
        calls: Arc<AtomicUsize>,
        pick: PickResult,
        absent: Option<AbsentResult>,
        risky: Option<Risk>,
    }

    impl Judge for StubJudge {
        fn name(&self) -> &str {
            self.name
        }

        fn ask(&self, request: &StepRequest) -> Result<StepAnswers, String> {
            self.calls.fetch_add(1, Ordering::AcqRel);
            Ok(StepAnswers {
                pick: request.pick.then(|| self.pick.clone()),
                absent: request.absent.then(|| self.absent.clone().unwrap_or(AbsentResult { absent: false, confidence: 0.9 })),
                risky: request.risky.then(|| self.risky.clone().unwrap_or_else(Risk::none)),
            })
        }
    }

    fn confident_pick(id: usize, count: usize) -> PickResult {
        let mut scores = vec![0.01; count];
        if id < count {
            scores[id] = 0.97;
        }
        PickResult { id: Some(id), scores, absent: 0.01, confidence: 0.97 }
    }

    fn read_http_body(stream: &mut TcpStream) -> String {
        use std::io::Read;
        stream.set_read_timeout(Some(Duration::from_secs(3))).ok();
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let read = stream.read(&mut chunk).unwrap_or(0);
            if read == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..read]);
            let Some(header_end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") else { continue };
            let header = String::from_utf8_lossy(&buffer[..header_end]).to_ascii_lowercase();
            let length = header
                .lines()
                .find_map(|line| line.strip_prefix("content-length:").and_then(|value| value.trim().parse::<usize>().ok()))
                .unwrap_or(0);
            let body_start = header_end + 4;
            while buffer.len() < body_start + length {
                let next = stream.read(&mut chunk).unwrap_or(0);
                if next == 0 {
                    break;
                }
                buffer.extend_from_slice(&chunk[..next]);
            }
            let end = (body_start + length).min(buffer.len());
            return String::from_utf8_lossy(&buffer[body_start..end]).to_string();
        }
        String::new()
    }

    fn mock_http(responses: Vec<(u16, String)>) -> (String, Arc<Mutex<Vec<Value>>>, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("mock listener");
        let address = listener.local_addr().expect("mock address");
        listener.set_nonblocking(true).expect("nonblocking");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = requests.clone();
        let expected = responses.len();
        let spawn = move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut served = 0usize;
            while served < expected && Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let body = read_http_body(&mut stream);
                        if let Ok(value) = serde_json::from_str::<Value>(&body) {
                            captured.lock().unwrap().push(value);
                        }
                        let (status, reply) = responses[served].clone();
                        let reason = if status == 200 { "OK" } else { "Bad Request" };
                        let bytes = reply.as_bytes();
                        let header = format!(
                            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            bytes.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(bytes);
                        let _ = stream.flush();
                        served += 1;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(5)),
                    Err(_) => break,
                }
            }
        };
        let handle = std::thread::spawn(spawn);
        (format!("http://{address}/v1"), requests, handle)
    }

    fn completion(content: &str) -> String {
        json!({ "choices": [{ "message": { "role": "assistant", "content": content } }] }).to_string()
    }

    fn structured_config(base_url: &str, provider: &str, model: &str, key: Option<&str>) -> StructuredConfig {
        StructuredConfig { provider: provider.into(), base_url: base_url.into(), model: model.into(), key: key.map(str::to_string) }
    }

    #[test]
    fn heuristics_exact_single_match() {
        let judge = HeuristicsJudge;
        let result = judge
            .pick("Save", &[candidate(10, "button", "Save"), candidate(20, "button", "Cancel")])
            .expect("heuristic pick");
        assert_eq!(result.id, Some(10));
        assert!(result.confidence >= 0.85);
        assert!(result.absent < 0.5);
        assert!(result.confident(JudgeThresholds::default()));
        let duplicate = judge.pick("Save", &[candidate(1, "button", "Save"), candidate(2, "link", "Save")]).expect("duplicate pick");
        assert!(!duplicate.confident(JudgeThresholds::default()), "two exact matches stay ambiguous");
        let fuzzy = judge.pick("Sve", &[candidate(1, "button", "Save")]).expect("fuzzy pick");
        assert!(!fuzzy.confident(JudgeThresholds::default()), "fuzzy matches stay below the strict gate");
    }

    #[test]
    fn laya_low_confidence_falls_through() {
        let laya_calls = Arc::new(AtomicUsize::new(0));
        let structured_calls = Arc::new(AtomicUsize::new(0));
        let laya = StubJudge {
            name: BACKEND_LAYA,
            calls: laya_calls.clone(),
            pick: PickResult { id: Some(1), scores: vec![0.55, 0.45], absent: 0.1, confidence: 0.55 },
            absent: None,
            risky: None,
        };
        let structured = StubJudge {
            name: "structured:test",
            calls: structured_calls.clone(),
            pick: confident_pick(1, 2),
            absent: None,
            risky: None,
        };
        let judges = Judges::new(vec![Box::new(laya), Box::new(structured)], JudgeThresholds::default());
        let result = judges.pick("Save", &[candidate(1, "button", "Save"), candidate(2, "button", "Cancel")]);
        assert_eq!(result.id, Some(1));
        assert!(result.confident(JudgeThresholds::default()));
        assert_eq!(laya_calls.load(Ordering::Acquire), 1);
        assert_eq!(structured_calls.load(Ordering::Acquire), 1, "low Laya confidence falls through to structured");
    }

    #[test]
    fn judge_cannot_lower_rule_risk() {
        let rules = Risk { kind: "delete".into(), score: 0.9 };
        let lowered = decide_risk(rules.clone(), Some(Risk { kind: "none".into(), score: 0.0 }));
        assert_eq!((lowered.kind.as_str(), lowered.score), ("delete", 0.9));
        let other = decide_risk(rules.clone(), Some(Risk { kind: "send".into(), score: 0.1 }));
        assert_eq!(other.kind, "delete");
        assert!(other.score >= rules.score);
        let raised = decide_risk(Risk::none(), Some(Risk { kind: "send".into(), score: 0.8 }));
        assert_eq!((raised.kind.as_str(), raised.score), ("send", 0.8));
        let window = WindowInfo { title: "Just a CAPTCHA".into(), ..Default::default() };
        let rule = rules_risk("click", None, &window);
        assert_eq!(rule.kind, "captcha");
        let protected = decide_risk(rule, Some(Risk { kind: "send".into(), score: 0.2 }));
        assert_eq!(protected.kind, "captcha");
    }

    #[test]
    fn judge_never_adds_steps() {
        let plan = vec!["click Save".to_string(), "type hello".to_string()];
        let before = plan.clone();
        let combined = decide_risk(Risk::none(), Some(Risk { kind: "send".into(), score: 0.9 }));
        assert_eq!(plan, before);
        let serialized = serde_json::to_value(&combined).unwrap();
        let object = serialized.as_object().unwrap();
        assert_eq!(object.len(), 2);
        assert!(object.contains_key("kind") && object.contains_key("score"));
        assert!(!object.contains_key("actions") && !object.contains_key("steps"));
        assert_eq!(confirm_kind_for_risk("send"), Some(ConfirmKind::Send));
        assert_eq!(confirm_kind_for_risk("not-a-kind"), None);
    }

    #[test]
    fn judge_enabled_off_skips_laya_and_structured() {
        let settings = BrainSettings {
            brain_kind: BrainKind::Local,
            provider: Provider::Compatible,
            provider_id: "lmstudio".into(),
            base_url: "http://127.0.0.1:1234/v1".into(),
            model: "lfm3-omni-2b".into(),
            ..Default::default()
        };
        let behavior = Behavior { judge_enabled: false, ..Default::default() };
        let specs = backend_specs_with_key(&settings, &behavior, Some("secret".into()));
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].name(), BACKEND_HEURISTICS);
        let made = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(AtomicUsize::new(0));
        let thresholds = JudgeThresholds::from_behavior(&behavior);
        let judges = Judges::from_specs(&specs, thresholds, |spec| {
            made.lock().unwrap().push(spec.name());
            Box::new(StubJudge {
                name: BACKEND_HEURISTICS,
                calls: calls.clone(),
                pick: confident_pick(1, 1),
                absent: None,
                risky: None,
            })
        });
        let result = judges.pick("Save", &[candidate(1, "button", "Save")]);
        assert_eq!(result.id, Some(1));
        assert_eq!(*made.lock().unwrap(), vec![BACKEND_HEURISTICS.to_string()]);
        assert_eq!(calls.load(Ordering::Acquire), 1, "only heuristics runs when judge is off");
    }

    #[test]
    fn judge_batches_step_questions() {
        let first_calls = Arc::new(AtomicUsize::new(0));
        let second_calls = Arc::new(AtomicUsize::new(0));
        let first = StubJudge {
            name: BACKEND_HEURISTICS,
            calls: first_calls.clone(),
            pick: PickResult { id: Some(1), scores: vec![0.2, 0.2], absent: 0.6, confidence: 0.2 },
            absent: Some(AbsentResult { absent: false, confidence: 0.9 }),
            risky: Some(Risk::none()),
        };
        let second = StubJudge {
            name: BACKEND_LAYA,
            calls: second_calls.clone(),
            pick: confident_pick(1, 2),
            absent: Some(AbsentResult { absent: false, confidence: 0.9 }),
            risky: Some(Risk { kind: "send".into(), score: 0.8 }),
        };
        let judges = Judges::new(vec![Box::new(first), Box::new(second)], JudgeThresholds::default());
        let request = StepRequest {
            goal: "Save".into(),
            candidates: vec![candidate(1, "button", "Save"), candidate(2, "button", "Cancel")],
            action: Some("click".into()),
            element: Some("Save".into()),
            window: Some(WindowInfo::default()),
            pick: true,
            absent: true,
            risky: true,
        };
        let answers = judges.ask_step(&request);
        assert!(answers.pick.as_ref().is_some_and(|pick| pick.id == Some(1) && pick.confident(JudgeThresholds::default())));
        assert!(answers.absent.is_some() && answers.risky.is_some());
        assert_eq!(first_calls.load(Ordering::Acquire), 1);
        assert_eq!(second_calls.load(Ordering::Acquire), 1);
        assert_eq!(first_calls.load(Ordering::Acquire) + second_calls.load(Ordering::Acquire), 2, "one call per backend, not one per question");
    }

    #[test]
    fn risky_runs_alongside_grounding() {
        let grounded_started = Arc::new(AtomicBool::new(false));
        let risky_started = Arc::new(AtomicBool::new(false));
        let first_for_ground = grounded_started.clone();
        let second_for_ground = risky_started.clone();
        let first_for_risky = grounded_started.clone();
        let second_for_risky = risky_started.clone();
        let (grounded, late) = run_alongside_grounding(
            move || {
                first_for_ground.store(true, Ordering::Release);
                let deadline = Instant::now() + Duration::from_secs(1);
                while !second_for_ground.load(Ordering::Acquire) && Instant::now() < deadline {
                    std::thread::yield_now();
                }
                assert!(second_for_ground.load(Ordering::Acquire), "risky ran while grounding was in flight");
                "Save"
            },
            move || {
                second_for_risky.store(true, Ordering::Release);
                let deadline = Instant::now() + Duration::from_secs(1);
                while !first_for_risky.load(Ordering::Acquire) && Instant::now() < deadline {
                    std::thread::yield_now();
                }
                assert!(first_for_risky.load(Ordering::Acquire), "grounding overlapped the risky lookup");
                Risk { kind: "send".into(), score: 0.96 }
            },
        );
        assert_eq!(grounded, "Save");
        let combined = decide_risk(Risk::none(), late);
        assert_eq!(combined.kind, "send");
        assert!(combined.score >= 0.95);
        let rules = Risk { kind: "delete".into(), score: 0.8 };
        let not_lowered = decide_risk(rules.clone(), Some(Risk { kind: "send".into(), score: 0.1 }));
        assert_eq!(not_lowered.kind, "delete");
        assert!(not_lowered.score >= rules.score);
    }

    #[test]
    fn pick_cache_invalidated_by_new_generation() {
        let calls = Arc::new(AtomicUsize::new(0));
        let judges = Judges::new(
            vec![Box::new(StubJudge {
                name: BACKEND_HEURISTICS,
                calls: calls.clone(),
                pick: confident_pick(1, 1),
                absent: None,
                risky: None,
            })],
            JudgeThresholds::default(),
        );
        let cache = PickCache::new();
        let candidates = vec![candidate(1, "button", "Save")];
        let first = cache.get_or_compute(7, 10, "Save", || judges.pick("Save", &candidates));
        let second = cache.get_or_compute(7, 10, "Save", || judges.pick("Save", &candidates));
        assert_eq!(first, second);
        assert_eq!(calls.load(Ordering::Acquire), 1, "same generation hits the cache");
        let third = cache.get_or_compute(7, 11, "Save", || judges.pick("Save", &candidates));
        assert_eq!(third.id, Some(1));
        assert_eq!(calls.load(Ordering::Acquire), 2, "new generation misses the cache");
    }

    #[test]
    fn structured_backend_parses_schema() {
        let content = json!({
            "pick": { "id": 1, "scores": [0.9, 0.08], "absent": 0.03, "confidence": 0.9 },
            "absent": { "absent": false, "confidence": 0.92 },
            "risky": { "kind": "none", "score": 0.0 }
        })
        .to_string();
        let (base_url, requests, server) = mock_http(vec![(200, completion(&content))]);
        let judge = StructuredJudge::new(structured_config(&base_url, "lmstudio", "lfm3-omni-2b", Some("test-key")));
        let request = StepRequest {
            goal: "Save".into(),
            candidates: vec![candidate(1, "button", "Save"), candidate(2, "button", "Settings")],
            action: Some("click".into()),
            element: Some("Save".into()),
            window: Some(WindowInfo { title: "App".into(), process: "app.exe".into(), ..Default::default() }),
            pick: true,
            absent: true,
            risky: true,
        };
        let answers = judge.ask(&request).expect("structured judge");
        let pick = answers.pick.expect("pick");
        assert_eq!(pick.id, Some(1));
        assert!((pick.scores[0] - 0.9).abs() < 1e-3 && (pick.scores[1] - 0.08).abs() < 1e-3);
        assert!(pick.confident(JudgeThresholds::default()));
        assert_eq!(answers.absent.expect("absent").absent, false);
        assert_eq!(answers.risky.expect("risky").kind, "none");
        server.join().expect("mock server");
        let captured = requests.lock().unwrap();
        assert_eq!(captured.len(), 1);
        let body = &captured[0];
        assert_eq!(body["model"], "lfm3-omni-2b");
        assert_eq!(body["temperature"], 0);
        assert!(body["max_tokens"].as_u64().is_some_and(|tokens| tokens <= 512));
        assert_eq!(body["response_format"]["type"], "json_schema");
        assert_eq!(body["response_format"]["json_schema"]["name"], "charlie_judge");
        assert_eq!(body["response_format"]["json_schema"]["strict"], true);
        assert!(body["response_format"]["json_schema"]["schema"]["properties"].get("pick").is_some());
        assert!(body["messages"][0]["content"].is_string() && body["messages"][1]["content"].is_string());
        assert!(!body.to_string().contains("image_url"), "judge sends text only");
        drop(captured);

        let refused = json!({ "error": { "message": "response_format json_schema is not supported" } }).to_string();
        let ok = completion(&json!({ "pick": { "id": 1, "scores": [0.95], "absent": 0.02, "confidence": 0.95 } }).to_string());
        let (base_url, requests, server) = mock_http(vec![(400, refused), (200, ok)]);
        let judge = StructuredJudge::new(structured_config(&base_url, "lmstudio", "lfm3-omni-2b", None));
        let pick = judge.pick("Save", &[candidate(1, "button", "Save")]).expect("plain JSON fallback");
        assert_eq!(pick.id, Some(1));
        server.join().expect("fallback server");
        let captured = requests.lock().unwrap();
        assert_eq!(captured.len(), 2, "schema refusal retries once without response_format");
        assert!(captured[0].get("response_format").is_some());
        assert!(captured[1].get("response_format").is_none());
    }

    #[test]
    fn structured_backend_uses_brain_provider() {
        let reply = completion(&json!({ "pick": { "id": 7, "scores": [0.96], "absent": 0.01, "confidence": 0.96 } }).to_string());
        let (base_url, requests, server) = mock_http(vec![(200, reply)]);
        let settings = BrainSettings {
            brain_kind: BrainKind::Local,
            provider: Provider::Compatible,
            provider_id: "lmstudio".into(),
            base_url: base_url.clone(),
            model: "lfm3-omni-2b".into(),
            ..Default::default()
        };
        let config = structured_config_for(&settings).expect("local brain config");
        assert_eq!((config.provider.as_str(), config.model.as_str(), config.base_url.as_str()), ("lmstudio", "lfm3-omni-2b", base_url.as_str()));
        let specs = backend_specs(&settings, &Behavior::default());
        assert_eq!(specs.last().unwrap().name(), "structured:lmstudio");
        let keyed = backend_specs_with_key(&settings, &Behavior::default(), Some("key".into()));
        assert!(matches!(keyed.last(), Some(BackendSpec::Structured(config)) if config.key.as_deref() == Some("key")));
        let blank = backend_specs_with_key(&settings, &Behavior::default(), Some("  ".into()));
        assert!(matches!(blank.last(), Some(BackendSpec::Structured(config)) if config.key.is_none()));
        let judge = StructuredJudge::new(config);
        let pick = judge.pick("Save", &[candidate(7, "button", "Save")]).expect("brain judge");
        assert_eq!(pick.id, Some(7));
        server.join().expect("mock server");
        let captured = requests.lock().unwrap();
        assert_eq!(captured[0]["model"], "lfm3-omni-2b");
        drop(captured);
        let cloud = BrainSettings {
            brain_kind: BrainKind::Cloud,
            provider: Provider::Compatible,
            provider_id: "openai".into(),
            base_url: "https://api.openai.com/v1".into(),
            model: "gpt-4o-mini".into(),
            ..Default::default()
        };
        let cloud_config = structured_config_for(&cloud).expect("cloud brain config");
        assert_eq!((cloud_config.provider.as_str(), cloud_config.model.as_str()), ("openai", "gpt-4o-mini"));
        let cli = BrainSettings { brain_kind: BrainKind::Cli, provider: Provider::Codex, ..Default::default() };
        assert!(structured_config_for(&cli).is_none(), "CLI brains never run the structured judge");
        assert_eq!(key_for_origin("https://api.openai.com/v1", "https://api.openai.com/v1/", Some("key".into())), Some("key".into()));
        assert_eq!(key_for_origin("https://api.openai.com/v1", "https://other.test/v1", Some("key".into())), None);
    }

    #[test]
    fn gemini_live_judge_has_no_network_by_default() {
        let mut settings = BrainSettings {
            brain_kind: BrainKind::GeminiLive,
            provider: Provider::Compatible,
            provider_id: "gemini".into(),
            base_url: "https://generativelanguage.googleapis.com/v1beta/openai".into(),
            model: "gemini-2.5-flash".into(),
            ..Default::default()
        };
        let behavior = Behavior::default();
        let config = structured_config_for(&settings).expect("configured model doubles as the decision model");
        assert_eq!(config.model, "gemini-2.5-flash");
        for backup in [None, Some("cloud".to_string()), Some("cli".to_string())] {
            settings.backup_brain = backup;
            let specs = backend_specs_with_key(&settings, &behavior, Some("key".into()));
            assert_eq!(
                specs.iter().map(BackendSpec::name).collect::<Vec<_>>(),
                vec![BACKEND_HEURISTICS.to_string(), BACKEND_LAYA.to_string(), "structured:gemini".to_string()]
            );
            let keyed = specs.iter().any(|spec| matches!(spec, BackendSpec::Structured(c) if c.key.as_deref() == Some("key")));
            assert!(keyed);
        }
        settings.provider = Provider::Codex;
        assert!(structured_config_for(&settings).is_none(), "CLI providers never run the structured judge");
    }

    #[test]
    fn gemini_live_uses_local_backup_brain_as_judge() {
        let settings = BrainSettings {
            brain_kind: BrainKind::GeminiLive,
            provider: Provider::Compatible,
            provider_id: "lmstudio".into(),
            base_url: "http://127.0.0.1:1234/v1".into(),
            model: "lfm3-omni-2b".into(),
            backup_brain: Some("local".into()),
            ..Default::default()
        };
        let config = structured_config_for(&settings).expect("local backup judge");
        assert_eq!((config.provider.as_str(), config.model.as_str(), config.base_url.as_str()), ("lmstudio", "lfm3-omni-2b", "http://127.0.0.1:1234/v1"));
        let specs = backend_specs(&settings, &Behavior::default());
        let names = specs.iter().map(BackendSpec::name).collect::<Vec<_>>();
        assert_eq!(names, vec!["heuristics".to_string(), "laya".to_string(), "structured:lmstudio".to_string()]);
    }

    #[test]
    fn no_jev_backend() {
        let settings = BrainSettings {
            brain_kind: BrainKind::Local,
            provider: Provider::Compatible,
            provider_id: "lmstudio".into(),
            base_url: "http://127.0.0.1:1234/v1".into(),
            model: "lfm3-omni-2b".into(),
            ..Default::default()
        };
        let names: Vec<String> = backend_specs(&settings, &Behavior::default()).iter().map(BackendSpec::name).collect();
        assert_eq!(names, vec!["heuristics".to_string(), "laya".to_string(), "structured:lmstudio".to_string()]);
        assert!(names.iter().all(|name| !name.to_ascii_lowercase().contains("jev")));
        assert!(names.iter().all(|name| name == "heuristics" || name == "laya" || name.starts_with("structured:")));
        let settings_json = serde_json::to_value(&settings).unwrap();
        assert!(settings_json.get("judge_url").is_none() && settings_json.get("judge_address").is_none());
    }

    #[test]
    fn addressed_question_parses() {
        let parsed = parse_addressed_result(&json!({ "addressed": true, "confidence": 1.4 })).expect("addressed parse");
        assert!(parsed.addressed);
        assert_eq!(parsed.confidence, 1.0);
        let heuristic = HeuristicsJudge;
        let question = heuristic.addressed("Charlie, can you open settings?", "").expect("addressed");
        assert!(question.addressed && question.confidence >= 0.8);
        let aside = heuristic.addressed("I will call you later", "").expect("aside");
        assert!(!aside.addressed);
        let other = heuristic.addressed("Can you click Save?", "").expect("question");
        assert!(other.addressed);
        let reply = completion(&json!({ "addressed": true, "confidence": 0.91 }).to_string());
        let (base_url, requests, server) = mock_http(vec![(200, reply)]);
        let judge = StructuredJudge::new(structured_config(&base_url, "lmstudio", "lfm3-omni-2b", None));
        let result = judge.addressed("Are you talking to me?", "").expect("structured addressed");
        assert!(result.addressed);
        assert!((result.confidence - 0.91).abs() < 1e-3);
        server.join().expect("mock server");
        let captured = requests.lock().unwrap();
        assert_eq!(captured[0]["response_format"]["json_schema"]["name"], "charlie_addressed");
        assert!(captured[0]["response_format"]["json_schema"]["schema"]["properties"].get("addressed").is_some());
    }

    #[test]
    fn judge_log_records_question_backend_and_ms_without_text() {
        let path = std::env::temp_dir().join(format!("charlie-judge-{}.jsonl", uuid::Uuid::new_v4()));
        let entry = JudgeLogEntry {
            question: "pick".into(),
            backend: "structured:lmstudio".into(),
            scores: vec![0.9, 0.1],
            confidence: 0.9,
            ok: true,
            ms: 42,
            at_ms: 7,
        };
        log_decision_to(&path, &entry).expect("log decision");
        let text = std::fs::read_to_string(&path).expect("read log");
        let _ = std::fs::remove_file(&path);
        let parsed: Value = serde_json::from_str(text.trim()).expect("json line");
        assert_eq!(parsed["question"], "pick");
        assert_eq!(parsed["backend"], "structured:lmstudio");
        assert_eq!(parsed["ms"], 42);
        assert!(parsed.get("goal").is_none() && parsed.get("text").is_none() && parsed.get("scores").is_some());
    }
}

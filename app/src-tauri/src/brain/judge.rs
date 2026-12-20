//! Local decision judge: deterministic heuristics, then the optional Laya local
//! reranker, then the configured text brain as an OpenAI-compatible judge.
//!
//! Every decision is logged as numbers, the question kind, the backend and
//! timings, with no goals, typed text or screenshots.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::behavior::Behavior;
use crate::fast_lane::Candidate as FastCandidate;

use super::{BrainKind, BrainSettings, Provider};

pub(crate) const BACKEND_HEURISTICS: &str = "heuristics";
pub(crate) const BACKEND_LAYA: &str = "laya";
const MAX_JUDGE_CANDIDATES: usize = 8;
const MAX_JUDGE_TOKENS: u32 = 256;
const JUDGE_REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
const JUDGE_LOG_FILE: &str = "judge.jsonl";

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
pub(crate) struct DoneResult {
    pub done: bool,
    pub confidence: f32,
}

fn finite_clamp01(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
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

fn top_candidate_indices(goal: &str, candidates: &[Candidate], limit: usize) -> Vec<usize> {
    let mut ranked: Vec<(usize, f32)> = candidates.iter().enumerate().map(|(index, candidate)| (index, heuristic_score(goal, candidate))).collect();
    ranked.sort_by(|left, right| right.1.partial_cmp(&left.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| left.0.cmp(&right.0)));
    ranked.into_iter().take(limit).map(|(index, _)| index).collect()
}

fn top_candidates(goal: &str, candidates: &[Candidate], limit: usize) -> Vec<Candidate> {
    top_candidate_indices(goal, candidates, limit)
        .into_iter()
        .filter_map(|index| candidates.get(index).cloned())
        .collect()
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

pub(crate) trait Judge: Send + Sync {
    fn name(&self) -> &str;
    fn pick(&self, goal: &str, candidates: &[Candidate]) -> Result<PickResult, String>;
    fn done(&self, _goal: &str, _step: &str, _before: &str, _after: &str, _evidence: &str) -> Result<DoneResult, String> {
        Err("this judge does not answer done".into())
    }
    fn stale(&self, _plan: &str, _items: &[Candidate]) -> Result<bool, String> {
        Err("this judge does not answer stale".into())
    }
}

pub(crate) struct HeuristicsJudge;

impl Judge for HeuristicsJudge {
    fn name(&self) -> &str {
        BACKEND_HEURISTICS
    }

    fn pick(&self, goal: &str, candidates: &[Candidate]) -> Result<PickResult, String> {
        Ok(heuristic_pick(goal, candidates))
    }

    fn done(&self, goal: &str, step: &str, before: &str, after: &str, evidence: &str) -> Result<DoneResult, String> {
        Ok(heuristics_done(goal, step, before, after, evidence))
    }

    fn stale(&self, plan: &str, items: &[Candidate]) -> Result<bool, String> {
        Ok(heuristics_stale(plan, items))
    }
}

pub(crate) struct LayaJudge;

impl Judge for LayaJudge {
    fn name(&self) -> &str {
        BACKEND_LAYA
    }

    fn pick(&self, goal: &str, candidates: &[Candidate]) -> Result<PickResult, String> {
        if candidates.is_empty() {
            return Ok(PickResult::empty(0));
        }
        if !crate::laya::available() {
            return Err("Laya model files are missing".into());
        }
        let indices = top_candidate_indices(goal, candidates, MAX_JUDGE_CANDIDATES);
        let fast: Vec<FastCandidate> = indices.iter().map(|&index| to_fast_lane(&candidates[index])).collect();
        let scored = crate::fast_lane::laya_score_candidates(goal, &fast)?;
        let mut scores = vec![0.0f32; candidates.len()];
        for (slot, &orig_index) in indices.iter().enumerate() {
            if let Some(&score) = scored.scores.get(slot) {
                scores[orig_index] = score;
            }
        }
        let (best_index, best_score) = scores
            .iter()
            .enumerate()
            .max_by(|(left_index, left), (right_index, right)| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal).then_with(|| right_index.cmp(left_index)))
            .map_or((None, 0.0), |(index, score)| (Some(index), *score));
        Ok(PickResult {
            id: best_index.filter(|_| best_score > 0.0).map(|index| candidates[index].id),
            scores,
            absent: finite_clamp01(scored.absent),
            confidence: finite_clamp01(best_score),
        })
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

    fn pick(&self, goal: &str, candidates: &[Candidate]) -> Result<PickResult, String> {
        let top = top_candidates(goal, candidates, MAX_JUDGE_CANDIDATES);
        let prompt = format!("Goal: {}\nCandidates (scores must be one probability per listed candidate in this order):\n{}", clip_prompt(goal), item_lines(&top));
        let schema = json!({
            "type": "object",
            "properties": { "pick": pick_schema(top.len()) },
            "required": ["pick"],
            "additionalProperties": false
        });
        let value = self.ask_json(
            "You are Charlie's local UI decision judge. Pick only from the listed candidates; never invent elements, actions or coordinates. Return JSON only.",
            &prompt,
            "charlie_judge",
            schema,
        )?;
        let pick_value = value.get("pick").unwrap_or(&value);
        Ok(parse_pick_result(pick_value, candidates, &top))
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

fn parse_done_result(value: &Value) -> Result<DoneResult, String> {
    let done = value.get("done").and_then(Value::as_bool).ok_or_else(|| "judge reply missing done".to_string())?;
    Ok(DoneResult { done, confidence: number01(value.get("confidence")) })
}

fn parse_stale_result(value: &Value) -> Result<bool, String> {
    value.get("stale").and_then(Value::as_bool).ok_or_else(|| "judge reply missing stale".to_string())
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum BackendSpec {
    Heuristics,
    Laya,
    Structured(StructuredConfig),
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
        BrainKind::GeminiLive => {
            if settings.backup_brain.as_deref() != Some("local") {
                return None;
            }
            if !super::is_local_endpoint(&settings.base_url) || !super::sends_local_schema(settings) {
                return None;
            }
        }
        BrainKind::Cloud | BrainKind::Local => {}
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
    let line = serde_json::to_string(entry).map_err(|error| error.to_string())?;
    crate::log_file::append_line(path, &line)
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
        let mut best: Option<(PickResult, String)> = None;
        for backend in &self.backends {
            let started = Instant::now();
            match backend.pick(goal, candidates) {
                Ok(result) => {
                    let confident = result.confident(self.thresholds);
                    self.log("pick", backend.name(), result.scores.clone(), result.confidence, confident, elapsed_ms(started));
                    let better = best.as_ref().is_none_or(|(existing, _)| result.confidence > existing.confidence);
                    if better {
                        best = Some((result.clone(), backend.name().to_string()));
                    }
                    if confident {
                        return (result, backend.name().to_string());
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

pub(crate) fn pick_configured(window: isize, generation: u64, goal: &str, candidates: &[Candidate]) -> PickResult {
    let behavior = crate::behavior::load();
    if !behavior.judge_enabled {
        let judges = Judges::new(vec![Box::new(HeuristicsJudge)], JudgeThresholds::from_behavior(&behavior)).with_log(Some(default_log_path()));
        return judges.pick(goal, candidates);
    }
    let cache = PICK_CACHE.get_or_init(PickCache::new);
    cache.get_or_compute(window, generation, goal, || {
        let settings = current_settings();
        if settings.brain_kind == BrainKind::GeminiLive {
            // Live answers fast: instant lexical ranking only; an ambiguous pick goes back to Live as a numbered list.
            return Judges::new(vec![Box::new(HeuristicsJudge)], JudgeThresholds::from_behavior(&behavior))
                .with_log(Some(default_log_path()))
                .pick(goal, candidates);
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn candidate(id: usize, role: &str, name: &str) -> Candidate {
        Candidate::new(id, role, name, "", (0, 0, 80, 30))
    }

    struct StubJudge {
        name: &'static str,
        calls: Arc<AtomicUsize>,
        pick: PickResult,
    }

    impl Judge for StubJudge {
        fn name(&self) -> &str {
            self.name
        }

        fn pick(&self, _goal: &str, _candidates: &[Candidate]) -> Result<PickResult, String> {
            self.calls.fetch_add(1, Ordering::AcqRel);
            Ok(self.pick.clone())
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

    fn spec_names(specs: &[BackendSpec]) -> Vec<String> {
        specs
            .iter()
            .map(|spec| match spec {
                BackendSpec::Heuristics => BACKEND_HEURISTICS.to_string(),
                BackendSpec::Laya => BACKEND_LAYA.to_string(),
                BackendSpec::Structured(config) => config.backend_name(),
            })
            .collect()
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
        };
        let structured = StubJudge { name: "structured:test", calls: structured_calls.clone(), pick: confident_pick(1, 2) };
        let judges = Judges::new(vec![Box::new(laya), Box::new(structured)], JudgeThresholds::default());
        let result = judges.pick("Save", &[candidate(1, "button", "Save"), candidate(2, "button", "Cancel")]);
        assert_eq!(result.id, Some(1));
        assert!(result.confident(JudgeThresholds::default()));
        assert_eq!(laya_calls.load(Ordering::Acquire), 1);
        assert_eq!(structured_calls.load(Ordering::Acquire), 1, "low Laya confidence falls through to structured");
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
        assert_eq!(spec_names(&specs), vec![BACKEND_HEURISTICS.to_string()]);
        let calls = Arc::new(AtomicUsize::new(0));
        let thresholds = JudgeThresholds::from_behavior(&behavior);
        let judges = Judges::new(
            vec![Box::new(StubJudge { name: BACKEND_HEURISTICS, calls: calls.clone(), pick: confident_pick(1, 1) })],
            thresholds,
        );
        let result = judges.pick("Save", &[candidate(1, "button", "Save")]);
        assert_eq!(result.id, Some(1));
        assert_eq!(calls.load(Ordering::Acquire), 1, "only heuristics runs when judge is off");
    }

    #[test]
    fn pick_cache_invalidated_by_new_generation() {
        let calls = Arc::new(AtomicUsize::new(0));
        let judges = Judges::new(
            vec![Box::new(StubJudge { name: BACKEND_HEURISTICS, calls: calls.clone(), pick: confident_pick(1, 1) })],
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
            "pick": { "id": 1, "scores": [0.9, 0.08], "absent": 0.03, "confidence": 0.9 }
        })
        .to_string();
        let (base_url, requests, server) = mock_http(vec![(200, completion(&content))]);
        let judge = StructuredJudge::new(structured_config(&base_url, "lmstudio", "lfm3-omni-2b", Some("test-key")));
        let pick = judge.pick("Save", &[candidate(1, "button", "Save"), candidate(2, "button", "Settings")]).expect("structured judge");
        assert_eq!(pick.id, Some(1));
        assert!((pick.scores[0] - 0.9).abs() < 1e-3 && (pick.scores[1] - 0.08).abs() < 1e-3);
        assert!(pick.confident(JudgeThresholds::default()));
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
        let specs = backend_specs_with_key(&settings, &Behavior::default(), None);
        assert_eq!(spec_names(&specs), vec!["heuristics".to_string(), "laya".to_string(), "structured:lmstudio".to_string()]);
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
        assert!(structured_config_for(&settings).is_none());
        for backup in [None, Some("cloud".to_string()), Some("cli".to_string())] {
            settings.backup_brain = backup;
            assert!(structured_config_for(&settings).is_none());
            let specs = backend_specs_with_key(&settings, &behavior, Some("key".into()));
            assert_eq!(spec_names(&specs), vec![BACKEND_HEURISTICS.to_string(), BACKEND_LAYA.to_string()]);
            assert!(specs.iter().all(|spec| !matches!(spec, BackendSpec::Structured(_))));
        }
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
        let specs = backend_specs_with_key(&settings, &Behavior::default(), None);
        assert_eq!(spec_names(&specs), vec!["heuristics".to_string(), "laya".to_string(), "structured:lmstudio".to_string()]);
        let cloud_backup = BrainSettings { backup_brain: Some("cloud".into()), ..settings.clone() };
        assert!(structured_config_for(&cloud_backup).is_none(), "Gemini Live never calls a cloud backup as judge");
        let misleading_local = BrainSettings { base_url: "https://api.openai.com/v1".into(), ..settings };
        assert!(structured_config_for(&misleading_local).is_none(), "a local backup must still point at a local endpoint");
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
        let names = spec_names(&backend_specs_with_key(&settings, &Behavior::default(), None));
        assert_eq!(names, vec!["heuristics".to_string(), "laya".to_string(), "structured:lmstudio".to_string()]);
        assert!(names.iter().all(|name| !name.to_ascii_lowercase().contains("jev")));
        assert!(names.iter().all(|name| name == "heuristics" || name == "laya" || name.starts_with("structured:")));
        let settings_json = serde_json::to_value(&settings).unwrap();
        assert!(settings_json.get("judge_url").is_none() && settings_json.get("judge_address").is_none());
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

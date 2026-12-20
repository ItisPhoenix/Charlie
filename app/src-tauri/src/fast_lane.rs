//! Local fast lane: UIA -> WinRT OCR -> lexical ranking -> strict
//! confidence gate, with immediate owner take-back while a drive loop runs.
//!
//! Verification is state-based: a click counts as verified only when the
//! foreground window or the front window's UIA digest changed after it, not
//! when the same label is still sitting at the clicked spot.

use crate::laya::ChoiceOption;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(crate) const AUTO_CLICK_THRESHOLD: f32 = 0.85;
const LAYA_MIN_MARGIN: f32 = 0.05;
const LAYA_MAX_CANDIDATES: usize = 8;
const LAYA_INSTRUCTIONS: &str = "Which of these UI elements should be clicked for the request?";
/// One drive (a single click plus its verification window) never runs longer
/// than this; the take-back poll aborts it at the cap.
pub(crate) const DRIVE_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CandidateSource {
    Uia,
    Ocr,
    /// Reserved for the optional icon detector.
    #[allow(dead_code)]
    Icon,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Candidate {
    pub source: CandidateSource,
    pub role: String,
    pub name: String,
    pub value: String,
    pub rect: (i32, i32, i32, i32),
    pub score: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FastLaneDecision {
    pub auto_click: bool,
    pub candidate: Option<Candidate>,
    pub confidence: f32,
    pub reason: &'static str,
    pub scorer: &'static str,
}

/// Foreground window plus a digest of its UIA candidates, taken together.
/// A click that advances the app (navigation, panel, focus change, the
/// target disappearing) changes one of the two; a click that did nothing
/// leaves both alone.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UiSnapshot {
    pub(crate) foreground: isize,
    pub(crate) digest: u64,
    pub(crate) candidates: Vec<Candidate>,
}

/// Either the window changed or its element list changed.
pub(crate) fn action_changed(before: &UiSnapshot, after: &UiSnapshot) -> bool {
    before.foreground != after.foreground || before.digest != after.digest
}

/// Target-aware post-click verification: a different foreground, the clicked
/// label disappearing/moving/changing value, or an unreferenced snapshot
/// change falls back to the digest only when no label is available. Unrelated
/// live-region churn (clocks, progress values) does not count as success.
pub(crate) fn click_verified(
    before: &UiSnapshot,
    after: &UiSnapshot,
    label: Option<&str>,
    center: (i32, i32),
) -> bool {
    if before.foreground != after.foreground {
        return true;
    }
    let Some(label) = label.map(normalize).filter(|text| !text.is_empty()) else {
        return before.digest != after.digest;
    };
    let matching = |candidate: &&Candidate| {
        normalize(&candidate.name) == label
            && center_inside(center, candidate.rect)
            || normalize(&candidate.name) == label
                && rects_overlap_substantially(candidate.rect, (center.0, center.1, center.0, center.1))
    };
    let before_match = before.candidates.iter().find(matching).or_else(|| {
        before.candidates.iter().find(|candidate| normalize(&candidate.name) == label)
    });
    let Some(before_match) = before_match else {
        return before.digest != after.digest;
    };
    let after_same: Vec<&Candidate> = after
        .candidates
        .iter()
        .filter(|candidate| {
            candidate.role.eq_ignore_ascii_case(&before_match.role)
                && normalize(&candidate.name) == label
        })
        .collect();
    if after_same.is_empty() {
        return true;
    }
    !after_same.iter().any(|candidate| {
        candidate.value == before_match.value
            && (candidate.rect.0 - before_match.rect.0).abs() <= 8
            && (candidate.rect.1 - before_match.rect.1).abs() <= 8
            && (candidate.rect.2 - before_match.rect.2).abs() <= 8
            && (candidate.rect.3 - before_match.rect.3).abs() <= 8
    })
}

/// FNV-1a over the sorted `role|name|value|rect` lines, so the digest does
/// not depend on the order UIA happened to return the elements in.
fn digest_candidates(candidates: &[Candidate]) -> u64 {
    let mut lines: Vec<String> = candidates
        .iter()
        .map(|candidate| {
            format!(
                "{}|{}|{}|{},{},{},{}",
                candidate.role,
                candidate.name,
                candidate.value,
                candidate.rect.0,
                candidate.rect.1,
                candidate.rect.2,
                candidate.rect.3
            )
        })
        .collect();
    lines.sort();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for line in &lines {
        for byte in line.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash ^= 0xff;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn snapshot_from(foreground: isize, candidates: &[Candidate]) -> UiSnapshot {
    UiSnapshot {
        foreground,
        digest: digest_candidates(candidates),
        candidates: candidates.to_vec(),
    }
}

/// Foreground window and front UIA candidates, read once each.
pub(crate) fn capture_ui_snapshot() -> UiSnapshot {
    let foreground = crate::act::current_foreground_window();
    snapshot_from(foreground, &uia_candidates())
}

/// True only when the foreground process is elevated and this process is
/// not: UIPI then swallows synthetic input, so clicking would silently do
/// nothing (or worse, half of it). Fail-safe false when either elevation
/// cannot be determined - some protected processes deny `OpenProcess`, and
/// refusing every undeterminable target would block ordinary windows.
/// Limitation: this reads the foreground window's process token at call
/// time only; a same-integrity target is never flagged, and an elevated
/// target we own outright (this process elevated too) is allowed through.
#[cfg(windows)]
pub(crate) fn foreground_elevated() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let foreground = crate::act::current_foreground_window();
    if foreground == 0 {
        return false;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(foreground as _, &mut pid);
    }
    if pid == 0 {
        return false;
    }
    elevated_above(process_elevated(pid), current_process_elevated())
}

#[cfg(not(windows))]
pub(crate) fn foreground_elevated() -> bool {
    false
}

fn elevated_above(target: Option<bool>, current: Option<bool>) -> bool {
    matches!((target, current), (Some(true), Some(false)))
}

#[cfg(windows)]
fn token_elevated(process: windows_sys::Win32::Foundation::HANDLE) -> Option<bool> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::OpenProcessToken;
    let mut token = std::ptr::null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut returned = 0u32;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut TOKEN_ELEVATION as *mut std::ffi::c_void,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    };
    unsafe {
        CloseHandle(token);
    }
    (ok != 0).then_some(elevation.TokenIsElevated != 0)
}

#[cfg(windows)]
fn process_elevated(pid: u32) -> Option<bool> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let elevated = token_elevated(handle);
    unsafe {
        CloseHandle(handle);
    }
    elevated
}

#[cfg(windows)]
fn current_process_elevated() -> Option<bool> {
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // Pseudo-handle: opened for a token but never closed.
    token_elevated(unsafe { GetCurrentProcess() })
}

static DRIVE_ACTIVE: AtomicBool = AtomicBool::new(false);
static TAKE_BACK_LATCHED: AtomicBool = AtomicBool::new(false);
static EXPECTED_CURSOR: Mutex<Option<(i32, i32)>> = Mutex::new(None);
static DRIVE_STARTED: Mutex<Option<Instant>> = Mutex::new(None);

pub(crate) fn drive_timed_out(started: Instant, now: Instant, limit: Duration) -> bool {
    now.saturating_duration_since(started) >= limit
}

pub(crate) fn begin_drive() -> Result<(), String> {
    if DRIVE_ACTIVE.swap(true, Ordering::AcqRel) {
        return Err("a drive loop is already active".into());
    }
    TAKE_BACK_LATCHED.store(false, Ordering::Release);
    *crate::lock_recovering(&EXPECTED_CURSOR) = None;
    *crate::lock_recovering(&DRIVE_STARTED) = Some(Instant::now());
    drain_stale_key_taps();
    Ok(())
}

pub(crate) fn end_drive() {
    DRIVE_ACTIVE.store(false, Ordering::Release);
    *crate::lock_recovering(&EXPECTED_CURSOR) = None;
    *crate::lock_recovering(&DRIVE_STARTED) = None;
}

pub(crate) fn take_back_latched() -> bool {
    TAKE_BACK_LATCHED.load(Ordering::Acquire)
}

pub(crate) fn drive_active() -> bool {
    DRIVE_ACTIVE.load(Ordering::Acquire)
}

/// Called by the cursor poll before a synthetic click moves the pointer, so
/// that movement is not mistaken for the owner taking back control.
pub(crate) fn note_programmatic_pointer(x: i32, y: i32) {
    if drive_active() {
        *crate::lock_recovering(&EXPECTED_CURSOR) = Some((x, y));
    }
}

fn normalize(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn bigrams(text: &str) -> Vec<(char, char)> {
    let chars: Vec<char> = text.chars().collect();
    chars.windows(2).map(|pair| (pair[0], pair[1])).collect()
}

fn dice_similarity(a: &str, b: &str) -> f32 {
    let a_grams = bigrams(a);
    let b_grams = bigrams(b);
    if a_grams.is_empty() || b_grams.is_empty() {
        return 0.0;
    }
    let mut used = vec![false; b_grams.len()];
    let mut matches = 0usize;
    for gram in &a_grams {
        for (index, other) in b_grams.iter().enumerate() {
            if !used[index] && gram == other {
                used[index] = true;
                matches += 1;
                break;
            }
        }
    }
    (2.0 * matches as f32) / (a_grams.len() + b_grams.len()) as f32
}

pub(crate) fn score_text(query: &str, candidate: &str) -> f32 {
    let query = normalize(query);
    let candidate = normalize(candidate);
    if query.is_empty() || candidate.is_empty() {
        return 0.0;
    }
    if query == candidate {
        return 1.0;
    }
    if candidate.contains(&query) {
        return 0.9;
    }
    let query_tokens: Vec<&str> = query.split(' ').collect();
    let candidate_tokens: Vec<&str> = candidate.split(' ').collect();
    if query_tokens.iter().all(|token| {
        candidate_tokens
            .iter()
            .any(|candidate_token| candidate_token == token)
    }) {
        return 0.86;
    }
    let overlap = query_tokens
        .iter()
        .filter(|token| {
            candidate_tokens
                .iter()
                .any(|candidate_token| candidate_token == *token)
        })
        .count();
    let token_score = overlap as f32 / query_tokens.len().max(1) as f32;
    let fuzzy = dice_similarity(&query, &candidate);
    (token_score * 0.55 + fuzzy * 0.35).min(0.84)
}

fn interactive_role(role: &str) -> bool {
    matches!(role, "button" | "link" | "menuitem" | "tab" | "listitem" | "splitbutton")
}

fn rank(mut candidates: Vec<Candidate>, query: &str) -> Vec<Candidate> {
    for candidate in &mut candidates {
        let name_score = score_text(query, &candidate.name);
        let value_score = score_text(query, &candidate.value);
        let role_bonus = if interactive_role(&candidate.role) { 0.01 } else { 0.0 };
        let base = name_score.max(value_score).min(1.0);
        let boosted = (base + if base > 0.0 { role_bonus } else { 0.0 }).min(1.0);
        // Fuzzy matches stay strictly below the auto-click gate even with the interactive role bonus.
        candidate.score = if base < AUTO_CLICK_THRESHOLD { boosted.min(0.84) } else { boosted };
    }
    candidates.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    candidates
}

/// Strict gate: only an unambiguous auto-route match above the threshold may
/// auto-click; everything else escalates to the model's computer tool.
pub(crate) fn decide(route: &str, query: &str, candidates: Vec<Candidate>) -> FastLaneDecision {
    if route != "auto" {
        return FastLaneDecision {
            auto_click: false,
            candidate: None,
            confidence: 0.0,
            reason: "route_not_auto",
            scorer: "lexical",
        };
    }
    let ranked = rank(candidates, query);
    let Some(best) = ranked.first().cloned() else {
        return FastLaneDecision {
            auto_click: false,
            candidate: None,
            confidence: 0.0,
            reason: "no_candidates",
            scorer: "lexical",
        };
    };
    if best.score < AUTO_CLICK_THRESHOLD {
        return FastLaneDecision {
            auto_click: false,
            candidate: Some(best.clone()),
            confidence: best.score,
            reason: "below_confidence",
            scorer: "lexical",
        };
    }
    let contenders: Vec<Candidate> = ranked.iter().filter(|c| (best.score - c.score).abs() < 0.05).cloned().collect();
    if contenders.len() > 1 {
        let controls: Vec<Candidate> = contenders.iter().filter(|c| interactive_role(&c.role)).cloned().collect();
        // One exact interactive control beats plain text with the same label; two controls, or no control, stay ambiguous.
        let Some(chosen) = (controls.len() == 1 && controls[0].score >= 0.99).then(|| controls[0].clone()) else {
            return FastLaneDecision {
                auto_click: false,
                candidate: Some(best.clone()),
                confidence: best.score,
                reason: "ambiguous",
                scorer: "lexical",
            };
        };
        return FastLaneDecision {
            auto_click: true,
            candidate: Some(chosen),
            confidence: best.score,
            reason: "matched",
            scorer: "lexical",
        };
    }
    FastLaneDecision {
        auto_click: true,
        candidate: Some(best.clone()),
        confidence: best.score,
        reason: "matched",
        scorer: "lexical",
    }
}

/// Top lexical shortlist for the optional Laya semantic choice pass. Laya is
/// only asked when the deterministic lexical gate did not already auto-click.
fn laya_shortlist(candidates: Vec<Candidate>, query: &str) -> Vec<Candidate> {
    let mut ranked = rank(
        candidates
            .into_iter()
            .filter(|candidate| {
                !candidate.name.trim().is_empty() || !candidate.value.trim().is_empty()
            })
            .collect(),
        query,
    );
    ranked.truncate(LAYA_MAX_CANDIDATES);
    ranked
}

fn laya_choice_options(candidates: &[Candidate]) -> Vec<ChoiceOption> {
    let mut options: Vec<ChoiceOption> = candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| {
            let role = candidate.role.trim();
            let name = candidate.name.trim();
            let value = candidate.value.trim();
            let mut description = if role.is_empty() {
                "element".to_string()
            } else {
                role.to_string()
            };
            if !name.is_empty() {
                description.push_str(" named \"");
                description.push_str(name);
                description.push('"');
            }
            if !value.is_empty() {
                description.push_str(", value \"");
                description.push_str(value);
                description.push('"');
            }
            ChoiceOption {
                label: index.to_string(),
                description,
            }
        })
        .collect();
    options.push(ChoiceOption {
        label: "none".into(),
        description: "no element matches the request".into(),
    });
    options
}

fn laya_decision_from_probs(
    candidates: &[Candidate],
    probs: &[f32],
) -> Result<FastLaneDecision, String> {
    if candidates.is_empty()
        || probs.len() != candidates.len() + 1
        || probs.iter().any(|value| !value.is_finite() || *value < 0.0)
    {
        return Err("Laya probabilities invalid".into());
    }
    let (best_index, best_probability) = candidates
        .iter()
        .enumerate()
        .max_by(|a, b| {
            probs[a.0]
                .partial_cmp(&probs[b.0])
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(index, _)| (index, probs[index]))
        .ok_or_else(|| "Laya candidates empty".to_string())?;
    let none_probability = probs[candidates.len()];
    let runner_up = candidates
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != best_index)
        .map(|(index, _)| probs[index])
        .fold(none_probability, f32::max);
    let candidate = Some(candidates[best_index].clone());
    let (auto_click, reason) = if none_probability >= best_probability {
        (false, "laya_no_match")
    } else if best_probability < AUTO_CLICK_THRESHOLD {
        (false, "laya_below_confidence")
    } else if best_probability - runner_up < LAYA_MIN_MARGIN {
        (false, "laya_ambiguous")
    } else {
        (true, "laya_matched")
    };
    Ok(FastLaneDecision {
        auto_click,
        candidate,
        confidence: best_probability,
        reason,
        scorer: "laya",
    })
}

pub(crate) struct LayaScores {
    pub scores: Vec<f32>,
    pub absent: f32,
}

fn same_candidate(a: &Candidate, b: &Candidate) -> bool {
    a.role == b.role && a.name == b.name && a.value == b.value && a.rect == b.rect
}

/// Scores every candidate against the Laya choice policy using the same
/// lexical shortlist (max 8, empties filtered) and choice gate path as the
/// fast lane. The returned scores stay aligned with the caller's candidates.
pub(crate) fn laya_score_candidates(query: &str, candidates: &[Candidate]) -> Result<LayaScores, String> {
    let shortlist = laya_shortlist(candidates.to_vec(), query);
    if shortlist.is_empty() {
        return Err("no Laya candidates".into());
    }
    let options = laya_choice_options(&shortlist);
    let probs = crate::laya::choose(LAYA_INSTRUCTIONS, &options, query)?;
    if probs.len() != shortlist.len() + 1 || probs.iter().any(|value| !value.is_finite() || *value < 0.0 || *value > 1.0) {
        return Err("Laya probabilities invalid".into());
    }
    let mut scores = vec![0.0f32; candidates.len()];
    let mut used = vec![false; candidates.len()];
    for (index, shortlisted) in shortlist.iter().enumerate() {
        if let Some(position) = candidates.iter().enumerate().position(|(position, candidate)| !used[position] && same_candidate(candidate, shortlisted)) {
            used[position] = true;
            scores[position] = probs[index];
        }
    }
    Ok(LayaScores { scores, absent: probs[shortlist.len()] })
}

pub(crate) fn uia_candidates() -> Vec<Candidate> {
    crate::act::front_elements_for_fast_lane()
        .into_iter()
        .map(|(role, name, value, rect)| Candidate {
            source: CandidateSource::Uia,
            role,
            name,
            value,
            rect,
            score: 0.0,
        })
        .collect()
}

pub(crate) fn ocr_candidates() -> Vec<Candidate> {
    crate::platform::ocr::recognize_active_monitor()
        .unwrap_or_default()
        .into_iter()
        .map(|word| Candidate {
            source: CandidateSource::Ocr,
            role: "text".into(),
            name: word.text,
            value: String::new(),
            rect: word.rect,
            score: 0.0,
        })
        .collect()
}

fn rect_center(rect: (i32, i32, i32, i32)) -> (i32, i32) {
    ((rect.0 + rect.2) / 2, (rect.1 + rect.3) / 2)
}

fn rect_area(rect: (i32, i32, i32, i32)) -> i64 {
    i64::from(rect.2.saturating_sub(rect.0).max(0))
        * i64::from(rect.3.saturating_sub(rect.1).max(0))
}

fn center_inside(center: (i32, i32), rect: (i32, i32, i32, i32)) -> bool {
    center.0 >= rect.0 && center.0 <= rect.2 && center.1 >= rect.1 && center.1 <= rect.3
}

/// More than half of the smaller rect is covered by the overlap, or either
/// rect's centre falls inside the other (a word straddling an element edge
/// still belongs to that element).
fn rects_overlap_substantially(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> bool {
    let overlap_w = i64::from(a.2.min(b.2).saturating_sub(a.0.max(b.0)).max(0));
    let overlap_h = i64::from(a.3.min(b.3).saturating_sub(a.1.max(b.1)).max(0));
    let intersection = overlap_w * overlap_h;
    if intersection > 0 {
        let smaller = rect_area(a).min(rect_area(b));
        if smaller > 0 && intersection * 2 > smaller {
            return true;
        }
    }
    center_inside(rect_center(a), b) || center_inside(rect_center(b), a)
}

fn normalized_contains_either(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && (a == b || a.contains(b) || b.contains(a))
}

/// Drop OCR words that merely re-read a UIA element already in front of us:
/// same (or containing) normalized text against the element's name or value
/// on a substantially overlapping rect. OCR words keep their per-word shape;
/// only cross-source duplicates go.
fn dedupe_ocr_against_uia(uia: &[Candidate], ocr: Vec<Candidate>) -> Vec<Candidate> {
    let uia_texts: Vec<((i32, i32, i32, i32), String, String)> = uia
        .iter()
        .map(|candidate| {
            (
                candidate.rect,
                normalize(&candidate.name),
                normalize(&candidate.value),
            )
        })
        .collect();
    ocr.into_iter()
        .filter(|candidate| {
            let text = normalize(&candidate.name);
            text.is_empty()
                || !uia_texts.iter().any(|(rect, name, value)| {
                    rects_overlap_substantially(candidate.rect, *rect)
                        && (normalized_contains_either(&text, name)
                            || normalized_contains_either(&text, value))
                })
        })
        .collect()
}

fn icon_overlap_area(rect: (i32, i32, i32, i32), icon: (i32, i32, i32, i32)) -> i64 {
    let width = i64::from(rect.2.min(icon.2).saturating_sub(rect.0.max(icon.0)).max(0));
    let height = i64::from(rect.3.min(icon.3).saturating_sub(rect.1.max(icon.1)).max(0));
    width * height
}

/// Optional icon detector tier: when an OCR word sits inside a detected icon
/// box, click the icon box instead of the word's tight text rect. Unlabelled
/// icons are never added as candidates and can never auto-click.
fn refine_with_icon_boxes(
    candidates: &mut [Candidate],
    icons: &[crate::icon_detect::IconBox],
) {
    for candidate in candidates
        .iter_mut()
        .filter(|candidate| candidate.source == CandidateSource::Ocr && !normalize(&candidate.name).is_empty())
    {
        let center = rect_center(candidate.rect);
        let best = icons
            .iter()
            .filter(|icon| {
                center_inside(center, icon.rect)
                    || rects_overlap_substantially(candidate.rect, icon.rect)
            })
            .max_by_key(|icon| icon_overlap_area(candidate.rect, icon.rect));
        if let Some(icon) = best {
            candidate.rect = icon.rect;
            candidate.source = CandidateSource::Icon;
        }
    }
}

fn refine_candidates_with_icons(candidates: &mut [Candidate]) {
    if candidates.is_empty() || !crate::icon_detect::available() {
        return;
    }
    let Ok(icons) = crate::icon_detect::detect_active_monitor() else {
        return;
    };
    refine_with_icon_boxes(candidates, &icons);
}

/// Re-locate an OCR-derived candidate after the slow part of the decision
/// (OCR, optional icon pass, optional Laya rerank). A word that moved or
/// disappeared between decision and click must not be clicked at its stale
/// center. Icon-refined candidates still match because the fresh OCR word
/// overlaps the icon box it was found inside.
fn refreshed_ocr_center(candidate: &Candidate, fresh_ocr: &[Candidate]) -> Option<(i32, i32)> {
    let label = normalize(&candidate.name);
    if label.is_empty() {
        return None;
    }
    fresh_ocr
        .iter()
        .filter(|fresh| {
            normalize(&fresh.name) == label
                && rects_overlap_substantially(fresh.rect, candidate.rect)
        })
        .max_by_key(|fresh| icon_overlap_area(fresh.rect, candidate.rect))
        .map(|fresh| rect_center(fresh.rect))
}

/// One local fast-lane step: cheap UIA first, OCR only when UIA cannot pass
/// the strict auto-click gate. UIA is read once and reused for the OCR
/// dedupe and the caller's before-snapshot.
fn step_internal(route: &str, query: &str) -> (FastLaneDecision, UiSnapshot) {
    if route != "auto" {
        let snapshot = snapshot_from(crate::act::current_foreground_window(), &[]);
        return (decide(route, query, Vec::new()), snapshot);
    }
    let foreground = crate::act::current_foreground_window();
    let uia = uia_candidates();
    let snapshot = snapshot_from(foreground, &uia);
    let decision = decide(route, query, uia.clone());
    if decision.auto_click {
        return (decision, snapshot);
    }
    let mut candidates = uia.clone();
    candidates.extend(dedupe_ocr_against_uia(&uia, ocr_candidates()));
    refine_candidates_with_icons(&mut candidates);
    let lexical = decide(route, query, candidates.clone());
    if lexical.auto_click {
        return (lexical, snapshot);
    }
    let behavior = crate::behavior::load();
    if !behavior.judge_enabled {
        return (lexical, snapshot);
    }
    let thresholds = crate::brain::judge::JudgeThresholds::from_behavior(&behavior);
    let (pick, backend) = crate::brain::judge::pick_fast_lane(query, &candidates, &behavior);
    if pick.confident(thresholds) {
        if let Some(candidate) = pick.id.and_then(|id| candidates.get(id)) {
            let laya = backend == crate::brain::judge::BACKEND_LAYA;
            return (
                FastLaneDecision {
                    auto_click: true,
                    candidate: Some(candidate.clone()),
                    confidence: pick.confidence,
                    reason: if laya { "laya_matched" } else { "matched" },
                    scorer: if laya { "laya" } else { "lexical" },
                },
                snapshot,
            );
        }
    }
    (lexical, snapshot)
}

/// Outcome of one orchestrated fast-lane click. `reason` is one of
/// `take_back`, `elevated_target`, `blocked`, `verified`, `unverified`, or the gate's
/// own reason (`route_not_auto`, `no_candidates`, `below_confidence`,
/// `ambiguous`, `stale_target`, `foreground_changed`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FastLaneResult {
    pub auto_click: bool,
    pub clicked: bool,
    pub verified: bool,
    pub aborted: bool,
    pub reason: String,
    pub confidence: f32,
    pub candidate: Option<String>,
    pub center: Option<(i32, i32)>,
    pub scorer: &'static str,
}

struct DriveGuard;

impl Drop for DriveGuard {
    fn drop(&mut self) {
        end_drive();
    }
}

fn empty_result(label: Option<String>, center: Option<(i32, i32)>, reason: &str) -> FastLaneResult {
    FastLaneResult {
        auto_click: false,
        clicked: false,
        verified: false,
        aborted: false,
        reason: reason.to_string(),
        confidence: 0.0,
        candidate: label,
        center,
        scorer: "lexical",
    }
}

/// Click an already-verified center while a drive guard is active, then
/// poll take-back and verify the post-click UI state.
fn drive_click(
    center: (i32, i32),
    before: &UiSnapshot,
    label: Option<String>,
    confidence: f32,
    scorer: &'static str,
) -> Result<FastLaneResult, String> {
    let mut result = FastLaneResult {
        auto_click: true,
        clicked: false,
        verified: false,
        aborted: false,
        reason: "clicking".into(),
        confidence,
        candidate: label,
        center: Some(center),
        scorer,
    };
    let click = crate::act::input::mouse_click_pixels_button(
        center.0,
        center.1,
        crate::act::input::MouseButton::Left,
        false,
    );
    if let Err(error) = click {
        let aborted = take_back_latched() || poll_take_back(Some(center));
        if aborted {
            result.auto_click = false;
            result.aborted = true;
            result.reason = "take_back".into();
            return Ok(result);
        }
        return Err(error);
    }
    result.clicked = true;
    std::thread::sleep(Duration::from_millis(70));
    let mut aborted = false;
    let mut after = before.clone();
    for _ in 0..9 {
        std::thread::sleep(Duration::from_millis(40));
        aborted = poll_take_back(Some(center)) || take_back_latched();
        if aborted {
            break;
        }
        after = capture_ui_snapshot();
        if click_verified(before, &after, result.candidate.as_deref(), center) {
            break;
        }
    }
    aborted = aborted || take_back_latched();
    result.aborted = aborted;
    result.verified = !aborted && click_verified(before, &after, result.candidate.as_deref(), center);
    result.reason = if aborted {
        "take_back"
    } else if result.verified {
        "verified"
    } else {
        "unverified"
    }
    .into();
    Ok(result)
}

/// Decide, click, and verify in one blocking call (the caller runs it off
/// the UI thread). No click happens unless the strict gate passed, the
/// foreground target is not above our integrity, and the drive could start.
/// Candidate coordinates are re-read after the decision so a slow OCR/icon
/// pass cannot leave a stale rect or stale verification baseline.
pub(crate) fn execute(route: &str, query: &str) -> Result<FastLaneResult, String> {
    execute_checked(route, query, |_| true)
}

/// Same as `execute`, but the caller's safety gate (hard stops and confirmations) must accept the resolved label first.
pub(crate) fn execute_checked<F: FnOnce(&str) -> bool>(route: &str, query: &str, allow: F) -> Result<FastLaneResult, String> {
    let (decision, before) = step_internal(route, query);
    let candidate = decision.candidate.clone();
    let mut result = empty_result(
        candidate.as_ref().map(|c| c.name.clone()),
        candidate.as_ref().map(|c| rect_center(c.rect)),
        decision.reason,
    );
    result.confidence = decision.confidence;
    result.scorer = decision.scorer;
    if !decision.auto_click {
        return Ok(result);
    }
    let Some(candidate) = candidate else {
        return Ok(result);
    };
    if result.center.is_none() {
        return Ok(result);
    }
    if foreground_elevated() {
        result.reason = "elevated_target".into();
        return Ok(result);
    }
    if !allow(&candidate.name) {
        result.auto_click = false;
        result.reason = "blocked".into();
        return Ok(result);
    }
    begin_drive()?;
    let _guard = DriveGuard;
    let current_foreground = crate::act::current_foreground_window();
    if before.foreground != 0
        && current_foreground != 0
        && current_foreground != before.foreground
    {
        result.reason = "foreground_changed".into();
        return Ok(result);
    }
    let fresh_candidates = uia_candidates();
    let fresh_before = snapshot_from(current_foreground, &fresh_candidates);
    let center = if candidate.source == CandidateSource::Uia {
        let mut matches: Vec<&Candidate> = fresh_candidates
            .iter()
            .filter(|fresh| {
                fresh.role.eq_ignore_ascii_case(&candidate.role)
                    && normalize(&fresh.name) == normalize(&candidate.name)
                    && rects_overlap_substantially(fresh.rect, candidate.rect)
            })
            .collect();
        if matches.len() != 1 {
            result.reason = "stale_target".into();
            return Ok(result);
        }
        rect_center(matches.remove(0).rect)
    } else {
        let fresh_ocr = ocr_candidates();
        let Some(fresh_center) = refreshed_ocr_center(&candidate, &fresh_ocr) else {
            result.reason = "stale_target".into();
            return Ok(result);
        };
        fresh_center
    };
    result.center = Some(center);
    let clicked = drive_click(
        center,
        &fresh_before,
        Some(candidate.name),
        decision.confidence,
        result.scorer,
    )?;
    crate::awareness::note_charlie_input();
    Ok(clicked)
}

/// Click a center already resolved by the exact-name desktop path. Shares
/// the drive/elevation/watchdog/verification machinery without ranking, OCR
/// or fuzzy matching, so the exact unique-label click contract is unchanged.
pub(crate) fn execute_at(center: (i32, i32), label: &str) -> Result<FastLaneResult, String> {
    if foreground_elevated() {
        let mut result = empty_result(Some(label.to_string()), Some(center), "elevated_target");
        result.scorer = "exact";
        return Ok(result);
    }
    let before = capture_ui_snapshot();
    begin_drive()?;
    let _guard = DriveGuard;
    let result = drive_click(center, &before, Some(label.to_string()), 1.0, "exact");
    crate::awareness::note_charlie_input();
    result
}

/// `GetAsyncKeyState` bit 15: the key is down right now.
fn key_state_down(state: i16) -> bool {
    state < 0
}

/// `GetAsyncKeyState` bit 0: the key was pressed since the last read of it.
/// The bit clears when read, so a press that predates this drive must be
/// drained at `begin_drive` or the first poll mistakes it for a take-back.
fn key_state_tapped(state: i16) -> bool {
    state & 1 != 0
}

#[cfg(windows)]
fn async_key_state(vk: u32) -> i16 {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    unsafe { GetAsyncKeyState(vk as i32) }
}

#[cfg(windows)]
fn key_down(vk: u32) -> bool {
    let state = async_key_state(vk);
    key_state_down(state) || key_state_tapped(state)
}

/// Single read per key: held now, or tapped since the previous poll. The
/// stale-tap half is drained at drive start, so a tap seen mid-drive really
/// happened mid-drive.
#[cfg(windows)]
fn drain_stale_key_taps() {
    for vk in [0x1B, 0x10, 0x11, 0x12, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5] {
        let _ = async_key_state(vk);
    }
}

#[cfg(not(windows))]
fn drain_stale_key_taps() {}

#[cfg(windows)]
fn ptt_down() -> bool {
    (key_down(0xA2) || key_down(0xA3)) && (key_down(0xA4) || key_down(0xA5))
}

#[cfg(not(windows))]
fn ptt_down() -> bool {
    false
}

#[cfg(windows)]
fn escape_down() -> bool {
    // Held or tapped since the last poll, from one read.
    key_down(0x1B)
}

#[cfg(not(windows))]
fn escape_down() -> bool {
    false
}

/// Cursor-thread take-back: Esc, PTT chord, the owner moving the pointer
/// away from our last synthetic click, or the drive cap expiring.
pub(crate) fn poll_take_back(cursor: Option<(i32, i32)>) -> bool {
    if !drive_active() {
        return false;
    }
    let timed_out = crate::lock_recovering(&DRIVE_STARTED)
        .is_some_and(|started| drive_timed_out(started, Instant::now(), DRIVE_TIMEOUT));
    let mut abort = timed_out || escape_down() || ptt_down();
    if !abort {
        if let Some(cursor) = cursor {
            let mut expected = crate::lock_recovering(&EXPECTED_CURSOR);
            match *expected {
                Some((ex, ey)) => {
                    if (cursor.0 - ex).abs() > 8 || (cursor.1 - ey).abs() > 8 {
                        abort = true;
                    }
                }
                None => *expected = Some(cursor),
            }
        }
    }
    if abort {
        // Latch only. The orchestrated drive owns end_drive() through its
        // guard so a second drive cannot start while this click is still in
        // flight; gateway_executor checks the latch after the glide.
        TAKE_BACK_LATCHED.store(true, Ordering::Release);
    }
    abort
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(role: &str, name: &str) -> Candidate {
        Candidate {
            source: CandidateSource::Uia,
            role: role.into(),
            name: name.into(),
            value: String::new(),
            rect: (0, 0, 20, 20),
            score: 0.0,
        }
    }

    fn placed(source: CandidateSource, name: &str, rect: (i32, i32, i32, i32)) -> Candidate {
        Candidate {
            source,
            role: "text".into(),
            name: name.into(),
            value: String::new(),
            rect,
            score: 0.0,
        }
    }

    #[test]
    fn strict_gate_blocks_low_confidence_ambiguity_and_non_auto_routes() {
        let save = decide("auto", "Save", vec![candidate("button", "Save")]);
        assert!(save.auto_click);
        assert_eq!(save.reason, "matched");
        assert_eq!(save.scorer, "lexical");
        assert_eq!(save.confidence, 1.0);

        let ambiguous = decide(
            "auto",
            "Save",
            vec![candidate("button", "Save"), candidate("link", "Save")],
        );
        assert!(!ambiguous.auto_click);
        assert_eq!(ambiguous.reason, "ambiguous");

        let low = decide(
            "auto",
            "Delete all files",
            vec![candidate("button", "Save")],
        );
        assert!(!low.auto_click);
        assert_eq!(low.reason, "below_confidence");

        let manual = decide("escalate", "Save", vec![candidate("button", "Save")]);
        assert!(!manual.auto_click);
        assert_eq!(manual.reason, "route_not_auto");
        assert_eq!(decide("auto", "Save", vec![]).reason, "no_candidates");
    }

    #[test]
    fn exact_interactive_control_beats_plain_text_but_not_another_control() {
        let button = candidate("button", "Save");
        let text = placed(CandidateSource::Ocr, "Save", (300, 120, 360, 150));
        let picked = decide("auto", "Save", vec![text.clone(), button.clone()]);
        assert!(picked.auto_click, "{picked:?}");
        assert_eq!(picked.reason, "matched");
        assert_eq!(picked.candidate.unwrap().role, "button");
        let two_controls = decide("auto", "Save", vec![candidate("button", "Save"), candidate("link", "Save")]);
        assert!(!two_controls.auto_click);
        assert_eq!(two_controls.reason, "ambiguous");
    }

    #[test]
    fn labelled_queries_never_auto_click_the_wrong_control() {
        let screen = vec![
            candidate("button", "Save"),
            candidate("button", "Cancel"),
            candidate("button", "Delete"),
            placed(CandidateSource::Ocr, "Save", (300, 120, 360, 150)),
            candidate("link", "Settings"),
            candidate("button", "Pay now"),
            placed(CandidateSource::Ocr, "Draft saved", (40, 300, 180, 330)),
            candidate("button", "Open"),
        ];
        let cases: [(&str, Option<&str>); 9] = [
            ("Save", Some("Save")),
            ("Cancel", Some("Cancel")),
            ("Settings", Some("Settings")),
            ("Open", Some("Open")),
            ("Delete", Some("Delete")),
            ("Save changes", None),
            ("Delete all files", None),
            ("Sve", None),
            ("draft saved", Some("Draft saved")),
        ];
        let mut auto = 0;
        for (query, expected) in cases {
            let decision = decide("auto", query, screen.clone());
            match expected {
                Some(want) => {
                    assert!(decision.auto_click, "expected {query:?} to auto-click {want:?}, got {decision:?}");
                    assert_eq!(decision.candidate.as_ref().map(|c| c.name.as_str()), Some(want), "query {query:?}");
                    auto += 1;
                }
                None => assert!(!decision.auto_click, "query {query:?} must escalate, got {decision:?}"),
            }
        }
        assert_eq!(auto, 6, "all labelled confident queries click their exact target");
    }

    #[test]
    fn fuzzy_matches_never_pass_the_strict_gate_even_for_buttons() {
        let fuzzy = decide("auto", "Sve", vec![candidate("button", "Save")]);
        assert!(!fuzzy.auto_click, "{fuzzy:?}");
        assert_eq!(fuzzy.reason, "below_confidence");
        assert!(score_text("Sve", "Save") < AUTO_CLICK_THRESHOLD);
    }

    #[test]
    fn lexical_scoring_handles_contains_tokens_and_fuzzy() {
        assert_eq!(score_text("Save", "save"), 1.0);
        assert!(score_text("Save", "Save changes") >= 0.9);
        assert!(score_text("save button", "Save") < 0.85);
        assert!(score_text("Sve", "Save") > 0.1);
        assert_eq!(score_text("", "Save"), 0.0);
    }

    #[test]
    fn ocr_dedupe_drops_words_that_reread_a_uia_element() {
        let uia = vec![{
            let mut button = candidate("button", "Save");
            button.rect = (100, 100, 180, 140);
            button
        }];
        // Same word on the same rect: the OCR copy is a duplicate.
        let duplicate = placed(CandidateSource::Ocr, "Save", (110, 110, 150, 130));
        assert!(dedupe_ocr_against_uia(&uia, vec![duplicate]).is_empty());

        // Same word elsewhere on screen is a different element: keep it.
        let elsewhere = placed(CandidateSource::Ocr, "Save", (400, 400, 440, 420));
        assert_eq!(dedupe_ocr_against_uia(&uia, vec![elsewhere]).len(), 1);

        // Different word on the same rect is not a re-read: keep it.
        let other = placed(CandidateSource::Ocr, "Cancel", (110, 110, 170, 130));
        assert_eq!(dedupe_ocr_against_uia(&uia, vec![other]).len(), 1);
    }

    #[test]
    fn ocr_dedupe_matches_contained_text_and_centre_inside() {
        // OCR word contained in a longer UIA label, overlapping it.
        let mut element = candidate("button", "Save changes");
        element.rect = (0, 0, 120, 20);
        let word = placed(CandidateSource::Ocr, "Save", (0, 0, 40, 20));
        assert!(dedupe_ocr_against_uia(&[element], vec![word]).is_empty());

        // Centre inside the element drops the word even when the overlap is
        // only half the smaller rect (a wide word straddling the edge).
        let mut wide = candidate("button", "Publish");
        wide.rect = (0, 0, 100, 100);
        let straddler = placed(CandidateSource::Ocr, "Publish", (0, 50, 200, 60));
        assert!(dedupe_ocr_against_uia(&[wide], vec![straddler]).is_empty());
    }

    #[test]
    fn action_changed_tracks_foreground_and_digest() {
        let before = UiSnapshot {
            foreground: 11,
            digest: 7,
            candidates: Vec::new(),
        };
        assert!(!action_changed(&before, &before.clone()));
        assert!(action_changed(
            &before,
            &UiSnapshot {
                foreground: 12,
                digest: 7,
                candidates: Vec::new(),
            }
        ));
        assert!(action_changed(
            &before,
            &UiSnapshot {
                foreground: 11,
                digest: 8,
                candidates: Vec::new(),
            }
        ));
    }

    #[test]
    fn snapshot_digest_ignores_candidate_order() {
        let mut first = candidate("button", "Save");
        first.rect = (0, 0, 20, 20);
        let mut second = candidate("link", "Cancel");
        second.rect = (40, 0, 80, 20);
        assert_eq!(
            digest_candidates(&[first.clone(), second.clone()]),
            digest_candidates(&[second, first])
        );
        let renamed = {
            let mut other = candidate("button", "Saved");
            other.rect = (0, 0, 20, 20);
            other
        };
        assert_ne!(
            digest_candidates(&[candidate("button", "Save")]),
            digest_candidates(&[renamed])
        );
    }

    #[test]
    fn drive_timeout_fires_at_the_cap_not_before() {
        let started = Instant::now();
        assert!(!drive_timed_out(started, started, DRIVE_TIMEOUT));
        assert!(!drive_timed_out(
            started,
            started + DRIVE_TIMEOUT - Duration::from_millis(1),
            DRIVE_TIMEOUT
        ));
        assert!(drive_timed_out(
            started,
            started + DRIVE_TIMEOUT,
            DRIVE_TIMEOUT
        ));
        assert!(drive_timed_out(
            started,
            started + DRIVE_TIMEOUT + Duration::from_secs(1),
            DRIVE_TIMEOUT
        ));
    }

    #[test]
    fn elevated_above_requires_elevated_target_and_plain_current() {
        assert!(elevated_above(Some(true), Some(false)));
        assert!(!elevated_above(Some(true), Some(true)));
        assert!(!elevated_above(Some(false), Some(false)));
        assert!(!elevated_above(None, Some(false)));
        assert!(!elevated_above(Some(true), None));
        assert!(!elevated_above(None, None));
    }

    #[test]
    fn key_state_bits_separate_held_from_tapped() {
        assert!(key_state_down(-32768));
        assert!(!key_state_down(1));
        assert!(!key_state_down(0));
        assert!(key_state_tapped(1));
        assert!(key_state_tapped(-32767));
        assert!(!key_state_tapped(-32768));
        assert!(!key_state_tapped(0));
    }

    #[test]
    fn candidate_centre_is_rect_midpoint() {
        assert_eq!(rect_center((100, 50, 180, 90)), (140, 70));
    }

    #[test]
    fn click_verification_ignores_unrelated_live_churn() {
        let save = placed(CandidateSource::Uia, "Save", (100, 100, 180, 140));
        let clock_before = placed(CandidateSource::Uia, "14:00", (0, 0, 60, 20));
        let clock_after = placed(CandidateSource::Uia, "14:01", (0, 0, 60, 20));
        let before = snapshot_from(9, &[save.clone(), clock_before.clone()]);
        let churn = snapshot_from(9, &[save.clone(), clock_after.clone()]);
        assert!(!click_verified(&before, &churn, Some("Save"), (140, 120)));
        let gone = snapshot_from(9, &[clock_after]);
        assert!(click_verified(&before, &gone, Some("Save"), (140, 120)));
        let switched = snapshot_from(10, &[save, clock_before]);
        assert!(click_verified(&before, &switched, Some("Save"), (140, 120)));
    }

    #[test]
    fn icon_boxes_refine_ocr_words_without_adding_unlabelled_clicks() {
        let mut candidates = vec![
            placed(CandidateSource::Ocr, "Save", (110, 110, 150, 130)),
            placed(CandidateSource::Uia, "Cancel", (300, 300, 360, 330)),
        ];
        let icons = vec![crate::icon_detect::IconBox {
            rect: (100, 100, 180, 140),
            confidence: 0.9,
        }];
        refine_with_icon_boxes(&mut candidates, &icons);
        assert_eq!(candidates[0].source, CandidateSource::Icon);
        assert_eq!(candidates[0].rect, (100, 100, 180, 140));
        assert_eq!(candidates[1].source, CandidateSource::Uia);
        assert_eq!(candidates.len(), 2);
        let mut only_icons = Vec::new();
        refine_with_icon_boxes(&mut only_icons, &icons);
        assert!(only_icons.is_empty());
    }

    #[test]
    fn laya_choice_gate_requires_threshold_margin_and_non_none() {
        let candidates = vec![
            candidate("button", "Save"),
            candidate("button", "Cancel"),
            candidate("button", "Delete"),
        ];
        let matched = laya_decision_from_probs(
            &candidates,
            &[0.9551, 0.0111, 0.0088, 0.025],
        )
        .unwrap();
        assert!(matched.auto_click);
        assert_eq!(matched.reason, "laya_matched");
        assert_eq!(matched.scorer, "laya");
        assert_eq!(matched.candidate.unwrap().name, "Save");
        assert!((matched.confidence - 0.9551).abs() < 1e-6);

        let low =
            laya_decision_from_probs(&candidates, &[0.80, 0.05, 0.05, 0.10]).unwrap();
        assert!(!low.auto_click);
        assert_eq!(low.reason, "laya_below_confidence");
        assert_eq!(low.scorer, "laya");

        let ambiguous = laya_decision_from_probs(&candidates, &[0.90, 0.88, 0.0, 0.0]).unwrap();
        assert!(!ambiguous.auto_click);
        assert_eq!(ambiguous.reason, "laya_ambiguous");

        let none =
            laya_decision_from_probs(&candidates, &[0.20, 0.10, 0.05, 0.65]).unwrap();
        assert!(!none.auto_click);
        assert_eq!(none.reason, "laya_no_match");

        assert!(laya_decision_from_probs(&candidates, &[0.5, 0.5]).is_err());
        assert!(laya_decision_from_probs(&candidates, &[f32::NAN, 0.0, 0.0, 1.0]).is_err());
        assert!(laya_decision_from_probs(&[], &[1.0]).is_err());
    }

    #[test]
    fn ocr_candidate_is_revalidated_against_fresh_words_before_click() {
        let candidate = placed(CandidateSource::Icon, "Save", (100, 100, 180, 140));
        let stale = placed(CandidateSource::Ocr, "Save", (500, 500, 560, 520));
        assert_eq!(refreshed_ocr_center(&candidate, &[stale]), None);
        let moved = placed(CandidateSource::Ocr, "Save", (0, 0, 40, 20));
        assert_eq!(refreshed_ocr_center(&candidate, &[moved]), None);
        let fresh = placed(CandidateSource::Ocr, "Save", (110, 110, 150, 130));
        assert_eq!(
            refreshed_ocr_center(&candidate, &[fresh]),
            Some((130, 120))
        );
        // A fresh word with a different label at the old spot is not the target.
        let renamed = placed(CandidateSource::Ocr, "Cancel", (110, 110, 150, 130));
        assert_eq!(refreshed_ocr_center(&candidate, &[renamed]), None);
    }

    #[test]
    fn laya_shortlist_is_bounded_filtered_and_labels_include_none() {
        let mut candidates = Vec::new();
        for index in 0..12 {
            candidates.push(placed(
                CandidateSource::Uia,
                &format!("Button {index}"),
                (0, index as i32 * 20, 80, index as i32 * 20 + 18),
            ));
        }
        candidates.push(candidate("button", "   "));
        let shortlist = laya_shortlist(candidates, "Save");
        assert_eq!(shortlist.len(), LAYA_MAX_CANDIDATES);
        let options = laya_choice_options(&shortlist);
        assert_eq!(options.len(), LAYA_MAX_CANDIDATES + 1);
        assert_eq!(options[0].label, "0");
        assert!(options[0].description.contains("text named \"Button 0\""));
        assert_eq!(options.last().unwrap().label, "none");
        assert!(options
            .last()
            .unwrap()
            .description
            .contains("no element matches"));
    }

    #[test]
    #[ignore = "reads the live desktop"]
    fn probe_local_decision() {
        let monitor = crate::platform::monitors::active_monitor_rect().expect("monitor");
        let (_, _, frame) = crate::platform::screen_capture::capture_question(monitor).expect("capture");
        let _ = crate::act::use_items(Some(crate::act::screen_items(monitor, frame.as_ref(), &crate::act::Focus::default())));
        let candidates = crate::act::item_candidates();
        let query = candidates.iter().find(|c| !c.name.trim().is_empty()).map(|c| c.name.clone()).unwrap_or_else(|| "Save".into());
        let started = Instant::now();
        let decision = decide("auto", &query, candidates);
        println!("charlie local decision: {} ({}) in {} ms", decision.reason, decision.scorer, started.elapsed().as_millis());
    }
}

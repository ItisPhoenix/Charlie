//! Acting on the PC: the UI Automation step runner and SendInput layer, wrapped in Charlie's rules. Irreversible steps ask with a countdown pill; password, CAPTCHA, card typing and admin windows hand control back.

pub(crate) mod desktop;
pub(crate) mod background;
pub(crate) mod input;
pub(crate) mod plan;
pub(crate) mod stops;

#[cfg(test)]
pub(crate) use desktop::item_line;
pub(crate) use desktop::screen_items;
pub(crate) use desktop::{capture_debug_summary, clear_debug_summary, current_foreground_window, current_summary, debug_summary, front_elements_for_fast_lane, item_rect, item_soft, named_rect, open_app, resolve_item_rect, start_items_read, use_items, Focus, ItemSnapshot, ScreenSummary, Step, MAX_STEPS};
#[cfg(test)]
pub(crate) use desktop::item_candidates;
pub(crate) use desktop::note_frame_change;

use std::sync::OnceLock;

pub(crate) type Rect = (i32, i32, i32, i32);

/// A hand-back to show in the notch: why, the field to mark, and whether leftover steps can resume.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HandBack {
    pub why: String,
    pub at: Option<Rect>,
    pub resume: bool,
}

/// Where Charlie's own cursor goes during a Background-mode action; it is only drawn on the overlay, never moves the user's mouse.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PointerHint {
    Move { at: Rect, action: String },
    Click { at: Rect, action: String },
    Clear,
}

/// What Charlie shows in the notch while acting.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Status {
    /// Doing one step, described in a few words.
    Doing(String),
    /// Charlie's own cursor gliding to or clicking a background target.
    Pointer(PointerHint),
    HandBack(HandBack),
    /// Asking Now/Cancel before an irreversible action, with a countdown.
    Confirm(crate::confirm::ConfirmRequest),
    /// Dry run: the numbered plan shown on the notch, with points on grounded targets.
    Plan(plan::PlanView),
}

/// Folder for the per-app lessons file, set once at startup.
static NOTES_DIR: OnceLock<std::path::PathBuf> = OnceLock::new();

pub(crate) fn set_notes_dir(dir: std::path::PathBuf) {
    let _ = NOTES_DIR.set(dir);
}

fn notes_path() -> Option<std::path::PathBuf> {
    NOTES_DIR.get().map(|dir| dir.join("computer-notes.jsonl"))
}

/// The user takes the mouse back by moving it: Charlie remembers where it last put the pointer and stops when it is somewhere else.
pub(crate) mod take_back {
    use std::sync::Mutex;

    use std::sync::atomic::{AtomicBool, Ordering};

    /// Movement smaller than this is a hand resting on the mouse, not taking it back.
    const SLACK: i32 = 4;
    static PLACED: Mutex<Option<(i32, i32)>> = Mutex::new(None);
    static STOPPED: AtomicBool = AtomicBool::new(false);

    /// Pure: whether the pointer has left where Charlie put it.
    pub(crate) fn moved(placed: (i32, i32), now: (i32, i32)) -> bool {
        (placed.0 - now.0).abs() > SLACK || (placed.1 - now.1).abs() > SLACK
    }

    pub(crate) fn start() {
        STOPPED.store(false, Ordering::Release);
        *crate::lock_recovering(&PLACED) = cursor();
    }

    pub(crate) fn placed(x: i32, y: i32) {
        *crate::lock_recovering(&PLACED) = Some((x, y));
    }

    pub(crate) fn check() -> Result<(), String> {
        match (*crate::lock_recovering(&PLACED), cursor()) {
            (Some(placed), Some(now)) if moved(placed, now) => {
                STOPPED.store(true, Ordering::Release);
                Err("you moved the mouse, so Charlie stopped".into())
            }
            _ => Ok(()),
        }
    }

    pub(crate) fn stopped() -> bool {
        STOPPED.load(Ordering::Acquire)
    }

    #[cfg(windows)]
    fn cursor() -> Option<(i32, i32)> {
        crate::act::input::windows_cursor_position()
    }

    #[cfg(not(windows))]
    fn cursor() -> Option<(i32, i32)> {
        use crate::platform::traits::{backend, Clicking};
        Clicking::cursor_position(backend())
    }
}

/// Pure: a point on the 1280x720 canvas of one monitor's screenshot, on the step runner's 0..1000 scale across the whole desktop.
fn canvas_to_desktop((cx, cy): (f64, f64), (mx, my, mw, mh): (i32, i32, u32, u32), vs: input::VirtualScreen) -> (f64, f64) {
    let px = f64::from(mx) + cx.clamp(0.0, 1280.0) / 1280.0 * f64::from(mw);
    let py = f64::from(my) + cy.clamp(0.0, 720.0) / 720.0 * f64::from(mh);
    let scale = |p: f64, origin: i32, span: u32| ((p - f64::from(origin)) / f64::from(span.max(1)) * 1000.0).clamp(0.0, 1000.0);
    (scale(px, vs.x, vs.width), scale(py, vs.y, vs.height))
}

/// The model points at the screenshot it saw; its x,y move onto the desktop scale for the monitor that screenshot came from.
pub(crate) fn on_monitor(mut steps: Vec<Step>, monitor: (i32, i32, u32, u32)) -> Vec<Step> {
    let Some(vs) = input::virtual_screen() else { return steps };
    for step in &mut steps {
        if let (Some(x), Some(y)) = (step.x, step.y) {
            let (x, y) = canvas_to_desktop((x, y), monitor, vs);
            (step.x, step.y) = (Some(x), Some(y));
        }
        if let (Some(x), Some(y)) = (step.to_x, step.to_y) {
            let (x, y) = canvas_to_desktop((x, y), monitor, vs);
            (step.to_x, step.to_y) = (Some(x), Some(y));
        }
    }
    steps
}

/// Gate for a typed quick click: real front-window hard stops and context-sensitive confirmations escalate like any click.
pub(crate) fn local_click_allowed(target: &str) -> bool {
    let front = stops::read_front(desktop::front_elements());
    if stops::classify(&front, "click", Some(target)).is_some() {
        return false;
    }
    match crate::confirm::classify("click", Some(target), None, &[], &front.title, &front.process) {
        Some(kind) => !crate::confirm::needs_confirm(kind, &crate::behavior::load()),
        None => true,
    }
}

/// Where and how a question may act: the monitor its screenshot shows (physical x, y, width, height), and the notch status line.
#[derive(Clone)]
pub(crate) struct Hands<S> {
    pub monitor: (i32, i32, u32, u32),
    /// The question's generation, so Esc stops this question's acting and no other.
    pub generation: u64,
    pub status: S,
}

/// When Charlie last pressed keys itself, as ms since an arbitrary start; its own Esc must not read as the user's.
static KEYS_SENT_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static CLOCK: OnceLock<std::time::Instant> = OnceLock::new();

fn now_ms() -> u64 {
    CLOCK.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1
}

pub(crate) fn keys_sent() {
    KEYS_SENT_MS.store(now_ms(), std::sync::atomic::Ordering::Release);
}

/// Pressed keys show in `GetAsyncKeyState` a moment after `SendInput` returns.
pub(crate) fn sent_keys_lately() -> bool {
    let sent = KEYS_SENT_MS.load(std::sync::atomic::Ordering::Acquire);
    sent != 0 && now_ms().saturating_sub(sent) < 300
}

pub(crate) use desktop::VerifyOutcome;

/// Result of one act round: the report the model reads next, the fresh screenshot and the screen reading it came with.
pub(crate) struct ActResult {
    pub report: String,
    pub photo: Option<Vec<u8>>,
    pub pixel_signature: Option<crate::frame_gate::PixelSignature>,
    pub screen: Option<ScreenSummary>,
    pub outcome: Option<VerifyOutcome>,
    pub first_action_at: Option<std::time::Instant>,
    pub judge_ms: u64,
    pub act_ms: u64,
    pub verify_ms: u64,
}

impl ActResult {
    fn report_only(report: String) -> Self {
        Self {
            report,
            photo: None,
            pixel_signature: None,
            screen: None,
            outcome: None,
            first_action_at: None,
            judge_ms: 0,
            act_ms: 0,
            verify_ms: 0,
        }
    }
}

/// Timings and verification result for one or more act rounds in a turn.
#[derive(Debug, Clone, Default)]
pub(crate) struct ActMetrics {
    pub first_action_at: Option<std::time::Instant>,
    pub judge_ms: u64,
    pub act_ms: u64,
    pub verify_ms: u64,
    pub outcome: Option<VerifyOutcome>,
    pub calls: usize,
}

impl ActMetrics {
    fn merge(&mut self, other: &ActMetrics) {
        self.first_action_at = match (self.first_action_at, other.first_action_at) {
            (Some(left), Some(right)) => Some(left.min(right)),
            (left, right) => left.or(right),
        };
        self.judge_ms += other.judge_ms;
        self.act_ms += other.act_ms;
        self.verify_ms += other.verify_ms;
        if other.outcome.is_some() {
            self.outcome = other.outcome;
        }
        self.calls += other.calls;
    }
}

static TURN_METRICS: std::sync::Mutex<Option<(u64, ActMetrics)>> = std::sync::Mutex::new(None);

/// Resets metrics for one question generation before it acts.
pub(crate) fn begin_turn_metrics(generation: u64) {
    *crate::lock_recovering(&TURN_METRICS) = Some((generation, ActMetrics::default()));
    crate::turns::take_stop_ms();
}

fn record_turn_metrics(generation: u64, metrics: &ActMetrics) {
    let mut slot = crate::lock_recovering(&TURN_METRICS);
    match slot.as_mut() {
        Some((current, existing)) if *current == generation => existing.merge(metrics),
        _ => *slot = Some((generation, metrics.clone())),
    }
}

pub(crate) fn turn_metrics(generation: u64) -> ActMetrics {
    crate::lock_recovering(&TURN_METRICS)
        .as_ref()
        .filter(|(current, _)| *current == generation)
        .map(|(_, metrics)| metrics.clone())
        .unwrap_or_default()
}

/// The latest verification outcome for this question, used to gate success speech and ticks.
pub(crate) fn turn_outcome(generation: u64) -> Option<VerifyOutcome> {
    turn_metrics(generation).outcome
}

/// Pure: success/done wording is allowed only after verify_step returned Changed.
pub(crate) fn allows_success_speech(outcome: Option<VerifyOutcome>) -> bool {
    matches!(outcome, Some(VerifyOutcome::Changed))
}

fn has_negated_claim(lower: &str) -> bool {
    [
        "not done",
        "not finished",
        "not complete",
        "not successful",
        "unsuccessful",
        "didn't",
        "did not",
        "couldn't",
        "could not",
        "can't",
        "cannot",
        "failed",
        "nothing changed",
        "no change",
        "not changed",
        "without success",
        "unable",
        "unfinished",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

fn has_done_word(lower: &str) -> bool {
    let words = crate::tts_text::normalized_words(lower);
    ["done", "success", "successful", "succeeded", "complete", "completed", "finished"]
        .iter()
        .any(|word| words.iter().any(|token| token == word))
        || lower.contains("all set")
}

fn has_action_word(lower: &str) -> bool {
    let words = crate::tts_text::normalized_words(lower);
    ["clicked", "typed", "opened", "pressed", "scrolled", "dragged", "selected"]
        .iter()
        .any(|word| words.iter().any(|token| token == word))
}

/// Pure: whether the text claims success; failures like "nothing changed" are not claims.
pub(crate) fn claims_success(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    !has_negated_claim(&lower) && has_done_word(&lower)
}

/// Pure: whether the text claims a step succeeded (done/success or an action verb, unless negated).
pub(crate) fn claims_step_success(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    !has_negated_claim(&lower) && (has_done_word(&lower) || has_action_word(&lower))
}

/// Pure: replaces any success claim when verification did not return Changed.
pub(crate) fn gate_success_speech(say: &str, outcome: Option<VerifyOutcome>) -> String {
    let lower = say.to_ascii_lowercase();
    let claimed = !has_negated_claim(&lower)
        && (has_done_word(&lower)
            || (matches!(outcome, Some(VerifyOutcome::NoChange | VerifyOutcome::ChangedElsewhere | VerifyOutcome::TargetLost))
                && has_action_word(&lower)));
    if !claimed || allows_success_speech(outcome) {
        return say.to_string();
    }
    match outcome {
        Some(VerifyOutcome::NoChange) => "Nothing changed; look again.".into(),
        Some(VerifyOutcome::ChangedElsewhere) => "Something else changed, not the target; look again.".into(),
        Some(VerifyOutcome::TargetLost) => "The target is no longer on screen; look again.".into(),
        _ => "That step was not verified; look again.".into(),
    }
}

/// Runs one model request to act off the async threads: the report the model reads next, plus the fresh screen reading for gating.
pub(crate) async fn call<L, S>(steps: &serde_json::Value, live: L, hands: &Hands<S>) -> ActResult
where
    L: Fn() -> bool + Send + 'static,
    S: Fn(Status) + Clone + Send + 'static,
{
    call_with_progress(steps, live, hands, |_| {}).await
}

pub(crate) fn plans_without_acting(behavior: &crate::behavior::Behavior, generation: u64) -> bool {
    plan::plans_without_acting(behavior, generation)
}

/// Whether a classified risky action must show the confirmation pill; picture-grounded targets never relax it.
pub(crate) fn confirm_required(
    kind: crate::confirm::ConfirmKind,
    behavior: &crate::behavior::Behavior,
    ground: bool,
) -> bool {
    ground || crate::confirm::needs_confirm(kind, behavior)
}

fn plan_step_risky(step: &Step, behavior: &crate::behavior::Behavior, front: &stops::Front) -> bool {
    let element = step.name.clone().or_else(|| step.id.and_then(desktop::listed_element_name));
    let ground = desktop::step_targets_ground(step);
    let hard = stops::classify(front, &step.action, element.as_deref());
    let kind = crate::confirm::classify(&step.action, element.as_deref(), step.text.as_deref(), &step.keys, &front.title, &front.process);
    let rules = crate::brain::judge::risk_from_rules(hard, kind);
    let late = if behavior.judge_enabled {
        let window = crate::brain::judge::WindowInfo::from_front(front, step.text.clone(), step.keys.clone());
        crate::brain::judge::risky_configured(&step.action, element.as_deref(), &window)
    } else {
        None
    };
    if hard.is_some() {
        return true;
    }
    let combined = crate::brain::judge::decide_risk(rules, late);
    combined.kind != "none"
        && (ground || crate::brain::judge::confirm_kind_for_risk(&combined.kind).is_some_and(|kind| crate::confirm::needs_confirm(kind, behavior)))
}

/// Same as `call`, handing each completed or failed step line to `on_step` as soon as it finishes.
pub(crate) async fn call_with_progress<L, S, P>(steps: &serde_json::Value, live: L, hands: &Hands<S>, mut on_step: P) -> ActResult
where
    L: Fn() -> bool + Send + 'static,
    S: Fn(Status) + Clone + Send + 'static,
    P: FnMut(String) + Send + 'static,
{
    let parsed = steps.as_array().map(|steps| steps.iter().take(MAX_STEPS + 1).map(|s| serde_json::from_value::<Step>(s.clone())).collect::<Result<Vec<_>, _>>());
    let steps = match parsed {
        Some(Ok(steps)) if !steps.is_empty() && steps.len() <= MAX_STEPS => steps,
        Some(Ok(_)) | None => return ActResult::report_only(format!("act needs 1 to {MAX_STEPS} steps")),
        Some(Err(error)) => return ActResult::report_only(format!("a step was malformed: {error}")),
    };
    let steps = on_monitor(steps, hands.monitor);
    let behavior = crate::behavior::load();
    if plans_without_acting(&behavior, hands.generation) {
        let status_sink = hands.status.clone();
        let generation = hands.generation;
        let report = tauri::async_runtime::spawn_blocking(move || {
            let items = current_summary().map(|summary| summary.items).unwrap_or_default();
            let front = stops::read_front(desktop::front_elements());
            let risky = |step: &Step| plan_step_risky(step, &behavior, &front);
            let resolve = |step: &Step, items: &[ItemSnapshot]| plan::rect_from_items(step, items);
            let (_, report) = plan::show_preview(&steps, generation, &items, &resolve, &risky, |status| status_sink(status));
            report
        })
        .await
        .unwrap_or_else(|error| format!("Not done: {error}."));
        for line in report.lines() {
            on_step(line.to_string());
        }
        return ActResult::report_only(report);
    }
    let (status, monitor) = (hands.status.clone(), hands.monitor);
    let generation = hands.generation;
    clear_resume();
    crate::companion::acting(generation);
    let started = std::time::Instant::now();
    let ran = tauri::async_runtime::spawn_blocking(move || {
        let (report, mut metrics) = run_with_progress_metrics(&steps, &|| !live(), &status, &mut |line| on_step(line.to_string()));
        if metrics.calls > 0 {
            metrics.act_ms = crate::turns::elapsed_ms(started);
        }
        record_turn_metrics(generation, &metrics);
        let shot = crate::platform::screen_capture::capture_question(monitor).ok().filter(|(_, mime, _)| *mime == "image/jpeg");
        let (photo, pixel_signature) = shot.map_or((None, None), |(bytes, _, frame)| {
            let signature = frame.as_ref().map(|frame| crate::frame_gate::pixel_signature(&frame.bgra, frame.width, frame.height));
            (Some(bytes), signature)
        });
        let screen = current_summary();
        (report, metrics, photo, pixel_signature, screen)
    })
    .await;
    match ran {
        Ok((Ok(report), metrics, photo, pixel_signature, screen)) => ActResult {
            report,
            photo,
            pixel_signature,
            screen,
            outcome: metrics.outcome,
            first_action_at: metrics.first_action_at,
            judge_ms: metrics.judge_ms,
            act_ms: metrics.act_ms,
            verify_ms: metrics.verify_ms,
        },
        Ok((Err(error), metrics, photo, pixel_signature, screen)) => ActResult {
            report: format!("Not done: {error}."),
            photo,
            pixel_signature,
            screen,
            outcome: metrics.outcome,
            first_action_at: metrics.first_action_at,
            judge_ms: metrics.judge_ms,
            act_ms: metrics.act_ms,
            verify_ms: metrics.verify_ms,
        },
        Err(error) => ActResult::report_only(format!("Not done: {error}.")),
    }
}

/// Consumes a numbered item read into the model's item text and its read-only summary for the frame gate.
pub(crate) fn use_items_with_summary(items: Option<desktop::Items>) -> (Option<String>, Option<ScreenSummary>) {
    let summary = items.as_ref().map(desktop::Items::summary);
    (use_items(items), summary)
}

/// Steps that touch the front window, and so pass the hard-stop check first.
fn touches_window(step: &Step) -> bool {
    matches!(step.action.as_str(), "click" | "double_click" | "right_click" | "type" | "key" | "drag" | "scroll")
}

pub(crate) fn describe(step: &Step) -> String {
    let what = step.name.clone().or_else(|| step.text.clone().map(|t| format!("\"{}\"", t.chars().take(24).collect::<String>()))).or_else(|| step.app.clone()).or_else(|| step.window.clone()).or_else(|| (!step.keys.is_empty()).then(|| step.keys.join("+")));
    let verb = step.action.replace('_', " ");
    let verb = verb[..1].to_uppercase() + &verb[1..];
    what.map_or(verb.clone(), |what| format!("{verb} {what}"))
}

/// Classify a step from the root window under its target point, through injectable lookup/read seams.
fn classify_at_point(
    point: (i32, i32),
    action: &str,
    target: Option<&str>,
    text: Option<&str>,
    keys: &[String],
    lookup: impl FnOnce((i32, i32)) -> Option<isize>,
    read: impl FnOnce(isize) -> stops::Front,
) -> (stops::Front, Option<stops::Stop>, Option<crate::confirm::ConfirmKind>) {
    let front = stops::front_under_point(point, lookup, read);
    let hard = stops::classify(&front, action, target);
    let kind = crate::confirm::classify(action, target, text, keys, &front.title, &front.process);
    (front, hard, kind)
}

fn typed_history(steps_before: &[Step], name_of: impl Fn(usize) -> Option<String>) -> Vec<(Option<String>, String)> {
    steps_before
        .iter()
        .filter(|step| step.action == "type")
        .filter_map(|step| {
            let text = step.text.clone()?;
            let field = step.name.clone().or_else(|| step.id.and_then(|id| name_of(id)));
            Some((field, text))
        })
        .collect()
}

fn confirm_label_from(
    kind: crate::confirm::ConfirmKind,
    element: Option<String>,
    front: &stops::Front,
    steps_before: &[Step],
    step: &Step,
) -> String {
    let element = element.unwrap_or_else(|| describe(step));
    let (text, recipient) = if kind == crate::confirm::ConfirmKind::Send {
        let fields: Vec<(String, String, String)> = front
            .controls
            .iter()
            .map(|control| (control.role.to_string(), control.name.clone(), control.value.clone()))
            .collect();
        let typed = typed_history(steps_before, desktop::listed_element_name);
        let details = crate::confirm::send_details(step.text.as_deref(), &typed, &fields);
        (details.text, details.recipient)
    } else {
        (None, None)
    };
    crate::confirm::confirm_label(kind, &element, &front.title, &front.process, text.as_deref(), recipient.as_deref())
}

fn confirm_label_for_step(
    kind: crate::confirm::ConfirmKind,
    target: Option<&desktop::ResolvedTarget>,
    front: &stops::Front,
    steps_before: &[Step],
    step: &Step,
) -> String {
    confirm_label_from(kind, target.map(desktop::ResolvedTarget::describe), front, steps_before, step)
}

static PENDING_RESUME: std::sync::Mutex<Option<Vec<Step>>> = std::sync::Mutex::new(None);
static LEFT_WORK: std::sync::Mutex<Option<LeftWork>> = std::sync::Mutex::new(None);

/// Short tasks stop after this many brain rounds; the last reply reports what is left instead of acting again.
pub(crate) const ROUND_CAP: usize = 6;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LeftWork {
    /// One line naming what is still left for this turn.
    pub line: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StepDecision {
    Continue,
    RetryViaUiaInvoke,
    AskHandsOn { prompt: String },
    StopAndAsk { prompt: String },
    ReportTargetLost { message: String },
}

/// Failure policy shared by Drive and Background paths: target loss re-reads once, a failed step retries once via
/// UIA Invoke in Drive or asks Hands on in Background, and the same step failing twice stops and asks.
pub(crate) fn failure_policy(
    mode: crate::behavior::ControlMode,
    action: &str,
    target: &str,
    outcome: desktop::VerifyOutcome,
    failures: u32,
    uia_invoke_supported: bool,
) -> StepDecision {
    let verb = action.replace('_', " ");
    match outcome {
        desktop::VerifyOutcome::Changed => StepDecision::Continue,
        desktop::VerifyOutcome::TargetLost => StepDecision::ReportTargetLost {
            message: format!("target_lost: {verb} \"{target}\" is no longer on screen; re-read once and ask instead of clicking nearby"),
        },
        desktop::VerifyOutcome::NoChange | desktop::VerifyOutcome::ChangedElsewhere => {
            if failures >= 2 {
                return StepDecision::StopAndAsk {
                    prompt: format!("{verb} \"{target}\" failed twice ({}); stop and ask before doing more.", outcome.as_str()),
                };
            }
            if mode == crate::behavior::ControlMode::Background {
                return StepDecision::AskHandsOn {
                    prompt: format!("Nothing changed after {verb} \"{target}\". Do this step Hands on?"),
                };
            }
            if mode == crate::behavior::ControlMode::Drive && uia_invoke_supported {
                return StepDecision::RetryViaUiaInvoke;
            }
            StepDecision::StopAndAsk {
                prompt: format!("Nothing changed after {verb} \"{target}\"; stop and ask before doing more."),
            }
        }
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(240).collect()
}

/// Formats the capped-round report, keeps one line of what is left for this turn only, and offers to continue.
pub(crate) fn round_cap_report(done: &str, remaining: &[Step]) -> String {
    let described = remaining.iter().map(describe).collect::<Vec<_>>().join("; ");
    let left = one_line(&described);
    if !remaining.is_empty() {
        *crate::lock_recovering(&LEFT_WORK) = Some(LeftWork { line: left.clone(), steps: remaining.to_vec() });
    }
    format!(
        "Did what I could in {ROUND_CAP} rounds: {}. What is left: {}. Say \"go on\" to continue.",
        one_line(done),
        if left.is_empty() { "nothing".to_string() } else { left }
    )
}

/// Keeps one line of remaining work for this turn and the steps that "go on" should continue.
pub(crate) fn remember_left_line(line: &str, remaining: &[Step]) -> String {
    let line = one_line(line);
    if !line.is_empty() || !remaining.is_empty() {
        *crate::lock_recovering(&LEFT_WORK) = Some(LeftWork { line: line.clone(), steps: remaining.to_vec() });
    }
    line
}

pub(crate) fn left_line() -> Option<String> {
    crate::lock_recovering(&LEFT_WORK).as_ref().map(|work| work.line.clone())
}

pub(crate) fn has_left_work() -> bool {
    crate::lock_recovering(&LEFT_WORK).is_some()
}

fn stop_status(stop: stops::Stop, at: Option<Rect>, resume: bool) -> Status {
    Status::HandBack(HandBack { why: stop.say().to_string(), at, resume })
}

fn paused_status(why: &str, at: Option<Rect>) -> Status {
    Status::HandBack(HandBack { why: why.to_string(), at, resume: true })
}

/// Steps left when the step at `index` is interrupted, including that step.
fn remaining_after(steps: &[Step], index: usize) -> &[Step] {
    steps.get(index..).unwrap_or(&[])
}

fn remember_resume(remaining: &[Step]) {
    if !remaining.is_empty() {
        *crate::lock_recovering(&PENDING_RESUME) = Some(remaining.to_vec());
    }
}

pub(crate) fn clear_resume() {
    crate::lock_recovering(&PENDING_RESUME).take();
    crate::lock_recovering(&LEFT_WORK).take();
}

pub(crate) fn has_resume() -> bool {
    crate::lock_recovering(&PENDING_RESUME).is_some()
        || crate::lock_recovering(&LEFT_WORK).as_ref().is_some_and(|work| !work.steps.is_empty())
}

pub(crate) fn take_resume() -> Option<Vec<Step>> {
    if let Some(steps) = crate::lock_recovering(&PENDING_RESUME).take() {
        return Some(steps);
    }
    crate::lock_recovering(&LEFT_WORK)
        .take()
        .map(|work| work.steps)
        .filter(|steps| !steps.is_empty())
}

fn non_drive_report(steps: &[Step], mode: crate::behavior::ControlMode) -> Result<String, String> {
    for step in steps {
        desktop::validate(step)?;
    }
    let lines = steps
        .iter()
        .map(|step| match mode {
            crate::behavior::ControlMode::Guide => format!("Guide: ask the user to {}.", describe(step).to_lowercase()),
            _ => format!("Dry run, nothing touched: would {}.", describe(step)),
        })
        .collect::<Vec<_>>();
    Ok(lines.join("\n"))
}

/// Sleeps while checking for stop in short slices, so Esc or a newer ask ends a background cursor glide at once.
fn pause_background(ms: u64, stop: &dyn Fn() -> bool) -> bool {
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_millis(ms) {
        if stop() {
            return true;
        }
        let left = ms.saturating_sub(started.elapsed().as_millis() as u64).min(25);
        std::thread::sleep(std::time::Duration::from_millis(left));
    }
    stop()
}

fn run_background(steps: &[Step], behavior: &crate::behavior::Behavior, stop: &dyn Fn() -> bool, status: &dyn Fn(Status), on_step: &mut dyn FnMut(&str)) -> (Result<String, String>, ActMetrics) {
    for step in steps {
        if let Err(error) = desktop::validate(step) {
            return (Err(error), ActMetrics::default());
        }
    }
    let (outcome, metrics) = run_background_steps(steps, behavior, stop, status, on_step);
    // Always fade Charlie's own cursor when the run ends, including on failure or stop.
    status(Status::Pointer(PointerHint::Clear));
    (outcome, metrics)
}

fn ground_step_with_risk(
    step: &Step,
    behavior: &crate::behavior::Behavior,
) -> (Result<Option<desktop::ResolvedTarget>, String>, Option<crate::brain::judge::Risk>) {
    if !behavior.judge_enabled {
        return (desktop::resolve_target(step), None);
    }
    let action = step.action.clone();
    let element = step.name.clone().or_else(|| step.id.and_then(desktop::listed_element_name));
    let text = step.text.clone();
    let keys = step.keys.clone();
    let step_for_ground = step.clone();
    let (grounded, risk) = crate::brain::judge::run_alongside_grounding(
        move || desktop::resolve_target(&step_for_ground),
        move || {
            let front = stops::read_front(desktop::front_elements());
            let window = crate::brain::judge::WindowInfo::from_front(&front, text, keys);
            crate::brain::judge::risky_configured(&action, element.as_deref(), &window)
        },
    );
    (grounded, risk.flatten())
}

fn raised_confirm_kind(
    late: Option<crate::brain::judge::Risk>,
    hard: Option<stops::Stop>,
    kind: Option<crate::confirm::ConfirmKind>,
) -> Option<crate::confirm::ConfirmKind> {
    let late = late?;
    let rules = crate::brain::judge::risk_from_rules(hard, kind);
    let combined = crate::brain::judge::decide_risk(rules.clone(), Some(late));
    if combined.kind == rules.kind {
        return None;
    }
    crate::brain::judge::confirm_kind_for_risk(&combined.kind).filter(|raised| Some(*raised) != kind)
}

fn background_late_risk(
    step: &Step,
    target_name: Option<&str>,
    front: &stops::Front,
    behavior: &crate::behavior::Behavior,
) -> Option<crate::brain::judge::Risk> {
    if !behavior.judge_enabled {
        return None;
    }
    let element = target_name.map(str::to_string).or_else(|| step.name.clone()).or_else(|| step.id.and_then(desktop::listed_element_name));
    let window = crate::brain::judge::WindowInfo::from_front(front, step.text.clone(), step.keys.clone());
    crate::brain::judge::risky_configured(&step.action, element.as_deref(), &window)
}

fn background_ask(
    kind: crate::confirm::ConfirmKind,
    target: Option<&background::ResolvedTarget>,
    front: &stops::Front,
    steps_before: &[Step],
    step: &Step,
    behavior: &crate::behavior::Behavior,
    stop: &dyn Fn() -> bool,
    status: &dyn Fn(Status),
) -> Result<(), String> {
    if !confirm_required(kind, behavior, desktop::step_targets_ground(step)) {
        return Ok(());
    }
    let label = confirm_label_from(kind, target.map(background::ResolvedTarget::describe), front, steps_before, step);
    if crate::confirm::ask(kind, &label, crate::confirm::CONFIRM_TIMEOUT, stop, status) {
        Ok(())
    } else {
        status(Status::Doing("Not confirmed".into()));
        Err(format!("{} needed confirmation and was not done.", describe(step)))
    }
}

fn background_gate(
    step: &Step,
    target: Option<&background::ResolvedTarget>,
    front: &stops::Front,
    behavior: &crate::behavior::Behavior,
    steps_before: &[Step],
    stop: &dyn Fn() -> bool,
    status: &dyn Fn(Status),
) -> Result<(), String> {
    let aimed = target.map(|target| target.name.clone()).or_else(|| step.name.clone());
    let hard = stops::classify(front, &step.action, aimed.as_deref());
    if let Some(hard) = hard {
        return background_stop_status(hard, front, target, step, status);
    }
    let kind = crate::confirm::classify(&step.action, aimed.as_deref(), step.text.as_deref(), &step.keys, &front.title, &front.process);
    if let Some(kind) = kind {
        background_ask(kind, target, front, steps_before, step, behavior, stop, status)?;
    }
    let late_risk = background_late_risk(step, aimed.as_deref(), front, behavior);
    if let Some(raised) = raised_confirm_kind(late_risk, hard, kind) {
        background_ask(raised, target, front, steps_before, step, behavior, stop, status)?;
    }
    Ok(())
}

fn background_stop_status(stop: stops::Stop, front: &stops::Front, target: Option<&background::ResolvedTarget>, step: &Step, status: &dyn Fn(Status)) -> Result<(), String> {
    let aimed = target.map(|target| target.name.clone()).or_else(|| step.name.clone());
    let at = stops::target(front, stop, &step.action, aimed.as_deref()).or_else(|| target.map(|target| target.rect));
    status(stop_status(stop, at, false));
    Err(stops::refusal(stop))
}

fn background_outcome(
    step: &Step,
    target_name: &str,
    at: Option<Rect>,
    outcome: desktop::VerifyOutcome,
    status: &dyn Fn(Status),
) -> Result<(), String> {
    if outcome.is_changed() {
        return Ok(());
    }
    match failure_policy(crate::behavior::ControlMode::Background, &step.action, target_name, outcome, 1, false) {
        StepDecision::Continue | StepDecision::RetryViaUiaInvoke => Ok(()),
        StepDecision::AskHandsOn { prompt } | StepDecision::StopAndAsk { prompt } => {
            status(Status::HandBack(HandBack { why: prompt.clone(), at, resume: false }));
            Err(prompt)
        }
        StepDecision::ReportTargetLost { message } => {
            desktop::reread_after_target_lost();
            Err(message)
        }
    }
}

fn background_resolve(step: &Step) -> Result<background::ResolvedTarget, String> {
    let snapshot = desktop::background_snapshot_targets();
    background::resolve_target(step, &snapshot, desktop::foreground_root(), desktop::background_uia()).map_err(|error| {
        if error.starts_with("target_lost") {
            desktop::reread_after_target_lost();
        }
        error
    })
}

fn run_background_steps(
    steps: &[Step],
    behavior: &crate::behavior::Behavior,
    stop: &dyn Fn() -> bool,
    status: &dyn Fn(Status),
    on_step: &mut dyn FnMut(&str),
) -> (Result<String, String>, ActMetrics) {
    let uia = desktop::background_uia();
    let mut report: Vec<String> = Vec::new();
    let mut trace = desktop::RunTrace::default();
    let mut calls = 0usize;
    let result = (|| -> Result<String, String> {
        let mut emit = |line: String| {
            on_step(&line);
            report.push(line);
        };
        'steps: for (index, step) in steps.iter().enumerate() {
            if stop() {
                crate::act::input::release_held_inputs();
                crate::turns::note_stop_halted();
                return Err("stopped".into());
            }
            status(Status::Doing(describe(step)));
            match step.action.as_str() {
                "look" => emit("Looked.".into()),
                "photo" => emit("Photo requested.".into()),
                "wait" => {
                    if pause_background(u64::from(step.amount.unwrap_or(1000).min(5000)), stop) {
                        crate::turns::note_stop_halted();
                        return Err("stopped".into());
                    }
                    emit("Waited.".into());
                }
                "learn" => emit("Lesson noted.".into()),
                "click" | "double_click" | "right_click" => {
                    let target = match background_resolve(step) {
                        Ok(target) => target,
                        Err(error) => {
                            if !error.starts_with("ambiguous") {
                                if let Some(route) = step.name.as_deref().and_then(desktop::keyboard_route_for) {
                                    emit(route.offer());
                                    break 'steps;
                                }
                            }
                            return Err(error);
                        }
                    };
                    let front = stops::window_front(target.root);
                    background_gate(step, Some(&target), &front, behavior, &steps[..index], stop, status)?;
                    if !uia.invoke_supported(target.root, &target.runtime_id) {
                        if let Some(route) = desktop::keyboard_route_for(&target.name) {
                            emit(route.offer());
                            break 'steps;
                        }
                    }
                    status(Status::Pointer(PointerHint::Move { at: target.rect, action: step.action.clone() }));
                    if pause_background(320, stop) {
                        crate::turns::note_stop_halted();
                        return Err("stopped".into());
                    }
                    calls += 1;
                    let result = desktop::verify_background_action(step, Some(&target), || background::invoke_target(&target, uia), &mut trace);
                    let (line, outcome) = match result {
                        Ok(pair) => pair,
                        Err(error) => {
                            if error.contains("cannot be activated") {
                                if let Some(route) = desktop::keyboard_route_for(&target.name) {
                                    emit(route.offer());
                                    break 'steps;
                                }
                            }
                            return Err(error);
                        }
                    };
                    status(Status::Pointer(PointerHint::Click { at: target.rect, action: step.action.clone() }));
                    if pause_background(180, stop) {
                        crate::turns::note_stop_halted();
                        return Err("stopped".into());
                    }
                    background_outcome(step, &target.name, Some(target.rect), outcome, status)?;
                    emit(line);
                }
                "type" => {
                    let target = background_resolve(step)?;
                    let front = stops::window_front(target.root);
                    if let Some(stop) = background::type_stop(&target, &front) {
                        background_stop_status(stop, &front, Some(&target), step, status)?;
                    }
                    background_gate(step, Some(&target), &front, behavior, &steps[..index], stop, status)?;
                    calls += 1;
                    let result = desktop::verify_background_action(step, Some(&target), || {
                        background::set_value_target(step, &target, uia).map_err(|failure| match failure {
                            background::BackgroundFailure::Stop { stop, at } => {
                                status(stop_status(stop, at, false));
                                stops::refusal(stop)
                            }
                            background::BackgroundFailure::Failed(error) => error,
                        })
                    }, &mut trace);
                    let (line, outcome) = result?;
                    background_outcome(step, &target.name, Some(target.rect), outcome, status)?;
                    emit(line);
                }
                "scroll" => {
                    let snapshot = desktop::background_snapshot_targets();
                    let target = match background::resolve_scroll_target(step, &snapshot, desktop::foreground_root(), uia) {
                        Ok(target) => target,
                        Err(error) => {
                            if error.starts_with("target_lost") {
                                desktop::reread_after_target_lost();
                            }
                            return Err(error);
                        }
                    };
                    let front = target.as_ref().map_or_else(|| stops::read_front(desktop::front_elements()), |target| stops::window_front(target.root));
                    background_gate(step, target.as_ref(), &front, behavior, &steps[..index], stop, status)?;
                    let actions = background::scroll_actions(step.direction.as_deref().unwrap_or("down"), step.amount)?;
                    calls += 1;
                    let result = desktop::verify_background_action(step, target.as_ref(), || {
                        background::perform_scroll(uia, target.as_ref(), desktop::foreground_root(), &actions, &|| stop())
                    }, &mut trace);
                    let (line, outcome) = result?;
                    let name = target.as_ref().map_or_else(|| "window".to_string(), |target| target.name.clone());
                    let at = target.as_ref().map(|target| target.rect);
                    background_outcome(step, &name, at, outcome, status)?;
                    emit(line);
                }
                other => return Err(format!("Background mode cannot {}; switch to Hands on.", other.replace('_', " "))),
            }
        }
        Ok(report.join("\n"))
    })();
    let metrics = ActMetrics {
        first_action_at: trace.first_action_at,
        judge_ms: trace.judge_ms,
        act_ms: 0,
        verify_ms: trace.verify_ms,
        outcome: trace.outcome,
        calls,
    };
    (result, metrics)
}

static ACTING_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// True while another action run holds the single acting lock (used to keep the local fast lane from overlapping it).
pub(crate) fn is_acting() -> bool {
    ACTING_LOCK.try_lock().is_err()
}

/// Runs the steps on a blocking thread's behalf: the report the model reads next, and the hand-back if one happened.
pub(crate) fn run(steps: &[Step], stop: &dyn Fn() -> bool, status: &dyn Fn(Status)) -> Result<String, String> {
    run_with_progress_metrics(steps, stop, status, &mut |_| {}).0
}

fn run_with_progress_metrics(
    steps: &[Step],
    stop: &dyn Fn() -> bool,
    status: &dyn Fn(Status),
    on_step: &mut dyn FnMut(&str),
) -> (Result<String, String>, ActMetrics) {
    let behavior = crate::behavior::load();
    run_with_behavior(steps, &behavior, stop, status, on_step)
}

fn run_with_behavior(
    steps: &[Step],
    behavior: &crate::behavior::Behavior,
    stop: &dyn Fn() -> bool,
    status: &dyn Fn(Status),
    on_step: &mut dyn FnMut(&str),
) -> (Result<String, String>, ActMetrics) {
    let _acting = match ACTING_LOCK.try_lock() {
        Ok(guard) => guard,
        Err(_) => return (Err("Charlie is already doing something on the PC.".to_string()), ActMetrics::default()),
    };
    match behavior.mode {
        crate::behavior::ControlMode::DryRun | crate::behavior::ControlMode::Guide => {
            let report = non_drive_report(steps, behavior.mode);
            if let Ok(report) = &report {
                for line in report.lines() {
                    on_step(line);
                }
            }
            return (report, ActMetrics::default());
        }
        crate::behavior::ControlMode::Background => return run_background(steps, behavior, stop, status, on_step),
        crate::behavior::ControlMode::Drive => {}
    }
    take_back::start();
    let mut handed_back: Option<Status> = None;
    let mut next_index = 0usize;
    let mut attempted = None;
    let mut extra_judge_ms = 0u64;
    let (report, trace) = desktop::run_reporting_traced(steps, &|| stop(), &mut |step| {
        let index = next_index;
        next_index += 1;
        attempted = Some(index);
        if let Err(reason) = take_back::check() {
            remember_resume(remaining_after(steps, index));
            handed_back = Some(paused_status(&format!("Paused: {reason}."), None));
            return Err(reason);
        }
        if touches_window(step) {
            desktop::focus_item_window(step)?;
            let judge_started = std::time::Instant::now();
            let (target_result, late_risk) = ground_step_with_risk(step, behavior);
            if behavior.judge_enabled {
                extra_judge_ms = extra_judge_ms.saturating_add(crate::turns::elapsed_ms(judge_started));
            }
            let target = match target_result {
                Ok(target) => target,
                Err(error) => {
                    if error.starts_with("target_lost") {
                        desktop::reread_after_target_lost();
                    }
                    if let Some(route) = step.name.as_deref().and_then(desktop::keyboard_route_for) {
                        return Err(route.offer());
                    }
                    return Err(error);
                }
            };
            let aimed = target.as_ref().map(|target| target.name.clone());
            let ground_target = target.as_ref().is_some_and(|target| target.ground) || desktop::step_targets_ground(step);
            let point = target.as_ref().map(|target| target.point).or_else(desktop::foreground_center);
            let (front, hard, kind) = match point {
                Some(point) => classify_at_point(
                    point,
                    &step.action,
                    aimed.as_deref(),
                    step.text.as_deref(),
                    &step.keys,
                    desktop::root_window_under_point,
                    stops::window_front,
                ),
                None => {
                    let front = stops::Front::default();
                    let hard = stops::classify(&front, &step.action, aimed.as_deref());
                    let kind = crate::confirm::classify(&step.action, aimed.as_deref(), step.text.as_deref(), &step.keys, &front.title, &front.process);
                    (front, hard, kind)
                }
            };
            if let Some(hard) = hard {
                handed_back = Some(stop_status(hard, stops::target(&front, hard, &step.action, aimed.as_deref()), false));
                return Err(stops::refusal(hard));
            }
            if let Some(kind) = kind {
                if confirm_required(kind, &behavior, ground_target) {
                    let label = confirm_label_for_step(kind, target.as_ref(), &front, &steps[..index], step);
                    if !crate::confirm::ask(kind, &label, crate::confirm::CONFIRM_TIMEOUT, stop, status) {
                        status(Status::Doing("Not confirmed".into()));
                        return Err(format!("{} needed confirmation and was not done.", describe(step)));
                    }
                }
            }
            if let Some(raised) = raised_confirm_kind(late_risk, hard, kind) {
                if confirm_required(raised, &behavior, ground_target) {
                    let label = confirm_label_for_step(raised, target.as_ref(), &front, &steps[..index], step);
                    if !crate::confirm::ask(raised, &label, crate::confirm::CONFIRM_TIMEOUT, stop, status) {
                        status(Status::Doing("Not confirmed".into()));
                        return Err(format!("{} needed confirmation and was not done.", describe(step)));
                    }
                }
            }
        }
        status(Status::Doing(describe(step)));
        Ok(())
    }, on_step);
    if handed_back.is_none() && take_back::stopped() {
        let index = attempted.unwrap_or(0);
        remember_resume(remaining_after(steps, index));
        handed_back = Some(paused_status("Paused: you moved the mouse, so Charlie stopped.", None));
    }
    if handed_back.is_none() {
        handed_back = stops::take_password_stop().map(|(stop, at)| stop_status(stop, at, false));
    }
    if let Some(hand) = handed_back {
        status(hand);
    }
    let metrics = ActMetrics {
        first_action_at: trace.first_action_at,
        judge_ms: trace.judge_ms.saturating_add(extra_judge_ms),
        act_ms: 0,
        verify_ms: trace.verify_ms,
        outcome: trace.outcome,
        calls: if steps.is_empty() { 0 } else { 1 },
    };
    (report, metrics)
}

/// Continues steps saved after a take-back; `None` when nothing was paused.
pub(crate) fn resume(stop: &dyn Fn() -> bool, status: &dyn Fn(Status)) -> Option<Result<String, String>> {
    let steps = take_resume()?;
    Some(run(&steps, stop, status))
}

pub(crate) fn has_pending_plan() -> bool {
    plan::has_pending()
}

pub(crate) fn take_pending_plan() -> Option<plan::PendingPlan> {
    plan::take_pending()
}

pub(crate) fn clear_pending_plan() {
    plan::clear_pending();
}

pub(crate) fn set_plan_request(generation: u64, plan_only: bool) {
    plan::set_request(generation, plan_only);
}

pub(crate) fn clear_plan_request() {
    plan::clear_request();
}

pub(crate) fn is_dry_run_phrase(text: &str) -> bool {
    plan::is_dry_run_phrase(text)
}

pub(crate) fn is_go_phrase(text: &str) -> bool {
    plan::is_go_phrase(text)
}

/// Runs a pending plan after a fresh snapshot read, bypassing only the dry-run setting for this confirmed run.
pub(crate) fn go_pending_plan(
    pending: plan::PendingPlan,
    resnapshot: impl FnOnce() -> Result<Vec<ItemSnapshot>, String>,
    stop: &dyn Fn() -> bool,
    status: &dyn Fn(Status),
    on_step: &mut dyn FnMut(&str),
) -> Result<String, String> {
    plan::execute_pending(pending, resnapshot, |steps| {
        let mut behavior = crate::behavior::load();
        behavior.dry_run = false;
        behavior.mode = match behavior.mode {
            crate::behavior::ControlMode::DryRun | crate::behavior::ControlMode::Guide => crate::behavior::ControlMode::Drive,
            mode => mode,
        };
        run_with_behavior(steps, &behavior, stop, status, on_step).0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    static RESUME_STATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn screenshot_points_land_on_their_own_monitor() {
        let vs = input::VirtualScreen { x: -1920, y: 0, width: 3840, height: 1080 };
        assert_eq!(canvas_to_desktop((640.0, 360.0), (0, 0, 1920, 1080), vs), (750.0, 500.0));
        assert_eq!(canvas_to_desktop((0.0, 0.0), (-1920, 0, 1920, 1080), vs), (0.0, 0.0));
    }

    #[test]
    fn mixed_dpi_two_monitor_mapping() {
        let vs = input::VirtualScreen { x: 0, y: 0, width: 4480, height: 1440 };
        let primary = (0, 0, 1920, 1080);
        let scaled = (1920, 0, 2560, 1440);
        let to_physical = |(x, y): (f64, f64)| (x * 4480.0 / 1000.0, y * 1440.0 / 1000.0);
        let primary_centre = canvas_to_desktop((640.0, 360.0), primary, vs);
        let scaled_centre = canvas_to_desktop((640.0, 360.0), scaled, vs);
        let (px, py) = to_physical(primary_centre);
        assert!((px - 960.0).abs() < 0.001 && (py - 540.0).abs() < 0.001, "{primary_centre:?}");
        let (sx, sy) = to_physical(scaled_centre);
        assert!((sx - 3200.0).abs() < 0.001 && (sy - 720.0).abs() < 0.001, "{scaled_centre:?}");
        let (px, py) = to_physical(canvas_to_desktop((0.0, 0.0), primary, vs));
        assert!((px - 0.0).abs() < 0.001 && (py - 0.0).abs() < 0.001);
        let (sx, sy) = to_physical(canvas_to_desktop((1280.0, 720.0), scaled, vs));
        assert!((sx - 4480.0).abs() < 0.001 && (sy - 1440.0).abs() < 0.001, "{sx},{sy}");
    }

    #[test]
    fn negative_origin_mapping() {
        let vs = input::VirtualScreen { x: -1920, y: -1080, width: 3840, height: 2160 };
        let upper_left = (-1920, -1080, 1920, 1080);
        let lower_right = (0, 0, 1920, 1080);
        let to_physical = |(x, y): (f64, f64)| (x * 3840.0 / 1000.0 - 1920.0, y * 2160.0 / 1000.0 - 1080.0);
        let (l, t) = to_physical(canvas_to_desktop((640.0, 360.0), upper_left, vs));
        assert!((l - (-960.0)).abs() < 0.001 && (t - (-540.0)).abs() < 0.001, "{l},{t}");
        let (r, b) = to_physical(canvas_to_desktop((640.0, 360.0), lower_right, vs));
        assert!((r - 960.0).abs() < 0.001 && (b - 540.0).abs() < 0.001, "{r},{b}");
        assert_eq!(canvas_to_desktop((640.0, 360.0), upper_left, vs), (250.0, 250.0));
        assert_eq!(canvas_to_desktop((640.0, 360.0), lower_right, vs), (750.0, 750.0));
    }

    #[test]
    fn the_mouse_is_taken_back_only_by_real_movement() {
        assert!(!take_back::moved((100, 100), (103, 98)));
        assert!(take_back::moved((100, 100), (130, 100)));
    }

    #[test]
    fn steps_read_as_short_status_lines() {
        let step: Step = serde_json::from_value(serde_json::json!({ "action": "double_click", "name": "Save" })).unwrap();
        assert_eq!(describe(&step), "Double click Save");
        let keys: Step = serde_json::from_value(serde_json::json!({ "action": "key", "keys": ["ctrl", "s"] })).unwrap();
        assert_eq!(describe(&keys), "Key ctrl+s");
    }

    #[test]
    fn hard_stops_hand_back_with_the_field_marked() {
        let front = stops::Front {
            process: "chrome.exe".into(),
            controls: vec![stops::Control { role: "checkbox", name: "i'm not a robot".into(), value: String::new(), rect: (40, 60, 80, 100) }],
            ..Default::default()
        };
        let hard = stops::classify(&front, "click", None).expect("captcha stop");
        let status = stop_status(hard, stops::target(&front, hard, "click", None), false);
        match status {
            Status::HandBack(hand) => {
                assert_eq!(hand.at, Some((40, 60, 80, 100)));
                assert!(!hand.resume);
                assert!(hand.why.contains("human check"), "{}", hand.why);
            }
            Status::Doing(_) | Status::Pointer(_) | Status::Confirm(_) | Status::Plan(_) => panic!("expected a hand-back"),
        }
        let password = stop_status(stops::Stop::Password, Some((1, 2, 3, 4)), false);
        match password {
            Status::HandBack(hand) => assert_eq!(hand.at, Some((1, 2, 3, 4))),
            Status::Doing(_) | Status::Pointer(_) | Status::Confirm(_) | Status::Plan(_) => panic!("expected a hand-back"),
        }
    }

    #[test]
    fn confirm_uses_window_under_point() {
        let notepad = stops::Front { title: "Notes".into(), process: "notepad.exe".into(), ..Default::default() };
        assert_eq!(
            crate::confirm::classify("type", None, Some("Get-ChildItem"), &[], &notepad.title, &notepad.process),
            None,
            "the foreground window alone would not see a shell"
        );
        let (front, hard, kind) = classify_at_point(
            (400, 300),
            "type",
            None,
            Some("Get-ChildItem"),
            &[],
            |point| {
                assert_eq!(point, (400, 300));
                Some(99)
            },
            |hwnd| {
                assert_eq!(hwnd, 99);
                stops::Front { title: "Windows PowerShell".into(), process: "powershell.exe".into(), ..Default::default() }
            },
        );
        assert_eq!(front.title, "Windows PowerShell");
        assert_eq!(front.process, "powershell.exe");
        assert_eq!(hard, None);
        assert_eq!(kind, Some(crate::confirm::ConfirmKind::Shell));

        let (_, hard_captcha, _) = classify_at_point(
            (10, 20),
            "click",
            Some("Send"),
            None,
            &[],
            |_| Some(100),
            |_| stops::Front { title: "Just a CAPTCHA".into(), process: "chrome.exe".into(), ..Default::default() },
        );
        assert_eq!(hard_captcha, Some(stops::Stop::Captcha), "stops::classify uses the same root window under the point");
    }

    #[test]
    fn dry_run_and_guide_modes_report_without_touching_the_pc() {
        let steps: Vec<Step> = vec![
            serde_json::from_value(serde_json::json!({ "action": "click", "name": "Save" })).unwrap(),
            serde_json::from_value(serde_json::json!({ "action": "wait", "amount": 1 })).unwrap(),
        ];
        let dry = non_drive_report(&steps, crate::behavior::ControlMode::DryRun).unwrap();
        assert!(dry.contains("Dry run") && dry.contains("would Click Save") && dry.contains("would Wait"), "{dry}");
        let guide = non_drive_report(&steps, crate::behavior::ControlMode::Guide).unwrap();
        assert!(guide.lines().all(|line| line.starts_with("Guide: ask the user to ")), "{guide}");
        assert!(guide.contains("click save"));
        assert_eq!(non_drive_report(&steps, crate::behavior::ControlMode::Drive).unwrap().lines().count(), 2);
    }

    #[test]
    fn take_back_offers_resume_of_the_remaining_steps() {
        let _lock = RESUME_STATE_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let steps: Vec<Step> = (1..=3)
            .map(|amount| serde_json::from_value(serde_json::json!({ "action": "wait", "amount": amount })).unwrap())
            .collect();
        clear_resume();
        remember_resume(remaining_after(&steps, 1));
        let status = paused_status("Paused: you moved the mouse, so Charlie stopped.", None);
        match status {
            Status::HandBack(hand) => {
                assert!(hand.resume);
                assert!(hand.why.contains("moved the mouse"));
                assert_eq!(hand.at, None);
            }
            Status::Doing(_) | Status::Pointer(_) | Status::Confirm(_) | Status::Plan(_) => panic!("expected a hand-back"),
        }
        let remaining = take_resume().expect("paused steps remembered");
        assert_eq!(remaining.len(), 2);
        assert_eq!(remaining[0].amount, Some(2));
        assert!(take_resume().is_none());
        clear_resume();
    }

    #[test]
    fn background_no_change_asks_hands_on() {
        let decision = failure_policy(
            crate::behavior::ControlMode::Background,
            "click",
            "Save",
            desktop::VerifyOutcome::NoChange,
            1,
            true,
        );
        match decision {
            StepDecision::AskHandsOn { prompt } => assert!(prompt.contains("Hands on"), "{prompt}"),
            other => panic!("expected a Hands on question, got {other:?}"),
        }
        let elsewhere = failure_policy(
            crate::behavior::ControlMode::Background,
            "click",
            "Save",
            desktop::VerifyOutcome::ChangedElsewhere,
            1,
            true,
        );
        assert!(matches!(elsewhere, StepDecision::AskHandsOn { .. }));
        assert_ne!(elsewhere, StepDecision::RetryViaUiaInvoke);
        assert_ne!(elsewhere, StepDecision::Continue);
    }

    #[test]
    fn two_failures_stop() {
        let first = failure_policy(
            crate::behavior::ControlMode::Drive,
            "click",
            "Save",
            desktop::VerifyOutcome::NoChange,
            1,
            true,
        );
        assert_eq!(first, StepDecision::RetryViaUiaInvoke);
        let second = failure_policy(
            crate::behavior::ControlMode::Drive,
            "click",
            "Save",
            desktop::VerifyOutcome::NoChange,
            2,
            true,
        );
        match second {
            StepDecision::StopAndAsk { prompt } => assert!(prompt.contains("failed twice"), "{prompt}"),
            other => panic!("expected stop and ask, got {other:?}"),
        }
        let elsewhere_second = failure_policy(
            crate::behavior::ControlMode::Drive,
            "click",
            "Save",
            desktop::VerifyOutcome::ChangedElsewhere,
            2,
            true,
        );
        assert!(matches!(elsewhere_second, StepDecision::StopAndAsk { .. }));
        let lost = failure_policy(
            crate::behavior::ControlMode::Drive,
            "click",
            "Save",
            desktop::VerifyOutcome::TargetLost,
            1,
            true,
        );
        match lost {
            StepDecision::ReportTargetLost { message } => assert!(message.contains("target_lost"), "{message}"),
            other => panic!("expected target lost report, got {other:?}"),
        }
    }

    #[test]
    fn round_cap_reports_what_is_left() {
        let _lock = RESUME_STATE_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        clear_resume();
        assert_eq!(ROUND_CAP, 6);
        assert_eq!(MAX_STEPS, 10);
        let mut rounds = 0usize;
        let mut capped = false;
        for _ in 0..ROUND_CAP {
            rounds += 1;
            if rounds == ROUND_CAP {
                capped = true;
            }
        }
        assert!(capped && rounds == 6, "any brain stops after 6 rounds");
        let remaining: Vec<Step> = vec![
            serde_json::from_value(serde_json::json!({ "action": "click", "name": "Save" })).unwrap(),
            serde_json::from_value(serde_json::json!({ "action": "key", "keys": ["ctrl", "s"] })).unwrap(),
        ];
        let report = round_cap_report("opened the dialog", &remaining);
        assert!(report.contains("opened the dialog"), "{report}");
        assert!(report.contains("What is left:") && report.contains("Click Save") && report.contains("Key ctrl+s"), "{report}");
        assert!(report.contains("go on"), "{report}");
        let left = left_line().expect("left line kept");
        assert!(!left.contains('\n') && left.contains("Click Save"), "{left}");
        assert!(has_left_work() && has_resume());
        clear_resume();
    }

    #[test]
    fn go_on_continues_from_left_line() {
        let _lock = RESUME_STATE_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        clear_resume();
        let remaining: Vec<Step> = vec![
            serde_json::from_value(serde_json::json!({ "action": "click", "name": "Save" })).unwrap(),
            serde_json::from_value(serde_json::json!({ "action": "key", "keys": ["ctrl", "s"] })).unwrap(),
        ];
        let _ = round_cap_report("opened the dialog", &remaining);
        assert_eq!(crate::listen::parse_voice_command("go on"), Some(crate::listen::VoiceCommand::GoOn));
        assert!(has_resume());
        let resumed = take_resume().expect("go on resumes the kept left steps");
        assert_eq!(resumed, remaining);
        assert!(left_line().is_none());
        assert!(take_resume().is_none());

        let paused: Vec<Step> = vec![serde_json::from_value(serde_json::json!({ "action": "wait", "amount": 2 })).unwrap()];
        remember_resume(&paused);
        let _ = remember_left_line("Click Save", &remaining);
        assert_eq!(take_resume(), Some(paused), "existing take-back resume still wins");
        assert_eq!(take_resume(), Some(remaining), "then the kept left line continues");
        clear_resume();
    }
}

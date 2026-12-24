//! Acting on the PC: the UI Automation step runner and SendInput layer, wrapped in Charlie's rules. Hard stops and the block list refuse unsafe actions; password, CAPTCHA, card typing and admin windows hand control back.

pub(crate) mod conditions;
pub(crate) mod desktop;
pub(crate) mod ask;
pub(crate) mod background;
pub(crate) mod input;
pub(crate) mod refine;
pub(crate) mod safety;
pub(crate) mod stages;
pub(crate) mod stops;
pub(crate) mod track;
pub(crate) mod typing;

/// Every act step action shared by Gemini Live and Classic, including local `assist` and `system`.
/// `open` takes an app, or `text: a web address` and only then an optional browser.
pub(crate) const ACTIONS: &[&str] = &[
    "look", "photo", "open", "focus", "snap", "resize", "move", "click", "double_click", "right_click", "type", "key", "press", "scroll", "drag", "wait", "repeat", "track", "learn", "assist", "system",
];

/// Every act step state value shared by both tool schemas.
pub(crate) const STATES: &[&str] = &[
    "appear", "disappear", "change", "color", "sound",
    "left", "right", "maximize", "minimize", "restore",
    "top_left", "top_right", "bottom_left", "bottom_right",
];

pub(crate) fn desktop_windows_edges() -> &'static [&'static str] {
    desktop::EDGES
}

#[cfg(test)]
pub(crate) use desktop::item_line;
#[cfg(test)]
pub(crate) use desktop::validate as validate_step;
pub(crate) use desktop::screen_items;
pub(crate) use desktop::{desktop_map, unique_folded_match, window_matches};
pub(crate) use desktop::{capture_debug_summary, clear_debug_summary, current_foreground_window, current_summary, debug_summary, front_elements_for_fast_lane, focus_window, open_app, start_items_read, use_items, Focus, ItemSnapshot, ScreenSummary, Step, MAX_STEPS};
pub(crate) use refine::place_highlight_ops;
#[cfg(test)]
pub(crate) use desktop::item_rect;
#[cfg(test)]
pub(crate) use desktop::item_candidates;
pub(crate) use desktop::note_frame_change;

use std::sync::{Arc, OnceLock};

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
    /// Doing one step, described in a few words. `light` names the action for the control light around the real pointer;
    /// Background work has none, because the pointer there is the user's.
    Doing { what: String, light: Option<String> },
    /// Charlie's own cursor gliding to or clicking a background target.
    Pointer(PointerHint),
    HandBack(HandBack),
    /// A yes or no question is open; `Asked` closes it, whatever the answer was.
    Ask(String),
    Asked,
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

    /// Movement up to this is a bumped desk or a hand resting on the mouse, not taking it back: more than half of the
    /// stops in the log were moves this small.
    const SLACK: i32 = 24;

    /// Where Charlie's pointer is: the last spot it placed, and where its own move in flight will land.
    #[derive(Clone, Copy)]
    struct Position {
        placed: Option<(i32, i32)>,
        pending: Option<(i32, i32)>,
    }

    static POSITION: Mutex<Position> = Mutex::new(Position { placed: None, pending: None });
    static LAST_DELTA: Mutex<(i32, i32)> = Mutex::new((0, 0));
    static STOPPED: AtomicBool = AtomicBool::new(false);

    /// Pure: whether the pointer has left where Charlie put it.
    pub(crate) fn moved(placed: (i32, i32), now: (i32, i32)) -> bool {
        (placed.0 - now.0).abs() > SLACK || (placed.1 - now.1).abs() > SLACK
    }

    /// Pure: whether `now` is somewhere Charlie did not put the pointer. A move in flight is Charlie's
    /// too, so its own travel never reads as the user taking back.
    pub(super) fn taken(placed: Option<(i32, i32)>, pending: Option<(i32, i32)>, now: (i32, i32)) -> bool {
        match placed {
            Some(placed) => moved(placed, now) && pending.is_none_or(|pending| moved(pending, now)),
            None => false,
        }
    }

    pub(crate) fn start() {
        STOPPED.store(false, Ordering::Release);
        *crate::lock_recovering(&LAST_DELTA) = (0, 0);
        let at = cursor();
        *crate::lock_recovering(&POSITION) = Position { placed: at, pending: None };
    }

    pub(crate) fn placed(x: i32, y: i32) {
        *crate::lock_recovering(&POSITION) = Position { placed: Some((x, y)), pending: None };
    }

    /// Records the actual cursor position read back after Charlie's own move while keeping the
    /// intended destination pending until the next move, so clamped or late-arriving moves are
    /// never mistaken for the user taking the mouse back.
    pub(crate) fn settled(actual: (i32, i32), intended: (i32, i32)) {
        *crate::lock_recovering(&POSITION) = Position { placed: Some(actual), pending: Some(intended) };
    }

    /// Records where Charlie's own move will land, before it is sent: a check while it is in flight
    /// accepts either end.
    pub(crate) fn landing(x: i32, y: i32) {
        crate::lock_recovering(&POSITION).pending = Some((x, y));
    }

    pub(crate) fn check() -> Result<(), String> {
        let position = *crate::lock_recovering(&POSITION);
        match cursor() {
            Some(now) if taken(position.placed, position.pending, now) => {
                if let Some(placed) = position.placed {
                    *crate::lock_recovering(&LAST_DELTA) = (now.0 - placed.0, now.1 - placed.1);
                }
                STOPPED.store(true, Ordering::Release);
                Err("you moved the mouse, so Charlie stopped".into())
            }
            _ => Ok(()),
        }
    }

    pub(crate) fn last_delta() -> (i32, i32) {
        *crate::lock_recovering(&LAST_DELTA)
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

/// Pure: convert a point on the asking monitor's 0..=1000 scale to the step runner's 0..=1000 whole-desktop scale.
fn space_to_desktop((cx, cy): (f64, f64), (mx, my, mw, mh): (i32, i32, u32, u32), vs: input::VirtualScreen) -> (f64, f64) {
    let (fx, fy) = (cx.clamp(0.0, 1000.0) / 1000.0, cy.clamp(0.0, 1000.0) / 1000.0);
    let px = f64::from(mx) + fx * f64::from(mw);
    let py = f64::from(my) + fy * f64::from(mh);
    let scale = |p: f64, origin: i32, span: u32| ((p - f64::from(origin)) / f64::from(span.max(1)) * 1000.0).clamp(0.0, 1000.0);
    (scale(px, vs.x, vs.width), scale(py, vs.y, vs.height))
}

fn map_region_in_space(x: &mut f64, y: &mut f64, w: &mut f64, h: &mut f64, monitor: (i32, i32, u32, u32), vs: input::VirtualScreen) {
    let (left, top) = space_to_desktop((*x, *y), monitor, vs);
    let (right, bottom) = space_to_desktop((*x + *w, *y + *h), monitor, vs);
    *x = left;
    *y = top;
    *w = (right - left).max(0.0);
    *h = (bottom - top).max(0.0);
}

fn map_optional_region_in_space(x: &mut Option<f64>, y: &mut Option<f64>, w: &mut Option<f64>, h: &mut Option<f64>, monitor: (i32, i32, u32, u32), vs: input::VirtualScreen) {
    match (*x, *y) {
        (Some(xv), Some(yv)) if w.is_some() && h.is_some() => {
            let (mut xm, mut ym, mut wm, mut hm) = (xv, yv, w.unwrap_or(0.0), h.unwrap_or(0.0));
            map_region_in_space(&mut xm, &mut ym, &mut wm, &mut hm, monitor, vs);
            *x = Some(xm);
            *y = Some(ym);
            *w = Some(wm);
            *h = Some(hm);
        }
        (Some(xv), Some(yv)) => {
            let (nx, ny) = space_to_desktop((xv, yv), monitor, vs);
            *x = Some(nx);
            *y = Some(ny);
        }
        _ => {}
    }
}

fn map_step_in_space(step: &mut Step, monitor: (i32, i32, u32, u32), vs: input::VirtualScreen) {
    map_optional_region_in_space(&mut step.x, &mut step.y, &mut step.w, &mut step.h, monitor, vs);
    if let (Some(x), Some(y)) = (step.to_x, step.to_y) {
        let (x, y) = space_to_desktop((x, y), monitor, vs);
        (step.to_x, step.to_y) = (Some(x), Some(y));
    }
    // An offset has no origin, only the monitor's share of the desktop.
    step.dx = step.dx.map(|dx| dx * f64::from(monitor.2) / f64::from(vs.width.max(1)));
    step.dy = step.dy.map(|dy| dy * f64::from(monitor.3) / f64::from(vs.height.max(1)));
    if let Some(until) = step.until.as_mut() {
        map_optional_region_in_space(&mut until.x, &mut until.y, &mut until.w, &mut until.h, monitor, vs);
        if let Some(region) = until.change.as_mut() {
            map_region_in_space(&mut region.x, &mut region.y, &mut region.w, &mut region.h, monitor, vs);
        }
    }
    if let Some(at) = step.at.as_mut() {
        if let Some(line_x) = at.x {
            at.x = Some(space_to_desktop((line_x, 0.0), monitor, vs).0);
        }
        if let Some(line_y) = at.y {
            at.y = Some(space_to_desktop((0.0, line_y), monitor, vs).1);
        }
    }
    for inner in &mut step.steps {
        map_step_in_space(inner, monitor, vs);
    }
}

/// Re-reads the live physical rect of the monitor containing `frame`'s centre, falling back to `frame` when unavailable.
fn live_monitor_rect(frame: (i32, i32, u32, u32)) -> (i32, i32, u32, u32) {
    let cx = frame.0.saturating_add((frame.2 / 2) as i32);
    let cy = frame.1.saturating_add((frame.3 / 2) as i32);
    crate::platform::monitors::monitor_rect_for_point(cx, cy).unwrap_or(frame)
}

/// The model points at the screenshot it saw; its x,y move onto the desktop scale for the live rect of the monitor that screenshot came from.
pub(crate) fn on_monitor(mut steps: Vec<Step>, monitor: (i32, i32, u32, u32)) -> Vec<Step> {
    let Some(vs) = input::virtual_screen() else { return steps };
    let monitor = live_monitor_rect(monitor);
    for step in &mut steps {
        map_step_in_space(step, monitor, vs);
    }
    steps
}

/// Gate for a typed quick click: hard stops and blocked actions escalate like any click.
pub(crate) fn local_click_allowed(target: &str) -> bool {
    let front = desktop::front_window_for("click", Some(target));
    if stops::classify(&front, "click", Some(target)).is_some() {
        return false;
    }
    crate::confirm::blocked("click", Some(target), None, &[], &front.title, &front.process).is_none()
        && crate::confirm::asks(None, "click", Some(target), &[]).is_none()
}

/// Who is asking for the single acting lock: a direct user/Live action, or a background job that yields between steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActingPriority {
    Interactive,
    Background,
}

/// Where and how a question may act: the monitor its screenshot shows (physical x, y, width, height), and the notch status line.
#[derive(Clone)]
pub(crate) struct Hands<S> {
    pub monitor: (i32, i32, u32, u32),
    /// The question's generation, so Esc stops this question's acting and no other.
    pub generation: u64,
    pub status: S,
    /// Whether the caller needs the post-action screenshot for gating; Live's periodic frame loop sets this off.
    pub capture_photo: bool,
    /// Background jobs use the lock for one step at a time so a waiting quick action runs next.
    pub priority: ActingPriority,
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
#[derive(Clone)]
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
    pub step_ms: Vec<stages::StageMs>,
}

impl ActResult {
    pub(crate) fn report_only(report: String) -> Self {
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
            step_ms: Vec::new(),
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
    pub step_ms: Vec<stages::StageMs>,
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
        self.step_ms.extend_from_slice(&other.step_ms);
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

/// Runs one model request with the user's goal attached, so verified success/failure updates the learned skill.
pub(crate) async fn call_with_goal<L, S>(steps: &serde_json::Value, goal: &str, live: L, hands: &Hands<S>) -> ActResult
where
    L: Fn() -> bool + Send + 'static,
    S: Fn(Status) + Clone + Send + 'static,
{
    call_with_progress(steps, goal, live, hands, |_| {}).await
}

/// Classic brain rounds may legitimately repeat a look; they bypass the Live duplicate window.
pub(crate) async fn call_uncached_with_progress<L, S, P>(steps: &serde_json::Value, goal: &str, live: L, hands: &Hands<S>, on_step: P) -> ActResult
where
    L: Fn() -> bool + Send + 'static,
    S: Fn(Status) + Clone + Send + 'static,
    P: FnMut(String) + Send + 'static,
{
    call_with_progress_inner(steps, goal, live, hands, on_step).await
}

const DEDUPE_WINDOW: std::time::Duration = std::time::Duration::from_secs(3);
static DEDUPE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

struct DedupeEntry {
    id: u64,
    signature: String,
    completed_at: Option<std::time::Instant>,
    tx: tokio::sync::watch::Sender<Option<ActResult>>,
}

static DEDUPE: std::sync::Mutex<Vec<DedupeEntry>> = std::sync::Mutex::new(Vec::new());

enum DedupeClaim {
    Run(u64, tokio::sync::watch::Sender<Option<ActResult>>),
    Wait(tokio::sync::watch::Receiver<Option<ActResult>>),
    Cached(ActResult),
}

fn dedupe_fresh(completed_at: std::time::Instant, now: std::time::Instant) -> bool {
    now.duration_since(completed_at) < DEDUPE_WINDOW
}

fn canonical_json(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for key in keys {
                out.insert(key.clone(), canonical_json(&map[key]));
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(items) => serde_json::Value::Array(items.iter().map(canonical_json).collect()),
        other => other.clone(),
    }
}

/// Canonical normalized step list for duplicate detection: casing/spacing of action and target fields ignored, typing text kept exact.
pub(crate) fn normalized_steps(steps: &serde_json::Value) -> Option<String> {
    use serde_json::Value;
    let array = steps.as_array()?;
    if array.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(array.len());
    for step in array {
        let object = step.as_object()?;
        let mut keys: Vec<&String> = object.keys().collect();
        keys.sort();
        let mut normalized = serde_json::Map::new();
        for key in keys {
            let value = &object[key];
            let value = match key.as_str() {
                "action" | "name" | "role" | "state" | "direction" | "app" | "window" => match value {
                    Value::String(text) => Value::String(text.trim().to_ascii_lowercase()),
                    other => other.clone(),
                },
                "keys" => match value.as_array() {
                    Some(keys) => Value::Array(
                        keys.iter()
                            .map(|key| match key.as_str() {
                                Some(key) => Value::String(key.trim().to_ascii_lowercase()),
                                None => key.clone(),
                            })
                            .collect(),
                    ),
                    None => value.clone(),
                },
                "text" => match value.as_str() {
                    Some(text) => Value::String(text.trim().to_string()),
                    None => value.clone(),
                },
                _ => canonical_json(value),
            };
            normalized.insert(key.clone(), value);
        }
        out.push(Value::Object(normalized));
    }
    serde_json::to_string(&out).ok()
}

fn claim_dedupe(signature: String, now: std::time::Instant) -> DedupeClaim {
    let mut entries = crate::lock_recovering(&DEDUPE);
    entries.retain(|entry| entry.completed_at.is_none_or(|at| dedupe_fresh(at, now)));
    if let Some(entry) = entries.iter().find(|entry| entry.signature == signature) {
        return match (*entry.tx.borrow()).clone() {
            Some(result) => DedupeClaim::Cached(result),
            None => DedupeClaim::Wait(entry.tx.subscribe()),
        };
    }
    let id = DEDUPE_ID.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    let (tx, _) = tokio::sync::watch::channel(None);
    entries.push(DedupeEntry { id, signature, completed_at: None, tx: tx.clone() });
    DedupeClaim::Run(id, tx)
}

fn finish_dedupe(id: u64, result: &ActResult, now: std::time::Instant) {
    let mut entries = crate::lock_recovering(&DEDUPE);
    if let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) {
        entry.completed_at = Some(now);
        // `send` drops the value when nobody is waiting yet, and the next identical call would then wait forever.
        entry.tx.send_replace(Some(result.clone()));
    }
}

/// Same as `call`, handing each completed or failed step line to `on_step` as soon as it finishes.
pub(crate) async fn call_with_progress<L, S, P>(steps: &serde_json::Value, goal: &str, live: L, hands: &Hands<S>, on_step: P) -> ActResult
where
    L: Fn() -> bool + Send + 'static,
    S: Fn(Status) + Clone + Send + 'static,
    P: FnMut(String) + Send + 'static,
{
    let Some(signature) = normalized_steps(steps) else {
        return call_with_progress_inner(steps, goal, live, hands, on_step).await;
    };
    match claim_dedupe(signature, std::time::Instant::now()) {
        DedupeClaim::Cached(result) => result,
        DedupeClaim::Wait(mut rx) => loop {
            let current = (*rx.borrow_and_update()).clone();
            if let Some(result) = current {
                return result;
            }
            if rx.changed().await.is_err() {
                return ActResult::report_only("Not done: stopped.".into());
            }
        },
        DedupeClaim::Run(id, _tx) => {
            struct FinishGuard {
                id: u64,
                done: bool,
            }
            impl Drop for FinishGuard {
                fn drop(&mut self) {
                    if !self.done {
                        crate::lock_recovering(&DEDUPE).retain(|entry| entry.id != self.id);
                    }
                }
            }
            let mut guard = FinishGuard { id, done: false };
            let result = call_with_progress_inner(steps, goal, live, hands, on_step).await;
            finish_dedupe(id, &result, std::time::Instant::now());
            guard.done = true;
            result
        }
    }
}

fn stamp_act_ms(mut metrics: ActMetrics, started: std::time::Instant) -> ActMetrics {
    // Elapsed covers any time spent waiting for the single acting lock, even when no step ran.
    metrics.act_ms = crate::turns::elapsed_ms(started);
    metrics
}

fn plan_failed(report: &str, outcome: Option<VerifyOutcome>) -> bool {
    let lower = report.to_ascii_lowercase();
    matches!(outcome, Some(VerifyOutcome::NoChange | VerifyOutcome::TargetLost))
        || report.starts_with("Not done")
        || report.starts_with("Stopped")
        || report.lines().any(|line| line.starts_with("Step ") && line.contains("failed"))
        || lower.contains("was not done")
        || lower.contains("is blocked")
        || lower.contains("needs the owner")
        || lower.contains("timed out")
        || lower.contains("your turn")
}

fn counts_as_repeat_failure(failed: bool, report: &str) -> bool {
    failed && !report.contains("moved the mouse") && !report.contains(NO_YES)
}

fn finish_plan_report(goal: &str, scope: &str, raw_steps: &[serde_json::Value], signature: Option<&str>, outcome: Option<VerifyOutcome>, failed: bool, mut report: String) -> String {
    static REPEAT_GUARD: std::sync::Mutex<Option<safety::RepeatGuard>> = std::sync::Mutex::new(None);
    let repeat_failed = counts_as_repeat_failure(failed, &report);
    let nudge = crate::lock_recovering(&REPEAT_GUARD)
        .get_or_insert_with(safety::RepeatGuard::default)
        .record(signature, repeat_failed);
    if nudge {
        report.push('\n');
        report.push_str(safety::SWITCH_STRATEGY_NOTE);
    }
    if !goal.trim().is_empty() {
        crate::learning::record_act_result(scope, goal, raw_steps, outcome, failed, &report);
    }
    report
}

/// Pure: what a plan that was cut off reports. The steps that did run are named, so nobody takes them for undone.
fn cut_off_report(error: &str, done: &[String]) -> String {
    if done.is_empty() {
        return format!("Not done: {error}.");
    }
    format!("Not done: {error}.\nThese steps ran before that, so do not do them again: {}", done.join("; "))
}

/// Pure: a drag without a start picks up what the click before it chose.
fn drags_what_was_clicked(mut steps: Vec<Step>) -> Vec<Step> {
    for index in 1..steps.len() {
        let (earlier, rest) = steps.split_at_mut(index);
        let (clicked, drag) = (&earlier[index - 1], &mut rest[0]);
        let no_start = drag.id.is_none() && drag.name.is_none() && drag.x.is_none() && drag.y.is_none();
        if drag.action == "drag" && no_start && clicked.action == "click" {
            (drag.id, drag.name, drag.role, drag.x, drag.y) = (clicked.id, clicked.name.clone(), clicked.role.clone(), clicked.x, clicked.y);
        }
    }
    steps
}

async fn call_with_progress_inner<L, S, P>(steps: &serde_json::Value, goal: &str, live: L, hands: &Hands<S>, mut on_step: P) -> ActResult
where
    L: Fn() -> bool + Send + 'static,
    S: Fn(Status) + Clone + Send + 'static,
    P: FnMut(String) + Send + 'static,
{
    let raw_steps: Vec<serde_json::Value> = steps.as_array().cloned().unwrap_or_default();
    let signature = normalized_steps(steps);
    let parsed = steps.as_array().map(|steps| steps.iter().take(MAX_STEPS + 1).map(|s| serde_json::from_value::<Step>(s.clone()).map(desktop::lift_point)).collect::<Result<Vec<_>, _>>().map(drags_what_was_clicked));
    let steps = match parsed {
        Some(Ok(steps)) if !steps.is_empty() && steps.len() <= MAX_STEPS => steps,
        Some(Ok(_)) | None => return ActResult::report_only(format!("act needs 1 to {MAX_STEPS} steps")),
        Some(Err(error)) => return ActResult::report_only(format!("a step was malformed: {error}")),
    };
    for step in &steps {
        if let Err(error) = desktop::validate(step) {
            return ActResult::report_only(error);
        }
    }
    let steps = on_monitor(steps, hands.monitor);
    let (status, monitor) = (hands.status.clone(), hands.monitor);
    let generation = hands.generation;
    let capture_photo = hands.capture_photo;
    clear_resume();
    crate::companion::acting(generation);
    let priority = hands.priority;
    let started = std::time::Instant::now();
    let scope = if goal.trim().is_empty() { String::new() } else { crate::learning::current_scope() };
    let goal = goal.to_string();
    let ran = tauri::async_runtime::spawn_blocking(move || {
        crate::platform::com::on_com_thread(move || {
            let mut done = Vec::new();
            let (report, metrics) = run_with_progress_metrics(&steps, &|| !live(), &status, priority, &mut |line| {
                done.push(line.to_string());
                on_step(line.to_string());
            });
            let report = report.map_err(|error| cut_off_report(&error, &done));
            let metrics = stamp_act_ms(metrics, started);
            record_turn_metrics(generation, &metrics);
            let (photo, pixel_signature) = if capture_photo {
                let shot = crate::platform::screen_capture::capture_question(monitor).ok().filter(|(_, mime, _)| *mime == "image/jpeg");
                shot.map_or((None, None), |(bytes, _, frame)| {
                    let signature = frame.as_ref().map(|frame| crate::frame_gate::pixel_signature(&frame.bgra, frame.width, frame.height));
                    (Some(bytes), signature)
                })
            } else {
                (None, None)
            };
            let screen = current_summary();
            (report, metrics, photo, pixel_signature, screen)
        })
    })
    .await;
    if take_back::stopped() {
        crate::companion::control_end_stopped();
    } else {
        crate::companion::control_act_finished();
    }
    match ran {
        Ok((Ok(report), metrics, photo, pixel_signature, screen)) => {
            let failed = plan_failed(&report, metrics.outcome);
            let report = finish_plan_report(&goal, &scope, &raw_steps, signature.as_deref(), metrics.outcome, failed, report);
            ActResult {
                report,
                photo,
                pixel_signature,
                screen,
                outcome: metrics.outcome,
                first_action_at: metrics.first_action_at,
                judge_ms: metrics.judge_ms,
                act_ms: metrics.act_ms,
                verify_ms: metrics.verify_ms,
                step_ms: metrics.step_ms,
            }
        }
        Ok((Err(error), metrics, photo, pixel_signature, screen)) => {
            let outcome = metrics.outcome;
            let report = finish_plan_report(&goal, &scope, &raw_steps, signature.as_deref(), outcome, true, error);
            ActResult {
                report,
                photo,
                pixel_signature,
                screen,
                outcome,
                first_action_at: metrics.first_action_at,
                judge_ms: metrics.judge_ms,
                act_ms: metrics.act_ms,
                verify_ms: metrics.verify_ms,
                step_ms: metrics.step_ms,
            }
        }
        Err(error) => {
            let report = finish_plan_report(&goal, &scope, &raw_steps, signature.as_deref(), None, true, format!("Not done: {error}."));
            ActResult::report_only(report)
        }
    }
}

/// Consumes a numbered item read into the model's item text and its read-only summary for the frame gate.
pub(crate) fn use_items_with_summary(items: Option<desktop::Items>) -> (Option<String>, Option<ScreenSummary>) {
    let summary = items.as_ref().map(desktop::Items::summary);
    (use_items(items), summary)
}

/// Like `use_items_with_summary` for background frame reads: never replaces a list the model holds ids for.
pub(crate) fn offer_items_with_summary(items: Option<desktop::Items>) -> (Option<String>, Option<ScreenSummary>) {
    let summary = items.as_ref().map(desktop::Items::summary);
    (desktop::offer_items(items), summary)
}

/// Steps that touch the front window, and so pass the hard-stop check first.
fn touches_window(step: &Step) -> bool {
    matches!(step.action.as_str(), "click" | "double_click" | "right_click" | "type" | "key" | "press" | "drag" | "scroll")
}

pub(crate) fn describe(step: &Step) -> String {
    let what = step.name.clone().or_else(|| step.text.clone().map(|t| format!("\"{}\"", t.chars().take(24).collect::<String>()))).or_else(|| step.app.clone()).or_else(|| step.window.clone()).or_else(|| (!step.keys.is_empty()).then(|| step.keys.join("+")));
    let verb = step.action.replace('_', " ");
    let verb = verb[..1].to_uppercase() + &verb[1..];
    what.map_or(verb.clone(), |what| format!("{verb} {what}"))
}

/// Validates a skill's or call's raw act steps through the same Step validation and returns the validated data.
pub(crate) fn validate_step_values(values: &[serde_json::Value]) -> Result<Vec<serde_json::Value>, String> {
    if values.is_empty() || values.len() > MAX_STEPS {
        return Err(format!("act needs 1 to {MAX_STEPS} steps"));
    }
    for value in values {
        let step: Step = serde_json::from_value(value.clone()).map_err(|error| format!("a step was malformed: {error}"))?;
        let step = desktop::lift_point(step);
        desktop::validate(&step)?;
    }
    Ok(values.to_vec())
}

pub(crate) fn describe_step_value(value: &serde_json::Value) -> Option<String> {
    let step: Step = serde_json::from_value(value.clone()).ok()?;
    let step = desktop::lift_point(step);
    desktop::validate(&step).ok()?;
    Some(describe(&step))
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
    RetryViaPattern,
    RetryViaRealInput,
    AskHandsOn { prompt: String },
    StopAndAsk { prompt: String },
    ReportTargetLost { message: String },
}

/// Failure policy shared by Drive and Background paths: target loss re-reads once, a failed pattern press in
/// Drive retries with real input unless the screen changed, a failed real-input press retries via pattern on the resolved runtime id
/// when supported, Background asks Hands on, and the same step failing twice stops and asks.
pub(crate) fn failure_policy(
    mode: crate::behavior::ControlMode,
    action: &str,
    target: &str,
    outcome: desktop::VerifyOutcome,
    failures: u32,
    pattern_tried: bool,
    pattern_supported: bool,
) -> StepDecision {
    let verb = action.replace('_', " ");
    match outcome {
        desktop::VerifyOutcome::Changed => StepDecision::Continue,
        desktop::VerifyOutcome::TargetLost => StepDecision::ReportTargetLost {
            message: format!("target_lost: {verb} \"{target}\" is no longer on screen; re-read once and ask instead of clicking nearby"),
        },
        // The press arrived and the screen answered in another place: pressing again would undo it or send twice.
        desktop::VerifyOutcome::ChangedElsewhere if matches!(action, "click" | "double_click" | "right_click") => StepDecision::Continue,
        desktop::VerifyOutcome::NoChange | desktop::VerifyOutcome::ChangedElsewhere => {
            if failures >= 2 {
                return StepDecision::StopAndAsk {
                    prompt: format!("{verb} \"{target}\" failed twice ({}); try a different way (another id, a shortcut, or look again).", outcome.as_str()),
                };
            }
            if mode == crate::behavior::ControlMode::Background {
                return StepDecision::AskHandsOn {
                    prompt: format!("Nothing changed after {verb} \"{target}\". Do this step Hands on?"),
                };
            }
            if mode == crate::behavior::ControlMode::Drive {
                if pattern_tried {
                    return StepDecision::RetryViaRealInput;
                }
                if pattern_supported {
                    return StepDecision::RetryViaPattern;
                }
            }
            StepDecision::StopAndAsk {
                prompt: format!("Nothing changed after {verb} \"{target}\"; try a different way (another id, a shortcut, or look again)."),
            }
        }
    }
}

/// Whether a step error counts as a failure toward `failure_policy`'s two-failures stop.
pub(crate) fn is_step_failure(error: &str) -> bool {
    error.starts_with("aim_missed:")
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

fn run_background(steps: &[Step], stop: &dyn Fn() -> bool, status: &dyn Fn(Status), background: bool, on_step: &mut dyn FnMut(&str)) -> (Result<String, String>, ActMetrics) {
    for step in steps {
        if let Err(error) = desktop::validate(step) {
            return (Err(error), ActMetrics::default());
        }
    }
    let (outcome, metrics) = run_background_steps(steps, stop, status, background, on_step);
    // Always fade Charlie's own cursor when the run ends, including on failure or stop.
    status(Status::Pointer(PointerHint::Clear));
    (outcome, metrics)
}

/// Why a step the user was asked about did not run. The work waits, as it does when they stop it.
pub(crate) const NO_YES: &str = "the user did not say yes, so this waits until they say continue";

/// Asks the user first where `confirm::asks` says so. `Ok(true)` when they were asked and said yes.
fn ask_first(step: &Step, aimed: Option<&str>, status: &dyn Fn(Status), stop: &dyn Fn() -> bool) -> Result<bool, String> {
    let Some(ask) = crate::confirm::asks(step.asks.as_deref(), &step.action, aimed, &step.keys) else { return Ok(false) };
    if !crate::behavior::load().ask_first {
        return Ok(false);
    }
    status(Status::Ask(ask.question(aimed)));
    let answer = ask::wait(ask::WAIT, stop);
    status(Status::Asked);
    match answer {
        Some(true) => Ok(true),
        Some(false) => Err(NO_YES.into()),
        None => Err("stopped".into()),
    }
}

/// After a question got no yes: keeps the step at `index` and what follows for "continue", and gives the pill that says so.
fn held_for_yes(reason: &str, steps: &[Step], index: usize) -> Option<Status> {
    (reason == NO_YES).then(|| {
        remember_resume(remaining_after(steps, index));
        paused_status("Not done. Say \"continue\" to go on.", None)
    })
}

fn background_gate(
    step: &Step,
    target: Option<&background::ResolvedTarget>,
    front: &stops::Front,
    status: &dyn Fn(Status),
    stop: &dyn Fn() -> bool,
) -> Result<(), String> {
    let aimed = target.map(|target| target.name.clone()).or_else(|| step.name.clone());
    let hard = stops::classify(front, &step.action, aimed.as_deref());
    if let Some(hard) = hard {
        return background_stop_status(hard, front, target, step, status);
    }
    match crate::confirm::blocked(&step.action, aimed.as_deref(), step.text.as_deref(), &step.keys, &front.title, &front.process) {
        Some(reason) => Err(format!("{} was not done: {reason}.", describe(step))),
        None => ask_first(step, aimed.as_deref(), status, stop).map(|_| ()),
    }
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
    match failure_policy(crate::behavior::ControlMode::Background, &step.action, target_name, outcome, 1, false, false) {
        StepDecision::Continue | StepDecision::RetryViaPattern | StepDecision::RetryViaRealInput => Ok(()),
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
    if !step.keys.is_empty() {
        return Err("a key cannot be held in the background; switch to Hands on.".into());
    }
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
    stop: &dyn Fn() -> bool,
    status: &dyn Fn(Status),
    background: bool,
    on_step: &mut dyn FnMut(&str),
) -> (Result<String, String>, ActMetrics) {
    let uia = desktop::background_uia();
    let mut report: Vec<String> = Vec::new();
    let mut trace = desktop::RunTrace::default();
    let mut calls = 0usize;
    let mut reached = 0usize;
    let result = (|| -> Result<String, String> {
        let mut emit = |line: String| {
            on_step(&line);
            report.push(line);
        };
        'steps: for (index, step) in steps.iter().enumerate() {
            reached = index;
            let _step_permit = if background {
                match acquire_acting(ActingPriority::Background, stop) {
                    Ok(permit) => Some(permit),
                    Err(error) => return Err(error),
                }
            } else {
                None
            };
            if stop() {
                crate::act::input::release_held_inputs();
                crate::turns::note_stop_halted();
                return Err("stopped".into());
            }
            status(Status::Doing { what: describe(step), light: None });
            // Clicks, typing and scrolling ask once their target is known.
            if !matches!(step.action.as_str(), "click" | "double_click" | "right_click" | "type" | "scroll") {
                ask_first(step, None, status, stop)?;
            }
            match step.action.as_str() {
                "look" => emit("Looked.".into()),
                "photo" => emit("Photo requested.".into()),
                "assist" | "system" => emit(desktop::perform_local_tool(step)?),
                "wait" => {
                    let line = if step.state.is_some() || step.color.is_some() || step.tolerance.is_some() || step.text.as_deref().is_some_and(|text| !text.trim().is_empty()) {
                        desktop::perform_wait_step(step, stop)?
                    } else {
                        if pause_background(u64::from(step.amount.unwrap_or(1000).min(5000)), stop) {
                            crate::turns::note_stop_halted();
                            return Err("stopped".into());
                        }
                        "Waited.".into()
                    };
                    emit(line);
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
                    let front = desktop::window_front_for(target.root, &step.action, Some(&target.name));
                    background_gate(step, Some(&target), &front, status, stop)?;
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
                    let front = desktop::window_front_for(target.root, &step.action, Some(&target.name));
                    if let Some(stop) = background::type_stop(&target, &front) {
                        background_stop_status(stop, &front, Some(&target), step, status)?;
                    }
                    background_gate(step, Some(&target), &front, status, stop)?;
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
                    let front = target.as_ref().map_or_else(
                        || desktop::front_window_for(&step.action, None),
                        |target| desktop::window_front_for(target.root, &step.action, Some(&target.name)),
                    );
                    background_gate(step, target.as_ref(), &front, status, stop)?;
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
                "snap" => {
                    emit(desktop::perform_snap(step)?);
                }
                "resize" => {
                    emit(desktop::perform_resize(step, true, stop)?);
                }
                "move" => {
                    emit(desktop::perform_move(step, true, stop)?);
                }
                other => return Err(format!("Background mode cannot {}; switch to Hands on.", other.replace('_', " "))),
            }
        }
        Ok(report.join("\n"))
    })();
    if let Some(held) = result.as_ref().err().and_then(|reason| held_for_yes(reason, steps, reached)) {
        status(held);
    }
    let metrics = ActMetrics {
        first_action_at: trace.first_action_at,
        judge_ms: trace.judge_ms,
        act_ms: 0,
        verify_ms: trace.verify_ms,
        outcome: trace.outcome,
        calls,
        step_ms: trace.step_ms,
    };
    (result, metrics)
}

/// Mirrors the acting gate so observers (the fast lane, the comet) never take the lock themselves and race a real run.
static ACTING_NOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Longest a quick step waits for the acting gate before reporting Charlie is busy.
const ACTING_WAIT: std::time::Duration = std::time::Duration::from_secs(8);
/// A background task step yields between steps, so it waits much longer for its turn while the user acts.
const ACTING_WAIT_BACKGROUND: std::time::Duration = std::time::Duration::from_secs(120);

struct Waiter {
    id: u64,
}

#[derive(Default)]
struct GateState {
    owner: Option<u64>,
    waiters: std::collections::VecDeque<Waiter>,
}

/// Fair single-actor gate: waiters are granted in arrival order, and a background job re-queues after each step,
/// so a quick click/act waiting behind it runs next instead of being starved.
struct ActingGate {
    state: std::sync::Mutex<GateState>,
    ready: std::sync::Condvar,
    next: std::sync::atomic::AtomicU64,
}

impl ActingGate {
    fn new() -> Self {
        Self { state: std::sync::Mutex::new(GateState::default()), ready: std::sync::Condvar::new(), next: std::sync::atomic::AtomicU64::new(1) }
    }

    fn acquire(self: &Arc<Self>, priority: ActingPriority, stop: &dyn Fn() -> bool, timeout: std::time::Duration) -> Result<ActingPermit, String> {
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        {
            let mut state = crate::lock_recovering(&self.state);
            state.waiters.push_back(Waiter { id });
        }
        let started = std::time::Instant::now();
        loop {
            let mut state = crate::lock_recovering(&self.state);
            if state.owner.is_none() && state.waiters.front().is_some_and(|waiter| waiter.id == id) {
                state.waiters.pop_front();
                state.owner = Some(id);
                ACTING_NOW.store(true, std::sync::atomic::Ordering::Release);
                return Ok(ActingPermit { gate: self.clone(), id, _priority: priority });
            }
            if stop() || started.elapsed() >= timeout {
                state.waiters.retain(|waiter| waiter.id != id);
                self.ready.notify_all();
                return Err("Charlie is already doing something on the PC.".to_string());
            }
            let remaining = timeout.saturating_sub(started.elapsed()).min(std::time::Duration::from_millis(25));
            let (guard, _) = self.ready.wait_timeout(state, remaining).unwrap_or_else(|poisoned| poisoned.into_inner());
            drop(guard);
        }
    }

    fn release(&self, id: u64) {
        let mut state = crate::lock_recovering(&self.state);
        if state.owner == Some(id) {
            state.owner = None;
            ACTING_NOW.store(false, std::sync::atomic::Ordering::Release);
            self.ready.notify_all();
        }
    }

    #[cfg(test)]
    fn waiting(&self) -> usize {
        crate::lock_recovering(&self.state).waiters.len()
    }
}

struct ActingPermit {
    gate: Arc<ActingGate>,
    id: u64,
    _priority: ActingPriority,
}

impl Drop for ActingPermit {
    fn drop(&mut self) {
        self.gate.release(self.id);
    }
}

static ACTING_GATE: OnceLock<Arc<ActingGate>> = OnceLock::new();

fn acting_gate() -> &'static Arc<ActingGate> {
    ACTING_GATE.get_or_init(|| Arc::new(ActingGate::new()))
}

fn acquire_acting(priority: ActingPriority, stop: &dyn Fn() -> bool) -> Result<ActingPermit, String> {
    let wait = if priority == ActingPriority::Background { ACTING_WAIT_BACKGROUND } else { ACTING_WAIT };
    acting_gate().acquire(priority, stop, wait)
}

/// True while an action run holds the single acting lock (used to keep the local fast lane from overlapping it).
pub(crate) fn is_acting() -> bool {
    ACTING_NOW.load(std::sync::atomic::Ordering::Acquire)
}

/// Runs the steps on a blocking thread's behalf: the report the model reads next, and the hand-back if one happened.
pub(crate) fn run(steps: &[Step], stop: &dyn Fn() -> bool, status: &dyn Fn(Status)) -> Result<String, String> {
    run_with_progress_metrics(steps, stop, status, ActingPriority::Interactive, &mut |_| {}).0
}

fn run_with_progress_metrics(
    steps: &[Step],
    stop: &dyn Fn() -> bool,
    status: &dyn Fn(Status),
    priority: ActingPriority,
    on_step: &mut dyn FnMut(&str),
) -> (Result<String, String>, ActMetrics) {
    let behavior = crate::behavior::load();
    run_with_behavior(steps, &behavior, stop, status, priority, on_step)
}

fn ensure_step_permit(slot: &std::cell::RefCell<Option<ActingPermit>>, background: bool, stop: &dyn Fn() -> bool) -> Result<(), String> {
    if background && slot.borrow().is_none() {
        *slot.borrow_mut() = Some(acquire_acting(ActingPriority::Background, stop)?);
    }
    Ok(())
}

fn run_with_behavior(
    steps: &[Step],
    behavior: &crate::behavior::Behavior,
    stop: &dyn Fn() -> bool,
    status: &dyn Fn(Status),
    priority: ActingPriority,
    on_step: &mut dyn FnMut(&str),
) -> (Result<String, String>, ActMetrics) {
    let background = priority == ActingPriority::Background;
    let slot = std::cell::RefCell::new(Option::<ActingPermit>::None);
    if !background {
        // A second plan sent while one runs waits its turn (up to 8 s) instead of failing; the model often sends two at once.
        match acquire_acting(priority, stop) {
            Ok(permit) => *slot.borrow_mut() = Some(permit),
            Err(error) => return (Err(error), ActMetrics::default()),
        }
    }
    match behavior.mode {
        crate::behavior::ControlMode::Background => {
            take_back::start();
            return run_background(steps, stop, status, background, on_step);
        }
        crate::behavior::ControlMode::Drive => {}
    }
    take_back::start();
    let mut handed_back: Option<Status> = None;
    let mut next_index = 0usize;
    let mut current_outer = 0usize;
    let mut attempted = None;
    let mut extra_judge_ms = 0u64;
    let mut before = |step: &Step, inner: bool| -> Result<(), String> {
        ensure_step_permit(&slot, background, stop)?;
        if !inner {
            let index = next_index;
            next_index += 1;
            current_outer = index;
            attempted = Some(index);
        }
        let index = current_outer;
        if let Err(reason) = take_back::check() {
            remember_resume(remaining_after(steps, index));
            handed_back = Some(paused_status(&format!("Paused: {reason}."), None));
            return Err(reason);
        }
        // The target a yes was given for. The screen may have changed while the question was open, so the step is checked
        // again from the start, and only that same target goes ahead.
        let mut agreed: Option<(Option<String>, isize)> = None;
        while touches_window(step) {
            desktop::focus_item_window(step)?;
            let judge_started = std::time::Instant::now();
            let target_result = stages::timed(stages::Stage::Resolve, || desktop::resolve_target(step));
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
            let point = target.as_ref().map(|target| target.point).or_else(desktop::foreground_center);
            let front = match point {
                Some(point) => stops::front_under_point(point, desktop::root_window_under_point, |hwnd| {
                    desktop::window_front_for(hwnd, &step.action, aimed.as_deref())
                }),
                None => stops::Front::default(),
            };
            let hard = stops::classify(&front, &step.action, aimed.as_deref());
            if let Some(hard) = hard {
                handed_back = Some(stop_status(hard, stops::target(&front, hard, &step.action, aimed.as_deref()), false));
                return Err(stops::refusal(hard));
            }
            if let Some(reason) = crate::confirm::blocked(&step.action, aimed.as_deref(), step.text.as_deref(), &step.keys, &front.title, &front.process) {
                return Err(format!("{} was not done: {reason}.", describe(step)));
            }
            let window = desktop::foreground_root();
            match &agreed {
                None => match ask_first(step, aimed.as_deref(), status, stop) {
                    Ok(false) => {}
                    Ok(true) => {
                        // The mouse went to the pill to answer; that is not taking it back.
                        take_back::start();
                        agreed = Some((aimed, window));
                        continue;
                    }
                    Err(reason) => {
                        handed_back = held_for_yes(&reason, steps, index);
                        return Err(reason);
                    }
                },
                Some(agreed) if *agreed != (aimed, window) => return Err("the screen changed while the user was asked; look again".into()),
                Some(_) => {}
            }
            desktop::cache_resolved_target(target);
            break;
        }
        if !touches_window(step) {
            match ask_first(step, None, status, stop) {
                Ok(true) => take_back::start(),
                Ok(false) => {}
                Err(reason) => {
                    handed_back = held_for_yes(&reason, steps, index);
                    return Err(reason);
                }
            }
        }
        status(Status::Doing { what: describe(step), light: Some(step.action.clone()) });
        Ok(())
    };
    let mut emit_step = |line: &str| {
        on_step(line);
        if background {
            // Releasing after every step lets a queued quick action take the next turn.
            slot.borrow_mut().take();
        }
    };
    // Where the comet flies in Hands on, the real cursor rides along: the same lifted Bezier at the
    // same 50-90 ms, so a pattern press lands with the pointer already on the target.
    let on_point = |rect: Rect| {
        let centre = (((rect.0 as i64 + rect.2 as i64) / 2) as i32, ((rect.1 as i64 + rect.3 as i64) / 2) as i32);
        let _ = input::travel_cursor_to(centre.0, centre.1, &|| stop());
    };
    let (report, trace) = desktop::run_reporting_traced(steps, &|| stop(), &mut before, &on_point, &mut emit_step);
    let report = if take_back::stopped() { report.map_err(name_the_take_back) } else { report };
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
        step_ms: trace.step_ms,
    };
    (report, metrics)
}

/// Pure: a bare "stopped" reads like a glitch, so the model tried again against the user's own hand on the mouse.
fn name_the_take_back(error: String) -> String {
    if error == "stopped" { "you moved the mouse, so Charlie stopped".into() } else { error }
}

/// Continues steps saved after a take-back; `None` when nothing was paused.
pub(crate) fn resume(stop: &dyn Fn() -> bool, status: &dyn Fn(Status)) -> Option<Result<String, String>> {
    let steps = take_resume()?;
    Some(run(&steps, stop, status))
}

#[cfg(test)]
mod tests {
    use super::*;

    static RESUME_STATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn a_take_back_is_named_in_the_report() {
        assert_eq!(name_the_take_back("stopped".into()), "you moved the mouse, so Charlie stopped");
        assert_eq!(name_the_take_back("no window to scroll".into()), "no window to scroll");
    }

    #[test]
    fn a_drag_offset_is_scaled_to_the_asking_monitor() {
        let vs = input::VirtualScreen { x: -1920, y: 0, width: 3840, height: 2160 };
        let mut step = Step { action: "drag".into(), dx: Some(100.0), dy: Some(-50.0), ..Default::default() };
        map_step_in_space(&mut step, (-1920, 0, 1920, 1080), vs);
        assert_eq!((step.dx, step.dy), (Some(50.0), Some(-25.0)), "an offset has no origin");
    }

    #[test]
    fn repeat_guard_ignores_mouse_stops() {
        assert!(!counts_as_repeat_failure(true, "Stopped before step 1: you moved the mouse, so Charlie stopped."));
        assert!(counts_as_repeat_failure(true, "Step 1 failed: target_lost"));
        assert!(!counts_as_repeat_failure(false, "Step 1 ok"));
        let mut guard = safety::RepeatGuard::default();
        assert!(!guard.record(Some("click A"), counts_as_repeat_failure(true, "you moved the mouse")));
        assert!(!guard.record(Some("click A"), counts_as_repeat_failure(true, "you moved the mouse")));
    }

    #[test]
    fn fair_gate_lets_a_waiting_quick_action_go_before_a_background_step() {
        let gate = Arc::new(ActingGate::new());
        let stop = || false;
        let background = gate.acquire(ActingPriority::Background, &stop, std::time::Duration::from_secs(1)).expect("background permit");
        let gate_quick = gate.clone();
        let (got_tx, got_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let quick = std::thread::spawn(move || {
            let _permit = gate_quick.acquire(ActingPriority::Interactive, &|| false, std::time::Duration::from_secs(1)).expect("quick permit");
            got_tx.send(()).unwrap();
            let _ = release_rx.recv_timeout(std::time::Duration::from_secs(1));
        });
        while gate.waiting() == 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        drop(background);
        got_rx.recv_timeout(std::time::Duration::from_secs(1)).expect("quick action runs next");
        let gate_bg = gate.clone();
        let (bg_tx, bg_rx) = std::sync::mpsc::channel();
        let bg = std::thread::spawn(move || {
            let _permit = gate_bg.acquire(ActingPriority::Background, &|| false, std::time::Duration::from_secs(1)).expect("background re-acquire");
            bg_tx.send(()).unwrap();
        });
        while gate.waiting() == 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(bg_rx.recv_timeout(std::time::Duration::from_millis(60)).is_err(), "background must wait while the quick action holds the gate");
        release_tx.send(()).unwrap();
        bg_rx.recv_timeout(std::time::Duration::from_secs(1)).expect("background runs after quick releases");
        quick.join().unwrap();
        bg.join().unwrap();
    }

    #[test]
    fn screenshot_points_land_on_their_own_monitor() {
        let vs = input::VirtualScreen { x: -1920, y: 0, width: 3840, height: 1080 };
        assert_eq!(space_to_desktop((500.0, 500.0), (0, 0, 1920, 1080), vs), (750.0, 500.0));
        assert_eq!(space_to_desktop((0.0, 0.0), (-1920, 0, 1920, 1080), vs), (0.0, 0.0));
    }

    #[test]
    fn regions_and_track_lines_map_from_the_asking_monitor_space() {
        let vs = input::VirtualScreen { x: 0, y: 0, width: 3840, height: 1080 };
        let monitor = (1920, 0, 1920, 1080);
        let (mut x, mut y, mut w, mut h) = (100.0, 200.0, 200.0, 100.0);
        map_region_in_space(&mut x, &mut y, &mut w, &mut h, monitor, vs);
        assert!((x - 550.0).abs() < 1e-6 && (y - 200.0).abs() < 1e-6, "{x},{y}");
        assert!((w - 100.0).abs() < 1e-6 && (h - 100.0).abs() < 1e-6, "{w},{h}");
        let until = crate::act::conditions::Until {
            text: None,
            gone: None,
            change: None,
            color: Some("#ffffff".into()),
            x: Some(200.0),
            y: Some(300.0),
            w: Some(100.0),
            h: Some(50.0),
            tolerance: Some(10),
        };
        let mut step = Step {
            action: "track".into(),
            at: Some(crate::act::conditions::At { x: Some(250.0), y: None }),
            until: Some(until),
            ..Default::default()
        };
        map_step_in_space(&mut step, monitor, vs);
        assert!((step.at.as_ref().and_then(|at| at.x).unwrap() - 625.0).abs() < 1e-6, "line x maps across the monitor");
        let until = step.until.as_ref().expect("until kept");
        assert!((until.x.unwrap() - 600.0).abs() < 1e-6 && (until.w.unwrap() - 50.0).abs() < 1e-6, "{until:?}");
    }

    #[test]
    fn mixed_dpi_two_monitor_mapping() {
        let vs = input::VirtualScreen { x: 0, y: 0, width: 4480, height: 1440 };
        let primary = (0, 0, 1920, 1080);
        let scaled = (1920, 0, 2560, 1440);
        let to_physical = |(x, y): (f64, f64)| (x * 4480.0 / 1000.0, y * 1440.0 / 1000.0);
        let primary_centre = space_to_desktop((500.0, 500.0), primary, vs);
        let scaled_centre = space_to_desktop((500.0, 500.0), scaled, vs);
        let (px, py) = to_physical(primary_centre);
        assert!((px - 960.0).abs() < 0.001 && (py - 540.0).abs() < 0.001, "{primary_centre:?}");
        let (sx, sy) = to_physical(scaled_centre);
        assert!((sx - 3200.0).abs() < 0.001 && (sy - 720.0).abs() < 0.001, "{scaled_centre:?}");
        let (px, py) = to_physical(space_to_desktop((0.0, 0.0), primary, vs));
        assert!((px - 0.0).abs() < 0.001 && (py - 0.0).abs() < 0.001);
        let (sx, sy) = to_physical(space_to_desktop((1000.0, 1000.0), scaled, vs));
        assert!((sx - 4480.0).abs() < 0.001 && (sy - 1440.0).abs() < 0.001, "{sx},{sy}");
    }

    #[test]
    fn secondary_negative_monitor_maps_centre_using_fresh_rect() {
        let vs = input::VirtualScreen { x: -2560, y: 0, width: 4480, height: 1440 };
        let fresh_secondary = (-2560, 0, 2560, 1440);
        let mapped = space_to_desktop((500.0, 500.0), fresh_secondary, vs);
        let px = vs.x as f64 + mapped.0 * f64::from(vs.width) / 1000.0;
        let py = vs.y as f64 + mapped.1 * f64::from(vs.height) / 1000.0;
        assert!((px - (-1280.0)).abs() < 0.001 && (py - 720.0).abs() < 0.001, "{mapped:?} -> ({px},{py})");
        let mut step: Step = serde_json::from_value(serde_json::json!({ "action": "click", "x": 500, "y": 500 })).unwrap();
        map_step_in_space(&mut step, fresh_secondary, vs);
        let step_px = vs.x as f64 + step.x.unwrap() * f64::from(vs.width) / 1000.0;
        let step_py = vs.y as f64 + step.y.unwrap() * f64::from(vs.height) / 1000.0;
        assert!((step_px - (-1280.0)).abs() < 0.001 && (step_py - 720.0).abs() < 0.001, "{step_px},{step_py}");
    }

    #[test]
    fn negative_origin_mapping() {
        let vs = input::VirtualScreen { x: -1920, y: -1080, width: 3840, height: 2160 };
        let upper_left = (-1920, -1080, 1920, 1080);
        let lower_right = (0, 0, 1920, 1080);
        let to_physical = |(x, y): (f64, f64)| (x * 3840.0 / 1000.0 - 1920.0, y * 2160.0 / 1000.0 - 1080.0);
        let (l, t) = to_physical(space_to_desktop((500.0, 500.0), upper_left, vs));
        assert!((l - (-960.0)).abs() < 0.001 && (t - (-540.0)).abs() < 0.001, "{l},{t}");
        let (r, b) = to_physical(space_to_desktop((500.0, 500.0), lower_right, vs));
        assert!((r - 960.0).abs() < 0.001 && (b - 540.0).abs() < 0.001, "{r},{b}");
        assert_eq!(space_to_desktop((500.0, 500.0), upper_left, vs), (250.0, 250.0));
        assert_eq!(space_to_desktop((500.0, 500.0), lower_right, vs), (750.0, 750.0));
    }

    #[test]
    fn the_mouse_is_taken_back_only_by_real_movement() {
        assert!(!take_back::moved((100, 100), (103, 98)));
        assert!(!take_back::moved((100, 100), (124, 76)), "a bumped desk is not taking the mouse back");
        assert!(take_back::moved((100, 100), (130, 100)));
    }

    #[test]
    fn charlie_own_moves_never_read_as_take_back() {
        assert!(!take_back::taken(Some((100, 100)), None, (103, 98)), "a resting hand is not a take-back");
        // A move in flight may be seen at either end.
        assert!(!take_back::taken(Some((100, 100)), Some((300, 160)), (100, 100)));
        assert!(!take_back::taken(Some((100, 100)), Some((300, 160)), (300, 160)));
        // Landed: the new spot is Charlie's.
        assert!(!take_back::taken(Some((300, 160)), None, (300, 160)));
        assert!(take_back::taken(Some((300, 160)), None, (160, 120)), "real user movement still takes the mouse back");
        assert!(!take_back::taken(None, None, (500, 500)), "nothing placed yet is never a take-back");
        // A clamped move records the actual read-back (e.g. y=0 instead of y=-27).
        assert!(!take_back::taken(Some((500, 0)), Some((500, -27)), (500, 0)), "clamped move is not a take-back");
        // A late-arriving move: placed is where the cursor was straight after send, pending is intended.
        assert!(!take_back::taken(Some((1400, 120)), Some((500, 20)), (1400, 120)), "still at old spot");
        assert!(!take_back::taken(Some((1400, 120)), Some((500, 20)), (500, 20)), "late arrival at intended spot");
        assert!(take_back::taken(Some((1400, 120)), Some((500, 20)), (900, 400)), "real user move away from both ends");
        assert!(take_back::taken(Some((500, 0)), None, (525, 0)), "a move past the slack stops Charlie");
        assert!(!take_back::taken(Some((500, 0)), None, (524, 0)));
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
            controls: vec![stops::Control { role: "checkbox", name: "i'm not a robot".into(), rect: (40, 60, 80, 100) }],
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
            _ => panic!("expected a hand-back"),
        }
        let password = stop_status(stops::Stop::Password, Some((1, 2, 3, 4)), false);
        match password {
            Status::HandBack(hand) => assert_eq!(hand.at, Some((1, 2, 3, 4))),
            _ => panic!("expected a hand-back"),
        }
    }

    #[test]
    fn block_and_hard_stop_use_the_window_under_point() {
        let front = stops::front_under_point(
            (400, 300),
            |point| {
                assert_eq!(point, (400, 300));
                Some(99)
            },
            |hwnd| {
                assert_eq!(hwnd, 99);
                stops::Front { title: "Windows PowerShell".into(), process: "powershell.exe".into(), ..Default::default() }
            },
        );
        assert!(crate::confirm::blocked("type", None, Some("Remove-Item C:\\x -Recurse"), &[], &front.title, &front.process).is_some());
        let captcha = stops::front_under_point((10, 20), |_| Some(100), |_| stops::Front { title: "Just a CAPTCHA".into(), process: "chrome.exe".into(), ..Default::default() });
        assert_eq!(stops::classify(&captcha, "click", Some("Send")), Some(stops::Stop::Captcha));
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
            _ => panic!("expected a hand-back"),
        }
        let remaining = take_resume().expect("paused steps remembered");
        assert_eq!(remaining.len(), 2);
        assert_eq!(remaining[0].amount, Some(2));
        assert!(take_resume().is_none());
        clear_resume();
    }

    #[test]
    fn a_no_keeps_the_step_and_what_follows_for_continue() {
        let _lock = RESUME_STATE_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let steps: Vec<Step> = (1..=3)
            .map(|amount| serde_json::from_value(serde_json::json!({ "action": "wait", "amount": amount })).unwrap())
            .collect();
        clear_resume();
        assert!(held_for_yes(NO_YES, &steps, 1).is_some_and(|status| matches!(status, Status::HandBack(hand) if hand.resume)));
        assert_eq!(take_resume().expect("kept").len(), 2);
        assert!(held_for_yes("stopped", &steps, 1).is_none());
        assert!(take_resume().is_none(), "a stop keeps nothing");
    }

    #[test]
    fn background_no_change_asks_hands_on() {
        let decision = failure_policy(
            crate::behavior::ControlMode::Background,
            "click",
            "Save",
            desktop::VerifyOutcome::NoChange,
            1,
            false,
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
            false,
            true,
        );
        assert_eq!(elsewhere, StepDecision::Continue, "a press that changed the screen is not pressed again");
    }

    #[test]
    fn a_press_that_changed_the_screen_elsewhere_is_never_repeated_nor_called_a_failure() {
        for action in ["click", "double_click", "right_click"] {
            for tried in [false, true] {
                let decision = failure_policy(crate::behavior::ControlMode::Drive, action, "Mute", desktop::VerifyOutcome::ChangedElsewhere, 1, tried, true);
                assert_eq!(decision, StepDecision::Continue, "{action}");
            }
        }
        let typed = failure_policy(crate::behavior::ControlMode::Drive, "type", "Name", desktop::VerifyOutcome::ChangedElsewhere, 1, true, true);
        assert_ne!(typed, StepDecision::Continue, "text that went somewhere else is still wrong");
        assert!(!plan_failed("Activated Mute. [700 ms]", Some(desktop::VerifyOutcome::ChangedElsewhere)));
        assert!(plan_failed("Step 1 (type) failed: it went elsewhere.", Some(desktop::VerifyOutcome::ChangedElsewhere)));
    }

    #[test]
    fn two_failures_stop() {
        let pattern_first = failure_policy(
            crate::behavior::ControlMode::Drive,
            "click",
            "Save",
            desktop::VerifyOutcome::NoChange,
            1,
            true,
            true,
        );
        assert_eq!(pattern_first, StepDecision::RetryViaRealInput);
        let real_first = failure_policy(
            crate::behavior::ControlMode::Drive,
            "click",
            "Save",
            desktop::VerifyOutcome::NoChange,
            1,
            false,
            true,
        );
        assert_eq!(real_first, StepDecision::RetryViaPattern);
        let real_unsupported = failure_policy(
            crate::behavior::ControlMode::Drive,
            "click",
            "Save",
            desktop::VerifyOutcome::NoChange,
            1,
            false,
            false,
        );
        assert!(matches!(real_unsupported, StepDecision::StopAndAsk { .. }));
        let second = failure_policy(
            crate::behavior::ControlMode::Drive,
            "click",
            "Save",
            desktop::VerifyOutcome::NoChange,
            2,
            true,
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
            true,
        );
        assert_eq!(elsewhere_second, StepDecision::Continue);
        let lost = failure_policy(
            crate::behavior::ControlMode::Drive,
            "click",
            "Save",
            desktop::VerifyOutcome::TargetLost,
            1,
            false,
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
        assert!(has_resume());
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

    #[test]
    fn duplicate_step_lists_normalize_and_share_the_recent_result() {
        assert_eq!(
            normalized_steps(&serde_json::json!([{ "action": "Click", "name": "Save", "keys": ["Ctrl", "S"] }])),
            normalized_steps(&serde_json::json!([{ "keys": [" ctrl ", "s"], "name": " save ", "action": " click " }])),
            "casing, spacing and field order normalize to the same step list"
        );
        assert_ne!(
            normalized_steps(&serde_json::json!([{ "action": "type", "text": "Hello" }])),
            normalized_steps(&serde_json::json!([{ "action": "type", "text": "hello" }])),
            "typed text keeps its case"
        );
        let unique = format!("dedupe-test-{}", uuid::Uuid::new_v4());
        let steps = serde_json::json!([{ "action": "click", "name": unique }]);
        let signature = normalized_steps(&steps).expect("normalized");
        let now = std::time::Instant::now();
        let DedupeClaim::Run(id, _tx) = claim_dedupe(signature.clone(), now) else {
            panic!("first submission owns the run");
        };
        let DedupeClaim::Wait(rx) = claim_dedupe(signature.clone(), now) else {
            panic!("a duplicate while in flight waits for the same result");
        };
        finish_dedupe(id, &ActResult::report_only("Clicked once.".into()), now);
        assert_eq!((*rx.borrow()).as_ref().map(|r| r.report.as_str()), Some("Clicked once."));
        match claim_dedupe(signature, now) {
            DedupeClaim::Cached(result) => assert_eq!(result.report, "Clicked once.", "a just-finished result is reused instead of re-running"),
            _ => panic!("recent duplicate must hit the cache"),
        }
        let alone = normalized_steps(&serde_json::json!([{ "action": "open", "app": format!("dedupe-alone-{}", uuid::Uuid::new_v4()) }])).expect("normalized");
        let DedupeClaim::Run(id, _) = claim_dedupe(alone.clone(), now) else {
            panic!("first submission owns the run");
        };
        finish_dedupe(id, &ActResult::report_only("Opened.".into()), now);
        assert!(
            matches!(claim_dedupe(alone, now), DedupeClaim::Cached(result) if result.report == "Opened."),
            "a result nobody was waiting for is still kept, so a later duplicate never waits forever"
        );
        assert!(dedupe_fresh(now, now + DEDUPE_WINDOW - std::time::Duration::from_millis(1)));
        assert!(!dedupe_fresh(now, now + DEDUPE_WINDOW));
    }

    #[test]
    fn lock_wait_is_recorded_in_act_metrics_even_with_no_calls() {
        let started = std::time::Instant::now();
        std::thread::sleep(std::time::Duration::from_millis(30));
        let metrics = stamp_act_ms(ActMetrics::default(), started);
        assert_eq!(metrics.calls, 0);
        assert!(metrics.act_ms >= 30, "a lock-wait failure records the wait instead of 0 ms: {}", metrics.act_ms);
    }
}

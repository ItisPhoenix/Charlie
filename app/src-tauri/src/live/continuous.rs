//! Hands-free Realtime: one persistent Gemini Live session listens continuously through server voice-activity detection, streams changed screen frames, and runs tool calls while the user keeps talking.

use super::*;
use super::guards::{failure_status, log_live, reconnecting_status, set_listen_style, set_screen_paused, screen_paused, style_name, Activity, EchoGate, LiveKeyCache, ScreenShare};
use super::screen::{capture_live, request_screen, screen_loop, FocusRequest, OwnerState};
use crate::brain::{BrainSettings, Line};
use crate::draw::draw_ops::{build_draw3d_payload, place_on_items, validate_scene_3d, RawScene3d};
use crate::listen::{ListenStyle, VoiceCommand, WakeGate};
use crate::platform::audio_output::{self, OutputKind, OutputTracker};
use crate::voice::wake::{WakeDetector, WAKE_CHECK_INTERVAL_MS, WAKE_RING_SAMPLES};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64};
use std::sync::Arc;
use tauri::Emitter;

pub(super) const OWNER: &str = "live";

type Monitor = (i32, i32, u32, u32);
pub(super) type Sink = early::Sink;

struct Handle {
    key: String,
    model: String,
    options: LiveOptions,
    style: ListenStyle,
    session: u64,
    stop: Arc<AtomicBool>,
    interrupt: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    activity: Arc<Activity>,
    focus: tokio::sync::broadcast::Sender<FocusRequest>,
    note: tokio::sync::broadcast::Sender<String>,
}

struct LiveOutput {
    tracker: OutputTracker,
    kind: OutputKind,
    echo_tail_ms: u32,
}

impl Default for LiveOutput {
    fn default() -> Self {
        Self { tracker: OutputTracker::default(), kind: OutputKind::Speakers, echo_tail_ms: 600 }
    }
}

#[derive(PartialEq, Eq)]
struct SettingsFiles {
    settings: Option<(u128, u64)>,
    live_key: Option<(u128, u64)>,
    brain_key: Option<(u128, u64)>,
}

static HANDLE: OnceLock<StdMutex<Option<Handle>>> = OnceLock::new();
static SESSION_ID: AtomicU64 = AtomicU64::new(1);
pub(super) static TURN_ID: AtomicU32 = AtomicU32::new(1);
static USER_PAUSED: AtomicBool = AtomicBool::new(false);
static FAILURES: OnceLock<StdMutex<(u32, Option<Instant>)>> = OnceLock::new();
static OUTPUT: OnceLock<StdMutex<LiveOutput>> = OnceLock::new();
static KEY_CACHE: OnceLock<StdMutex<LiveKeyCache>> = OnceLock::new();
static SEEN_FILES: OnceLock<StdMutex<Option<SettingsFiles>>> = OnceLock::new();
static WAS_LIVE: AtomicBool = AtomicBool::new(false);

fn handle_slot() -> &'static StdMutex<Option<Handle>> {
    HANDLE.get_or_init(|| StdMutex::new(None))
}

fn failures() -> &'static StdMutex<(u32, Option<Instant>)> {
    FAILURES.get_or_init(|| StdMutex::new((0, None)))
}

fn output_slot() -> &'static StdMutex<LiveOutput> {
    OUTPUT.get_or_init(|| StdMutex::new(LiveOutput::default()))
}

fn key_cache() -> &'static StdMutex<LiveKeyCache> {
    KEY_CACHE.get_or_init(|| StdMutex::new(LiveKeyCache::default()))
}

fn file_sig(path: &Path) -> Option<(u128, u64)> {
    let metadata = std::fs::metadata(path).ok()?;
    let ms = metadata.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
    Some((ms, metadata.len()))
}

fn settings_files(app: &AppHandle) -> SettingsFiles {
    let Some(dir) = crate::brain::data_dir(app).ok() else {
        return SettingsFiles { settings: None, live_key: None, brain_key: None };
    };
    SettingsFiles { settings: file_sig(&dir.join("brain.json")), live_key: file_sig(&dir.join("live.key")), brain_key: file_sig(&dir.join("brain.key")) }
}

/// Settings notifications plus a file-mtime fallback for edits the notification hook missed.
fn settings_revision(app: &AppHandle) -> u64 {
    let files = settings_files(app);
    let mut seen = crate::lock_recovering(SEEN_FILES.get_or_init(|| StdMutex::new(None)));
    if seen.as_ref().is_some_and(|old| old != &files) {
        crate::live::notify_settings_changed();
    }
    *seen = Some(files);
    drop(seen);
    crate::live::settings_revision()
}

fn refresh_output(settings: &BrainSettings) -> Option<OutputKind> {
    let detected = audio_output::default_output();
    let mut out = crate::lock_recovering(output_slot());
    let previous = (out.kind, out.echo_tail_ms);
    out.tracker.refresh(&settings.audio_output, detected);
    out.kind = out.tracker.kind();
    out.echo_tail_ms = audio_output::echo_tail_ms(out.kind, settings.live_echo_tail_ms);
    ((out.kind, out.echo_tail_ms) != previous).then_some(out.kind)
}

fn current_output() -> (OutputKind, u32) {
    let out = crate::lock_recovering(output_slot());
    (out.kind, out.echo_tail_ms)
}

fn output_label() -> String {
    current_output().0.label().to_string()
}

fn backoff(count: u32) -> Duration {
    Duration::from_secs(match count {
        0 => 0,
        1 => 2,
        2 => 5,
        3 => 10,
        _ => 20,
    })
}

/// True while the hands-free Live session is connected and listening.
pub(crate) fn continuous_active() -> bool {
    crate::lock_recovering(handle_slot()).as_ref().is_some_and(|handle| handle.ready.load(Ordering::Acquire) && !handle.stop.load(Ordering::Acquire))
}

/// False while connecting, backing off or after a failure, so companion_ask can use the backup brain.
pub(crate) fn live_ready() -> bool {
    continuous_active()
}

/// Points the next hands-free reply at this overlay and refreshes its screen context at once (hold-to-talk in Realtime).
pub(crate) fn focus_continuous(owner: &str, monitor: Monitor, focus: crate::act::Focus) {
    if let Some(handle) = crate::lock_recovering(handle_slot()).as_ref() {
        let _ = handle.focus.send(FocusRequest { owner: owner.to_string(), monitor, focus });
        request_screen();
    }
    // A receiver exists only while connected; a focus that arrives between reconnects is simply dropped.
}

/// Stops the current spoken reply and any acting run; the ears stay open for the next request.
pub(crate) fn interrupt_continuous() {
    crate::turns::note_stop_requested();
    if let Some(handle) = crate::lock_recovering(handle_slot()).as_ref() {
        handle.interrupt.store(true, Ordering::Release);
    }
    // Cancel the active acting generation immediately so a running step stops and releases input without waiting a tick.
    crate::companion::cancel_generation();
}

/// Adds a short context note (such as a circled area) to the running hands-free session.
pub(crate) fn note_continuous(text: &str) {
    if let Some(handle) = crate::lock_recovering(handle_slot()).as_ref() {
        let _ = handle.note.send(text.to_string());
        request_screen();
    }
}

/// Temporarily drops microphone audio while local dictation owns the mic; the Live session stays warm.
pub(crate) fn pause_continuous(paused: bool) {
    USER_PAUSED.store(paused, Ordering::Release);
    if let Some(handle) = crate::lock_recovering(handle_slot()).as_ref() {
        handle.paused.store(paused, Ordering::Release);
    }
}

/// The island pill for the always-listening Realtime session, with its pause state and effective output.
pub(super) fn listen_state() -> Value {
    json!({
        "kind": "listen",
        "continuous": true,
        "paused": USER_PAUSED.load(Ordering::Acquire),
        "screen_paused": screen_paused(),
        "style": style_name(super::guards::listen_style()),
        "cloud_audio": true,
        "output": output_label(),
        "from": OWNER,
    })
}

pub(crate) fn live_set_paused(app: &AppHandle, paused: bool) -> bool {
    pause_continuous(paused);
    if continuous_active() {
        let _ = app.emit_to("island", "notch://state", listen_state());
    }
    paused
}

pub(crate) fn live_set_screen_paused(app: &AppHandle, paused: bool) -> bool {
    set_screen_paused(paused);
    if continuous_active() {
        let _ = app.emit_to("island", "notch://state", listen_state());
    }
    paused
}

pub(crate) fn live_stop_now(app: &AppHandle) {
    interrupt_continuous();
    pause_continuous(true);
    let _ = app.emit_to("island", "notch://state", listen_state());
}

fn stop_handle() -> bool {
    let mut slot = crate::lock_recovering(handle_slot());
    if let Some(handle) = slot.as_ref() {
        handle.stop.store(true, Ordering::Release);
    }
    slot.take().is_some()
}

fn emit_idle(app: &AppHandle) {
    WAS_LIVE.store(false, Ordering::Release);
    let _ = app.emit_to("island", "notch://state", json!({ "kind": "idle", "from": OWNER }));
}

/// Keeps the hands-free session in step with Settings: Gemini Live needs a key, a model and Wake or Always listening; other brains and Hold stop it.
pub(crate) fn sync(app: &AppHandle) {
    let settings = crate::brain::load_settings(app);
    let realtime = settings.brain_kind == crate::brain::BrainKind::GeminiLive;
    let style = crate::listen::effective_style(settings.listen, crate::voice::wake::installed());
    set_listen_style(style);
    if !realtime || style == ListenStyle::Hold {
        let stopped = stop_handle();
        *crate::lock_recovering(failures()) = (0, None);
        crate::lock_recovering(key_cache()).invalidate();
        if stopped || WAS_LIVE.swap(false, Ordering::AcqRel) {
            emit_idle(app);
        }
        return;
    }
    if refresh_output(&settings).is_some() && continuous_active() {
        let speaking = crate::lock_recovering(handle_slot()).as_ref().is_some_and(|handle| handle.activity.speaking());
        if !speaking {
            let _ = app.emit_to("island", "notch://state", listen_state());
        }
    }
    let revision = settings_revision(app);
    if settings.live_model.trim().is_empty() {
        let stopped = stop_handle();
        *crate::lock_recovering(failures()) = (0, None);
        crate::lock_recovering(key_cache()).end_session();
        if stopped || WAS_LIVE.swap(false, Ordering::AcqRel) {
            emit_idle(app);
        }
        return;
    }
    let options = LiveOptions::from_settings(&settings);
    let running = {
        let slot = crate::lock_recovering(handle_slot());
        slot.as_ref().map(|handle| (handle.key.clone(), handle.model.clone(), handle.options.clone(), handle.style, handle.stop.load(Ordering::Acquire)))
    };
    let cache_current = crate::lock_recovering(key_cache()).is_current(revision, &settings.live_model);
    if let Some((key, model, running_options, running_style, stop)) = &running {
        if !stop && cache_current && &settings.live_model == model && &options == running_options && style == *running_style && crate::lock_recovering(key_cache()).key().as_deref() == Some(key.as_str()) {
            return;
        }
    }
    if running.is_none() {
        let (count, at) = *crate::lock_recovering(failures());
        if count > 0 && at.is_some_and(|at| at.elapsed() < backoff(count)) {
            let remaining = backoff(count).saturating_sub(at.unwrap_or_else(Instant::now).elapsed());
            WAS_LIVE.store(true, Ordering::Release);
            let _ = app.emit_to("island", "notch://state", reconnecting_status(remaining, &output_label()));
            return;
        }
    }
    // The protected key is read from DPAPI only when the settings revision/model changed, backoff ended or a new session starts.
    let mut key = crate::lock_recovering(key_cache()).get(revision, &settings.live_model, || crate::brain::google_key(app));
    let needed = running.as_ref().is_none_or(|(running_key, model, running_options, running_style, stop)| {
        key.as_deref() != Some(running_key.as_str()) || &settings.live_model != model || &options != running_options || *running_style != style || *stop
    });
    if needed && cache_current {
        crate::lock_recovering(key_cache()).end_session();
        key = crate::lock_recovering(key_cache()).get(revision, &settings.live_model, || crate::brain::google_key(app));
    }
    let desired = key.is_some();
    if running.is_some() {
        if !needed && desired {
            return;
        }
        let mut slot = crate::lock_recovering(handle_slot());
        if let Some(handle) = slot.as_ref() {
            handle.stop.store(true, Ordering::Release);
        }
        *slot = None;
    }
    if !desired {
        *crate::lock_recovering(failures()) = (0, None);
        if WAS_LIVE.swap(false, Ordering::AcqRel) {
            emit_idle(app);
        }
        return;
    }
    let (count, at) = *crate::lock_recovering(failures());
    if count > 0 && at.is_some_and(|at| at.elapsed() < backoff(count)) {
        let remaining = backoff(count).saturating_sub(at.unwrap_or_else(Instant::now).elapsed());
        WAS_LIVE.store(true, Ordering::Release);
        let _ = app.emit_to("island", "notch://state", reconnecting_status(remaining, &output_label()));
        return;
    }
    let Some(key) = key else { return };
    let stop = Arc::new(AtomicBool::new(false));
    let interrupt = Arc::new(AtomicBool::new(false));
    let ready = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(USER_PAUSED.load(Ordering::Acquire)));
    let activity = Arc::new(Activity::default());
    let (focus, _) = tokio::sync::broadcast::channel(8);
    let (note, _) = tokio::sync::broadcast::channel(8);
    let session = SESSION_ID.fetch_add(1, Ordering::AcqRel) + 1;
    *crate::lock_recovering(handle_slot()) = Some(Handle {
        key: key.clone(),
        model: settings.live_model.clone(),
        options: options.clone(),
        style,
        session,
        stop: stop.clone(),
        interrupt: interrupt.clone(),
        ready: ready.clone(),
        paused: paused.clone(),
        activity: activity.clone(),
        focus: focus.clone(),
        note: note.clone(),
    });
    WAS_LIVE.store(true, Ordering::Release);
    let app = app.clone();
    let model = settings.live_model;
    tauri::async_runtime::spawn(async move {
        let end = SessionEnd { session, ready: ready.clone(), app: Some(app.clone()) };
        let result = run_session(&app, key, model, options, style, activity, stop, interrupt, ready, paused, focus, note).await;
        if let Err(error) = &result {
            eprintln!("charlie live: {}", crate::brain::redact(error));
        }
        drop(end);
        if let Err(error) = result {
            eprintln!("charlie live: hands-free session stopped; retrying later");
            let count = {
                let mut state = crate::lock_recovering(failures());
                let count = (state.0 + 1).min(5);
                *state = (count, Some(Instant::now()));
                count
            };
            crate::lock_recovering(key_cache()).end_session();
            WAS_LIVE.store(true, Ordering::Release);
            let _ = app.emit_to("island", "notch://state", failure_status(&error, backoff(count), &output_label()));
        } else {
            *crate::lock_recovering(failures()) = (0, None);
        }
    });
}

/// Clears the session slot, readiness flag and overlays however its task ends, including a panic.
fn clear_session(session: u64, ready: &AtomicBool, app: Option<&AppHandle>) {
    ready.store(false, Ordering::Release);
    let mut slot = crate::lock_recovering(handle_slot());
    let current = slot.as_ref().map(|handle| handle.session);
    if current == Some(session) {
        slot.take();
    }
    drop(slot);
    if current.is_some() && current != Some(session) {
        return;
    }
    let Some(app) = app else { return };
    clear_graphics(Some(app));
    for (label, _) in crate::companion::overlay_rects() {
        let _ = app.emit_to(&label, "companion://live", serde_json::json!({ "active": false }));
    }
    let _ = app.emit_to("island", "notch://state", serde_json::json!({ "kind": "idle", "from": OWNER }));
    WAS_LIVE.store(false, Ordering::Release);
}

struct SessionEnd {
    session: u64,
    ready: Arc<AtomicBool>,
    app: Option<AppHandle>,
}

impl Drop for SessionEnd {
    fn drop(&mut self) {
        clear_session(self.session, &self.ready, self.app.as_ref());
    }
}

fn abort_tasks(tasks: &Arc<StdMutex<Vec<tokio::task::JoinHandle<()>>>>) {
    let handles: Vec<_> = std::mem::take(&mut *crate::lock_recovering(tasks));
    for handle in handles {
        handle.abort();
    }
}

#[derive(Default)]
pub(super) struct LiveTurnTiming {
    pub(super) request_at: Option<Instant>,
    pub(super) first_response_at: Option<Instant>,
    pub(super) first_action_at: Option<Instant>,
    pub(super) judge_ms: u64,
    pub(super) act_ms: u64,
    pub(super) verify_ms: u64,
    pub(super) calls: usize,
    pub(super) outcome: Option<crate::act::VerifyOutcome>,
    pub(super) asked_question: bool,
}

#[derive(Default)]
pub(super) struct SessionView {
    pub(super) jpeg: Option<Vec<u8>>,
    pub(super) items: Option<String>,
    pub(super) monitor: Option<Monitor>,
    pub(super) timing: LiveTurnTiming,
}

pub(super) async fn send_out(sink: &Sink, value: Value) -> Result<(), String> {
    let mut guard = sink.lock().await;
    guard.send(Message::Text(value.to_string().into())).await.map_err(|error| format!("Gemini Live broke off: {error}"))
}

enum ConnectionEnd {
    Stopped,
    Rotate(Option<String>),
}

struct Turn {
    id: u32,
    overlay: String,
    monitor: Monitor,
    said: Vec<crate::rewind::Said>,
    reply: String,
}

fn begin_turn(owner: &Arc<StdMutex<OwnerState>>) -> Turn {
    let (overlay, monitor) = crate::lock_recovering(owner).target();
    Turn { id: TURN_ID.fetch_add(1, Ordering::AcqRel), overlay, monitor, said: Vec::new(), reply: String::new() }
}

fn elapsed_between(from: Option<Instant>, to: Option<Instant>) -> Option<u64> {
    from.zip(to).map(|(from, to)| to.saturating_duration_since(from).as_millis().min(u128::from(u64::MAX)) as u64)
}

fn take_live_timing(view: &Arc<StdMutex<SessionView>>) -> crate::turns::TurnTiming {
    let timing = std::mem::take(&mut crate::lock_recovering(view).timing);
    crate::turns::TurnTiming {
        brain: crate::brain::BrainKind::GeminiLive,
        listen: super::guards::listen_style(),
        fast_lane: false,
        first_action_ms: elapsed_between(timing.request_at, timing.first_action_at),
        snapshot_ms: None,
        brain_ms: elapsed_between(timing.request_at, timing.first_response_at),
        judge_ms: (timing.calls > 0).then_some(timing.judge_ms),
        act_ms: (timing.calls > 0).then_some(timing.act_ms),
        verify_ms: (timing.calls > 0).then_some(timing.verify_ms),
        stop_ms: crate::turns::take_stop_ms(),
    }
}

fn note_response_started(view: &Arc<StdMutex<SessionView>>) {
    let mut state = crate::lock_recovering(view);
    let now = Instant::now();
    if state.timing.request_at.is_none() {
        state.timing.request_at = Some(now);
    }
    if state.timing.first_response_at.is_none() {
        state.timing.first_response_at = Some(now);
    }
}

/// Splits a spoken request into clear local commands for immediate execution while the user is still talking.
fn fast_spoken_steps(text: &str, settled: bool) -> Vec<Value> {
    let mut steps = Vec::new();
    for (raw, complete) in split_clauses(text, settled) {
        if !complete {
            continue;
        }
        let clause = strip_filler(raw.trim());
        if clause.is_empty() {
            continue;
        }
        let lower = clause.to_ascii_lowercase();
        let step = if let Some(rest) = verb_rest(clause, &lower, "open").or_else(|| verb_rest(clause, &lower, "launch")).or_else(|| verb_rest(clause, &lower, "start")) {
            let app = clean_label(rest);
            if app.is_empty() || app.chars().count() > 60 {
                None
            } else {
                Some(json!({ "action": "open", "app": app }))
            }
        } else if let Some(rest) = verb_rest(clause, &lower, "type") {
            let value = rest.trim().trim_end_matches(['.', '!']).trim();
            (!value.is_empty()).then(|| json!({ "action": "type", "text": value }))
        } else if let Some(rest) = verb_rest(clause, &lower, "double click") {
            let name = clean_label(rest);
            (!name.is_empty() && name.chars().count() <= 100).then(|| json!({ "action": "double_click", "name": name }))
        } else if let Some(rest) = verb_rest(clause, &lower, "right click") {
            let name = clean_label(rest);
            (!name.is_empty() && name.chars().count() <= 100).then(|| json!({ "action": "right_click", "name": name }))
        } else if let Some(rest) = verb_rest(clause, &lower, "click").or_else(|| verb_rest(clause, &lower, "tap")) {
            let name = clean_label(rest);
            let generic = matches!(name.to_ascii_lowercase().as_str(), "it" | "that" | "this" | "button" | "link" | "tab" | "field" | "icon" | "item" | "option" | "there" | "here");
            (!name.is_empty() && name.chars().count() <= 100 && !generic).then(|| json!({ "action": "click", "name": name }))
        } else if let Some(rest) = verb_rest(clause, &lower, "focus") {
            let window = clean_label(rest);
            (!window.is_empty() && window.chars().count() <= 100).then(|| json!({ "action": "focus", "window": window }))
        } else if let Some(rest) = verb_rest(clause, &lower, "scroll") {
            let direction = match rest.split_whitespace().next().unwrap_or("down").to_ascii_lowercase().as_str() {
                "up" => "up",
                "down" => "down",
                "left" => "left",
                "right" => "right",
                _ => continue,
            };
            Some(json!({ "action": "scroll", "direction": direction, "amount": 5 }))
        } else if let Some(rest) = verb_rest(clause, &lower, "press") {
            let mut keys = Vec::new();
            let mut valid = true;
            for token in rest.split(|c: char| c.is_whitespace() || c == '+' || c == ',') {
                let lower = token.to_ascii_lowercase();
                let key = match lower.as_str() {
                    "" => continue,
                    "control" | "ctrl" => "ctrl",
                    "shift" => "shift",
                    "alt" | "option" => "alt",
                    "win" | "windows" | "super" => "win",
                    "enter" | "return" => "enter",
                    "tab" => "tab",
                    "escape" | "esc" => "escape",
                    "backspace" => "backspace",
                    "delete" | "del" => "delete",
                    "space" => "space",
                    "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown" => token,
                    other if other.len() == 1 && other.chars().all(|c| c.is_ascii_alphanumeric()) => other,
                    other if other.starts_with('f') && other[1..].chars().all(|c| c.is_ascii_digit()) && other.len() <= 3 => other,
                    _ => {
                        valid = false;
                        break;
                    }
                };
                keys.push(key.to_string());
            }
            (valid && !keys.is_empty()).then(|| json!({ "action": "key", "keys": keys }))
        } else {
            let shortcut = match lower.as_str() {
                "save" | "save it" => Some(vec!["ctrl", "s"]),
                "copy" | "copy that" => Some(vec!["ctrl", "c"]),
                "paste" | "paste it" => Some(vec!["ctrl", "v"]),
                "cut" | "cut that" => Some(vec!["ctrl", "x"]),
                "undo" | "undo that" => Some(vec!["ctrl", "z"]),
                "redo" => Some(vec!["ctrl", "y"]),
                "select all" => Some(vec!["ctrl", "a"]),
                "select everything" => Some(vec!["ctrl", "a"]),
                _ => None,
            };
            shortcut.map(|keys| json!({ "action": "key", "keys": keys }))
        };
        if let Some(value) = step {
            if serde_json::from_value::<crate::act::Step>(value.clone()).is_ok() && !steps.contains(&value) {
                steps.push(value);
            }
        }
    }
    steps
}

fn split_clauses(text: &str, settled: bool) -> Vec<(&str, bool)> {
    let mut clauses = Vec::new();
    let mut rest = text;
    loop {
        let lower = rest.to_ascii_lowercase();
        let sep = [" then ", " and then ", " and ", ", then ", ";"]
            .iter()
            .filter_map(|needle| lower.find(needle).map(|at| (at, needle.len())))
            .min_by_key(|(at, _)| *at);
        let Some((at, len)) = sep else {
            clauses.push((rest, settled));
            break;
        };
        clauses.push((&rest[..at], true));
        rest = &rest[at + len..];
    }
    clauses
}

fn verb_rest<'a>(clause: &'a str, lower: &str, verb: &str) -> Option<&'a str> {
    if !lower.starts_with(verb) {
        return None;
    }
    let after = clause.get(verb.len()..)?;
    after.chars().next().is_some_and(char::is_whitespace).then(|| after.trim())
}

fn strip_filler(mut text: &str) -> &str {
    loop {
        let lower = text.to_ascii_lowercase();
        let before = text;
        for prefix in ["hey charlie", "hi charlie", "charlie", "please", "can you", "could you", "would you", "will you", "go ahead and", "now"] {
            if lower.starts_with(prefix) {
                let rest = &text[prefix.len()..];
                if rest.chars().next().is_some_and(|c| c.is_whitespace() || matches!(c, ',' | ';')) {
                    text = rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';'));
                    break;
                }
            }
        }
        if text == before {
            return text;
        }
    }
}

fn clean_label(raw: &str) -> String {
    let mut text = raw.trim().trim_matches(|c| c == '"' || c == '\'').trim_end_matches(['.', '!', '?', ',']).trim().to_string();
    loop {
        let before = text.clone();
        let lower = text.to_ascii_lowercase();
        for suffix in [" for me", " please", " now"] {
            if lower.ends_with(suffix) && text.len() > suffix.len() {
                text = text[..text.len() - suffix.len()].trim().to_string();
                break;
            }
        }
        for prefix in ["on the ", "at the ", "to the ", "in the ", "inside the ", "inside ", "on ", "at ", "to ", "in ", "the ", "a ", "an "] {
            if text.to_ascii_lowercase().starts_with(prefix) && text.len() > prefix.len() {
                text = text[prefix.len()..].trim().to_string();
                break;
            }
        }
        for suffix in [" button", " link", " tab", " field", " app", " application", " window"] {
            if text.to_ascii_lowercase().ends_with(suffix) && text.len() > suffix.len() {
                text = text[..text.len() - suffix.len()].trim().to_string();
                break;
            }
        }
        if text == before {
            return text;
        }
    }
}

/// True when the spoken request asks Charlie to do something on the PC; commands stay silent unless the user asked a question.
fn is_command_like(text: &str) -> bool {
    let stripped = strip_filler(text.trim());
    let lower = stripped.to_ascii_lowercase();
    let first = lower.split_whitespace().next().unwrap_or("");
    matches!(
        first,
        "open" | "launch"
            | "start"
            | "click"
            | "double"
            | "right"
            | "tap"
            | "press"
            | "type"
            | "write"
            | "scroll"
            | "focus"
            | "close"
            | "minimize"
            | "maximize"
            | "drag"
            | "select"
            | "copy"
            | "paste"
            | "save"
            | "run"
            | "send"
            | "delete"
            | "switch"
            | "go"
            | "turn"
            | "put"
            | "make"
            | "set"
            | "search"
            | "play"
            | "pause"
            | "stop"
            | "characters"
    ) || lower.contains(" and write ")
        || lower.contains(" and type ")
}

/// Merges partial transcript chunks so local stop/go-on phrases are spotted while the user is still speaking.
fn append_partial(partial: &mut String, chunk: &str) {
    early::append_chunk(partial, chunk);
}

fn finish_turn(app: &AppHandle, turn: Turn, view: &Arc<StdMutex<SessionView>>) {
    crate::turns::log_turn(&take_live_timing(view));
    let reply = turn.reply.trim().to_string();
    if reply.is_empty() {
        return;
    }
    let asked = "Hands-free request".to_string();
    crate::memory::remember_chat(&asked, &reply);
    let at_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    crate::rewind::remember(app, crate::rewind::Answer { at_ms, overlay: turn.overlay, ask: asked, lines: turn.said });
}

/// Overlay payload for one hands-free line: voiced lines are already heard in Gemini's voice, and marks/scenes ride with their sentence.
fn line_payload(turn: u32, line: &Line, draw: Option<Value>, scene: Vec<Value>) -> Value {
    serde_json::json!({
        "turn": turn,
        "say": &line.say,
        "draw": draw,
        "scene": scene,
        "next": &line.next,
        "voiced": true,
        "hands_free": true,
    })
}

/// Emits one typed line to the overlay and returns the placed draw ops for Rewind.
pub(super) fn emit_line(app: &AppHandle, overlay: &str, monitor: Monitor, turn: u32, index: &mut u32, line: &Line) -> Vec<RawDrawOp> {
    let mut draw_ops = line.draw.clone();
    let raw = draw_ops.clone();
    place_on_items(&mut draw_ops, monitor, crate::act::item_rect);
    let group = format!("live-{turn}-{}", *index);
    *index += 1;
    let draw = crate::brain::draw_payload(draw_ops.clone(), &group);
    if let Some(payload) = &draw {
        crate::draw::follow::remember(&group, &raw, monitor, payload);
    }
    let scene: Vec<Value> = line.scene.iter().enumerate().map(|(i, item)| build_draw3d_payload(item, &format!("{group}-3d-{i}"))).collect();
    if !line.say.is_empty() || draw.is_some() || !scene.is_empty() {
        let _ = app.emit_to(overlay, "companion://say", line_payload(turn, line, draw, scene));
    }
    draw_ops
}

async fn run_session(
    app: &AppHandle,
    key: String,
    model: String,
    options: LiveOptions,
    style: ListenStyle,
    activity: Arc<Activity>,
    stop: Arc<AtomicBool>,
    interrupt: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    focus_tx: tokio::sync::broadcast::Sender<FocusRequest>,
    note_tx: tokio::sync::broadcast::Sender<String>,
) -> Result<(), String> {
    let mut resumption: Option<String> = None;
    let ledger = Arc::new(StdMutex::new(ToolLedger::default()));
    let view = Arc::new(StdMutex::new(SessionView::default()));
    let owner = Arc::new(StdMutex::new(OwnerState::default()));
    let share = ScreenShare::from_setting(&options.screen);
    loop {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let wake_detector = match style {
            ListenStyle::Wake => Some(WakeDetector::load().map_err(|error| {
                log_live("wake_unavailable", "load");
                format!("Wake word detector unavailable: {error}")
            })?),
            _ => None,
        };
        let wake_gate = Arc::new(StdMutex::new(WakeGate::new()));
        let warm = open_warm(&key, &model, resumption.clone(), true, &options).await?;
        let Warm { ws, speaker, .. } = warm;
        let queue = speaker.queue.clone();
        let (mic_tx, mut mic_rx) = mpsc::unbounded_channel::<Vec<i16>>();
        let mic = crate::companion::mic::start_continuous(mic_tx, paused.clone())?;
        let (sink, mut stream) = ws.split();
        let sink: Sink = Arc::new(Mutex::new(sink));
        let (kind, tail) = current_output();
        let output_gate = Arc::new(StdMutex::new(EchoGate::new(kind, tail, crate::echo::echo_cancellation_running())));

        let initial_monitor = crate::lock_recovering(&owner).screen_monitor().or_else(crate::platform::monitors::active_monitor_rect).unwrap_or((0, 0, 1920, 1080));
        let mut gate = crate::frame_gate::FrameGate::new(crate::behavior::frame_threshold());
        let initial = tauri::async_runtime::spawn_blocking(move || capture_live(initial_monitor, crate::act::Focus::default())).await;
        if let Ok(capture) = initial {
            {
                let mut latest = crate::lock_recovering(&view);
                latest.jpeg = capture.jpeg.clone();
                latest.items = capture.items.clone();
                latest.monitor = Some(initial_monitor);
            }
            let bytes = capture.jpeg.as_ref().map_or(0, Vec::len);
            if share.sends(false) {
                let step = gate.observe(crate::frame_gate::GateMode::Live, capture.pixels.as_ref(), capture.screen.as_ref(), true, bytes);
                if step.send_image {
                    if let Some(jpeg) = &capture.jpeg {
                        let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                        let _ = send_out(&sink, json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } })).await;
                    }
                }
            }
        }

        ready.store(true, Ordering::Release);
        for (label, _) in crate::companion::overlay_rects() {
            let _ = app.emit_to(&label, "companion://live", json!({ "active": true }));
        }
        let _ = app.emit_to("island", "notch://state", listen_state());
        eprintln!("charlie live: hands-free listening");

        let cancel = Arc::new(AtomicBool::new(false));
        let tool_epoch = Arc::new(AtomicU64::new(0));
        let tasks: Arc<StdMutex<Vec<tokio::task::JoinHandle<()>>>> = Arc::new(StdMutex::new(Vec::new()));
        let turn_active = Arc::new(AtomicBool::new(false));

        let audio_sink = sink.clone();
        let audio_stop = stop.clone();
        let audio_queue = queue.clone();
        let audio_gate = output_gate.clone();
        let audio_wake_gate = wake_gate.clone();
        let audio = tokio::spawn(async move {
            let mut wake_detector = wake_detector;
            let mut wake_ring: Vec<f32> = Vec::new();
            let mut last_wake_check = Instant::now().checked_sub(Duration::from_millis(WAKE_CHECK_INTERVAL_MS)).unwrap_or_else(Instant::now);
            let mut wake_error_logged = false;
            // Speakers leak Charlie's voice back into the microphone. The gate keeps uploads closed from the first
            // model audio until turnComplete, a drained queue and the echo tail; earphones may stay open for barge-in.
            while let Some(chunk) = mic_rx.recv().await {
                if audio_stop.load(Ordering::Acquire) {
                    break;
                }
                let allowed = match style {
                    ListenStyle::Wake => {
                        let open = crate::lock_recovering(&audio_wake_gate).allows_audio();
                        if open {
                            true
                        } else if let Some(detector) = wake_detector.as_mut() {
                            match feed_wake(&mut wake_ring, &chunk, detector, &mut last_wake_check, Instant::now()) {
                                Ok(true) => {
                                    crate::lock_recovering(&audio_wake_gate).on_wake();
                                    wake_ring.clear();
                                    true
                                }
                                Ok(false) => false,
                                Err(error) => {
                                    if !wake_error_logged {
                                        wake_error_logged = true;
                                        eprintln!("charlie live wake: {error}");
                                        log_live("wake_failed", "inference");
                                    }
                                    false
                                }
                            }
                        } else {
                            false
                        }
                    }
                    ListenStyle::Always => super::guards::mic_chunk_allowed(style, true),
                    ListenStyle::Hold => false,
                };
                if !allowed {
                    continue;
                }
                let now = Instant::now();
                let (kind, tail) = current_output();
                let queue_len = crate::lock_recovering(&audio_queue).len();
                let open = {
                    let mut gate = crate::lock_recovering(&audio_gate);
                    gate.set_output(kind, tail, crate::echo::echo_cancellation_running());
                    gate.check(now, queue_len)
                };
                if !open {
                    continue;
                }
                let bytes: Vec<u8> = chunk.iter().flat_map(|sample| sample.to_le_bytes()).collect();
                let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
                if send_out(&audio_sink, json!({ "realtimeInput": { "audio": { "mimeType": "audio/pcm;rate=16000", "data": data } } })).await.is_err() {
                    break;
                }
            }
        });
        let screen = tokio::spawn(screen_loop(sink.clone(), stop.clone(), focus_tx.subscribe(), view.clone(), owner.clone(), gate, activity.clone(), share));
        let mut note_rx = note_tx.subscribe();
        let note_sink = sink.clone();
        let note_stop = stop.clone();
        let notes = tokio::spawn(async move {
            loop {
                match note_rx.recv().await {
                    Ok(text) => {
                        if note_stop.load(Ordering::Acquire) {
                            break;
                        }
                        if send_out(&note_sink, json!({ "realtimeInput": { "text": text } })).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        let outcome = receive_loop(
            app,
            &sink,
            &mut stream,
            &queue,
            stop.clone(),
            interrupt.clone(),
            ledger.clone(),
            view.clone(),
            owner.clone(),
            cancel.clone(),
            tool_epoch.clone(),
            tasks.clone(),
            turn_active.clone(),
            &options,
            activity.clone(),
            output_gate.clone(),
            wake_gate.clone(),
        )
        .await;

        screen.abort();
        notes.abort();
        cancel.store(true, Ordering::Release);
        tool_epoch.fetch_add(1, Ordering::AcqRel);
        abort_tasks(&tasks);
        crate::lock_recovering(&ledger).clear_pending();
        mic.stop();
        activity.set_speaking(false);
        crate::lock_recovering(&output_gate).interrupt();
        let _ = audio.await;
        drop(speaker);
        crate::lock_recovering(&owner).release();
        turn_active.store(false, Ordering::Release);
        ready.store(false, Ordering::Release);

        match outcome {
            Ok(ConnectionEnd::Stopped) => return Ok(()),
            Ok(ConnectionEnd::Rotate(next)) => {
                resumption = next;
                continue;
            }
            Err(error) => return Err(error),
        }
    }
}

/// Buffers the last two seconds of mic audio and checks the wake word at the configured interval.
fn feed_wake(ring: &mut Vec<f32>, chunk: &[i16], detector: &mut WakeDetector, last_check: &mut Instant, now: Instant) -> Result<bool, String> {
    ring.extend(chunk.iter().map(|sample| f32::from(*sample) / 32768.0));
    if ring.len() > WAKE_RING_SAMPLES {
        let excess = ring.len() - WAKE_RING_SAMPLES;
        ring.drain(..excess);
    }
    if now.duration_since(*last_check) < Duration::from_millis(WAKE_CHECK_INTERVAL_MS) || ring.len() < 1_600 {
        return Ok(false);
    }
    *last_check = now;
    detector.is_triggered(ring)
}

#[allow(clippy::too_many_arguments)]
async fn receive_loop(
    app: &AppHandle,
    sink: &Sink,
    stream: &mut futures_util::stream::SplitStream<Ws>,
    queue: &Arc<StdMutex<playback::Queue>>,
    stop: Arc<AtomicBool>,
    interrupt: Arc<AtomicBool>,
    ledger: Arc<StdMutex<ToolLedger>>,
    view: Arc<StdMutex<SessionView>>,
    owner: Arc<StdMutex<OwnerState>>,
    cancel: Arc<AtomicBool>,
    tool_epoch: Arc<AtomicU64>,
    tasks: Arc<StdMutex<Vec<tokio::task::JoinHandle<()>>>>,
    turn_active: Arc<AtomicBool>,
    options: &LiveOptions,
    activity: Arc<Activity>,
    output_gate: Arc<StdMutex<EchoGate>>,
    wake_gate: Arc<StdMutex<WakeGate>>,
) -> Result<ConnectionEnd, String> {
    let mut held: Held = Held::new();
    let mut transcript = String::new();
    let mut user_text = String::new();
    let mut partial = String::new();
    let mut ticked = false;
    let mut sentence_at = 0u64;
    let mut response_open = false;
    let mut speaking = false;
    let mut turn: Option<Turn> = None;
    let mut index = 0u32;
    let mut resumption: Option<String> = None;
    let mut handled_command: Option<VoiceCommand> = None;
    let stream_done: Arc<StdMutex<Vec<Value>>> = Arc::new(StdMutex::new(Vec::new()));
    let mut allow_speech = false;
    let mut stream_changed_at: Option<Instant> = None;
    loop {
        if stop.load(Ordering::Acquire) {
            stop_speaking(queue, &mut held);
            activity.set_speaking(false);
            crate::lock_recovering(&output_gate).interrupt();
            return Ok(ConnectionEnd::Stopped);
        }
        if interrupt.swap(false, Ordering::AcqRel) {
            crate::turns::note_stop_requested();
            reset_live_turn(app, queue, &mut held, &mut transcript, &mut response_open, &mut speaking, &activity, &output_gate, &owner, &tool_epoch, &tasks, &ledger, &turn_active, &mut turn, &view, &wake_gate, true);
            handled_command = None;
            ticked = false;
            user_text.clear();
            partial.clear();
            allow_speech = false;
            stream_changed_at = None;
            crate::lock_recovering(&stream_done).clear();
        }
        // Run clear spoken steps instantly while the user keeps talking: no network round trip.
        if !user_text.trim().is_empty() && crate::listen::parse_voice_command(&user_text).is_none() {
            let settled = stream_changed_at.is_none_or(|at| at.elapsed() >= Duration::from_millis(280));
            let steps = fast_spoken_steps(&user_text, settled);
            let new_steps = {
                let mut done = crate::lock_recovering(&stream_done);
                if steps.len() > done.len() && steps[..done.len()] == done[..] {
                    let fresh: Vec<Value> = steps[done.len()..].to_vec();
                    done.extend(fresh.iter().cloned());
                    Some(fresh)
                } else {
                    None
                }
            };
            if let Some(new_steps) = new_steps {
                let (overlay, monitor) = crate::lock_recovering(&owner).target_for_tool(false);
                let status = crate::companion::status_reporter(app.clone(), OWNER, Some(overlay), Some(monitor));
                let generation = crate::companion::current_generation();
                let hands = crate::act::Hands { monitor, generation, status };
                let task_stop = stop.clone();
                let task_cancel = cancel.clone();
                let task_epoch = tool_epoch.clone();
                let task_activity = activity.clone();
                let epoch = tool_epoch.load(Ordering::Acquire);
                let handle = tokio::spawn(async move {
                    let _acting = task_activity.start_acting();
                    let flag = task_stop.clone();
                    let cancel_flag = task_cancel.clone();
                    let epoch_flag = task_epoch.clone();
                    let live = move || {
                        !flag.load(Ordering::Acquire)
                            && !cancel_flag.load(Ordering::Acquire)
                            && epoch_flag.load(Ordering::Acquire) == epoch
                            && crate::companion::current_generation() == generation
                    };
                    let _ = crate::act::call(&Value::Array(new_steps), live, &hands).await;
                });
                crate::lock_recovering(&tasks).push(handle);
            }
        }
        let played = crate::lock_recovering(queue).played;
        let mut released = Vec::new();
        release(&mut held, played, &mut |line| released.push(line));
        for line in released {
            let Some(current) = turn.as_mut() else { continue };
            let overlay = current.overlay.clone();
            let monitor = current.monitor;
            let id = current.id;
            let draw = emit_line(app, &overlay, monitor, id, &mut index, &line);
            if !line.say.is_empty() {
                let _ = app.emit_to("island", "notch://state", json!({ "kind": "speak", "caption": line.say, "output": output_label(), "from": OWNER }));
                if !current.reply.is_empty() {
                    current.reply.push(' ');
                }
                current.reply.push_str(&line.say);
            }
            current.said.push(crate::rewind::Said { say: line.say.clone(), draw });
        }
        let drained = crate::lock_recovering(queue).len() == 0;
        if speaking && !response_open && held.is_empty() && drained {
            speaking = false;
            activity.set_speaking(false);
            if let Some(done) = turn.take() {
                finish_turn(app, done, &view);
            }
            ticked = false;
            user_text.clear();
            partial.clear();
            allow_speech = false;
            stream_changed_at = None;
            crate::lock_recovering(&stream_done).clear();
            crate::lock_recovering(&owner).release();
            turn_active.store(false, Ordering::Release);
            let _ = app.emit_to("island", "notch://state", listen_state());
        }

        let read = tokio::time::timeout(TICK, stream.next()).await;
        let message = match read {
            Err(_) => continue,
            Ok(None) => return Err("Gemini Live closed the connection.".into()),
            Ok(Some(Err(error))) => return Err(format!("Gemini Live broke off: {error}")),
            Ok(Some(Ok(message))) => message,
        };
        let Some(frame) = frame_of(message)? else { continue };
        let update = &frame["sessionResumptionUpdate"];
        if let Some(handle) = update["newHandle"].as_str().or_else(|| frame["session_resumption_update"]["new_handle"].as_str()).filter(|handle| !handle.is_empty()) {
            resumption = Some(handle.to_string());
        }
        if frame.get("goAway").is_some() || frame.get("go_away").is_some() {
            return Ok(ConnectionEnd::Rotate(resumption));
        }
        if let Some(error) = frame.get("error") {
            let status = error["status"].as_str().or_else(|| error["message"].as_str()).unwrap_or("unknown error");
            return Err(format!("Gemini Live error: {}", crate::brain::redact(status)));
        }
        if let Some(calls) = frame["toolCall"]["functionCalls"].as_array() {
            note_response_started(&view);
            tools::handle_tool_calls(app, sink, calls, &ledger, queue, &view, &owner, &stop, &cancel, &tool_epoch, &tasks, &turn_active, options, &activity, &stream_done).await;
        }
        let content = &frame["serverContent"];
        if content.is_null() {
            continue;
        }
        if let Some(text) = content["inputTranscription"]["text"].as_str() {
            if !text.trim().is_empty() {
                append_partial(&mut partial, text);
                early::append_chunk(&mut user_text, text);
                allow_speech = !is_command_like(&user_text) || crate::tts_text::asked_question(&user_text);
                stream_changed_at = Some(Instant::now());
            }
            if let Some(command) = crate::listen::parse_voice_command(&partial) {
                match command {
                    VoiceCommand::Stop if handled_command != Some(VoiceCommand::Stop) => {
                        handled_command = Some(VoiceCommand::Stop);
                        crate::turns::note_stop_requested();
                        reset_live_turn(app, queue, &mut held, &mut transcript, &mut response_open, &mut speaking, &activity, &output_gate, &owner, &tool_epoch, &tasks, &ledger, &turn_active, &mut turn, &view, &wake_gate, true);
                        ticked = false;
                        user_text.clear();
                        partial.clear();
                        allow_speech = false;
                        stream_changed_at = None;
                        crate::lock_recovering(&stream_done).clear();
                    }
                    VoiceCommand::GoOn if handled_command != Some(VoiceCommand::GoOn) => {
                        handled_command = Some(VoiceCommand::GoOn);
                        crate::companion::resume_pending(app);
                        partial.clear();
                    }
                    _ => {}
                }
            } else if !text.trim().is_empty() {
                handled_command = None;
                let mut state = crate::lock_recovering(&view);
                if state.timing.request_at.is_none() {
                    state.timing.request_at = Some(Instant::now());
                }
                if crate::tts_text::asked_question(&user_text) {
                    state.timing.asked_question = true;
                }
            }
        }
        let model_activity = content["modelTurn"].is_object() || content["outputTranscription"].is_object();
        if model_activity && allow_speech {
            note_response_started(&view);
            response_open = true;
            speaking = true;
            activity.set_speaking(true);
            if turn.is_none() {
                turn = Some(begin_turn(&owner));
                turn_active.store(true, Ordering::Release);
            }
            if let Some(parts) = content["modelTurn"]["parts"].as_array() {
                for part in parts {
                    if let Some(data) = part["inlineData"]["data"].as_str() {
                        let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap_or_default();
                        if !bytes.is_empty() {
                            crate::lock_recovering(&output_gate).model_audio(Instant::now());
                            crate::lock_recovering(queue).push_pcm(&bytes);
                        }
                    }
                }
            }
            if let Some(text) = content["outputTranscription"]["text"].as_str() {
                if turn.is_none() {
                    note_response_started(&view);
                    turn = Some(begin_turn(&owner));
                    turn_active.store(true, Ordering::Release);
                }
                let (played_now, pushed_now) = {
                    let q = crate::lock_recovering(queue);
                    (q.played, q.pushed)
                };
                if transcript.trim().is_empty() {
                    sentence_at = played_now.max(pushed_now.saturating_sub(playback::RATE as u64 / 2));
                }
                transcript.push_str(text);
                for say in take_sentences(&mut transcript) {
                    let mark = sentence_at;
                    held.push_back((mark, Line { say, draw: Vec::new(), act: Vec::new(), scene: Vec::new(), next: Vec::new() }));
                    sentence_at = crate::lock_recovering(queue).pushed;
                }
            }
        }
        if content["interrupted"] == true {
            reset_live_turn(app, queue, &mut held, &mut transcript, &mut response_open, &mut speaking, &activity, &output_gate, &owner, &tool_epoch, &tasks, &ledger, &turn_active, &mut turn, &view, &wake_gate, false);
            handled_command = None;
            ticked = false;
            user_text.clear();
            partial.clear();
            allow_speech = false;
            stream_changed_at = None;
            crate::lock_recovering(&stream_done).clear();
        }
        if content["turnComplete"] == true {
            crate::lock_recovering(&output_gate).turn_complete();
            crate::lock_recovering(&wake_gate).end_turn();
            handled_command = None;
            response_open = false;
            user_text.clear();
            partial.clear();
            allow_speech = false;
            stream_changed_at = None;
            crate::lock_recovering(&stream_done).clear();
            let rest = transcript.trim().to_string();
            transcript.clear();
            if !rest.is_empty() {
                held.push_back((sentence_at, Line { say: rest, draw: Vec::new(), act: Vec::new(), scene: Vec::new(), next: Vec::new() }));
            }
            if !speaking {
                crate::lock_recovering(&owner).release();
                turn_active.store(false, Ordering::Release);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn reset_live_turn(
    app: &AppHandle,
    queue: &Arc<StdMutex<playback::Queue>>,
    held: &mut Held,
    transcript: &mut String,
    response_open: &mut bool,
    speaking: &mut bool,
    activity: &Activity,
    output_gate: &Arc<StdMutex<EchoGate>>,
    owner: &Arc<StdMutex<OwnerState>>,
    tool_epoch: &Arc<AtomicU64>,
    tasks: &Arc<StdMutex<Vec<tokio::task::JoinHandle<()>>>>,
    ledger: &Arc<StdMutex<ToolLedger>>,
    turn_active: &Arc<AtomicBool>,
    turn: &mut Option<Turn>,
    view: &Arc<StdMutex<SessionView>>,
    wake_gate: &Arc<StdMutex<WakeGate>>,
    clear_resume: bool,
) {
    crate::turns::note_stop_halted();
    stop_speaking(queue, held);
    clear_graphics(Some(app));
    crate::companion::cancel_generation();
    if clear_resume {
        crate::act::clear_resume();
    }
    tool_epoch.fetch_add(1, Ordering::AcqRel);
    abort_tasks(tasks);
    crate::lock_recovering(ledger).clear_pending();
    transcript.clear();
    *response_open = false;
    if let Some(done) = turn.take() {
        finish_turn(app, done, view);
    } else {
        crate::lock_recovering(view).timing = LiveTurnTiming::default();
        let _ = crate::turns::take_stop_ms();
    }
    *speaking = false;
    activity.set_speaking(false);
    crate::lock_recovering(output_gate).interrupt();
    crate::lock_recovering(owner).interrupt();
    turn_active.store(false, Ordering::Release);
    crate::lock_recovering(wake_gate).end_turn();
    let _ = app.emit_to("island", "notch://state", listen_state());
}

#[cfg(test)]
#[path = "continuous_tests.rs"]
mod tests;

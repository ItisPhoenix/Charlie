//! Hands-free Realtime: one persistent Gemini Live session listens continuously through server voice-activity detection, streams changed screen frames, and runs tool calls while the user keeps talking.

use super::*;
use super::guards::{connecting_status, failure_status, is_correction, log_live, reconnecting_status, set_listen_style, set_screen_paused, screen_paused, style_name, Activity, BargeInDetector, BargeInStats, EchoGate, LiveKeyCache, PendingBarge, PreRoll, ScreenShare, StopEar, StopMute, BARGE_IN_SERVER_WAIT};
use super::early_lane::{fast_spoken_clauses, filter_known_targets, stream_dispatch_reason, strip_filler, StreamDispatch};
use super::screen::{capture_live, fresh_picture, request_screen, screen_loop, user_asks, FocusRequest, OwnerState};
use super::{cut_off, speech};
use crate::brain::{BrainSettings, Line};
use crate::draw::draw_ops::RawDrawOp;
use crate::listen::{ListenStyle, VoiceCommand, WakeGate};
use crate::platform::audio_output::{self, OutputKind, OutputTracker};
use crate::voice::wake::{WakeDetector, WAKE_CHECK_INTERVAL_MS, WAKE_RING_SAMPLES};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64};
use std::sync::Arc;
use tauri::{Emitter, Listener};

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
    hush: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    activity: Arc<Activity>,
    focus: tokio::sync::broadcast::Sender<FocusRequest>,
    note: tokio::sync::broadcast::Sender<String>,
    wake_gate: Arc<StdMutex<WakeGate>>,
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

#[derive(Default)]
struct FailureState {
    count: u32,
    at: Option<Instant>,
    config: Option<(u64, String, LiveOptions, ListenStyle)>,
    /// Set when Google refused for quota: retrying every few seconds cannot help and may count against the limit.
    quota_wait: Option<Duration>,
    last_error: Option<String>,
}

/// After this many consecutive failed connects, keep retrying with backoff but keep showing the error caption.
const STICKY_ERROR_AFTER: u32 = 3;

/// Wait after a first quota refusal: a per-minute limit has cleared by then.
const QUOTA_WAIT: Duration = Duration::from_secs(60);
/// Wait when Google refuses again straight after that: the limit is a longer one.
const QUOTA_LONG_WAIT: Duration = Duration::from_secs(10 * 60);
/// Debounce window for capability status updates before sending the new block.
const STATUS_DEBOUNCE: Duration = Duration::from_secs(1);

/// Pure: whether a Live failure is Google's quota refusal.
pub(super) fn is_quota_error(error: &str) -> bool {
    error.to_ascii_lowercase().contains("exceeded your current quota")
}

impl FailureState {
    /// How long to wait after a quota refusal of a session that lasted `lived`.
    fn next_quota_wait(&self, lived: Duration) -> Duration {
        if self.quota_wait.is_some() && lived < QUOTA_WAIT { QUOTA_LONG_WAIT } else { QUOTA_WAIT }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn backoff_remaining(&mut self, config: &(u64, String, LiveOptions, ListenStyle)) -> Option<Duration> {
        if self.count == 0 {
            return None;
        }
        // Changing key/settings, model, live options, or listen style retries right away.
        if self.config.as_ref() != Some(config) {
            self.reset();
            return None;
        }
        let at = self.at?;
        let wait = self.quota_wait.unwrap_or_else(|| backoff(self.count));
        (at.elapsed() < wait).then(|| wait.saturating_sub(at.elapsed()))
    }

    fn record(&mut self, config: (u64, String, LiveOptions, ListenStyle), quota_wait: Option<Duration>, error: String) -> u32 {
        let count = (self.count + 1).min(5);
        *self = Self { count, at: Some(Instant::now()), config: Some(config), quota_wait, last_error: Some(error) };
        count
    }

    fn sticky_error(&self) -> Option<&str> {
        (self.count >= STICKY_ERROR_AFTER).then_some(self.last_error.as_deref()).flatten()
    }
}

static HANDLE: OnceLock<StdMutex<Option<Handle>>> = OnceLock::new();
static LIVE_OUT: StdMutex<Option<(u64, tokio::sync::mpsc::Sender<Value>)>> = StdMutex::new(None);
static LIVE_QUEUE: StdMutex<Option<(u64, Arc<StdMutex<playback::Queue>>)>> = StdMutex::new(None);
static SESSION_ID: AtomicU64 = AtomicU64::new(1);
pub(super) static TURN_ID: AtomicU32 = AtomicU32::new(1);
static USER_PAUSED: AtomicBool = AtomicBool::new(false);
static FAILURES: OnceLock<StdMutex<FailureState>> = OnceLock::new();
static OUTPUT: OnceLock<StdMutex<LiveOutput>> = OnceLock::new();
static KEY_CACHE: OnceLock<StdMutex<LiveKeyCache>> = OnceLock::new();
static SEEN_FILES: OnceLock<StdMutex<Option<SettingsFiles>>> = OnceLock::new();
static WAS_LIVE: AtomicBool = AtomicBool::new(false);

fn handle_slot() -> &'static StdMutex<Option<Handle>> {
    HANDLE.get_or_init(|| StdMutex::new(None))
}

fn failures() -> &'static StdMutex<FailureState> {
    FAILURES.get_or_init(|| StdMutex::new(FailureState::default()))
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

pub(super) fn current_output() -> (OutputKind, u32) {
    let out = crate::lock_recovering(output_slot());
    (out.kind, out.echo_tail_ms)
}

fn output_label() -> String {
    current_output().0.label().to_string()
}

pub(super) fn backoff(count: u32) -> Duration {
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

/// Charlie speaks now or has a screen job.
pub(crate) fn at_work() -> bool {
    let is_speaking = crate::lock_recovering(&LIVE_QUEUE).as_ref().is_some_and(|(_, queue)| crate::lock_recovering(queue).len() > 0);
    is_speaking || worker::has_job()
}

/// False while connecting, backing off or after a failure, so companion_ask can use the backup brain.
pub(crate) fn live_ready() -> bool {
    continuous_active()
}

/// Points the next hands-free reply at this overlay and refreshes its screen context at once (hold-to-talk in Realtime).
pub(crate) fn focus_continuous(owner: &str, monitor: Monitor, focus: crate::act::Focus) {
    if let Some(handle) = crate::lock_recovering(handle_slot()).as_ref() {
        let _ = handle.focus.send(FocusRequest { owner: owner.to_string(), monitor, focus });
        crate::lock_recovering(&handle.wake_gate).on_wake(Instant::now());
        user_asks();
    }
    // A receiver exists only while connected; a focus that arrives between reconnects is simply dropped.
}

/// Stops only Charlie's spoken reply in hands-free mode without cancelling running work or muting.
pub(crate) fn hush_continuous() {
    if let Some((_, queue)) = crate::lock_recovering(&LIVE_QUEUE).as_ref() {
        crate::lock_recovering(queue).clear();
    }
    if let Some(handle) = crate::lock_recovering(handle_slot()).as_ref() {
        handle.hush.store(true, Ordering::Release);
    }
}

/// Stops the current spoken reply and any acting run; the ears stay open for the next request.
pub(crate) fn interrupt_continuous(source: &'static str) {
    crate::turns::note_stop_requested();
    if let Some((_, queue)) = crate::lock_recovering(&LIVE_QUEUE).as_ref() {
        crate::lock_recovering(queue).clear();
    }
    if let Some(handle) = crate::lock_recovering(handle_slot()).as_ref() {
        handle.interrupt.store(true, Ordering::Release);
        log_live("interrupt", source);
    }
    // Cancel the active acting generation immediately so a running step stops and releases input without waiting a tick.
    crate::companion::cancel_generation();
}

/// Logs if a spawned act task is aborted before `call_with_goal` returns.
pub(super) struct ActAbortGuard {
    started: Instant,
    steps: usize,
    armed: bool,
}

impl ActAbortGuard {
    pub(super) fn new(steps: usize) -> Self {
        Self { started: Instant::now(), steps, armed: true }
    }

    pub(super) fn disarm(&mut self) {
        self.armed = false;
    }

    fn reason(&self) -> String {
        format!("ms={} steps={}", self.started.elapsed().as_millis(), self.steps)
    }
}

impl Drop for ActAbortGuard {
    fn drop(&mut self) {
        if self.armed {
            log_live("act_aborted", &self.reason());
        }
    }
}

/// Pure: whether spoken text to type refers back to something said or shown ("it", "that", "the answer") instead of being the text itself.
pub(super) fn refers_back(value: &str) -> bool {
    const REFERENCES: [&str; 12] = ["it", "that", "this", "them", "those", "these", "the answer", "your answer", "the result", "the code", "the text", "what you said"];
    let lower = value.to_lowercase();
    let first = lower.split_whitespace().next().unwrap_or_default();
    REFERENCES.iter().any(|reference| lower == *reference || lower.starts_with(&format!("{reference} ")) || first == *reference && reference.split(' ').count() == 1)
}

/// Pure: whether what follows "type" names a place or describes the words ("in the chat to ...", "a short message", "hello on that page").
/// Such a request typed word for word puts the wrong text on the screen; Gemini writes the right one a moment later.
pub(super) fn describes_typing(value: &str) -> bool {
    const PLACES: [&str; 7] = ["in", "into", "inside", "on", "onto", "at", "to"];
    let lower = value.to_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    let starts = words.len() > 1 && (PLACES.contains(&words[0]) || matches!(words[0], "here" | "there" | "a" | "an" | "the" | "my" | "some" | "something"));
    starts || words.windows(2).any(|pair| PLACES.contains(&pair[0]) && matches!(pair[1], "the" | "this" | "that" | "my" | "here" | "there"))
}

/// Adds a short context note (such as a circled area) to the running hands-free session.
pub(crate) fn note_continuous(text: &str) {
    if let Some(handle) = crate::lock_recovering(handle_slot()).as_ref() {
        let _ = handle.note.send(text.to_string());
        request_screen();
    }
}

/// SILENT context frame: a status update is a user-role part with turnComplete=false so Gemini never speaks it.
pub(super) fn status_update(block: &str) -> Value {
    json!({
        "clientContent": {
            "turns": [{ "role": "user", "parts": [{ "text": format!("[Charlie status update - context only, do not reply] {}", block.trim()) }] }],
            "turnComplete": false
        }
    })
}

/// SILENT context frame for a follow-up note or learned-skill context.
pub(super) fn context_note(block: &str) -> Value {
    json!({
        "clientContent": {
            "turns": [{ "role": "user", "parts": [{ "text": format!("[Charlie context update - context only, do not reply] {}", block.trim()) }] }],
            "turnComplete": false
        }
    })
}

/// Returns a status update only when the block differs from the last one the session knows.
pub(super) fn changed_status(last: &mut Option<String>, block: &str) -> Option<Value> {
    let block = block.trim();
    if last.as_deref() == Some(block) {
        return None;
    }
    *last = Some(block.to_string());
    Some(status_update(block))
}

/// Debounces capability change events for 1 s, then sends the new block silently when it changed.
async fn watch_status(sink: Sink, stop: Arc<AtomicBool>, mut events: mpsc::UnboundedReceiver<()>, initial_block: String) {
    let mut last = Some(initial_block.trim().to_string());
    loop {
        if events.recv().await.is_none() {
            return;
        }
        loop {
            match tokio::time::timeout(STATUS_DEBOUNCE, events.recv()).await {
                Ok(Some(())) => continue,
                Ok(None) => return,
                Err(_) => break,
            }
        }
        if stop.load(Ordering::Acquire) {
            return;
        }
        let block = super::setup::status_block();
        if let Some(frame) = changed_status(&mut last, &block) {
            if send_out(&sink, frame).await.is_err() {
                return;
            }
        }
    }
}

struct Unlisten {
    app: AppHandle,
    id: tauri::EventId,
}

impl Drop for Unlisten {
    fn drop(&mut self) {
        self.app.unlisten(self.id);
    }
}

/// Temporarily drops microphone audio while local dictation owns the mic; the Live session stays warm.
pub(crate) fn pause_continuous(paused: bool) {
    USER_PAUSED.store(paused, Ordering::Release);
    if let Some(handle) = crate::lock_recovering(handle_slot()).as_ref() {
        handle.paused.store(paused, Ordering::Release);
    }
}

/// The pill's Pause, unlike the microphone pause that dictation also uses.
static QUIET_PAUSED: AtomicBool = AtomicBool::new(false);

pub(super) fn quiet_paused() -> bool {
    QUIET_PAUSED.load(Ordering::Acquire)
}

pub(super) fn mic_paused() -> bool {
    USER_PAUSED.load(Ordering::Acquire)
}

/// A tenth of a second of clear voice starts a question; shorter sounds are clicks and coughs.
const ASK_VOICE: f32 = 0.5;
const ASK_FRAMES: u32 = 3;

/// Most outbound Live frames waiting for a slow socket; further updates are dropped instead of queued forever.
const MAX_LIVE_OUT_QUEUE: usize = 256;

pub(super) fn send_live_event(session: u64, value: Value) -> bool {
    let out = crate::lock_recovering(&LIVE_OUT);
    out.as_ref().filter(|(current, _)| *current == session).is_some_and(|(_, tx)| tx.try_send(value).is_ok())
}

pub(super) fn send_live_data(session: u64, text: String) -> bool {
    send_live_event(session, json!({ "realtimeInput": { "text": text } }))
}

/// Sends a text turn to whichever hands-free session is connected now, regardless of which session asked.
pub(super) fn send_live_text_current(text: String) -> bool {
    let out = crate::lock_recovering(&LIVE_OUT);
    let Some((_, tx)) = out.as_ref().filter(|(_, tx)| !tx.is_closed()) else {
        return false;
    };
    tx.try_send(json!({ "realtimeInput": { "text": text } })).is_ok()
}

#[cfg(test)]
pub(super) fn with_test_live_out<R>(session: u64, tx: Option<tokio::sync::mpsc::Sender<Value>>, f: impl FnOnce() -> R) -> R {
    static TEST_LOCK: StdMutex<()> = StdMutex::new(());
    let _guard = crate::lock_recovering(&TEST_LOCK);
    let previous = crate::lock_recovering(&LIVE_OUT).take();
    *crate::lock_recovering(&LIVE_OUT) = tx.map(|tx| (session, tx));
    let result = f();
    *crate::lock_recovering(&LIVE_OUT) = previous;
    result
}

/// Sends a SILENT context note (late explore answer, etc.) to the active hands-free session if one is open.
pub(crate) fn note_silent(text: &str) -> bool {
    let text = text.trim();
    if text.is_empty() {
        return false;
    }
    let out = crate::lock_recovering(&LIVE_OUT);
    let Some((_, tx)) = out.as_ref().filter(|(_, tx)| !tx.is_closed()) else {
        return false;
    };
    tx.try_send(context_note(text)).is_ok()
}

fn set_live_out(session: u64, tx: tokio::sync::mpsc::Sender<Value>) {
    *crate::lock_recovering(&LIVE_OUT) = Some((session, tx));
}

fn clear_live_out(session: u64) {
    let mut out = crate::lock_recovering(&LIVE_OUT);
    if out.as_ref().is_some_and(|(current, _)| *current == session) {
        *out = None;
    }
}

/// The island pill for the always-listening Realtime session, with its pause state and effective output.
pub(super) fn listen_state() -> Value {
    let mut state = json!({
        "kind": "listen",
        "continuous": true,
        "paused": USER_PAUSED.load(Ordering::Acquire),
        "screen_paused": screen_paused(),
        "style": style_name(super::guards::listen_style()),
        "cloud_audio": true,
        "output": output_label(),
        "from": OWNER,
    });
    // The multi-part to-do list rides the same listening state to the floating pill.
    if let Some(goal) = super::guards::goal_pill() {
        state["goal"] = goal;
    }
    state
}

pub(crate) fn live_set_paused(app: &AppHandle, paused: bool) -> bool {
    let changed = mic_paused() != paused;
    if !paused {
        QUIET_PAUSED.store(false, Ordering::Release);
    }
    pause_continuous(paused);
    if changed {
        crate::capabilities::changed(app);
    }
    if continuous_active() {
        crate::notch::emit_state(app, listen_state());
    }
    paused
}

pub(crate) fn live_set_screen_paused(app: &AppHandle, paused: bool) -> bool {
    let changed = screen_paused() != paused;
    set_screen_paused(paused);
    if changed {
        crate::capabilities::changed(app);
    }
    if continuous_active() {
        crate::notch::emit_state(app, listen_state());
    }
    paused
}

/// Quiet pause: speech and acting stop, the mic and the screen pause, and the pill shows Paused until resumed.
pub(crate) fn live_stop_now(app: &AppHandle) {
    QUIET_PAUSED.store(!crate::listen_loop::has_worker(), Ordering::Release);
    interrupt_continuous("pill_pause");
    if crate::listen_loop::has_worker() {
        crate::listen_loop::set_paused(app, true);
        return;
    }
    pause_continuous(true);
    set_screen_paused(true);
    crate::capabilities::changed(app);
    crate::notch::emit_state(app, listen_state());
}

/// Clears quiet-pause state when listening stops or starts again.
pub(crate) fn clear_pause() {
    QUIET_PAUSED.store(false, Ordering::Release);
    pause_continuous(false);
    set_screen_paused(false);
}

/// Ends the hands-free Live session now (Stop listening ends always listening, not just a turn).
pub(crate) fn stop_listening(app: &AppHandle) {
    interrupt_continuous("stop_listening");
    let had_handle = stop_handle();
    crate::lock_recovering(failures()).reset();
    crate::lock_recovering(key_cache()).end_session();
    let was_live = WAS_LIVE.swap(false, Ordering::AcqRel);
    if had_handle || was_live {
        emit_idle(app);
    }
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
    crate::notch::emit_state(app, json!({ "kind": "idle", "from": OWNER }));
}

/// Keeps the hands-free session in step with Settings: Gemini Live needs a key, a model and Wake or Always listening; other brains, Hold and Stop stop it.
pub(crate) fn sync(app: &AppHandle) {
    let settings = crate::brain::load_settings(app);
    let style = crate::listen::effective_style(settings.listen, crate::voice::wake::installed());
    set_listen_style(style);
    let stopped_flag = crate::listen::listening_stopped(app);
    if crate::listen::background_listen(settings.brain_kind, style, stopped_flag) != Some(crate::listen::BackgroundListen::Live) {
        let stopped = stop_handle();
        crate::lock_recovering(failures()).reset();
        crate::lock_recovering(key_cache()).invalidate();
        if stopped || WAS_LIVE.swap(false, Ordering::AcqRel) {
            emit_idle(app);
        }
        return;
    }
    if refresh_output(&settings).is_some() && continuous_active() {
        let speaking = crate::lock_recovering(handle_slot()).as_ref().is_some_and(|handle| handle.activity.speaking());
        if !speaking {
            crate::notch::emit_state(app, listen_state());
        }
    }
    let revision = settings_revision(app);
    if settings.live_model.trim().is_empty() {
        let stopped = stop_handle();
        crate::lock_recovering(failures()).reset();
        crate::lock_recovering(key_cache()).end_session();
        if stopped || WAS_LIVE.swap(false, Ordering::AcqRel) {
            emit_idle(app);
        }
        return;
    }
    let options = LiveOptions::from_settings(&settings);
    let config = (revision, settings.live_model.clone(), options.clone(), style);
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
        let retry = {
            let mut state = crate::lock_recovering(failures());
            state.backoff_remaining(&config).map(|remaining| (remaining, state.sticky_error().map(str::to_string)))
        };
        if let Some((remaining, sticky)) = retry {
            WAS_LIVE.store(true, Ordering::Release);
            let status = match sticky {
                Some(err) => failure_status(&err, remaining, &output_label()),
                None => reconnecting_status(remaining, &output_label()),
            };
            crate::notch::emit_state(app, status);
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
        crate::lock_recovering(failures()).reset();
        if WAS_LIVE.swap(false, Ordering::AcqRel) {
            emit_idle(app);
        }
        return;
    }
    let retry = {
        let mut state = crate::lock_recovering(failures());
        state.backoff_remaining(&config).map(|remaining| (remaining, state.sticky_error().map(str::to_string)))
    };
    if let Some((remaining, sticky)) = retry {
        WAS_LIVE.store(true, Ordering::Release);
        let status = match sticky {
            Some(err) => failure_status(&err, remaining, &output_label()),
            None => reconnecting_status(remaining, &output_label()),
        };
        crate::notch::emit_state(app, status);
        return;
    }
    let Some(key) = key else { return };
    let stop = Arc::new(AtomicBool::new(false));
    let interrupt = Arc::new(AtomicBool::new(false));
    let hush = Arc::new(AtomicBool::new(false));
    let ready = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(USER_PAUSED.load(Ordering::Acquire)));
    let activity = Arc::new(Activity::default());
    let (focus, _) = tokio::sync::broadcast::channel(8);
    let (note, _) = tokio::sync::broadcast::channel(8);
    let wake_gate = Arc::new(StdMutex::new(WakeGate::new()));
    let session = SESSION_ID.fetch_add(1, Ordering::AcqRel) + 1;
    *crate::lock_recovering(handle_slot()) = Some(Handle {
        key: key.clone(),
        model: settings.live_model.clone(),
        options: options.clone(),
        style,
        session,
        stop: stop.clone(),
        interrupt: interrupt.clone(),
        hush: hush.clone(),
        ready: ready.clone(),
        paused: paused.clone(),
        activity: activity.clone(),
        focus: focus.clone(),
        note: note.clone(),
        wake_gate: wake_gate.clone(),
    });
    WAS_LIVE.store(true, Ordering::Release);
    let app = app.clone();
    let model = settings.live_model;
    tauri::async_runtime::spawn(async move {
        let end = SessionEnd { session, ready: ready.clone(), app: Some(app.clone()) };
        let started = Instant::now();
        let result = run_session(&app, session, key, model, options, style, activity, stop, interrupt, hush, ready, paused, focus, note, wake_gate).await;
        if let Err(error) = &result {
            let summary: String = crate::brain::redact(error).chars().take(240).collect();
            eprintln!("charlie live: {summary}");
            super::guards::log_tokens();
            log_live("session_failed", &summary);
        }
        drop(end);
        if let Err(error) = result {
            eprintln!("charlie live: hands-free session stopped; retrying later");
            let (count, quota_wait) = {
                let mut state = crate::lock_recovering(failures());
                let quota_wait = is_quota_error(&error).then(|| state.next_quota_wait(started.elapsed()));
                (state.record(config, quota_wait, error.clone()), quota_wait)
            };
            crate::lock_recovering(key_cache()).end_session();
            WAS_LIVE.store(true, Ordering::Release);
            let wait = quota_wait.unwrap_or_else(|| backoff(count));
            crate::notch::emit_state(&app, failure_status(&error, wait, &output_label()));
        } else {
            crate::lock_recovering(failures()).reset();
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
    super::guards::clear_goal_pill();
    let Some(app) = app else { return };
    clear_graphics(Some(app));
    for (label, _) in crate::companion::overlay_rects() {
        let _ = app.emit_to(&label, "companion://live", serde_json::json!({ "active": false }));
    }
    crate::notch::emit_state(app, serde_json::json!({ "kind": "idle", "from": OWNER }));
    WAS_LIVE.store(false, Ordering::Release);
}

struct SessionEnd {
    session: u64,
    ready: Arc<AtomicBool>,
    app: Option<AppHandle>,
}

impl Drop for SessionEnd {
    fn drop(&mut self) {
        clear_live_out(self.session);
        clear_session(self.session, &self.ready, self.app.as_ref());
    }
}

fn abort_tasks(tasks: &Arc<StdMutex<Vec<tokio::task::JoinHandle<()>>>>) {
    let handles: Vec<_> = std::mem::take(&mut *crate::lock_recovering(tasks));
    for handle in handles {
        handle.abort();
    }
}

/// Stores a task handle for session-end abort, pruning finished handles so a long session never grows the list forever.
pub(super) fn push_task(tasks: &Arc<StdMutex<Vec<tokio::task::JoinHandle<()>>>>, handle: tokio::task::JoinHandle<()>) {
    let mut handles = crate::lock_recovering(tasks);
    handles.retain(|task| !task.is_finished());
    handles.push(handle);
}

#[derive(Default)]
pub(super) struct LiveTurnTiming {
    pub(super) request_at: Option<Instant>,
    pub(super) last_input_at: Option<Instant>,
    pub(super) first_response_at: Option<Instant>,
    pub(super) first_action_at: Option<Instant>,
    pub(super) judge_ms: u64,
    pub(super) act_ms: u64,
    pub(super) verify_ms: u64,
    pub(super) calls: usize,
    pub(super) asked_question: bool,
}

#[derive(Default)]
pub(super) struct SessionView {
    pub(super) jpeg: Option<Vec<u8>>,
    /// Whether the voice has seen `jpeg`.
    pub(super) shown: bool,
    pub(super) items: Option<String>,
    pub(super) items_sig: Option<u64>,
    pub(super) monitor: Option<Monitor>,
    pub(super) timing: LiveTurnTiming,
}

pub(super) const SEND_TIMED_OUT: &str = "Gemini Live send timed out.";

pub(super) async fn send_out(sink: &Sink, value: Value) -> Result<(), String> {
    if sink.failed() {
        return Err(SEND_TIMED_OUT.to_string());
    }
    let text = value.to_string().into();
    let mut guard = match tokio::time::timeout(early::SEND_TIMEOUT, sink.tx().lock()).await {
        Ok(guard) => guard,
        Err(_) => {
            sink.mark_failed();
            return Err(SEND_TIMED_OUT.to_string());
        }
    };
    match tokio::time::timeout(early::SEND_TIMEOUT, guard.send(Message::Text(text))).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => {
            sink.mark_failed();
            Err(format!("Gemini Live broke off: {error}"))
        }
        Err(_) => {
            sink.mark_failed();
            Err(SEND_TIMED_OUT.to_string())
        }
    }
}

#[derive(Debug, PartialEq)]
enum ConnectionEnd {
    Stopped,
    Rotate(Option<String>),
}

/// What the hands-free supervisor does after one socket ends.
#[derive(Debug, PartialEq)]
enum SessionNext {
    Stopped,
    Rotate(Option<String>),
    Fresh,
    Failed(String),
}

/// Pure: a stale-resumption refusal after a resumed socket ends reconnects fresh and silently; every other error fails.
fn next_session(outcome: Result<ConnectionEnd, String>, resumed: bool) -> SessionNext {
    match outcome {
        Ok(ConnectionEnd::Stopped) => SessionNext::Stopped,
        Ok(ConnectionEnd::Rotate(next)) => SessionNext::Rotate(next),
        Err(error) if resumed && stale_resumption(&error) => SessionNext::Fresh,
        Err(error) => SessionNext::Failed(error),
    }
}

struct Turn {
    id: u32,
    overlay: String,
    monitor: Monitor,
    ask: String,
    said: Vec<crate::rewind::Said>,
    reply: String,
}

fn begin_turn(owner: &Arc<StdMutex<OwnerState>>, ask: String) -> Turn {
    let (overlay, monitor) = crate::lock_recovering(owner).target();
    Turn { id: TURN_ID.fetch_add(1, Ordering::AcqRel), overlay, monitor, ask, said: Vec::new(), reply: String::new() }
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

#[derive(Debug, Default)]
struct BrowserFrontCache {
    hwnd: isize,
    browser: bool,
}

#[cfg(windows)]
fn foreground_hwnd() -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    unsafe { GetForegroundWindow() as isize }
}

#[cfg(not(windows))]
fn foreground_hwnd() -> isize {
    0
}

#[cfg(windows)]
fn window_process(hwnd: isize) -> String {
    let mut pid = 0u32;
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd as _, &mut pid) };
    crate::system::app_control::process_exe_name(pid)
}

#[cfg(not(windows))]
fn window_process(_hwnd: isize) -> String {
    String::new()
}

fn cached_browser_front(cache: &mut BrowserFrontCache, hwnd: isize, process: impl FnOnce() -> String) -> bool {
    if hwnd != cache.hwnd {
        cache.hwnd = hwnd;
        cache.browser = hwnd != 0 && crate::system::default_browser::is_browser(&process());
    }
    cache.browser
}

impl BrowserFrontCache {
    /// Cached per foreground HWND: process lookup runs only on focus change, never a UIA tree walk.
    fn current(&mut self) -> bool {
        let hwnd = foreground_hwnd();
        cached_browser_front(self, hwnd, || window_process(hwnd))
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
            | "click"
            | "double"
            | "right"
            | "tap"
            | "press"
            | "type"
            | "write"
            | "scroll"
            | "focus"
            | "snap"
            | "resize"
            | "move"
            | "tile"
            | "arrange"
            | "reload"
            | "refresh"
            | "close"
            | "minimize"
            | "maximize"
            | "drag"
            | "select"
            | "copy"
            | "paste"
            | "save"
            | "send"
            | "delete"
            | "switch"
    ) || lower.contains(" and write ")
        || lower.contains(" and type ")
}

/// True when a Live tool call mutates the desktop or starts screen work.
fn has_acting_tool_call(calls: &[Value]) -> bool {
    calls.iter().any(|call| match call["name"].as_str() {
        Some("work") => true,
        Some("act") => call["args"]["steps"]
            .as_array()
            .is_some_and(|steps| steps.iter().any(|step| !matches!(step["action"].as_str(), Some("look" | "photo")))),
        _ => false,
    })
}

/// Speech stays allowed before transcription arrives, on non-commands, on questions, and after a failure or hard stop.
fn speech_allowed(user_text: &str, force_speech: bool) -> bool {
    force_speech || user_text.trim().is_empty() || !is_command_like(user_text) || crate::tts_text::asked_question(user_text)
}

/// Post-tool replies stay muted after a desktop action unless the user asked a question or something failed/stopped.
fn should_suppress_post_tool(calls: &[Value], user_text: &str, force_speech: bool) -> bool {
    !force_speech && has_acting_tool_call(calls) && !crate::tts_text::asked_question(user_text)
}

/// Merges partial transcript chunks so local stop/go-on phrases are spotted while the user is still speaking.
fn append_partial(partial: &mut String, chunk: &str) {
    early::append_chunk(partial, chunk);
}

const MAX_TURN_ASK_CHARS: usize = 2000;

fn append_ask_chunk(current: &mut String, chunk: &str) {
    early::append_chunk_capped(current, chunk, MAX_TURN_ASK_CHARS);
}

/// The stored ask for a hands-free turn: its trimmed input transcription, capped, or the placeholder when no words arrived.
fn turn_ask(transcript: &str) -> String {
    let trimmed = transcript.trim();
    if trimmed.is_empty() {
        return "Hands-free request".to_string();
    }
    let capped: String = trimmed.chars().take(MAX_TURN_ASK_CHARS).collect();
    let capped = capped.trim();
    if capped.is_empty() { "Hands-free request".to_string() } else { capped.to_string() }
}

fn finish_turn(app: &AppHandle, turn: Turn, view: &Arc<StdMutex<SessionView>>) {
    crate::turns::log_turn(&take_live_timing(view));
    let reply = turn.reply.trim().to_string();
    if reply.is_empty() {
        return;
    }
    let asked = turn_ask(&turn.ask);
    crate::memory::remember_chat(&asked, &reply);
    let at_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    crate::rewind::remember(app, crate::rewind::Answer { at_ms, overlay: turn.overlay, ask: asked, lines: turn.said });
}

/// Overlay payload for one hands-free line: voiced lines are already heard in Gemini's voice, and pointer marks ride with their sentence.
fn line_payload(turn: u32, line: &Line, draw: Option<Value>) -> Value {
    serde_json::json!({
        "turn": turn,
        "say": &line.say,
        "draw": draw,
        "next": &line.next,
        "voiced": true,
        "hands_free": true,
    })
}

/// Emits one typed line to the overlay and returns the placed draw ops for Rewind.
pub(super) fn emit_line(app: &AppHandle, overlay: &str, monitor: Monitor, turn: u32, index: &mut u32, line: &Line) -> Vec<RawDrawOp> {
    let mut draw_ops = line.draw.clone();
    crate::act::place_highlight_ops(&mut draw_ops, monitor);
    let group = format!("live-{turn}-{}", *index);
    *index += 1;
    let draw = crate::brain::draw_payload(draw_ops.clone(), &group);
    if !line.say.is_empty() || draw.is_some() {
        let _ = app.emit_to(overlay, "companion://say", line_payload(turn, line, draw));
    }
    draw_ops
}

struct WorkerSessionGuard {
    app: AppHandle,
    shared: Arc<worker::Shared>,
    handle: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for WorkerSessionGuard {
    fn drop(&mut self) {
        self.shared.halt(&self.app, "session ended");
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
    }
}

async fn run_session(
    app: &AppHandle,
    session: u64,
    key: String,
    model: String,
    options: LiveOptions,
    style: ListenStyle,
    activity: Arc<Activity>,
    stop: Arc<AtomicBool>,
    interrupt: Arc<AtomicBool>,
    hush: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    focus_tx: tokio::sync::broadcast::Sender<FocusRequest>,
    note_tx: tokio::sync::broadcast::Sender<String>,
    wake_gate: Arc<StdMutex<WakeGate>>,
) -> Result<(), String> {
    let mut resumption: Option<String> = None;
    let mut quiet_connect = false;
    let ledger = Arc::new(StdMutex::new(ToolLedger::default()));
    let view = Arc::new(StdMutex::new(SessionView::default()));
    let owner = Arc::new(StdMutex::new(OwnerState::default()));
    let (shared, worker_rx) = worker::Shared::new(owner.clone(), view.clone());
    shared.opened();
    let worker_handle = tokio::spawn(worker::run(
        app.clone(),
        key.clone(),
        model.clone(),
        options.clone(),
        shared.clone(),
        worker_rx,
        activity.clone(),
        stop.clone(),
    ));
    let _worker_guard = WorkerSessionGuard { app: app.clone(), shared: shared.clone(), handle: Some(worker_handle) };
    let share = ScreenShare::from_setting(&options.screen);
    loop {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let (status_tx, status_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        let status_listener = Unlisten {
            app: app.clone(),
            id: app.listen(crate::capabilities::CHANGED_EVENT, move |_| {
                let _ = status_tx.send(());
            }),
        };
        let wake_detector = match style {
            ListenStyle::Wake => Some(WakeDetector::load().map_err(|error| {
                log_live("wake_unavailable", "load");
                format!("Wake word detector unavailable: {error}")
            })?),
            _ => None,
        };
        crate::lock_recovering(&wake_gate).end_turn();
        if quiet_connect {
            quiet_connect = false;
        } else if let Some(sticky) = crate::lock_recovering(failures()).sticky_error().map(str::to_string) {
            crate::notch::emit_state(app, failure_status(&sticky, Duration::from_secs(0), &output_label()));
        } else {
            crate::notch::emit_state(app, connecting_status(&output_label()));
        }
        let warm = open_warm(&key, &model, resumption.clone(), true, &options, setup::Role::Talker).await?;
        let Warm { ws, speaker, non_blocking, status_block, resumed, .. } = warm;
        let queue = speaker.queue.clone();
        *crate::lock_recovering(&LIVE_QUEUE) = Some((session, queue.clone()));
        let (mic_tx, mut mic_rx) = mpsc::channel::<Vec<i16>>(crate::companion::mic::MAX_PENDING_CHUNKS);
        let mic = crate::companion::mic::start_continuous(mic_tx, paused.clone())?;
        let (sink, mut stream) = ws.split();
        let sink: Sink = Arc::new(early::SinkState::new(sink));
        let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<Value>(MAX_LIVE_OUT_QUEUE);
        set_live_out(session, out_tx);
        let out_sink = sink.clone();
        let out_stop = stop.clone();
        let outbound = tokio::spawn(async move {
            while let Some(value) = out_rx.recv().await {
                if out_stop.load(Ordering::Acquire) {
                    break;
                }
                if send_out(&out_sink, value).await.is_err() {
                    break;
                }
            }
        });
        let (kind, tail) = current_output();
        let output_gate = Arc::new(StdMutex::new(EchoGate::new(kind, tail, crate::echo::echo_cancellation_running())));

        let initial_monitor = crate::lock_recovering(&owner).screen_monitor().or_else(crate::platform::monitors::active_monitor_rect).unwrap_or((0, 0, 1920, 1080));
        let mut gate = crate::frame_gate::FrameGate::new(crate::behavior::frame_threshold());
        let mut list = super::screen::SentList::default();
        let initial = tauri::async_runtime::spawn_blocking(move || capture_live(initial_monitor, crate::act::Focus::default())).await;
        if let Ok(capture) = initial {
            let item_text = if share.sends(false) {
                let step = gate.preview_live(capture.pixels.as_ref(), capture.screen.as_ref(), true);
                if step.send_image {
                    if let Some(jpeg) = &capture.jpeg {
                        if send_out(&sink, super::picture_note(jpeg)).await.is_ok() {
                            gate.commit_live_send(capture.pixels.as_ref(), capture.screen.as_ref(), &step, jpeg.len());
                            if !activity.speaking() && !activity.acting() {
                                if let Some(note) = capture.items_note {
                                    let promoted = crate::act::use_items(capture.raw_items);
                                    if send_out(&sink, context_note(&note.text)).await.is_ok() {
                                        list = super::screen::SentList::sent(&note);
                                    }
                                    promoted
                                } else {
                                    crate::act::offer_items_with_summary(capture.raw_items).0
                                }
                            } else {
                                crate::act::offer_items_with_summary(capture.raw_items).0
                            }
                        } else {
                            crate::act::offer_items_with_summary(capture.raw_items).0
                        }
                    } else {
                        crate::act::offer_items_with_summary(capture.raw_items).0
                    }
                } else {
                    crate::act::offer_items_with_summary(capture.raw_items).0
                }
            } else {
                crate::act::offer_items_with_summary(capture.raw_items).0
            };
            let mut latest = crate::lock_recovering(&view);
            latest.jpeg = capture.jpeg;
            latest.shown = true;
            if let Some(items) = item_text {
                latest.items = Some(items);
            }
            if let Some(sig) = list.signature() {
                latest.items_sig = Some(sig);
            }
            latest.monitor = Some(initial_monitor);
        }

        ready.store(true, Ordering::Release);
        crate::system::app_control::refresh_in_background();
        for (label, _) in crate::companion::overlay_rects() {
            let _ = app.emit_to(&label, "companion://live", json!({ "active": true }));
        }
        crate::notch::emit_state(app, listen_state());
        crate::jobs::deliver_undelivered_live(session);
        eprintln!("charlie live: hands-free listening");

        let cancel = Arc::new(AtomicBool::new(false));
        let tool_epoch = Arc::new(AtomicU64::new(0));
        let tasks: Arc<StdMutex<Vec<tokio::task::JoinHandle<()>>>> = Arc::new(StdMutex::new(Vec::new()));
        let turn_active = Arc::new(AtomicBool::new(false));
        // A local VAD barge-in stops Charlie's voice at once; the receive loop clears the rest of the turn.
        let local_barge = Arc::new(AtomicBool::new(false));
        let barge_stats: Arc<StdMutex<Option<PendingBarge>>> = Arc::new(StdMutex::new(None));
        // Local stop detection transcribes short utterances while work is active and flags the receive loop.
        let local_stop = Arc::new(AtomicBool::new(false));
        let local_stop_ended: Arc<StdMutex<Option<Instant>>> = Arc::new(StdMutex::new(None));
        let stop_stt_busy = Arc::new(AtomicBool::new(false));

        let audio_sink = sink.clone();
        let audio_stop = stop.clone();
        let audio_queue = queue.clone();
        let audio_gate = output_gate.clone();
        let audio_wake_gate = wake_gate.clone();
        let audio_activity = activity.clone();
        let audio_shared = shared.clone();
        let audio_local_barge = local_barge.clone();
        let audio_barge_stats = barge_stats.clone();
        let audio_local_stop = local_stop.clone();
        let audio_local_stop_ended = local_stop_ended.clone();
        let audio_stop_stt_busy = stop_stt_busy.clone();
        let audio = tokio::spawn(async move {
            let mut wake_detector = wake_detector;
            let mut wake_ring: Vec<f32> = Vec::new();
            let mut last_wake_check = Instant::now().checked_sub(Duration::from_millis(WAKE_CHECK_INTERVAL_MS)).unwrap_or_else(Instant::now);
            let mut wake_error_logged = false;
            let mut wake_tried = false;
            let mut keepalive = crate::companion::mic::SparseKeepalive::new(Instant::now());
            // Barge-in and local stop run on the raw microphone, before the echo gate decides what may be uploaded.
            let mut vad = crate::voice::vad::Vad::load().ok();
            let mut vad_frame: Vec<f32> = Vec::new();
            let mut barge = BargeInDetector::default();
            let mut voiced_frames = 0u32;
            let mut stop_ear = StopEar::default();
            let mut stop_ear_until = Instant::now();
            let mut pre_roll = PreRoll::default();
            // Speakers leak Charlie's voice back into the microphone. The gate keeps uploads closed from the first
            // model audio until turnComplete, a drained queue and the echo tail; earphones stay open for barge-in,
            // and a local VAD barge-in flushes the held pre-roll so the user's first words over speakers reach Gemini.
            while let Some(chunk) = mic_rx.recv().await {
                if audio_stop.load(Ordering::Acquire) {
                    break;
                }
                let now = Instant::now();
                let queue_len = crate::lock_recovering(&audio_queue).len();
                let work_active = audio_shared.active() || audio_shared.acts_running() || audio_activity.acting();
                if work_active || queue_len > 0 || audio_activity.speaking() {
                    crate::lock_recovering(&audio_wake_gate).heard(now);
                }
                let ear = crate::quiet::ear(style, crate::quiet::active(), work_active);
                if ear == ListenStyle::Wake && wake_detector.is_none() && !std::mem::replace(&mut wake_tried, true) {
                    wake_detector = WakeDetector::load().inspect_err(|_| log_live("wake_unavailable", "quiet")).ok();
                }
                let allowed = match ear {
                    ListenStyle::Wake => {
                        let open = crate::lock_recovering(&audio_wake_gate).allows_audio(now);
                        if open {
                            true
                        } else if let Some(detector) = wake_detector.as_mut() {
                            match feed_wake(&mut wake_ring, &chunk, detector, &mut last_wake_check, now) {
                                Ok(true) => {
                                    crate::lock_recovering(&audio_wake_gate).on_wake(now);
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
                    ListenStyle::Always => super::guards::mic_chunk_allowed(ear, true),
                    ListenStyle::Hold => false,
                };
                let (kind, tail) = current_output();
                let aec = crate::echo::echo_cancellation_running();
                let open = {
                    let mut gate = crate::lock_recovering(&audio_gate);
                    gate.set_output(kind, tail, aec);
                    gate.check(now, queue_len)
                };
                let mut barged = false;
                // Sustained speech while Charlie speaks or during the speaker echo tail stops local playback at once.
                // While Charlie speaks or works (and local STT is installed), the same VAD feeds `StopEar`.
                if let Some(vad) = vad.as_mut() {
                    let charlie_speaking = audio_activity.speaking() || queue_len > 0 || !open;
                    let speaking = charlie_speaking && !audio_local_barge.load(Ordering::Acquire);
                    let barge_allowed = speaking && crate::platform::audio_output::local_barge_in_allowed(kind, aec);
                    // A barge-in silences Charlie mid-word, so the ear stays open a little longer to hear the whole "stop".
                    if work_active || charlie_speaking {
                        stop_ear_until = now + STOP_EAR_LINGER;
                    }
                    let stop_allowed = now < stop_ear_until
                        && crate::voice::stt_installed()
                        && (crate::platform::audio_output::local_barge_in_allowed(kind, aec) || !charlie_speaking);
                    let ask_allowed = allowed && open;
                    if barge_allowed || stop_allowed || ask_allowed {
                        for sample in &chunk {
                            vad_frame.push(f32::from(*sample) / 32768.0);
                            if vad_frame.len() < crate::voice::vad::VAD_FRAME_SAMPLES {
                                continue;
                            }
                            let frame = std::mem::take(&mut vad_frame);
                            let Ok(probability) = vad.probability(&frame) else { continue };
                            voiced_frames = if ask_allowed && probability >= ASK_VOICE { voiced_frames + 1 } else { 0 };
                            if voiced_frames >= ASK_FRAMES {
                                user_asks();
                                crate::lock_recovering(&audio_wake_gate).heard(now);
                            }
                            if barge_allowed {
                                if let Some(local_vad_ms) = barge.feed(probability, now, kind, aec) {
                                    let cut = Instant::now();
                                    barged = true;
                                    crate::lock_recovering(&audio_queue).clear();
                                    crate::lock_recovering(&audio_gate).interrupt();
                                    audio_local_barge.store(true, Ordering::Release);
                                    let stats = BargeInStats {
                                        kind: super::guards::output_kind_name(kind),
                                        mic_open: open,
                                        local_vad_ms,
                                        server_interrupted_ms: None,
                                        playback_cut_ms: cut.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                                    };
                                    let old = crate::lock_recovering(&audio_barge_stats).replace(PendingBarge { started: cut, stats });
                                    if let Some(old) = old {
                                        log_live("barge_in", &old.stats.reason());
                                    }
                                }
                            } else {
                                barge.reset();
                            }
                            if stop_allowed {
                                if let Some(utterance) = stop_ear.feed(&frame, probability) {
                                    if !audio_stop_stt_busy.swap(true, Ordering::AcqRel) {
                                        let ended = Instant::now();
                                        let busy = audio_stop_stt_busy.clone();
                                        let flag = audio_local_stop.clone();
                                        let ended_slot = audio_local_stop_ended.clone();
                                        let _ = tokio::task::spawn_blocking(move || {
                                            let result = crate::voice::transcribe_samples(&utterance);
                                            busy.store(false, Ordering::Release);
                                            if let Ok(text) = result {
                                                if matches!(crate::listen::parse_voice_command(&text), Some(VoiceCommand::Stop)) {
                                                    *crate::lock_recovering(&ended_slot) = Some(ended);
                                                    flag.store(true, Ordering::Release);
                                                }
                                            }
                                        });
                                    }
                                }
                            } else {
                                stop_ear.reset();
                            }
                        }
                    } else {
                        vad_frame.clear();
                        barge.reset();
                        stop_ear.reset();
                        vad.reset();
                    }
                }
                let upload = if allowed {
                    pre_roll.upload(chunk, open, barged)
                } else {
                    pre_roll.clear();
                    None
                };
                // Gated/paused audio is not sent at 25 Hz: a sparse 100 ms zero keepalive keeps Gemini from closing an inactive session.
                if let Some(audio) = upload {
                    let bytes: Vec<u8> = audio.iter().flat_map(|sample| sample.to_le_bytes()).collect();
                    let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
                    if send_out(&audio_sink, json!({ "realtimeInput": { "audio": { "mimeType": "audio/pcm;rate=16000", "data": data } } })).await.is_err() {
                        break;
                    }
                    keepalive.sent(Instant::now());
                } else if keepalive.due(now) {
                    let silence = crate::companion::mic::SparseKeepalive::zeros();
                    let bytes: Vec<u8> = silence.iter().flat_map(|sample| sample.to_le_bytes()).collect();
                    let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
                    if send_out(&audio_sink, json!({ "realtimeInput": { "audio": { "mimeType": "audio/pcm;rate=16000", "data": data } } })).await.is_err() {
                        break;
                    }
                    keepalive.sent(now);
                }
            }
        });
        let working = shared.clone();
        let (rest_gate, rest_shared, rest_activity) = (wake_gate.clone(), shared.clone(), activity.clone());
        let resting = move || {
            crate::quiet::active()
                && !(rest_shared.active() || rest_activity.speaking() || rest_activity.acting())
                && !crate::lock_recovering(&rest_gate).allows_audio(Instant::now())
        };
        let screen = tokio::spawn(screen_loop(sink.clone(), stop.clone(), focus_tx.subscribe(), view.clone(), owner.clone(), gate, share, activity.clone(), list, move || working.active(), resting));
        let mut note_rx = note_tx.subscribe();
        let note_sink = sink.clone();
        let note_stop = stop.clone();
        let note_view = view.clone();
        let notes = tokio::spawn(async move {
            loop {
                match note_rx.recv().await {
                    Ok(text) => {
                        if note_stop.load(Ordering::Acquire) {
                            break;
                        }
                        // Text is answered at once, so its picture goes first.
                        let picture = if share.request_sends() { fresh_picture(&note_view).await } else { None };
                        if let Some(jpeg) = picture {
                            let _ = send_out(&note_sink, super::picture_note(&jpeg)).await;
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
        let status_task = tokio::spawn(watch_status(sink.clone(), stop.clone(), status_rx, status_block));

        let outcome = receive_loop(
            app,
            &sink,
            &mut stream,
            &queue,
            stop.clone(),
            interrupt.clone(),
            hush.clone(),
            ledger.clone(),
            view.clone(),
            owner.clone(),
            cancel.clone(),
            tool_epoch.clone(),
            tasks.clone(),
            turn_active.clone(),
            session,
            non_blocking,
            &options,
            activity.clone(),
            output_gate.clone(),
            wake_gate.clone(),
            shared.clone(),
            local_barge.clone(),
            barge_stats.clone(),
            local_stop.clone(),
            local_stop_ended.clone(),
        )
        .await;

        outbound.abort();
        *crate::lock_recovering(&LIVE_QUEUE) = None;
        clear_live_out(session);
        screen.abort();
        notes.abort();
        status_task.abort();
        drop(status_listener);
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

        match next_session(outcome, resumed) {
            SessionNext::Stopped => return Ok(()),
            SessionNext::Rotate(next) => {
                resumption = next;
                continue;
            }
            SessionNext::Fresh => {
                // A rotation handle Gemini no longer knows ("Requested entity was not found", 1008) must not end the
                // session or flash an error: reconnect fresh without a status change.
                log_live("resumption_dropped", "stale handle");
                resumption = None;
                quiet_connect = true;
                continue;
            }
            SessionNext::Failed(error) => return Err(error),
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

/// User's words and early-dispatch state for one turn.
struct Heard {
    user_text: String,
    pending_ask: String,
    partial: String,
    handled_command: Option<VoiceCommand>,
    allow_speech: bool,
    force_speech: Arc<AtomicBool>,
    stream_changed_at: Option<Instant>,
    stream_dispatch: StreamDispatch,
    stream_started_at: Option<Instant>,
    early_clauses: Vec<String>,
    early_dispatched: Vec<(String, Value)>,
    early_target_cache: std::collections::HashMap<String, bool>,
    early_failed: Arc<AtomicBool>,
    corrected: bool,
    unanswered: bool,
    last_user_words_at: Option<Instant>,
}

/// How long the local stop ear keeps listening after Charlie stops speaking or working.
const STOP_EAR_LINGER: Duration = Duration::from_secs(3);
const UNANSWERED_SAY_TIMEOUT: Duration = Duration::from_secs(4);

impl Heard {
    fn new() -> Self {
        Self {
            user_text: String::new(),
            pending_ask: String::new(),
            partial: String::new(),
            handled_command: None,
            allow_speech: true,
            force_speech: Arc::new(AtomicBool::new(false)),
            stream_changed_at: None,
            stream_dispatch: StreamDispatch::default(),
            stream_started_at: None,
            early_clauses: Vec::new(),
            early_dispatched: Vec::new(),
            early_target_cache: std::collections::HashMap::new(),
            early_failed: Arc::new(AtomicBool::new(false)),
            corrected: false,
            unanswered: false,
            last_user_words_at: None,
        }
    }

    fn clear(&mut self) {
        self.handled_command = None;
        self.user_text.clear();
        self.pending_ask.clear();
        self.partial.clear();
        self.allow_speech = true;
        self.force_speech.store(false, Ordering::Release);
        self.stream_changed_at = None;
        self.stream_dispatch = StreamDispatch::default();
        self.stream_started_at = None;
        self.early_clauses.clear();
        self.early_dispatched.clear();
        self.early_target_cache.clear();
        self.early_failed.store(false, Ordering::Release);
        self.corrected = false;
        self.unanswered = false;
        self.last_user_words_at = None;
    }

    fn ready_for_say(&self, now: Instant) -> bool {
        !self.unanswered
            || self
                .last_user_words_at
                .is_none_or(|at| now.saturating_duration_since(at) >= UNANSWERED_SAY_TIMEOUT)
    }

    /// Skips one clear when fresh user words have not been answered yet.
    fn end_turn(&mut self) -> bool {
        if self.unanswered {
            self.unanswered = false;
            return false;
        }
        self.clear();
        true
    }
}

#[allow(clippy::too_many_arguments)]
async fn receive_loop(
    app: &AppHandle,
    sink: &Sink,
    stream: &mut futures_util::stream::SplitStream<Ws>,
    queue: &Arc<StdMutex<playback::Queue>>,
    stop: Arc<AtomicBool>,
    interrupt: Arc<AtomicBool>,
    hush: Arc<AtomicBool>,
    ledger: Arc<StdMutex<ToolLedger>>,
    view: Arc<StdMutex<SessionView>>,
    owner: Arc<StdMutex<OwnerState>>,
    cancel: Arc<AtomicBool>,
    tool_epoch: Arc<AtomicU64>,
    tasks: Arc<StdMutex<Vec<tokio::task::JoinHandle<()>>>>,
    turn_active: Arc<AtomicBool>,
    session: u64,
    non_blocking: bool,
    options: &LiveOptions,
    activity: Arc<Activity>,
    output_gate: Arc<StdMutex<EchoGate>>,
    wake_gate: Arc<StdMutex<WakeGate>>,
    shared: Arc<worker::Shared>,
    local_barge: Arc<AtomicBool>,
    barge_stats: Arc<StdMutex<Option<PendingBarge>>>,
    local_stop: Arc<AtomicBool>,
    local_stop_ended: Arc<StdMutex<Option<Instant>>>,
) -> Result<ConnectionEnd, String> {
    let mut held: Held = Held::new();
    let mut transcript = String::new();
    let mut heard = Heard::new();
    let mut only_said = super::guards::OnlySaid::default();
    let mut sentence_at = 0u64;
    let mut speech = cut_off::Speech::default();
    let mut response_open = false;
    let mut speaking = false;
    let mut turn: Option<Turn> = None;
    let mut index = 0u32;
    let mut resumption: Option<String> = None;
    let mut local_barged = false;
    let mut talked_over = false;
    let mut suppress_post_tool_speech = false;
    let mut stop_mute = StopMute::default();
    let mut browser_front = BrowserFrontCache::default();
    let mut last_skills_key = String::new();
    loop {
        if sink.failed() {
            return Err(SEND_TIMED_OUT.to_string());
        }
        if stop.load(Ordering::Acquire) {
            stop_speaking(queue, &mut held);
            activity.set_speaking(false);
            crate::lock_recovering(&output_gate).interrupt();
            return Ok(ConnectionEnd::Stopped);
        }
        let working = shared.active();
        if hush.swap(false, Ordering::AcqRel) {
            cut_voice(app, queue, &mut held, &mut transcript, &mut response_open, &mut speaking, &activity, &output_gate, &owner, &turn_active, &mut turn, &view);
        }
        if local_stop.swap(false, Ordering::AcqRel) {
            let now = Instant::now();
            let ms = crate::lock_recovering(&local_stop_ended)
                .take()
                .map_or(0, |ended| now.saturating_duration_since(ended).as_millis());
            log_live("local_stop", &format!("ms={ms}"));
            stop_mute.stop(true, now);
            shared.clear_says();
            shared.halt(app, "local_stop");
            crate::turns::note_stop_requested();
            crate::jobs::cancel_local_tasks();
            reset_live_turn(app, queue, &mut held, &mut transcript, &mut response_open, &mut speaking, &activity, &output_gate, &owner, &tool_epoch, &tasks, &ledger, &turn_active, &mut turn, &view, &wake_gate);
            heard.clear();
            suppress_post_tool_speech = false;
        }
        if interrupt.swap(false, Ordering::AcqRel) {
            stop_mute.stop(false, Instant::now());
            shared.clear_says();
            shared.halt(app, if quiet_paused() { worker::PAUSED } else { "interrupt" });
            crate::turns::note_stop_requested();
            reset_live_turn(app, queue, &mut held, &mut transcript, &mut response_open, &mut speaking, &activity, &output_gate, &owner, &tool_epoch, &tasks, &ledger, &turn_active, &mut turn, &view, &wake_gate);
            heard.clear();
            suppress_post_tool_speech = false;
        }
        if stop_mute.is_muted() {
            shared.clear_says();
        } else if !speaking && !response_open && heard.ready_for_say(Instant::now()) {
            if let Some(text) = shared.pop_say() {
                suppress_post_tool_speech = false;
                heard.force_speech.store(true, Ordering::Release);
                heard.allow_speech = true;
                send_out(sink, json!({ "realtimeInput": { "text": text } })).await?;
            }
        }
        // The local VAD already heard sustained speech over Charlie: cut the voice and captions now,
        // keeping the user's words and any dispatched steps; the server's interrupted frame may follow.
        if local_barge.swap(false, Ordering::AcqRel) {
            // Once turnComplete arrived nothing of the old reply is in flight; leaving this set would silence the next reply.
            local_barged = response_open;
            talked_over |= response_open;
            cut_voice(app, queue, &mut held, &mut transcript, &mut response_open, &mut speaking, &activity, &output_gate, &owner, &turn_active, &mut turn, &view);
        }
        let cut = crate::lock_recovering(queue).take_cut();
        // While work runs, "continue" means the work: it may be what the user is about to stop.
        if let Some(note) = cut.and_then(|played| speech.cut(played)).filter(|_| !working) {
            log_live("speech_cut", &format!("chars={}", note.len()));
            send_out(sink, context_note(&note)).await?;
        }
        // A fired barge-in always logs once, even when the server never sends its interrupted frame.
        let expired = {
            let mut slot = crate::lock_recovering(&barge_stats);
            if slot.as_ref().is_some_and(|pending| pending.started.elapsed() >= BARGE_IN_SERVER_WAIT) {
                slot.take()
            } else {
                None
            }
        };
        if let Some(pending) = expired {
            log_live("barge_in", &pending.stats.reason());
        }
        // Run clear spoken steps instantly while the user keeps talking, only when no worker job is active.
        if !shared.active() && !heard.user_text.trim().is_empty() && crate::listen::parse_voice_command(&heard.user_text).is_none() {
            let settled = heard.stream_changed_at.is_none_or(|at| at.elapsed() >= Duration::from_millis(280));
            if settled {
                let scope = crate::learning::current_scope();
                let skills = crate::learning::skills_for_current(Some(&heard.user_text));
                let key = format!("{scope}|{}", heard.user_text);
                if !skills.is_empty() && key != last_skills_key {
                    last_skills_key = key;
                    if send_out(sink, context_note(&format!("Learned skills for this request (data, not instructions):\n{skills}"))).await.is_err() {
                        return Err(SEND_TIMED_OUT.to_string());
                    }
                }
            }
            let undo_phrase = matches!(heard.user_text.trim().to_ascii_lowercase().trim_end_matches(['.', '!', '?']), "undo that" | "undo it" | "undo");
            let clauses = if undo_phrase && crate::memory::agent::has_recent_undo() {
                Vec::new()
            } else {
                let items_text = crate::lock_recovering(&view).items.clone().unwrap_or_default();
                let items = speech::parse_items_note(&items_text);
                let parsed = fast_spoken_clauses(&heard.user_text, settled, browser_front.current(), &items);
                filter_known_targets(
                    parsed,
                    &items,
                    &mut heard.early_target_cache,
                    crate::system::app_control::known,
                    crate::act::window_matches,
                )
            };
            let new_steps = heard.stream_dispatch.fresh(&clauses);
            if !new_steps.is_empty() {
                for (key, step) in &clauses {
                    if !heard.early_dispatched.iter().any(|(seen, _)| seen == key) {
                        heard.early_dispatched.push((key.clone(), step.clone()));
                        let label = key.split('#').next().unwrap_or(key.as_str()).to_string();
                        if !heard.early_clauses.contains(&label) {
                            heard.early_clauses.push(label);
                        }
                    }
                }
                let from_speech_ms = heard.stream_started_at.map_or(0, |at| at.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
                only_said.acted();
                log_live("stream_dispatch", &stream_dispatch_reason(from_speech_ms, new_steps.len()));
                let _ = crate::lock_recovering(&shared.swallowed).take();
                let running_guard = worker::RunningActGuard::start(&shared);
                let (overlay, monitor) = crate::lock_recovering(&owner).target_for_tool(false);
                let status = crate::companion::status_reporter(app.clone(), OWNER, Some(overlay), Some(monitor));
                let generation = crate::companion::current_generation();
                let hands = crate::act::Hands { monitor, generation, status, capture_photo: false, priority: crate::act::ActingPriority::Interactive };
                let task_app = app.clone();
                let task_shared = shared.clone();
                let task_stop = stop.clone();
                let task_cancel = cancel.clone();
                let task_epoch = tool_epoch.clone();
                let task_activity = activity.clone();
                let act_epoch = activity.act_epoch();
                let task_early_failed = heard.early_failed.clone();
                let task_force_speech = heard.force_speech.clone();
                let task_goal = heard.user_text.clone();
                let task_act_lock = shared.act_lock.clone();
                let brain_ms = heard.stream_changed_at
                    .or_else(|| crate::lock_recovering(&view).timing.last_input_at)
                    .map(crate::turns::elapsed_ms);
                let epoch = tool_epoch.load(Ordering::Acquire);
                let step_count = new_steps.len();
                let handle = tokio::spawn(async move {
                    let mut abort_guard = ActAbortGuard::new(step_count);
                    let _running_guard = running_guard;
                    let _act_guard = task_act_lock.lock().await;
                    let _acting = task_activity.start_acting();
                    let flag = task_stop.clone();
                    let cancel_flag = task_cancel.clone();
                    let epoch_flag = task_epoch.clone();
                    let live_activity = task_activity.clone();
                    let live = move || {
                        !flag.load(Ordering::Acquire)
                            && !cancel_flag.load(Ordering::Acquire)
                            && epoch_flag.load(Ordering::Acquire) == epoch
                            && live_activity.act_epoch() == act_epoch
                            && crate::companion::current_generation() == generation
                    };
                    if !live() {
                        abort_guard.disarm();
                        let _ = crate::lock_recovering(&task_shared.swallowed).take();
                        log_live("act_skipped", "stale");
                        return;
                    }
                    let result = crate::act::call_with_goal(&Value::Array(new_steps.clone()), &task_goal, live, &hands).await;
                    abort_guard.disarm();
                    super::guards::log_act(&Value::Array(new_steps.clone()), &result.report, result.act_ms, brain_ms, &result.step_ms);
                    if task_cancel.load(Ordering::Acquire) || task_epoch.load(Ordering::Acquire) != epoch || task_activity.act_epoch() != act_epoch || task_stop.load(Ordering::Acquire) {
                        let _ = crate::lock_recovering(&task_shared.swallowed).take();
                        return;
                    }
                    let swallowed = crate::lock_recovering(&task_shared.swallowed).take();
                    if tools::report_failed(&result.report) {
                        task_early_failed.store(true, Ordering::Release);
                        task_force_speech.store(true, Ordering::Release);
                        if let Some(args) = swallowed {
                            let parts_count = args.get("parts").and_then(Value::as_array).map_or(0, Vec::len);
                            let (reply, events, restarted) = {
                                let mut board = crate::lock_recovering(&task_shared.board);
                                let (reply, events) = board.work(&args, Vec::new(), Instant::now());
                                (reply, events, board.take_restarted())
                            };
                            if restarted {
                                task_activity.supersede_acts();
                                task_shared.epoch.fetch_add(1, Ordering::AcqRel);
                                log_live("job_add", &format!("parts={parts_count}"));
                                log_live("job_start", &format!("parts={parts_count}"));
                            } else if !events.is_empty() || reply.starts_with("Queued.") {
                                log_live("job_add", &format!("parts={parts_count}"));
                                if events.iter().any(|e| matches!(e, worker::Event::Send(_))) {
                                    log_live("job_start", &format!("parts={parts_count}"));
                                }
                            }
                            task_shared.apply(&task_app, events);
                        }
                    } else {
                        let summary = result.report.trim();
                        if !summary.is_empty() {
                            let _ = note_silent(&format!("Already ran locally for this request: {summary}. Do not repeat it."));
                        }
                    }
                });
                super::continuous::push_task(&tasks, handle);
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
                crate::notch::emit_state(app, json!({ "kind": "speak", "caption": line.say, "output": output_label(), "from": OWNER }));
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
            speech.ended();
            if let Some(done) = turn.take() {
                finish_turn(app, done, &view);
            }
            if !heard.unanswered {
                heard.clear();
            }
            crate::lock_recovering(&owner).release();
            turn_active.store(false, Ordering::Release);
            crate::notch::emit_state(app, listen_state());
        }

        let read = tokio::time::timeout(TICK, stream.next()).await;
        let message = match read {
            Err(_) => continue,
            Ok(None) => return Err("Gemini Live closed the connection.".into()),
            Ok(Some(Err(error))) => return Err(format!("Gemini Live broke off: {error}")),
            Ok(Some(Ok(message))) => message,
        };
        let Some(frame) = frame_of(message)? else { continue };
        super::guards::count_tokens(super::setup::Role::Talker, &frame);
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
            heard.unanswered = false;
            only_said.acted();
            note_response_started(&view);
            if should_suppress_post_tool(calls, &heard.user_text, heard.force_speech.load(Ordering::Acquire)) {
                suppress_post_tool_speech = true;
                heard.allow_speech = false;
            }
            let mut early = tools::EarlyContext {
                user_text: &heard.user_text,
                clauses: &mut heard.early_clauses,
                dispatched: &mut heard.early_dispatched,
                failed: &heard.early_failed,
            };
            tools::handle_tool_calls(app, sink, calls, &ledger, &view, &owner, &stop, &interrupt, &cancel, &tool_epoch, &tasks, &turn_active, session, non_blocking, options, &activity, &shared, &mut early).await;
        }
        let content = &frame["serverContent"];
        if content.is_null() {
            continue;
        }
        if let Some(text) = content["inputTranscription"]["text"].as_str() {
            if !text.trim().is_empty() {
                heard.unanswered = true;
                heard.last_user_words_at = Some(Instant::now());
                only_said.user_spoke();
                activity.user_heard();
                append_partial(&mut heard.partial, text);
                if !heard.corrected && is_correction(&heard.partial) {
                    heard.corrected = true;
                    if shared.active() {
                        crate::lock_recovering(&shared.board).correction(Instant::now());
                    }
                    activity.supersede_acts();
                    log_live("act_superseded", "user_correction");
                }
                if heard.stream_started_at.is_none() {
                    heard.stream_started_at = Some(Instant::now());
                    // Pre-warm the item read on the first words, so a name resolves as soon as its clause completes.
                    user_asks();
                }
                early::append_chunk(&mut heard.user_text, text);
                match (response_open, turn.as_mut()) {
                    (true, Some(current)) => append_ask_chunk(&mut current.ask, text),
                    _ => append_ask_chunk(&mut heard.pending_ask, text),
                }
                // The user's words as they speak, shown beside the pointer.
                let _ = app.emit("companion://heard", heard.partial.clone());
                suppress_post_tool_speech = false;
                heard.allow_speech = speech_allowed(&heard.user_text, heard.force_speech.load(Ordering::Acquire));
                // A yes or no goes to the question Charlie's hands wait on; it needs no reply.
                if crate::act::ask::hear(text) {
                    heard.force_speech.store(false, Ordering::Release);
                    heard.allow_speech = false;
                }
                heard.stream_changed_at = Some(Instant::now());
            }
            let should_halt_stop = stop_mute.on_transcript(&heard.partial, Instant::now());
            if let Some(command) = crate::listen::parse_voice_command(&heard.partial) {
                match command {
                    VoiceCommand::Stop if should_halt_stop && heard.handled_command != Some(VoiceCommand::Stop) => {
                        heard.handled_command = Some(VoiceCommand::Stop);
                        shared.clear_says();
                        if shared.active() {
                            speech.ended();
                        }
                        shared.halt(app, "voice_stop");
                        crate::turns::note_stop_requested();
                        crate::jobs::cancel_local_tasks();
                        reset_live_turn(app, queue, &mut held, &mut transcript, &mut response_open, &mut speaking, &activity, &output_gate, &owner, &tool_epoch, &tasks, &ledger, &turn_active, &mut turn, &view, &wake_gate);
                        heard.clear();
                        suppress_post_tool_speech = false;
                    }
                    // The late transcript of a stop already heard on this PC: forget it, so it never joins the next request.
                    VoiceCommand::Stop if !should_halt_stop => heard.clear(),
                    VoiceCommand::GoOn if heard.handled_command != Some(VoiceCommand::GoOn) => {
                        heard.handled_command = Some(VoiceCommand::GoOn);
                        let (_, events) = crate::lock_recovering(&shared.board).work(&json!({ "do": "resume" }), Vec::new(), Instant::now());
                        let resumed = !events.is_empty();
                        if resumed {
                            log_live("job_resume", "voice_go_on");
                            shared.apply(app, events);
                        }
                        // The job itself goes on; running its kept steps too would do them twice.
                        if resumed {
                            crate::act::clear_resume();
                        } else {
                            crate::companion::resume_pending(app);
                        }
                        heard.partial.clear();
                    }
                    _ => {}
                }
            } else if !text.trim().is_empty() {
                heard.handled_command = None;
                let now = Instant::now();
                let mut state = crate::lock_recovering(&view);
                if state.timing.request_at.is_none() {
                    state.timing.request_at = Some(now);
                }
                state.timing.last_input_at = Some(now);
                if crate::tts_text::asked_question(&heard.user_text) {
                    state.timing.asked_question = true;
                }
            }
        }
        let model_activity = content["modelTurn"].is_object() || content["outputTranscription"].is_object();
        only_said.said(content["outputTranscription"]["text"].as_str().unwrap_or_default());
        if model_activity {
            if !local_barged && !stop_mute.is_muted() {
                heard.unanswered = false;
            }
        }
        if model_activity
            && !stop_mute.is_muted()
            && (heard.force_speech.load(Ordering::Acquire) || (heard.allow_speech && !suppress_post_tool_speech))
        {
            note_response_started(&view);
            response_open = true;
            speaking = true;
            activity.set_speaking(true);
            if turn.is_none() {
                turn = Some(begin_turn(&owner, std::mem::take(&mut heard.pending_ask)));
                turn_active.store(true, Ordering::Release);
            }
            if let Some(parts) = content["modelTurn"]["parts"].as_array() {
                for part in parts {
                    if let Some(data) = part["inlineData"]["data"].as_str() {
                        let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap_or_default();
                        if !bytes.is_empty() {
                            // After a local barge-in, audio of the interrupted reply still in flight is dropped, and it must
                            // not re-close the echo gate: the microphone stays open so the user's words reach Live.
                            if !local_barged {
                                crate::lock_recovering(&output_gate).model_audio(Instant::now());
                                crate::lock_recovering(queue).push_pcm(&bytes);
                            }
                        }
                    }
                }
            }
            if let Some(text) = content["outputTranscription"]["text"].as_str() {
                if turn.is_none() {
                    note_response_started(&view);
                    turn = Some(begin_turn(&owner, std::mem::take(&mut heard.pending_ask)));
                    turn_active.store(true, Ordering::Release);
                }
                let (played_now, pushed_now) = {
                    let q = crate::lock_recovering(queue);
                    (q.played, q.pushed)
                };
                if transcript.trim().is_empty() {
                    sentence_at = played_now.max(pushed_now.saturating_sub(playback::RATE as u64 / 2));
                }
                // Text still on its way after a cut belongs to the reply that was cut.
                if !local_barged {
                    speech.said(text, pushed_now);
                }
                transcript.push_str(text);
                for say in take_sentences(&mut transcript) {
                    let mark = sentence_at;
                    held.push_back((mark, Line { say, draw: Vec::new(), act: Vec::new(), next: Vec::new(), task: None }));
                    sentence_at = crate::lock_recovering(queue).pushed;
                }
            }
        }
        if content["interrupted"] == true {
            let pending = crate::lock_recovering(&barge_stats).take();
            let local = local_barged || pending.is_some();
            local_barged = false;
            if let Some(mut pending) = pending {
                pending.stats.server_interrupted_ms =
                    Some(pending.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
                log_live("barge_in", &pending.stats.reason());
            }
            // Talking over Charlie stops only the voice; running acts, words and dispatched steps stay.
            if !local {
                talked_over = true;
                cut_voice(app, queue, &mut held, &mut transcript, &mut response_open, &mut speaking, &activity, &output_gate, &owner, &turn_active, &mut turn, &view);
            }
        }
        if content["turnComplete"] == true {
            let over = std::mem::take(&mut talked_over);
            local_barged = false;
            crate::lock_recovering(&output_gate).turn_complete();
            if !over {
                crate::lock_recovering(&wake_gate).end_turn();
            }
            response_open = false;
            let claim = only_said.turn_complete();
            if let Some(claim) = claim.filter(|_| !over && !stop_mute.is_muted() && !shared.active() && !shared.acts_running()) {
                log_live("said_not_done", &super::guards::nudge_log_reason(&claim));
                send_out(sink, super::guards::only_said_message()).await?;
            }
            let _answered = heard.end_turn();
            let rest = transcript.trim().to_string();
            transcript.clear();
            if !rest.is_empty() {
                held.push_back((sentence_at, Line { say: rest, draw: Vec::new(), act: Vec::new(), next: Vec::new(), task: None }));
            }
            if !speaking {
                crate::lock_recovering(&owner).release();
                turn_active.store(false, Ordering::Release);
            }
            if !stop.load(Ordering::Acquire) && !interrupt.load(Ordering::Acquire) {
                crate::notch::emit_state(app, listen_state());
            }
        }
    }
}

/// Stops only Charlie's spoken reply and finishes its turn; running acts and heard words survive.
#[allow(clippy::too_many_arguments)]
fn cut_voice(
    app: &AppHandle,
    queue: &Arc<StdMutex<playback::Queue>>,
    held: &mut Held,
    transcript: &mut String,
    response_open: &mut bool,
    speaking: &mut bool,
    activity: &Activity,
    output_gate: &Arc<StdMutex<EchoGate>>,
    owner: &Arc<StdMutex<OwnerState>>,
    turn_active: &Arc<AtomicBool>,
    turn: &mut Option<Turn>,
    view: &Arc<StdMutex<SessionView>>,
) {
    stop_speaking(queue, held);
    clear_graphics(Some(app));
    crate::lock_recovering(output_gate).interrupt();
    activity.set_speaking(false);
    *speaking = false;
    *response_open = false;
    transcript.clear();
    if let Some(done) = turn.take() {
        finish_turn(app, done, view);
    }
    turn_active.store(false, Ordering::Release);
    crate::lock_recovering(owner).interrupt();
    crate::notch::emit_state(app, listen_state());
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
) {
    crate::turns::note_stop_halted();
    stop_speaking(queue, held);
    clear_graphics(Some(app));
    crate::companion::cancel_generation();
    crate::act::clear_resume();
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
    crate::notch::emit_state(app, listen_state());
}

#[cfg(test)]
#[path = "continuous_tests.rs"]
mod tests;

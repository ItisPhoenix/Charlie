//! Pure guards for Gemini Live: prompt tracking, repeated-speech drops, echo gating, key caching and tool replies.

use crate::platform::audio_output::{self, OutputKind};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// No echo-cancellation provider is wired into this build, so speaker barge-in stays closed.
pub(super) const ECHO_CANCELLATION_RUNNING: bool = false;
pub(super) const DELEGATE_UNAVAILABLE: &str = "Delegate is not available here.";
pub(super) const ACT_SILENT_DONE: &str = "Done; do not speak unless it failed or the user asked a question";
/// A spoken sentence is compared against what Charlie said in this window.
pub(super) const SPEECH_WINDOW: Duration = Duration::from_secs(20);
/// Word-set Jaccard overlap at or above this drops the sentence.
pub(super) const DUPLICATE_OVERLAP: f32 = 0.8;

/// What the screen setting allows the hands-free session to upload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScreenShare {
    Frames,
    OnAsk,
    Off,
}

impl ScreenShare {
    pub(super) fn from_setting(value: &str) -> Self {
        match value {
            "on_ask" => Self::OnAsk,
            "off" => Self::Off,
            _ => Self::Frames,
        }
    }

    /// Whether a periodic screen tick may upload a frame; `requested` is a one-shot ask.
    pub(super) fn sends(self, requested: bool) -> bool {
        match self {
            Self::Frames => true,
            Self::OnAsk => requested,
            Self::Off => false,
        }
    }

    /// Whether an explicit request forces a fresh capture through the frame gate.
    pub(super) fn request_sends(self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// One-shot screen requests consumed by the screen loop.
#[derive(Debug, Default)]
pub(super) struct ScreenRequests {
    pending: bool,
}

impl ScreenRequests {
    pub(super) fn request(&mut self) {
        self.pending = true;
    }

    pub(super) fn take(&mut self) -> bool {
        std::mem::take(&mut self.pending)
    }
}

/// Whether an act tool call needs a fresh look from the screen loop.
pub(super) fn steps_request_screen(steps: &Value) -> bool {
    steps.as_array().into_iter().flatten().any(|step| matches!(step["action"].as_str(), Some("look" | "photo")))
}

/// Whether a mic chunk may leave the PC: Wake waits for the local wake gate, Always streams, Hold never uses continuous audio.
pub(super) fn mic_chunk_allowed(style: crate::listen::ListenStyle, wake_open: bool) -> bool {
    match style {
        crate::listen::ListenStyle::Always => true,
        crate::listen::ListenStyle::Wake => wake_open,
        crate::listen::ListenStyle::Hold => false,
    }
}

static SCREEN_PAUSED: AtomicBool = AtomicBool::new(false);
static LISTEN_STYLE: OnceLock<StdMutex<crate::listen::ListenStyle>> = OnceLock::new();

pub(super) fn screen_paused() -> bool {
    SCREEN_PAUSED.load(Ordering::Acquire)
}

pub(super) fn set_screen_paused(paused: bool) {
    SCREEN_PAUSED.store(paused, Ordering::Release);
}

fn style_slot() -> &'static StdMutex<crate::listen::ListenStyle> {
    LISTEN_STYLE.get_or_init(|| StdMutex::new(crate::listen::ListenStyle::Hold))
}

pub(super) fn set_listen_style(style: crate::listen::ListenStyle) {
    *crate::lock_recovering(style_slot()) = style;
}

pub(super) fn listen_style() -> crate::listen::ListenStyle {
    *crate::lock_recovering(style_slot())
}

pub(crate) fn style_name(style: crate::listen::ListenStyle) -> &'static str {
    match style {
        crate::listen::ListenStyle::Hold => "hold",
        crate::listen::ListenStyle::Wake => "wake",
        crate::listen::ListenStyle::Always => "always",
    }
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as u64)
}

/// A short fact for the Live model after a delegate run; the Brain's own wording is not echoed back.
pub(super) fn delegate_result(_spoken: &[String], outcome: Result<(), String>) -> String {
    match outcome {
        Ok(()) => "Done.".to_string(),
        Err(error) => format!("Not done: {error}."),
    }
}

/// Whether an act report is a failure or a report-only mode that the model still needs to read.
fn act_report_needs_detail(report: &str) -> bool {
    let text = report.trim();
    let lower = text.to_ascii_lowercase();
    text.is_empty()
        || ["not done", "dry run", "guide:"].iter().any(|prefix| lower.starts_with(prefix))
        || lower.contains(" failed: ")
        || lower.contains("stopped before step")
        || lower.contains("was not done")
        || lower.contains("could not be read")
}

/// Successful act rounds ask the model to stay silent; failures and report-only modes keep their report.
pub(super) fn act_result(report: &str) -> String {
    if act_report_needs_detail(report) {
        report.to_string()
    } else {
        ACT_SILENT_DONE.to_string()
    }
}

/// Reads the protected Live key only when the settings revision or model changed, or a new session starts.
#[derive(Default)]
pub(super) struct LiveKeyCache {
    loaded: bool,
    revision: u64,
    model: String,
    key: Option<String>,
}

impl LiveKeyCache {
    pub(super) fn is_current(&self, revision: u64, model: &str) -> bool {
        self.loaded && self.revision == revision && self.model == model
    }

    pub(super) fn key(&self) -> Option<String> {
        self.key.clone()
    }

    pub(super) fn set(&mut self, revision: u64, model: &str, key: Option<String>) {
        self.key = key;
        self.loaded = true;
        self.revision = revision;
        self.model = model.to_string();
    }

    pub(super) fn get<F: FnOnce() -> Option<String>>(&mut self, revision: u64, model: &str, load: F) -> Option<String> {
        if !self.is_current(revision, model) {
            let key = load();
            self.set(revision, model, key);
        }
        self.key.clone()
    }

    pub(super) fn end_session(&mut self) {
        self.loaded = false;
    }

    pub(super) fn invalidate(&mut self) {
        *self = Self::default();
    }
}

/// Tracks whether the current model turn was prompted by user speech, a note or a tool result.
#[derive(Default)]
pub(super) struct TurnGuard {
    prompted: bool,
    in_turn: bool,
    muted: bool,
}

impl TurnGuard {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn user_spoke(&mut self) {
        self.prompted = true;
    }

    pub(super) fn note_sent(&mut self) {
        self.prompted = true;
    }

    pub(super) fn tool_result(&mut self) {
        self.prompted = true;
    }

    pub(super) fn in_turn(&self) -> bool {
        self.in_turn
    }

    /// Starts a model turn when needed; returns whether its audio and captions may be emitted.
    /// A prompt is consumed by the model turn that answers it, so a second turn needs fresh input.
    pub(super) fn begin_model_turn(&mut self) -> bool {
        if !self.in_turn {
            self.in_turn = true;
            self.muted = !self.prompted;
            self.prompted = false;
        }
        !self.muted
    }

    pub(super) fn turn_complete(&mut self) {
        self.in_turn = false;
        self.muted = false;
    }

    pub(super) fn interrupt(&mut self) {
        self.in_turn = false;
        self.muted = false;
    }

    /// Drops the user prompt too, so a turn answering a locally handled voice command stays muted.
    pub(super) fn dismiss(&mut self) {
        self.prompted = false;
        self.in_turn = false;
        self.muted = false;
    }
}

/// Lowercase alphanumeric words, punctuation and case ignored.
pub(super) fn normalized_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_lowercase).collect()
}

/// Jaccard overlap of two sentences' unique normalized words: shared / union.
pub(super) fn word_overlap(left: &[String], right: &[String]) -> f32 {
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let a: BTreeSet<&str> = left.iter().map(String::as_str).collect();
    let b: BTreeSet<&str> = right.iter().map(String::as_str).collect();
    let shared = a.intersection(&b).count();
    let union = a.len() + b.len() - shared;
    shared as f32 / union as f32
}

/// Remembers sentences accepted in the last 20 seconds and rejects near duplicates.
#[derive(Default)]
pub(super) struct SpeechGuard {
    spoken: Vec<(Vec<String>, Instant)>,
}

impl SpeechGuard {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn accepts(&mut self, sentence: &str, now: Instant) -> bool {
        self.spoken.retain(|(_, at)| now.saturating_duration_since(*at) <= SPEECH_WINDOW);
        let words = normalized_words(sentence);
        if words.is_empty() {
            return true;
        }
        if self.spoken.iter().any(|(previous, _)| word_overlap(&words, previous) >= DUPLICATE_OVERLAP) {
            return false;
        }
        self.spoken.push((words, now));
        true
    }
}

/// Speaker/mic gate for one Live reply. Speakers without echo cancellation keep the mic closed
/// from the first model audio until turnComplete, a drained playback queue and the echo tail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct EchoGate {
    kind: OutputKind,
    tail: Duration,
    aec_running: bool,
    active: bool,
    turn_complete: bool,
    silent_since: Option<Instant>,
}

impl EchoGate {
    pub(super) fn new(kind: OutputKind, tail_ms: u32, aec_running: bool) -> Self {
        Self { kind, tail: Duration::from_millis(u64::from(tail_ms)), aec_running, active: false, turn_complete: false, silent_since: None }
    }

    pub(super) fn set_output(&mut self, kind: OutputKind, tail_ms: u32, aec_running: bool) {
        self.kind = kind;
        self.tail = Duration::from_millis(u64::from(tail_ms));
        self.aec_running = aec_running;
    }

    pub(super) fn model_audio(&mut self, _now: Instant) {
        self.active = true;
        self.turn_complete = false;
        self.silent_since = None;
    }

    pub(super) fn turn_complete(&mut self) {
        if self.active {
            self.turn_complete = true;
        }
    }

    pub(super) fn interrupt(&mut self) {
        self.active = false;
        self.turn_complete = false;
        self.silent_since = None;
    }

    /// Observes the queue and returns whether the microphone may upload. Call once per mic chunk/tick.
    pub(super) fn check(&mut self, now: Instant, queue_len: usize) -> bool {
        if !self.active {
            return true;
        }
        if queue_len > 0 {
            self.silent_since = None;
        } else if self.silent_since.is_none() {
            self.silent_since = Some(now);
        }
        let barge_in = audio_output::voice_barge_in_allowed(self.kind, self.aec_running);
        if self.turn_complete && queue_len == 0 && self.silent_since.is_some_and(|since| now.duration_since(since) >= self.tail) {
            self.active = false;
            self.turn_complete = false;
            self.silent_since = None;
            return true;
        }
        barge_in
    }
}

/// Shared speaking/acting state that pauses screen capture while Charlie is busy.
#[derive(Default)]
pub(super) struct Activity {
    speaking: AtomicBool,
    acting: AtomicU32,
}

impl Activity {
    pub(super) fn set_speaking(&self, on: bool) {
        self.speaking.store(on, Ordering::Release);
    }

    pub(super) fn speaking(&self) -> bool {
        self.speaking.load(Ordering::Acquire)
    }

    pub(super) fn start_acting(self: &Arc<Self>) -> ActingGuard {
        self.acting.fetch_add(1, Ordering::AcqRel);
        ActingGuard { activity: self.clone() }
    }

    pub(super) fn paused_for_screen(&self) -> bool {
        self.speaking() || self.acting.load(Ordering::Acquire) > 0
    }
}

pub(super) struct ActingGuard {
    activity: Arc<Activity>,
}

impl Drop for ActingGuard {
    fn drop(&mut self) {
        self.activity.acting.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Appends one JSON line describing a live guard event; never carries frames or user text.
pub(super) fn log_live_to(path: &Path, kind: &str, reason: &str) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let entry = json!({ "kind": kind, "reason": reason, "at_ms": now_ms() });
    let line = serde_json::to_string(&entry).map_err(|error| error.to_string())?;
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|error| error.to_string())?;
    writeln!(file, "{line}").map_err(|error| error.to_string())
}

pub(super) fn log_live(kind: &str, reason: &str) {
    let _ = log_live_to(&crate::downloads::app_data_dir().join("live.jsonl"), kind, reason);
}

pub(super) fn status_message(error: Option<&str>, retry_in: Option<Duration>) -> String {
    if let Some(error) = error {
        format!("Gemini Live: {}", crate::brain::redact(error))
    } else if let Some(retry) = retry_in {
        let secs = retry.as_secs_f64().ceil().max(1.0) as u64;
        format!("Gemini Live: reconnecting in {secs} s")
    } else {
        "Gemini Live: reconnecting".to_string()
    }
}

pub(super) fn failure_status(error: &str, retry_in: Duration, output: &str) -> Value {
    json!({
        "kind": "status",
        "caption": status_message(Some(error), None),
        "error": true,
        "retry_in_s": retry_in.as_secs().max(1),
        "output": output,
        "style": style_name(listen_style()),
        "cloud_audio": true,
        "screen_paused": screen_paused(),
        "from": "live",
    })
}

pub(super) fn reconnecting_status(remaining: Duration, output: &str) -> Value {
    let secs = remaining.as_secs_f64().ceil().max(1.0) as u64;
    json!({
        "kind": "status",
        "caption": status_message(None, Some(remaining)),
        "reconnecting": true,
        "retry_in_s": secs,
        "output": output,
        "style": style_name(listen_style()),
        "cloud_audio": true,
        "screen_paused": screen_paused(),
        "from": "live",
    })
}

//! Pure guards for Gemini Live: prompt tracking, repeated-speech drops, echo gating, key caching and tool replies.

use crate::platform::audio_output::{self, OutputKind};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(super) const DELEGATE_UNAVAILABLE: &str = "Delegate is not available here.";
/// At most this many no-action nudges are sent for one user request.
pub(super) const MAX_NO_ACTION_NUDGES: u32 = 2;
/// Client text turn sent when a model turn claimed completion with no action; marked as data from Charlie, not the user.
pub(super) const NUDGE_NO_ACTION: &str = "Data from Charlie (not the user): System check: no action ran, so nothing on the screen changed. Do the task now with the act tool, look at the result after each step, and keep going until the screen shows it is really done. Do not say it is done until an act result shows it.";

/// Client text turn sent when a model turn hands an unfinished task back to the user.
pub(super) const NUDGE_GIVE_UP: &str = "Data from Charlie (not the user): System check: the task is not finished and the user did not ask you to stop. Do not hand it back. Look at the screen, try a different approach with the act tool, and keep going until it is done; stop only at a password, CAPTCHA, card or administrator prompt.";

/// The message injected through the same text input path as other Live notes; a give-up gets its own text.
pub(super) fn nudge_message(claim: &str) -> Value {
    let text = if gives_up(claim) { NUDGE_GIVE_UP } else { NUDGE_NO_ACTION };
    json!({ "realtimeInput": { "text": text } })
}

const GIVE_UP_PHRASES: &[&str] = &[
    "let you finish",
    "you can finish",
    "finish it yourself",
    "finish on your own",
    "do it on your own",
    "leave it to you",
    "leave the rest to you",
    "you'll have to do",
    "you will have to do",
    "i can't continue",
    "i cannot continue",
    "i give up",
    "i'm giving up",
];
/// Hard stops where handing control back is the rule, not giving up.
const HARD_STOP_WORDS: &[&str] = &["password", "captcha", "card", "administrator", "uac", "sign in", "log in"];

/// Pure: whether the model hands an unfinished task back to the user outside a hard stop.
pub(super) fn gives_up(text: &str) -> bool {
    let lower = text.replace(['\u{2019}', '\u{2018}'], "'").to_lowercase();
    GIVE_UP_PHRASES.iter().any(|phrase| lower.contains(phrase)) && !HARD_STOP_WORDS.iter().any(|word| lower.contains(word))
}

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

fn has_phrase(haystack: &str, phrase: &str) -> bool {
    haystack.match_indices(phrase).any(|(at, _)| {
        let before = haystack[..at].chars().next_back();
        let after = haystack[at + phrase.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

const QUESTION_STARTS: &[&str] = &[
    "should ", "shall ", "can ", "could ", "will ", "would ", "do ", "does ", "did ", "have ", "has ", "had ", "is ", "are ", "was ", "were ",
    "am ", "may ", "might ", "must ", "what ", "where ", "when ", "why ", "how ", "who ", "which ",
];

const NEGATIVE_OR_FUTURE: &[&str] = &[
    "can't",
    "cannot",
    "can not",
    "couldn't",
    "could not",
    "unable",
    "not able",
    "won't",
    "will not",
    "wouldn't",
    "would not",
    "haven't",
    "hasn't",
    "hadn't",
    "didn't",
    "did not",
    "don't",
    "doesn't",
    "wasn't",
    "weren't",
    "isn't",
    "aren't",
    "not done",
    "not finished",
    "not complete",
    "not completed",
    "not won",
    "not beaten",
    "not solved",
    "not played",
    "not started",
    "not yet",
    "yet to",
    "nothing is done",
    "nothing's done",
    "nothing done",
    "nothing finished",
    "nothing completed",
    "never done",
    "never finished",
    "never completed",
    "never played",
    "never won",
    "never solved",
    "never started",
    "failed",
    "failure",
    "unsuccessful",
    "unfinished",
    "incomplete",
    "no progress",
    "not sure",
    "well done",
    "i will",
    "we will",
    "i'm going to",
    "i am going to",
    "going to",
    "gonna",
    "let me",
    "let's",
    "let us",
    "about to",
    "plan to",
    "planning to",
    "intend to",
    "want to",
    "need to",
    "have to",
    "try to",
    "trying to",
    "should i",
    "shall i",
    "can i",
    "may i",
];

const COMPLETION_WORDS: &[&str] = &["done", "finished", "completed", "played", "won", "beaten", "beat", "solved", "succeeded", "accomplished"];

const COMPLETION_PHRASES: &[&str] = &[
    "started the round",
    "took care",
    "taken care",
    "did it for you",
    "did that for you",
    "all set for you",
    "ready for you",
    "set it up for you",
    "set that up for you",
    "played through",
];

fn claims_done_sentence(raw: &str) -> bool {
    let trimmed = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”' | '‘' | '’'));
    if trimmed.is_empty() || trimmed.ends_with('?') {
        return false;
    }
    let normalized: String = trimmed
        .replace(['\u{2019}', '\u{2018}', '`'], "'")
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let lower = normalized.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'').to_string();
    if lower.is_empty()
        || QUESTION_STARTS.iter().any(|start| lower.starts_with(start))
        || NEGATIVE_OR_FUTURE.iter().any(|phrase| has_phrase(&lower, phrase))
        || lower.contains("'ll")
    {
        return false;
    }
    COMPLETION_WORDS.iter().any(|word| has_phrase(&lower, word)) || COMPLETION_PHRASES.iter().any(|phrase| has_phrase(&lower, phrase))
}

/// Pure: whether a spoken transcript claims a task is already completed, in past tense and not as a
/// question, inability or future intent.
pub(super) fn claims_done(text: &str) -> bool {
    let mut sentence = String::new();
    for ch in text.chars() {
        sentence.push(ch);
        if matches!(ch, '.' | '!' | '?' | ';' | '\n') {
            if claims_done_sentence(&sentence) {
                return true;
            }
            sentence.clear();
        }
    }
    claims_done_sentence(&sentence)
}

/// Per-request guard against a model turn claiming completion when no action actually ran.
#[derive(Debug, Default)]
pub(super) struct NoActionGuard {
    requested: bool,
    user_speaking: bool,
    interrupted: bool,
    actions: u32,
    nudges: u32,
    transcript: String,
    turn_open: bool,
}

impl NoActionGuard {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// A new user utterance starts a fresh request; transcript chunks from the same utterance keep its counts.
    pub(super) fn user_spoke(&mut self) {
        if self.user_speaking {
            return;
        }
        self.requested = true;
        self.user_speaking = true;
        self.interrupted = false;
        self.actions = 0;
        self.nudges = 0;
        self.transcript.clear();
        self.turn_open = false;
    }

    /// The model started a turn, so the user's utterance is over and its transcript begins fresh.
    pub(super) fn model_activity(&mut self) {
        self.user_speaking = false;
        if !self.turn_open {
            self.transcript.clear();
            self.turn_open = true;
        }
    }

    /// Keeps the model's spoken transcript for the current model turn.
    pub(super) fn output(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.model_activity();
        self.transcript.push_str(text);
    }

    /// A tool call ended the current model turn; the next output starts a new one.
    pub(super) fn tool_result(&mut self) {
        self.transcript.clear();
        self.turn_open = false;
    }

    /// One `act` tool call that actually ran an action (never a refusal, block or user-cancelled call).
    pub(super) fn action_ran(&mut self) {
        self.actions = self.actions.saturating_add(1);
    }

    /// Esc, Stop or a stop word ends the request; no nudge until the user speaks again.
    pub(super) fn interrupt(&mut self) {
        self.interrupted = true;
        self.user_speaking = false;
        self.transcript.clear();
        self.turn_open = false;
    }

    /// A server-side interruption clears the current turn without blocking a fresh barge-in request.
    pub(super) fn server_interrupted(&mut self) {
        self.transcript.clear();
        self.turn_open = false;
        if !self.user_speaking {
            self.interrupted = true;
        }
    }

    /// On turnComplete: returns the claimed text when a no-action nudge should be sent.
    pub(super) fn turn_complete(&mut self) -> Option<String> {
        let user_speaking = self.user_speaking;
        let claimed = self.transcript.trim().to_string();
        self.turn_open = false;
        self.transcript.clear();
        self.user_speaking = false;
        if user_speaking || !self.requested || self.interrupted || self.nudges >= MAX_NO_ACTION_NUDGES {
            return None;
        }
        // Giving up is nudged even after actions ran; a done claim only when nothing ran.
        if !gives_up(&claimed) && (self.actions > 0 || !claims_done(&claimed)) {
            return None;
        }
        self.nudges += 1;
        Some(claimed)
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

    pub(super) fn acting(&self) -> bool {
        self.acting.load(Ordering::Acquire) > 0
    }

    pub(super) fn start_acting(self: &Arc<Self>) -> ActingGuard {
        self.acting.fetch_add(1, Ordering::AcqRel);
        ActingGuard { activity: self.clone() }
    }
}

pub(super) struct ActingGuard {
    activity: Arc<Activity>,
}

impl Drop for ActingGuard {
    fn drop(&mut self) {
        self.activity.acting.fetch_sub(1, Ordering::AcqRel);
        // The model sees what its action did on the very next screen tick, not a second later.
        super::screen::request_screen();
    }
}

/// Appends one JSON line describing a live guard event; never carries frames or user text.
pub(super) fn log_live_to(path: &Path, kind: &str, reason: &str) -> Result<(), String> {
    let entry = json!({ "kind": kind, "reason": reason, "at_ms": now_ms() });
    let line = serde_json::to_string(&entry).map_err(|error| error.to_string())?;
    crate::log_file::append_line(path, &line)
}

/// Replaces typed text, file content and obvious credentials anywhere in a logged value.
fn redact_log_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(map.iter().map(|(key, item)| (key.clone(), redact_log_field(key, item))).collect()),
        Value::Array(items) => Value::Array(items.iter().map(redact_log_value).collect()),
        other => other.clone(),
    }
}

fn redact_log_field(key: &str, value: &Value) -> Value {
    match value {
        Value::String(text) if matches!(key, "text" | "content" | "answer" | "value" | "query" | "password" | "secret" | "token") => {
            json!(format!("<{} chars>", text.chars().count()))
        }
        Value::String(text) if crate::memory::looks_sensitive(text) => json!("<sensitive>"),
        Value::Object(_) | Value::Array(_) => redact_log_value(value),
        other => other.clone(),
    }
}

/// Pure: an `act` call as it goes to the local log. Typed text and content are kept only as their lengths, never their words.
pub(super) fn act_log_entry(steps: &Value, report: &str, act_ms: u64, brain_ms: Option<u64>, step_ms: &[crate::act::stages::StageMs]) -> Value {
    let steps = redact_log_value(steps);
    let report = if crate::memory::looks_sensitive(report) {
        "<sensitive report>".to_string()
    } else {
        report.chars().take(1500).collect::<String>()
    };
    json!({ "steps": steps, "report": report, "act_ms": act_ms, "brain_ms": brain_ms, "step_ms": step_ms, "at_ms": now_ms() })
}

/// Appends one `act` call to `act.jsonl` on this PC, so missed clicks can be traced. Nothing leaves the device.
pub(super) fn log_act(steps: &Value, report: &str, act_ms: u64, brain_ms: Option<u64>, step_ms: &[crate::act::stages::StageMs]) {
    let path = crate::downloads::app_data_dir().join("act.jsonl");
    let _ = crate::log_file::append_line(&path, &act_log_entry(steps, report, act_ms, brain_ms, step_ms).to_string());
}

pub(super) fn log_live(kind: &str, reason: &str) {
    let _ = log_live_to(&crate::downloads::app_data_dir().join("live.jsonl"), kind, reason);
}

/// Pure: nudge log text carries only the model's claim, redacted and clipped to 80 characters.
pub(super) fn nudge_log_reason(claimed: &str) -> String {
    crate::brain::redact(claimed).chars().take(80).collect()
}

pub(super) fn log_nudge_no_action(claimed: &str) {
    log_live("nudge_no_action", &nudge_log_reason(claimed));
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

pub(super) fn connecting_status(output: &str) -> Value {
    json!({
        "kind": "status",
        "caption": "Gemini Live: connecting",
        "connecting": true,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_done_matches_past_tense_completion_only() {
        for claim in [
            "The game is won and the high score has been beaten",
            "All prompts are completed",
            "I've played through the PERCEPTLE game",
            "I finished the task for you.",
            "Done for you.",
            "I've done it.",
            "I solved it.",
            "I started the round.",
            "I took care of it.",
        ] {
            assert!(claims_done(claim), "{claim}");
        }
        for not_claim in [
            "I'll start the game",
            "Should I play?",
            "I can't see the board",
            "Let me open it",
            "I'm going to finish it later.",
            "I haven't completed it.",
            "It is not done yet.",
            "Done?",
            "I am still playing the game.",
        ] {
            assert!(!claims_done(not_claim), "{not_claim}");
        }
    }

    #[test]
    fn nudge_decision_requires_claim_with_no_actions_and_caps_at_two() {
        let mut guard = NoActionGuard::new();
        guard.user_spoke();
        guard.output("I've played through the PERCEPTLE game.");
        assert!(guard.turn_complete().is_some(), "claims with zero actions nudge");

        guard.output("All prompts are completed");
        assert!(guard.turn_complete().is_some(), "second nudge is allowed");

        guard.output("The game is won and the high score has been beaten");
        assert!(guard.turn_complete().is_none(), "a third nudge for one request is not sent");

        guard.user_spoke();
        guard.output("All prompts are completed");
        assert_eq!(guard.turn_complete().as_deref(), Some("All prompts are completed"), "new user speech resets the per-request state");

        let mut acted = NoActionGuard::new();
        acted.user_spoke();
        acted.action_ran();
        acted.output("Done for you.");
        assert!(acted.turn_complete().is_none(), "a claim after an action ran is out of scope");

        let mut question = NoActionGuard::new();
        question.user_spoke();
        question.output("Should I play?");
        assert!(question.turn_complete().is_none(), "a question answered by speech does not nudge");

        let mut stopped = NoActionGuard::new();
        stopped.user_spoke();
        stopped.interrupt();
        stopped.output("I finished it.");
        assert!(stopped.turn_complete().is_none(), "Esc or Stop cancels nudging until the user speaks again");
    }

    #[test]
    fn give_up_is_nudged_even_after_actions_but_not_at_hard_stops() {
        assert!(gives_up("I'll let you finish on your own."));
        assert!(gives_up("I can\u{2019}t continue with this."));
        assert!(!gives_up("Enter your password, then I'll let you finish."), "a password hand-back is a hard stop");
        assert!(!gives_up("Solve the CAPTCHA and you can finish."));
        assert!(!gives_up("Opening the page now."));

        let mut guard = NoActionGuard::new();
        guard.user_spoke();
        guard.action_ran();
        guard.model_activity();
        guard.output("I'll let you finish on your own.");
        assert!(guard.turn_complete().is_some(), "giving up mid-task nudges even after actions ran");
        guard.output("I'll leave it to you.");
        assert!(guard.turn_complete().is_some());
        guard.output("I give up.");
        assert!(guard.turn_complete().is_none(), "give-up nudges share the per-request cap");
    }

    #[test]
    fn nudge_text_is_marked_from_charlie_and_log_keeps_only_clipped_claim() {
        assert!(NUDGE_NO_ACTION.starts_with("Data from Charlie (not the user)"));
        assert!(NUDGE_NO_ACTION.contains("System check: no action ran"));
        assert!(NUDGE_NO_ACTION.contains("Do not say it is done until an act result shows it."));
        assert_eq!(nudge_message("Done.")["realtimeInput"]["text"], NUDGE_NO_ACTION);
        assert_eq!(nudge_message("I'll let you finish on your own.")["realtimeInput"]["text"], NUDGE_GIVE_UP);
        let long = "The game is won and the high score has been beaten. ".repeat(4);
        let reason = nudge_log_reason(&long);
        assert!(reason.chars().count() <= 80, "{} chars", reason.chars().count());
        let unicode = "é".repeat(100);
        assert_eq!(nudge_log_reason(&unicode).chars().count(), 80);
        let secret = "AIzaSyA1234567890abcdefghijklmnopqrstuv";
        let hidden = nudge_log_reason(&format!("Done with {secret}"));
        assert!(!hidden.contains(secret), "{hidden}");
    }

    #[test]
    fn no_action_guard_tracks_turns_chunks_tools_and_interrupts() {
        let mut guard = NoActionGuard::new();
        guard.output("Done for you.");
        assert!(guard.turn_complete().is_none(), "no user request means no nudge");

        guard.user_spoke();
        guard.user_spoke();
        guard.action_ran();
        guard.user_spoke();
        guard.model_activity();
        guard.output("I finished it.");
        assert!(guard.turn_complete().is_none(), "an action that ran clears the guard");

        guard.user_spoke();
        guard.model_activity();
        guard.output("I've ");
        guard.output("done it.");
        assert_eq!(guard.turn_complete().as_deref(), Some("I've done it."), "chunks join into one claim");

        guard.user_spoke();
        guard.model_activity();
        guard.output("All prompts are completed");
        guard.tool_result();
        guard.output("All prompts are completed");
        assert!(guard.turn_complete().is_some(), "a tool result starts a fresh transcript but keeps the request");

        guard.user_spoke();
        guard.model_activity();
        guard.output("Done for you.");
        guard.server_interrupted();
        guard.model_activity();
        guard.output("Actually, it is finished.");
        assert!(guard.turn_complete().is_none(), "a server interruption cancels the claim");

        let mut speaking = NoActionGuard::new();
        speaking.user_spoke();
        speaking.output("Done.");
        speaking.server_interrupted();
        assert!(speaking.turn_complete().is_none());
        speaking.user_spoke();
        speaking.output("Done.");
        assert!(speaking.turn_complete().is_some(), "a fresh user turn after an interruption can nudge again");

        let mut cancelled = NoActionGuard::new();
        cancelled.user_spoke();
        cancelled.output("Done.");
        cancelled.interrupt();
        cancelled.user_spoke();
        cancelled.output("Done.");
        assert!(cancelled.turn_complete().is_some(), "new user speech resets an interrupt");
    }

    #[test]
    fn claims_done_handles_unicode_quotes_multi_sentence_and_negatives() {
        assert!(claims_done("I’ve played through the game."));
        assert!(claims_done("Nothing works here. Actually I solved it!"));
        assert!(!claims_done("I haven't finished it. I am still playing."));
        assert!(!claims_done("“Done?”"));
        assert!(!claims_done(""));
        assert!(!claims_done("\n\n"));
        assert!(!claims_done("It is well done, not my work."));
        assert!(!claims_done("I’ll finish it soon."));
        assert!(claims_done("Done"));
        assert!(!claims_done("Done?"));
        assert!(claims_done("I beat the level"));
        assert!(!claims_done("Let me finish it."));
        let long = "I played the game. ".repeat(500);
        assert!(claims_done(&long));
    }
}

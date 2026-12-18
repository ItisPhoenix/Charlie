//! Realtime early action: Gemini Live streams the user's input transcription while they are still speaking;
//! once a short, explicit local command settles, the guarded fast lane acts on it before the model's turn ends.

use super::Ws;
use futures_util::stream::SplitSink;
use futures_util::SinkExt;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;

pub(super) type Sink = Arc<Mutex<SplitSink<Ws, Message>>>;

/// How long a partial transcript must stay unchanged before its command is acted on.
const EARLY_DEBOUNCE: Duration = Duration::from_millis(320);
const MAX_TRANSCRIPT_CHARS: usize = 600;
const MAX_ATTEMPTS: usize = 16;
/// How long a matching Live act call is ignored after the fast lane finished the command.
const EARLY_DEDUPE: Duration = Duration::from_secs(3);

type Completed = Arc<StdMutex<Vec<(String, Instant)>>>;

/// A fast-lane note is context for the current turn, never a user turn of its own.
fn note_message(note: &str) -> Value {
    json!({ "clientContent": { "turns": [{ "role": "user", "parts": [{ "text": note }] }], "turnComplete": false } })
}

/// Normalizes a command phrase or target name for case-insensitive matching.
fn normalize(text: &str) -> String {
    text.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>().join(" ")
}

/// Pure: the canonical fast-lane phrase for one named click or open step.
fn step_phrase(steps: &Value) -> Option<String> {
    let steps = steps.as_array()?;
    if steps.len() != 1 {
        return None;
    }
    let step = &steps[0];
    let action = step["action"].as_str()?;
    let name = match action {
        "click" => step["name"].as_str()?,
        "open" => step["app"].as_str()?,
        _ => return None,
    };
    let name = name.trim();
    (!name.is_empty()).then(|| format!("{action} {name}"))
}

/// Pure: whether one act call repeats a fast-lane command phrase.
fn steps_match_phrase(steps: &Value, phrase: &str) -> bool {
    step_phrase(steps).is_some_and(|step| normalize(&step) == normalize(phrase))
}

/// Pure: whether an act call matches a command completed within the dedupe window.
fn already_done_at(completed: &[(String, Instant)], steps: &Value, now: Instant) -> bool {
    completed.iter().any(|(phrase, at)| {
        now.checked_duration_since(*at).is_some_and(|elapsed| elapsed <= EARLY_DEDUPE) && steps_match_phrase(steps, phrase)
    })
}

fn record_completed(completed: &StdMutex<Vec<(String, Instant)>>, phrase: String, at: Instant) {
    let mut entries = crate::lock_recovering(completed);
    entries.retain(|(_, done)| at.checked_duration_since(*done).is_some_and(|elapsed| elapsed <= EARLY_DEDUPE));
    entries.push((phrase, at));
    if entries.len() > MAX_ATTEMPTS {
        entries.remove(0);
    }
}

/// Merges delta or cumulative transcription chunks into one partial transcript.
pub(crate) fn append_chunk(current: &mut String, chunk: &str) {
    let chunk = chunk.trim();
    if chunk.is_empty() {
        return;
    }
    let current_trim = current.trim_end();
    if !current_trim.is_empty() && chunk.starts_with(current_trim) {
        *current = chunk.to_string();
    } else if chunk == current_trim {
        return;
    } else if current.is_empty() {
        *current = chunk.to_string();
    } else {
        if !current.ends_with(char::is_whitespace) && !chunk.starts_with(|c: char| c.is_whitespace() || matches!(c, ',' | '.' | '!' | '?' | ';')) {
            current.push(' ');
        }
        current.push_str(chunk);
    }
    let count = current.chars().count();
    if count > MAX_TRANSCRIPT_CHARS {
        *current = current.chars().skip(count - MAX_TRANSCRIPT_CHARS).collect();
    }
}

/// Extracts an explicit local command from a partial transcript, preferring its latest sentence.
pub(crate) fn early_command(transcript: &str) -> Option<crate::local_command::LocalCommand> {
    let text = transcript.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(command) = crate::local_command::parse_command(text) {
        return Some(command);
    }
    let tail = text.rsplit(['.', '!', '?', '\n', ';']).next().unwrap_or("").trim_start_matches([' ', ',']);
    if tail.is_empty() || tail == text {
        return None;
    }
    crate::local_command::parse_command(tail)
}

/// Tracks the live input transcript and spawns one guarded fast-lane attempt per settled command.
pub(crate) struct EarlyWatch {
    transcript: String,
    changed_at: Option<Instant>,
    attempted: Vec<String>,
    busy: Arc<AtomicBool>,
    completed: Completed,
}

impl EarlyWatch {
    pub(crate) fn new() -> Self {
        Self { transcript: String::new(), changed_at: None, attempted: Vec::new(), busy: Arc::new(AtomicBool::new(false)), completed: Arc::new(StdMutex::new(Vec::new())) }
    }

    pub(crate) fn reset(&mut self) {
        self.transcript.clear();
        self.changed_at = None;
        self.attempted.clear();
    }

    pub(crate) fn transcript(&self) -> &str {
        &self.transcript
    }

    pub(crate) fn push(&mut self, chunk: &str) {
        append_chunk(&mut self.transcript, chunk);
        self.changed_at = Some(Instant::now());
    }

    /// True when an act call repeats a command the fast lane finished in the last few seconds.
    pub(crate) fn already_done(&self, steps: &Value, now: Instant) -> bool {
        let completed = crate::lock_recovering(&self.completed);
        already_done_at(&completed, steps, now)
    }

    pub(crate) fn tick(&mut self, now: Instant, sink: &Sink, stop: &Arc<AtomicBool>, tasks: &Arc<std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>>) {
        if self.busy.load(Ordering::Acquire) {
            return;
        }
        let Some(changed_at) = self.changed_at else {
            return;
        };
        if now.duration_since(changed_at) < EARLY_DEBOUNCE {
            return;
        }
        let Some(command) = early_command(&self.transcript) else {
            return;
        };
        let phrase = command.phrase();
        if self.attempted.iter().any(|prior| prior == &phrase) {
            return;
        }
        self.attempted.push(phrase.clone());
        if self.attempted.len() > MAX_ATTEMPTS {
            self.attempted.remove(0);
        }
        self.changed_at = None;
        self.busy.store(true, Ordering::Release);
        let sink = sink.clone();
        let stop = stop.clone();
        let busy = self.busy.clone();
        let completed = self.completed.clone();
        let handle = tokio::spawn(async move {
            let attempt_phrase = phrase.clone();
            let started = Instant::now();
            let outcome = tauri::async_runtime::spawn_blocking(move || crate::local_command::try_run(&attempt_phrase)).await.ok().flatten();
            if let Some(done) = outcome {
                let elapsed = crate::turns::elapsed_ms(started);
                crate::turns::log_turn(&crate::turns::TurnTiming {
                    brain: crate::brain::BrainKind::GeminiLive,
                    listen: super::guards::listen_style(),
                    fast_lane: true,
                    first_action_ms: Some(elapsed),
                    snapshot_ms: None,
                    brain_ms: None,
                    judge_ms: None,
                    act_ms: Some(elapsed),
                    verify_ms: None,
                    stop_ms: crate::turns::take_stop_ms(),
                });
                let verified = crate::companion::fast_lane_verified_changed(&done);
                let asked = crate::tts_text::asked_question(&phrase);
                record_completed(&completed, phrase, Instant::now());
                if !stop.load(Ordering::Acquire) {
                    if verified && !asked {
                        if let Some(app) = crate::app_handle() {
                            if let Some((label, _)) = crate::companion::overlay_rects().into_iter().next() {
                                crate::companion::emit_tick(app, &label);
                            }
                        }
                    }
                    let note = if verified && !asked {
                        format!("System note: the local fast lane already handled this (\"{done}\"). Charlie played the success tick; do not speak or repeat that action.")
                    } else {
                        format!("System note: the local fast lane already handled this (\"{done}\"). Do not repeat that action; reply with one short confirmation or stay silent.")
                    };
                    let value = note_message(&note);
                    let mut guard = sink.lock().await;
                    let _ = guard.send(Message::Text(value.to_string().into())).await;
                }
            }
            busy.store(false, Ordering::Release);
        });
        crate::lock_recovering(tasks).push(handle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_note_is_context_not_turn() {
        let value = note_message("System note: handled.");
        assert!(value.get("realtimeInput").is_none());
        assert_eq!(value["clientContent"]["turnComplete"], false);
        assert_eq!(value["clientContent"]["turns"][0]["role"], "user");
        assert_eq!(value["clientContent"]["turns"][0]["parts"][0]["text"], "System note: handled.");
    }

    #[test]
    fn transcription_chunks_merge_deltas_and_cumulative_updates() {
        let mut text = String::new();
        for chunk in ["click", " Save"] {
            append_chunk(&mut text, chunk);
        }
        assert_eq!(text, "click Save");
        append_chunk(&mut text, "click Save as");
        assert_eq!(text, "click Save as", "a cumulative snapshot replaces the partial");
        let mut delta = String::new();
        for chunk in ["please ", "open ", "Notepad"] {
            append_chunk(&mut delta, chunk);
        }
        assert_eq!(delta, "please open Notepad");
    }

    #[test]
    fn early_command_fires_only_on_explicit_local_commands() {
        assert_eq!(early_command("click the Save button"), Some(crate::local_command::LocalCommand::Click("Save".into())));
        assert_eq!(early_command("I finished that. please open Notepad"), Some(crate::local_command::LocalCommand::Open("Notepad".into())));
        assert_eq!(early_command("what is on my screen"), None);
        assert_eq!(early_command("click"), None);
        assert_eq!(early_command(""), None);
    }

    #[test]
    fn early_lane_dedupes_live_act() {
        let at = Instant::now();
        let completed = vec![("click Save".to_string(), at)];
        let click = serde_json::json!([{ "action": "click", "name": "Save" }]);
        assert!(steps_match_phrase(&click, "click save"));
        assert!(already_done_at(&completed, &click, at + Duration::from_millis(250)));
        assert!(already_done_at(&completed, &serde_json::json!([{ "action": "click", "name": "SAVE" }]), at));
        let other = serde_json::json!([{ "action": "click", "name": "Cancel" }]);
        assert!(!steps_match_phrase(&other, "click Save"));
        assert!(!already_done_at(&completed, &other, at + Duration::from_millis(250)));
        let multi = serde_json::json!([{ "action": "click", "name": "Save" }, { "action": "click", "name": "Cancel" }]);
        assert!(!already_done_at(&completed, &multi, at + Duration::from_millis(250)));
        assert!(already_done_at(&completed, &click, at + Duration::from_millis(3000)));
        assert!(!already_done_at(&completed, &click, at + Duration::from_millis(3001)));
        let open = vec![("open Notepad".to_string(), at)];
        assert!(already_done_at(&open, &serde_json::json!([{ "action": "open", "app": "notepad" }]), at + Duration::from_millis(100)));
        assert!(!already_done_at(&open, &serde_json::json!([{ "action": "open", "app": "Paint" }]), at + Duration::from_millis(100)));
    }
}

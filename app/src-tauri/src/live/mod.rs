//! Realtime mode: a warm Gemini Live session with streamed hold-to-talk audio, held captions and marks, barge-in and task delegation to the Brain.

mod playback;
mod repeats;
mod continuous;
mod cut_off;
mod early;
mod early_lane;
mod guards;
mod screen;
mod setup;
mod speech;
mod tools;
mod worker;
#[cfg(test)]
use setup::setup;
use setup::{setup_with, SetupOptions};
pub(crate) use setup::LiveOptions;
pub(crate) use guards::style_name;

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::AppHandle;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, Mutex, MutexGuard};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, http::HeaderValue, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::brain::{Line, TurnInput};
use guards::{delegate_result, goal_continue_message, goal_stuck_message, log_live, log_nudge_no_action, nudge_message, GoalDecision, GoalGuard, GoalInterrupt, NoActionGuard, DELEGATE_UNAVAILABLE};

static SETTINGS_REVISION: AtomicU64 = AtomicU64::new(1);

/// Tells the Live supervisor that settings changed so it re-reads the protected key once.
pub(crate) fn notify_settings_changed() {
    SETTINGS_REVISION.fetch_add(1, Ordering::AcqRel);
}

pub(crate) fn settings_revision() -> u64 {
    SETTINGS_REVISION.load(Ordering::Acquire)
}

const URL: &str = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
const MODELS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1000";
pub(crate) const PROMPT: &str = concat!(include_str!("../persona/soul.md"), "\n", include_str!("prompt.md"));
#[cfg(test)]
pub(crate) use setup::{PROMPT_TALKER, PROMPT_WORKER};
/// Longest silence from Live before the question is given up.
const QUIET_LIMIT: Duration = Duration::from_secs(30);
/// Longest wait for the connection to open.
const CONNECT_LIMIT: Duration = Duration::from_secs(10);
/// How long a turn that ended on a tool call waits for the spoken reply after it.
const AFTER_TOOL_WAIT: Duration = Duration::from_secs(3);
/// Kept open after the last sample so a slow output device still plays it.
const SPEAKER_TAIL: Duration = Duration::from_millis(400);
/// How often a quiet connection checks whether the user has moved on.
const TICK: Duration = Duration::from_millis(100);
/// Audio sent per message: one second of 16-bit mono at 16 kHz.
const AUDIO_CHUNK: usize = 32_000;
/// A warm Live session closes after this long with no question.
const IDLE_CLOSE: Duration = Duration::from_secs(5 * 60);
/// How long a question waits for its numbered items before going without them.
const ITEMS_WAIT: Duration = Duration::from_millis(1500);

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub(crate) use continuous::{at_work, clear_pause, continuous_active, focus_continuous, hush_continuous, interrupt_continuous, live_ready, note_continuous, note_silent, pause_continuous, stop_listening};

/// Whether the hands-free Live microphone or screen sharing is paused for capability context.
pub(crate) fn mic_paused() -> bool {
    continuous::mic_paused()
}

pub(crate) fn log_quiet(quiet: bool) {
    guards::log_live("quiet", if quiet { "full_screen" } else { "over" });
}

pub(crate) fn screen_paused() -> bool {
    guards::screen_paused()
}

/// Sends a short delegated-job progress note as a SILENT FunctionResponse for the still-open delegate call.
pub(crate) fn send_job_progress(session: u64, call_id: &str, name: &str, note: &str) -> bool {
    let response = json!({ "id": call_id, "name": name, "response": { "result": note }, "scheduling": "SILENT" });
    continuous::send_live_event(session, json!({ "toolResponse": { "functionResponses": [response] } }))
}

fn job_result_context(result: &str) -> String {
    let result: String = result.trim().chars().take(9000).collect();
    format!("Data from Charlie (not the user): A delegated background task has finished. Result: {result}\nTell the user the result briefly.")
}

/// Sends the completed delegated-job result as a WHEN_IDLE FunctionResponse for the original delegate call,
/// falling back to a context turn in the current Live session when that session has reconnected.
pub(crate) fn send_job_result(session: u64, call_id: &str, name: &str, result: &str) -> bool {
    let response = json!({ "id": call_id, "name": name, "response": { "result": result }, "scheduling": "WHEN_IDLE" });
    if continuous::send_live_event(session, json!({ "toolResponse": { "functionResponses": [response] } })) {
        return true;
    }
    continuous::send_live_text_current(job_result_context(result))
}

/// Sends a text turn to one specific hands-free Live session while it is the current connection.
pub(crate) fn send_live_text(session: u64, text: &str) -> bool {
    continuous::send_live_data(session, text.to_string())
}

/// Sends a text turn to whichever hands-free Live session is connected now.
pub(crate) fn send_live_text_current(text: &str) -> bool {
    continuous::send_live_text_current(text.to_string())
}

/// Relays a Hermes approval/clarify question into the Live session as data so the model can answer with delegate_reply;
/// if that session is gone it uses the current one, and queues it in jobs.json for the next session when none is connected.
pub(crate) fn send_delegate_question(session: u64, job_id: &str, text: &str, choices: &[String]) -> bool {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text: String = text.chars().take(800).collect();
    let choices = if choices.is_empty() { String::new() } else { format!(" Choices: {}.", choices.join(", ")) };
    let message = format!(
        "Data from Charlie (not the user): Hermes asks (job {job_id}): {text}.{choices} Answer with delegate_reply using what the user said; ask the user only if you cannot answer."
    );
    if continuous::send_live_data(session, message.clone()) || continuous::send_live_text_current(message.clone()) {
        true
    } else {
        crate::jobs::queue_live_question(job_id, &message)
    }
}

/// Relays a local task's single data question into the current Live session; false when no session is connected.
pub(crate) fn send_task_question(session: u64, job_id: &str, question: &str) -> bool {
    let message = task_question_message(job_id, question);
    continuous::send_live_data(session, message.clone()) || continuous::send_live_text_current(message)
}

/// Relays a local task's question into whichever Live session is connected now.
pub(crate) fn send_task_question_current(job_id: &str, question: &str) -> bool {
    continuous::send_live_text_current(task_question_message(job_id, question))
}

fn task_question_message(job_id: &str, question: &str) -> String {
    let question: String = question.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(400).collect();
    format!(
        "Data from Charlie (not the user): Local task job {job_id} needs these details: {question} Ask the user aloud in one short question, then call delegate_reply with job_id \"{job_id}\" and their answer."
    )
}

#[cfg(test)]
pub(crate) fn with_test_live_out<R>(session: u64, tx: Option<mpsc::Sender<Value>>, f: impl FnOnce() -> R) -> R {
    continuous::with_test_live_out(session, tx, f)
}

/// Island pill controls for the always-listening session: pause/resume the microphone, or quiet-pause the rest.
#[tauri::command]
pub fn live_set_paused(window: tauri::WebviewWindow, app: AppHandle, paused: bool) -> Result<bool, String> {
    crate::require_window(&window, &["island", "livepill"])?;
    if crate::listen_loop::has_worker() {
        crate::listen_loop::set_paused(&app, paused);
        return Ok(paused);
    }
    Ok(continuous::live_set_paused(&app, paused))
}

/// Island pill control for screen sharing in the hands-free Realtime session.
#[tauri::command]
pub fn live_set_screen_paused(window: tauri::WebviewWindow, app: AppHandle, paused: bool) -> Result<bool, String> {
    crate::require_window(&window, &["island", "livepill"])?;
    Ok(continuous::live_set_screen_paused(&app, paused))
}

#[tauri::command]
pub fn live_stop_now(window: tauri::WebviewWindow, app: AppHandle) -> Result<(), String> {
    crate::require_window(&window, &["island", "livepill"])?;
    continuous::live_stop_now(&app);
    Ok(())
}

/// Sentences finished so far in the running transcript; the unfinished rest stays in `text`.
fn take_sentences(text: &mut String) -> Vec<String> {
    let mut out = Vec::new();
    while let Some(end) = text.char_indices().find(|(i, c)| matches!(c, '.' | '!' | '?') && text[i + c.len_utf8()..].starts_with(char::is_whitespace)).map(|(i, c)| i + c.len_utf8()) {
        let sentence = text[..end].trim().to_string();
        *text = text[end..].trim_start().to_string();
        if !sentence.is_empty() {
            out.push(sentence);
        }
    }
    out
}

/// PCM samples and rate from the 44-byte WAV the mic produces.
fn pcm(wav: &[u8]) -> Option<(&[u8], u32)> {
    (wav.len() >= 44 && &wav[0..4] == b"RIFF").then(|| (&wav[44..], u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]])))
}

fn circled_line(input: &TurnInput) -> Option<String> {
    input.circled.map(|(x, y, w, h)| format!("I circled the area x={x:.0} y={y:.0} w={w:.0} h={h:.0} on the canvas."))
}

/// A typed question as one complete turn, or a whole WAV as context then one bracketed spoken turn.
fn question(input: &TurnInput) -> Vec<Value> {
    let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    let mut turns: Vec<Value> = crate::brain::recent(&input.history)
        .into_iter()
        .flat_map(|(ask, reply)| [json!({ "role": "user", "parts": [{ "text": ask }] }), json!({ "role": "model", "parts": [{ "text": reply }] })])
        .collect();
    let circled = circled_line(input);
    let Some((samples, rate)) = input.wav.as_deref().and_then(pcm) else {
        let mut parts = Vec::new();
        if let Some(jpeg) = &input.jpeg {
            parts.push(picture_part(jpeg));
        }
        parts.extend(circled.map(|text| json!({ "text": text })));
        parts.extend(input.items.as_deref().map(|text| json!({ "text": text })));
        parts.extend(input.text.as_deref().map(|text| json!({ "text": text })));
        turns.push(json!({ "role": "user", "parts": parts }));
        return vec![json!({ "clientContent": { "turns": turns, "turnComplete": true } })];
    };
    turns.extend(input.items.as_deref().map(|text| json!({ "role": "user", "parts": [{ "text": text }] })));
    turns.extend(input.jpeg.as_deref().map(|jpeg| json!({ "role": "user", "parts": [picture_part(jpeg)] })));
    let mut out = Vec::new();
    if !turns.is_empty() {
        out.push(json!({ "clientContent": { "turns": turns, "turnComplete": false } }));
    }
    out.extend(circled.map(|text| json!({ "realtimeInput": { "text": text } })));
    out.push(json!({ "realtimeInput": { "activityStart": {} } }));
    out.extend(samples.chunks(AUDIO_CHUNK).map(|chunk| json!({ "realtimeInput": { "audio": { "mimeType": format!("audio/pcm;rate={rate}"), "data": b64(chunk) } } })));
    out.push(json!({ "realtimeInput": { "activityEnd": {} } }));
    out
}

/// A line held until the voice reaches the point it belongs to, counted in queued samples.
type Held = std::collections::VecDeque<(u64, Line)>;

/// Queues a line in playback order; timestamps never go backwards, so a later sentence cannot sit behind an earlier tool graphic.
fn hold(held: &mut Held, at: u64, line: Line) {
    let at = held.back().map_or(at, |(last, _)| at.max(*last));
    held.push_back((at, line));
}

/// Hands over every held line whose point in the voice has been played.
fn release(held: &mut Held, played: u64, on_line: &mut impl FnMut(Line)) {
    while held.front().is_some_and(|(at, _)| *at <= played) {
        if let Some((_, line)) = held.pop_front() {
            on_line(line);
        }
    }
}

/// Barge-in or a server interruption: drop queued voice and held lines at once.
fn stop_speaking(queue: &StdMutex<playback::Queue>, held: &mut Held) {
    crate::lock_recovering(queue).clear();
    held.clear();
}

/// Clears the pointer's marks on every overlay after an interruption or session end.
pub(crate) fn clear_graphics(app: Option<&AppHandle>) {
    if let Some(app) = app {
        use tauri::Emitter;
        let _ = app.emit("companion://clear", ());
    }
}

/// Remembers tool-call answers so a call delivered again after a reconnect never runs twice.
#[derive(Default)]
struct ToolLedger {
    order: Vec<String>,
    answers: HashMap<String, Value>,
    pending: std::collections::HashSet<String>,
}

impl ToolLedger {
    fn get(&self, id: &str) -> Option<Value> {
        if id.is_empty() {
            return None;
        }
        self.answers.get(id).cloned()
    }

    /// Claims a call id before a slow tool starts, so a repeated id never runs the work twice.
    fn reserve(&mut self, id: &str) -> bool {
        if id.is_empty() || self.pending.contains(id) {
            return false;
        }
        self.pending.insert(id.to_string());
        true
    }

    fn clear_pending(&mut self) {
        self.pending.clear();
    }

    fn remember(&mut self, id: &str, answer: Value) {
        if !id.is_empty() {
            self.pending.remove(id);
        }
        if id.is_empty() || self.answers.contains_key(id) {
            return;
        }
        self.order.push(id.to_string());
        self.answers.insert(id.to_string(), answer);
        while self.order.len() > 64 {
            let oldest = self.order.remove(0);
            self.answers.remove(&oldest);
        }
    }
}

struct Warm {
    id: u64,
    key: String,
    model: String,
    options: LiveOptions,
    ws: Ws,
    speaker: playback::Speaker,
    resumption: Option<String>,
    rotate: bool,
    answered: ToolLedger,
    last_used: Instant,
    /// False when the server rejected NON_BLOCKING declarations and this session uses the blocking tool flow.
    non_blocking: bool,
    /// The capability block sent in this session's setup, so status updates skip unchanged text.
    status_block: String,
    /// Whether the socket was opened with a resumption handle; a later 1008 not-found close is then a stale handle.
    resumed: bool,
}

/// Pure: Gemini's refusal of a session-resumption handle: it no longer holds the session, or still counts the broken connection as open.
pub(super) fn stale_resumption(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("(1008)") && ["not found", "already connected"].iter().any(|refusal| lower.contains(refusal))
}

/// Pure: whether a setup failure names the NON_BLOCKING tool declarations or behavior field.
pub(crate) fn non_blocking_rejected(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    ["behavior", "non_blocking", "non-blocking", "functiondeclaration", "function declaration", "function calling", "tool declaration"]
        .iter()
        .any(|needle| lower.contains(needle))
}

/// Pure: whether a setup failure names the proactivity field or proactiveAudio option.
pub(crate) fn proactivity_rejected(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    ["proactiv", "proactiveaudio", "proactive_audio"].iter().any(|needle| lower.contains(needle))
}

static NON_BLOCKING_FALLBACK_LOGGED: AtomicBool = AtomicBool::new(false);
static PROACTIVITY_FALLBACK_LOGGED: AtomicBool = AtomicBool::new(false);
static REJECTED_MODELS: OnceLock<StdMutex<Vec<String>>> = OnceLock::new();
static REJECTED_PROACTIVITY_MODELS: OnceLock<StdMutex<Vec<String>>> = OnceLock::new();

fn rejected_model(model: &str) -> bool {
    crate::lock_recovering(REJECTED_MODELS.get_or_init(|| StdMutex::new(Vec::new()))).iter().any(|item| item == model)
}

fn remember_rejected(model: &str) {
    let mut models = crate::lock_recovering(REJECTED_MODELS.get_or_init(|| StdMutex::new(Vec::new())));
    if !models.iter().any(|item| item == model) {
        if models.len() >= 64 {
            models.remove(0);
        }
        models.push(model.to_string());
    }
}

fn rejected_proactivity(model: &str) -> bool {
    crate::lock_recovering(REJECTED_PROACTIVITY_MODELS.get_or_init(|| StdMutex::new(Vec::new()))).iter().any(|item| item == model)
}

fn remember_rejected_proactivity(model: &str) {
    let mut models = crate::lock_recovering(REJECTED_PROACTIVITY_MODELS.get_or_init(|| StdMutex::new(Vec::new())));
    if !models.iter().any(|item| item == model) {
        if models.len() >= 64 {
            models.remove(0);
        }
        models.push(model.to_string());
    }
}

fn log_non_blocking_fallback(error: &str) {
    if !NON_BLOCKING_FALLBACK_LOGGED.swap(true, Ordering::AcqRel) {
        eprintln!("charlie live: NON_BLOCKING tools rejected; using blocking tools");
        guards::log_live("non_blocking_fallback", &crate::brain::redact(error).chars().take(200).collect::<String>());
    }
}

fn log_proactivity_fallback(error: &str) {
    if !PROACTIVITY_FALLBACK_LOGGED.swap(true, Ordering::AcqRel) {
        eprintln!("charlie live: proactivity rejected; continuing without proactiveAudio");
        guards::log_live("proactivity_fallback", &crate::brain::redact(error).chars().take(200).collect::<String>());
    }
}

static SESSION: OnceLock<Mutex<Option<Warm>>> = OnceLock::new();
static NEXT_SESSION: AtomicU64 = AtomicU64::new(0);

fn session() -> &'static Mutex<Option<Warm>> {
    SESSION.get_or_init(|| Mutex::new(None))
}

fn resumption_handle(frame: &Value) -> Option<&str> {
    let update = &frame["sessionResumptionUpdate"];
    update["newHandle"]
        .as_str()
        .or_else(|| frame["session_resumption_update"]["new_handle"].as_str())
        .filter(|handle| !handle.is_empty())
}

fn go_away_frame(frame: &Value) -> bool {
    ["goAway", "go_away"].iter().any(|key| match frame.get(*key) {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::String(text)) => !text.trim().is_empty(),
        Some(_) => true,
    })
}

fn absorb_control(warm: &mut Warm, frame: &Value) {
    if let Some(handle) = resumption_handle(frame) {
        warm.resumption = Some(handle.to_string());
    }
    if go_away_frame(frame) {
        warm.rotate = true;
    }
}

/// A picture as quiet message content. Of pictures streamed as realtime video, Gemini Live keeps an early one and
/// answers from it, so none are sent that way.
fn picture_note(jpeg: &[u8]) -> Value {
    json!({ "clientContent": { "turns": [{ "role": "user", "parts": [picture_part(jpeg)] }], "turnComplete": false } })
}

fn picture_part(jpeg: &[u8]) -> Value {
    json!({ "inlineData": { "mimeType": "image/jpeg", "data": base64::engine::general_purpose::STANDARD.encode(jpeg) } })
}

/// A tool answer with the picture it is about. A picture sent beside the answer is not seen, and gets made up.
fn with_picture(mut response: Value, jpeg: Option<&[u8]>) -> Value {
    if let Some(jpeg) = jpeg {
        response["parts"] = json!([picture_part(jpeg)]);
    }
    response
}

fn frame_of(message: Message) -> Result<Option<Value>, String> {
    match message {
        Message::Text(text) => Ok(Some(serde_json::from_str(&text).unwrap_or_default())),
        Message::Binary(bytes) => Ok(Some(serde_json::from_slice(&bytes).unwrap_or_default())),
        Message::Close(close) => Err(close.as_ref().map_or_else(
            || "Gemini Live closed the connection.".into(),
            |c| {
                let reason = crate::brain::redact(&c.reason);
                if reason.is_empty() {
                    format!("Gemini Live closed ({}).", c.code)
                } else {
                    format!("Gemini Live refused ({}): {reason}", c.code)
                }
            },
        )),
        _ => Ok(None),
    }
}

async fn send_json(ws: &mut Ws, value: Value) -> Result<(), String> {
    ws.send(Message::Text(value.to_string().into())).await.map_err(|e| format!("Gemini Live broke off: {e}"))
}

/// Sends one message, reconnecting once when the warm socket dropped between questions.
async fn send_reconnecting(guard: &mut MutexGuard<'static, Option<Warm>>, key: &str, model: &str, options: &LiveOptions, value: Value) -> Result<(), String> {
    let first = {
        let warm = guard.as_mut().ok_or("Gemini Live session is unavailable.")?;
        send_json(&mut warm.ws, value.clone()).await
    };
    if first.is_ok() {
        return Ok(());
    }
    reconnect_guard(guard, key, model, options).await?;
    let warm = guard.as_mut().ok_or("Gemini Live session is unavailable.")?;
    send_json(&mut warm.ws, value).await
}

async fn open_socket(key: &str, model: &str, resumption: Option<&str>, continuous: bool, options: &LiveOptions, role: setup::Role, non_blocking: bool, proactive: bool) -> Result<(Ws, String), String> {
    let mut request = URL.into_client_request().map_err(|e| e.to_string())?;
    request.headers_mut().insert("x-goog-api-key", HeaderValue::from_str(key.trim()).map_err(|_| "The saved key is not valid.")?);
    let (mut ws, _) = tokio::time::timeout(CONNECT_LIMIT, tokio_tungstenite::connect_async(request))
        .await
        .map_err(|_| "Gemini Live did not answer.".to_string())?
        .map_err(|e| format!("Could not reach Gemini Live: {e}"))?;
    let status_block = setup::status_block();
    let mut setup_options = SetupOptions::from_live(options);
    setup_options.role = role;
    setup_options.non_blocking = non_blocking;
    setup_options.proactive = proactive;
    setup_options.status_block = Some(status_block.clone());
    // Barge-in needs a quick start of speech where the mic can hear the user over Charlie.
    setup_options.start_sensitivity = crate::platform::audio_output::start_speech_sensitivity(
        continuous::current_output().0,
        crate::echo::echo_cancellation_running(),
        &options.sensitivity,
    );
    send_json(&mut ws, setup_with(model, resumption, continuous, &setup_options)).await?;
    let deadline = Instant::now() + CONNECT_LIMIT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("Gemini Live setup timed out.".into());
        }
        let message = match tokio::time::timeout(remaining, ws.next()).await {
            Err(_) => return Err("Gemini Live setup timed out.".into()),
            Ok(None) => return Err("Gemini Live closed the connection during setup.".into()),
            Ok(Some(Err(e))) => return Err(format!("Gemini Live refused the connection: {e}")),
            Ok(Some(Ok(message))) => message,
        };
        let Some(frame) = frame_of(message)? else { continue };
        if let Some(error) = frame.get("error") {
            let status = error["status"].as_str().or_else(|| error["message"].as_str()).unwrap_or("setup failed");
            return Err(format!("Gemini Live setup error: {}", crate::brain::redact(status)));
        }
        if frame.get("setupComplete").is_some() || frame.get("setup_complete").is_some() {
            return Ok((ws, status_block));
        }
    }
}

/// Opens with NON_BLOCKING async tool declarations and native-audio proactivity, falling back cleanly when rejected.
async fn open_socket_auto(key: &str, model: &str, resumption: Option<&str>, continuous: bool, options: &LiveOptions, role: setup::Role) -> Result<(Ws, bool, String), String> {
    let mut non_blocking = !rejected_model(model);
    let mut proactive = options.proactive && setup::supports_proactivity(model) && !rejected_proactivity(model);
    loop {
        match open_socket(key, model, resumption, continuous, options, role, non_blocking, proactive).await {
            Ok((ws, status_block)) => return Ok((ws, non_blocking, status_block)),
            Err(error) if proactive && proactivity_rejected(&error) => {
                remember_rejected_proactivity(model);
                log_proactivity_fallback(&error);
                proactive = false;
            }
            Err(error) if non_blocking && non_blocking_rejected(&error) => {
                remember_rejected(model);
                log_non_blocking_fallback(&error);
                non_blocking = false;
            }
            Err(error) => return Err(error),
        }
    }
}

async fn open_warm(key: &str, model: &str, resumption: Option<String>, continuous: bool, options: &LiveOptions, role: setup::Role) -> Result<Warm, String> {
    let mut resumed = resumption.is_some();
    let (ws, non_blocking, status_block) = match open_socket_auto(key, model, resumption.as_deref(), continuous, options, role).await {
        Ok(triple) => triple,
        Err(first) if resumption.is_some() => {
            if stale_resumption(&first) {
                guards::log_live("resumption_dropped", "stale handle");
            }
            resumed = false;
            open_socket_auto(key, model, None, continuous, options, role).await.map_err(|error| format!("{first}; {error}"))?
        }
        Err(error) => return Err(error),
    };
    let speaker = tauri::async_runtime::spawn_blocking(playback::Speaker::open).await.map_err(|e| e.to_string())??;
    let id = NEXT_SESSION.fetch_add(1, Ordering::AcqRel) + 1;
    Ok(Warm { id, key: key.to_string(), model: model.to_string(), options: options.clone(), ws, speaker, resumption: None, rotate: false, answered: ToolLedger::default(), last_used: Instant::now(), non_blocking, status_block, resumed })
}

fn spawn_idle_closer(id: u64) {
    tokio::spawn(async move {
        loop {
            let wait = {
                let guard = session().lock().await;
                match guard.as_ref() {
                    Some(warm) if warm.id == id => IDLE_CLOSE.saturating_sub(warm.last_used.elapsed()).max(Duration::from_millis(50)),
                    _ => return,
                }
            };
            tokio::time::sleep(wait).await;
            let old = {
                let mut guard = session().lock().await;
                match guard.as_ref() {
                    Some(warm) if warm.id == id && warm.last_used.elapsed() >= IDLE_CLOSE => guard.take(),
                    Some(warm) if warm.id == id => None,
                    _ => return,
                }
            };
            if let Some(mut warm) = old {
                let _ = warm.ws.close(None).await;
                return;
            }
        }
    });
}

async fn acquire_session(key: &str, model: &str, options: &LiveOptions) -> Result<MutexGuard<'static, Option<Warm>>, String> {
    let mut guard = session().lock().await;
    let same = guard.as_ref().is_some_and(|warm| warm.key == key && warm.model == model && warm.options == *options);
    let reusable = guard.as_ref().is_some_and(|warm| warm.key == key && warm.model == model && warm.options == *options && !warm.rotate && warm.last_used.elapsed() < IDLE_CLOSE);
    if !reusable {
        let resumption = if same { guard.as_ref().and_then(|warm| warm.resumption.clone()) } else { None };
        let mut answered = ToolLedger::default();
        if let Some(mut old) = guard.take() {
            if same {
                answered = std::mem::take(&mut old.answered);
            }
            let _ = old.ws.close(None).await;
        }
        let mut warm = open_warm(key, model, resumption, false, options, setup::Role::Solo).await?;
        warm.answered = answered;
        let id = warm.id;
        *guard = Some(warm);
        spawn_idle_closer(id);
    }
    if let Some(warm) = guard.as_mut() {
        warm.last_used = Instant::now();
    }
    Ok(guard)
}

async fn reconnect_guard(guard: &mut MutexGuard<'static, Option<Warm>>, key: &str, model: &str, options: &LiveOptions) -> Result<(), String> {
    let resumption = guard.as_ref().and_then(|warm| warm.resumption.clone());
    let mut answered = ToolLedger::default();
    if let Some(mut old) = guard.take() {
        answered = std::mem::take(&mut old.answered);
        let _ = old.ws.close(None).await;
    }
    let mut warm = open_warm(key, model, resumption, false, options, setup::Role::Solo).await?;
    warm.answered = answered;
    let id = warm.id;
    **guard = Some(warm);
    spawn_idle_closer(id);
    Ok(())
}

/// Starts the hands-free Realtime supervisor: in Realtime mode one Live session listens continuously; Classic stops it.
pub(crate) fn start_live_supervisor(app: AppHandle) {
    let _ = std::thread::Builder::new().name("charlie-live".into()).spawn(move || loop {
        continuous::sync(&app);
        std::thread::sleep(Duration::from_millis(700));
    });
}

async fn reset_session() {
    let old = { session().lock().await.take() };
    if let Some(mut old) = old {
        let _ = old.ws.close(None).await;
    }
}

/// Ends the cached warm push-to-talk/typed Live session; the next turn opens a fresh one.
pub(crate) fn stop_warm_session() {
    tauri::async_runtime::spawn(async move { reset_session().await });
}

/// Context read while the chord is held and reused by the question that follows.
pub(crate) struct HoldInfo {
    pub(crate) jpeg: Option<Vec<u8>>,
    pub(crate) items: Option<String>,
    pub(crate) pixel_signature: Option<crate::frame_gate::PixelSignature>,
    pub(crate) screen: Option<crate::act::ScreenSummary>,
}

struct HoldSlot {
    generation: u64,
    done: oneshot::Receiver<Result<HoldInfo, String>>,
}

static HOLD: OnceLock<StdMutex<Option<HoldSlot>>> = OnceLock::new();

fn hold_slot() -> &'static StdMutex<Option<HoldSlot>> {
    HOLD.get_or_init(|| StdMutex::new(None))
}

/// Starts capturing the screen and streaming held-to-talk PCM into the warm Live session while the chord is held.
pub(crate) fn start_hold(app: AppHandle, generation: u64, monitor: (i32, i32, u32, u32), focus: crate::act::Focus, rx: mpsc::Receiver<Vec<i16>>) {
    let (done_tx, done) = oneshot::channel();
    *crate::lock_recovering(hold_slot()) = Some(HoldSlot { generation, done });
    tauri::async_runtime::spawn(async move {
        let result = run_hold(&app, monitor, focus, rx).await;
        if result.is_err() {
            reset_session().await;
        }
        let _ = done_tx.send(result);
    });
}

/// Drops a pending hold, returning its completion receiver only for the matching talk generation.
pub(crate) fn take_hold(generation: u64) -> Option<oneshot::Receiver<Result<HoldInfo, String>>> {
    let mut slot = crate::lock_recovering(hold_slot());
    if slot.as_ref().is_some_and(|slot| slot.generation == generation) {
        slot.take().map(|slot| slot.done)
    } else {
        None
    }
}

/// Cancels a held talk: the next Live question reconnects cleanly.
pub(crate) fn cancel_hold() {
    let had = crate::lock_recovering(hold_slot()).take().is_some();
    if had {
        tauri::async_runtime::spawn(async move { reset_session().await });
    }
}

async fn run_hold(app: &AppHandle, monitor: (i32, i32, u32, u32), focus: crate::act::Focus, mut rx: mpsc::Receiver<Vec<i16>>) -> Result<HoldInfo, String> {
    let settings = crate::brain::load_settings(app);
    let options = LiveOptions::from_settings(&settings);
    let key = crate::brain::google_key(app).ok_or("Realtime needs the Gemini provider and its key in Settings → Brain.")?;
    let model = settings.live_model;
    if model.is_empty() {
        return Err("Pick a Live model in Settings → Brain.".into());
    }
    let reading = crate::act::start_items_read();
    let shot = tauri::async_runtime::spawn_blocking(move || crate::platform::screen_capture::capture_question(monitor))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| eprintln!("charlie capture: {e}"))
        .ok()
        .filter(|(_, mime, _)| *mime == "image/jpeg");
    let (jpeg, frame) = shot.map_or((None, None), |(bytes, _, frame)| (Some(bytes), frame));
    let pixel_signature = frame.as_ref().map(|frame| crate::frame_gate::pixel_signature(&frame.bgra, frame.width, frame.height));
    let started = Instant::now();
    let reading = tauri::async_runtime::spawn_blocking(move || reading.finish(monitor, frame.as_ref(), &focus));
    let (items, screen) = crate::act::use_items_with_summary(match tokio::time::timeout(ITEMS_WAIT, reading).await {
        Ok(Ok(items)) => Some(items),
        _ => None,
    });
    eprintln!("charlie items: {} in {} ms", items.as_deref().map_or(0, |t| t.lines().count()), started.elapsed().as_millis());
    let mut guard = acquire_session(&key, &model, &options).await?;
    if let Some(text) = items.as_deref() {
        send_reconnecting(&mut guard, &key, &model, &options, json!({ "clientContent": { "turns": [{ "role": "user", "parts": [{ "text": text }] }], "turnComplete": false } })).await?;
    }
    if let Some(jpeg) = &jpeg {
        send_reconnecting(&mut guard, &key, &model, &options, picture_note(jpeg)).await?;
    }
    send_reconnecting(&mut guard, &key, &model, &options, json!({ "realtimeInput": { "activityStart": {} } })).await?;
    let warm = guard.as_mut().ok_or("Gemini Live session is unavailable.")?;
    let mut chunks = 0usize;
    while let Some(chunk) = rx.recv().await {
        if chunk.is_empty() {
            continue;
        }
        chunks += 1;
        let bytes: Vec<u8> = chunk.iter().flat_map(|sample| sample.to_le_bytes()).collect();
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
        send_json(&mut warm.ws, json!({ "realtimeInput": { "audio": { "mimeType": "audio/pcm;rate=16000", "data": data } } })).await?;
    }
    if chunks == 0 {
        return Err("The microphone did not send any audio. Check the default input device and try again.".into());
    }
    warm.last_used = Instant::now();
    drop(guard);
    Ok(HoldInfo { jpeg, items, pixel_signature, screen })
}

/// Asks Live one question: its voice plays on the speaker as it streams, each finished sentence and each set of marks goes to `on_line`, and the call returns once the reply has been heard.
pub(crate) async fn turn<L, S>(app: &AppHandle, model: &str, input: TurnInput, live: L, hands: crate::act::Hands<S>, on_line: impl FnMut(Line)) -> Result<(), String>
where
    L: Fn() -> bool + Clone + Send + Sync + 'static,
    S: Fn(crate::act::Status) + Clone + Send + Sync + 'static,
{
    let settings = crate::brain::load_settings(app);
    let key = crate::brain::google_key(app).ok_or("Realtime needs the Gemini provider and its key in Settings → Brain.")?;
    if model.is_empty() {
        return Err("Pick a Live model in Settings → Brain.".into());
    }
    let options = LiveOptions::from_settings(&settings);
    run_turn(Some(app), &key, model, &options, input, live, Some(hands), on_line).await
}

#[cfg(test)]
async fn ask<L, S>(key: &str, model: &str, input: TurnInput, live: L, hands: Option<crate::act::Hands<S>>, on_line: impl FnMut(Line)) -> Result<(), String>
where
    L: Fn() -> bool + Clone + Send + Sync + 'static,
    S: Fn(crate::act::Status) + Clone + Send + Sync + 'static,
{
    run_turn(None, key, model, &LiveOptions::default(), input, live, hands, on_line).await
}

async fn run_turn<L, S>(app: Option<&AppHandle>, key: &str, model: &str, options: &LiveOptions, input: TurnInput, live: L, hands: Option<crate::act::Hands<S>>, mut on_line: impl FnMut(Line)) -> Result<(), String>
where
    L: Fn() -> bool + Clone + Send + Sync + 'static,
    S: Fn(crate::act::Status) + Clone + Send + Sync + 'static,
{
    let mut retried = false;
    let goal = input.text.clone().unwrap_or_default();
    'attempt: loop {
        let mut guard = acquire_session(key, model, options).await?;
        let queue = {
            let warm = guard.as_ref().ok_or("Gemini Live session is unavailable.")?;
            warm.speaker.queue.clone()
        };
        let turn_started = Instant::now();
        let prelude = async {
            let warm = guard.as_mut().ok_or("Gemini Live session is unavailable.")?;
            if input.streamed {
                if let Some(text) = circled_line(&input) {
                    send_json(&mut warm.ws, json!({ "realtimeInput": { "text": text } })).await?;
                }
                send_json(&mut warm.ws, json!({ "realtimeInput": { "activityEnd": {} } })).await?;
            } else {
                for message in question(&input) {
                    send_json(&mut warm.ws, message).await?;
                }
            }
            Ok::<(), String>(())
        }
        .await;
        if let Err(error) = prelude {
            if !retried && !input.streamed {
                retried = true;
                reconnect_guard(&mut guard, key, model, options).await?;
                continue 'attempt;
            }
            return Err(error);
        }
        let mut held = Held::new();
        let mut transcript = String::new();
        let mut sentence_at = 0u64;
        let mut after_tool = false;
        let mut ending: Option<Instant> = None;
        let mut quiet = Duration::ZERO;
        let mut emitted = 0usize;
        let mut heard_audio = false;
        let mut first_logged = false;
        let mut no_action = NoActionGuard::new();
        let mut goal_guard = GoalGuard::new();
        no_action.user_spoke();
        loop {
            if !live() {
                stop_speaking(&queue, &mut held);
                return Ok(());
            }
            let played = crate::lock_recovering(&queue).played;
            release(&mut held, played, &mut |line| {
                emitted += 1;
                on_line(line);
            });
            if ending.is_some_and(|at| Instant::now() >= at) {
                break;
            }
            let read = {
                let warm = guard.as_mut().ok_or("Gemini Live session is unavailable.")?;
                tokio::time::timeout(TICK, warm.ws.next()).await
            };
            let message = match read {
                Err(_) if quiet >= QUIET_LIMIT => return Err("Gemini Live stopped answering.".into()),
                Err(_) => {
                    quiet += TICK;
                    continue;
                }
                Ok(None) => {
                    if !retried && !input.streamed && emitted == 0 && !heard_audio {
                        retried = true;
                        reconnect_guard(&mut guard, key, model, options).await?;
                        continue 'attempt;
                    }
                    return Err("Gemini Live closed the connection.".into());
                }
                Ok(Some(Err(e))) => {
                    if !retried && !input.streamed && emitted == 0 && !heard_audio {
                        retried = true;
                        reconnect_guard(&mut guard, key, model, options).await?;
                        continue 'attempt;
                    }
                    return Err(format!("Gemini Live broke off: {e}"));
                }
                Ok(Some(Ok(message))) => message,
            };
            quiet = Duration::ZERO;
            let Some(frame) = frame_of(message)? else { continue };
            let warm = guard.as_mut().ok_or("Gemini Live session is unavailable.")?;
            absorb_control(warm, &frame);
            let non_blocking = warm.non_blocking;
            if let Some(calls) = frame["toolCall"]["functionCalls"].as_array() {
                no_action.tool_result();
                let mut responses = Vec::new();
                for call in calls {
                    let id = call["id"].as_str().unwrap_or_default();
                    if let Some(cached) = warm.answered.get(id) {
                        responses.push(cached);
                        continue;
                    }
                    let mut act_picture = None;
                    let result = match (call["name"].as_str(), &hands) {
                        (Some("act"), Some(hands)) => {
                            let steps = call["args"]["steps"].clone();
                            let crate::act::ActResult { report: act_report, photo, first_action_at, .. } = crate::act::call_with_goal(&steps, &goal, live.clone(), hands).await;
                            if !live() {
                                match goal_guard.pause_or_clear() {
                                    GoalInterrupt::Paused => log_live("goal_pause", "interrupted"),
                                    GoalInterrupt::Cleared => log_live("goal_stop", "interrupted"),
                                    GoalInterrupt::None => {}
                                }
                            } else {
                                if first_action_at.is_some() {
                                    no_action.action_ran();
                                    goal_guard.record_act(&steps);
                                }
                                if tools::report_stopped_goal(&act_report) {
                                    match goal_guard.pause_or_clear() {
                                        GoalInterrupt::Paused => log_live("goal_pause", "act_stopped"),
                                        GoalInterrupt::Cleared => log_live("goal_stop", "act_stopped"),
                                        GoalInterrupt::None => {}
                                    }
                                }
                            }
                            if let Some(jpeg) = photo {
                                act_picture = Some(jpeg);
                            }
                            if act_report.chars().count() > 9000 {
                                act_report.chars().take(9000).collect::<String>()
                            } else {
                                act_report
                            }
                        }
                        (Some("assist"), _) => crate::assist::run(&call["args"]).await,
                        (Some("system"), _) => {
                            let args = call["args"].clone();
                            tauri::async_runtime::spawn_blocking(move || crate::system_tool::run(&args))
                                .await
                                .unwrap_or_else(|error| format!("System failed: {error}"))
                        }
                        (Some("delegate"), _) if !options.delegate => DELEGATE_UNAVAILABLE.to_string(),
                        (Some("goal"), _) => match tools::goal_args(&call["args"]) {
                            Err(error) => error,
                            Ok(tools::GoalCommand::Open { text, items }) => {
                                goal_guard.open_with_items(&text, items, Instant::now());
                                log_live("goal_open", "open");
                                "Goal open.".to_string()
                            }
                            Ok(tools::GoalCommand::Step(step)) => match goal_guard.step(step) {
                                Ok(summary) => {
                                    log_live("goal_step", &summary);
                                    summary
                                }
                                Err(error) => error,
                            },
                            Ok(tools::GoalCommand::Met) => {
                                if goal_guard.clear() {
                                    log_live("goal_met", "met");
                                }
                                "Goal met.".to_string()
                            }
                            Ok(tools::GoalCommand::Stop) => {
                                if goal_guard.clear() {
                                    log_live("goal_stop", "stop");
                                }
                                "Goal stopped.".to_string()
                            }
                        },
                        (Some("task"), _) => match crate::executor::TaskSpec::parse(&call["args"]) {
                            Err(error) => error,
                            Ok(spec) => match app {
                                Some(app) => match crate::jobs::enqueue_local_task(app, spec, None, "", "") {
                                    Ok(job) => {
                                        crate::jobs::start_delegate_job(app, &job.id);
                                        json!({ "started": job.id }).to_string()
                                    }
                                    Err(error) => error,
                                },
                                None => "The Brain is not available here.".to_string(),
                            },
                        },
                        (Some("delegate_reply"), _) => {
                            let job_id = call["args"]["job_id"].as_str().unwrap_or_default();
                            let answer = call["args"]["answer"].as_str().unwrap_or_default();
                            match crate::hermes::reply_pending(job_id, answer) {
                                Ok(message) => message,
                                Err(error) if error.contains("No Hermes question") => crate::jobs::answer_task(job_id, answer).unwrap_or(error),
                                Err(error) => error,
                            }
                        }
                        (Some("delegate"), _) => match tools::delegate_args(&call["args"]) {
                            Err(error) => error,
                            Ok((task, needs_screen)) => {
                                let settings = app.map(crate::brain::load_settings);
                                let hermes_ready = settings.as_ref().is_some_and(|settings| settings.delegate_hermes) && crate::hermes::configured();
                                let backup_ready = settings.as_ref().is_some_and(|settings| crate::brain::adapter::configured_backup(settings).is_some());
                                match crate::jobs::delegate_route(needs_screen, hermes_ready, backup_ready) {
                                    None if needs_screen => "Tasks that need this PC's screen need a backup brain: choose one in Settings, Brain, Long tasks and backup.".to_string(),
                                    None => "Long tasks need a main model: choose one in Settings, Brain, Long tasks and backup.".to_string(),
                                    Some(crate::jobs::DelegateRoute::Hermes) => match crate::hermes::run_task(&task).await {
                                        Ok(output) => delegate_result(&[output.trim().to_string()], Ok(())),
                                        Err(error) => delegate_result(&[], Err(error)),
                                    },
                                    Some(crate::jobs::DelegateRoute::Backup) => match (app, hands.clone()) {
                                        (Some(app), Some(hands)) => {
                                            let delegate_input = TurnInput { history: input.history.clone(), text: Some(task), wav: None, jpeg: input.jpeg.clone(), circled: None, items: input.items.clone(), pixel_signature: input.pixel_signature.clone(), screen: input.screen.clone(), streamed: false, read_only: false, notices: Vec::new() };
                                            let mut said = Vec::new();
                                            match crate::brain::turn(app, delegate_input, live.clone(), hands, |line| {
                                                if !line.say.is_empty() {
                                                    said.push(line.say);
                                                }
                                            })
                                            .await
                                            {
                                                Ok(()) => delegate_result(&said, Ok(())),
                                                Err(error) => delegate_result(&said, Err(error)),
                                            }
                                        }
                                        _ => "The Brain is not available here.".to_string(),
                                    },
                                }
                            }
                        },
                        _ => "That tool is not available here.".to_string(),
                    };
                    let mut response = json!({ "id": call["id"], "name": call["name"], "response": { "result": result } });
                    if non_blocking {
                        match call["name"].as_str() {
                            Some("task" | "goal") => response["scheduling"] = json!("SILENT"),
                            Some("delegate") => response["scheduling"] = json!("WHEN_IDLE"),
                            _ => {}
                        }
                    }
                    warm.answered.remember(id, response.clone());
                    responses.push(with_picture(response, act_picture.as_deref()));
                }
                send_json(&mut warm.ws, json!({ "toolResponse": { "functionResponses": responses } })).await?;
                after_tool = true;
            }
            let content = &frame["serverContent"];
            if content["modelTurn"].is_object() || content["outputTranscription"].is_object() {
                after_tool = false;
                ending = None;
                no_action.model_activity();
            }
            for part in content["modelTurn"]["parts"].as_array().into_iter().flatten() {
                if let Some(data) = part["inlineData"]["data"].as_str() {
                    let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap_or_default();
                    if !bytes.is_empty() && !first_logged {
                        first_logged = true;
                        eprintln!("charlie live: first audio in {} ms", turn_started.elapsed().as_millis());
                    }
                    if !bytes.is_empty() {
                        heard_audio = true;
                    }
                    crate::lock_recovering(&queue).push_pcm(&bytes);
                }
            }
            if let Some(text) = content["outputTranscription"]["text"].as_str() {
                no_action.output(text);
                let (played_now, pushed_now) = {
                    let q = crate::lock_recovering(&queue);
                    (q.played, q.pushed)
                };
                if transcript.trim().is_empty() {
                    sentence_at = played_now.max(pushed_now.saturating_sub(playback::RATE as u64 / 2));
                }
                transcript.push_str(text);
                for say in take_sentences(&mut transcript) {
                    let mark = sentence_at;
                    hold(&mut held, mark, Line { say, draw: Vec::new(), act: Vec::new(), next: Vec::new(), task: None });
                    sentence_at = crate::lock_recovering(&queue).pushed;
                }
            }
            if content["interrupted"] == true {
                no_action.interrupt();
                stop_speaking(&queue, &mut held);
                clear_graphics(app);
                transcript.clear();
                sentence_at = 0;
                after_tool = false;
                ending = None;
            }
            if content["turnComplete"] == true {
                let nudge = no_action.turn_complete();
                if let Some(claim) = nudge {
                    if live() {
                        let rest = transcript.trim().to_string();
                        transcript.clear();
                        if !rest.is_empty() {
                            hold(&mut held, sentence_at, Line { say: rest, draw: Vec::new(), act: Vec::new(), next: Vec::new(), task: None });
                        }
                        send_json(&mut warm.ws, nudge_message(&claim)).await?;
                        log_nudge_no_action(&claim);
                        after_tool = false;
                        ending = None;
                        continue;
                    }
                }
                if after_tool {
                    after_tool = false;
                    ending = Some(Instant::now() + AFTER_TOOL_WAIT);
                } else if live() {
                    match goal_guard.turn_complete(Instant::now(), None) {
                        GoalDecision::None => break,
                        GoalDecision::Continue { text, count } => {
                            send_json(&mut warm.ws, goal_continue_message(&text)).await?;
                            log_live("goal_continue", &format!("round={count}"));
                            after_tool = false;
                            ending = None;
                            continue;
                        }
                        GoalDecision::Cleared { reason } => {
                            log_live("goal_stop", reason);
                            break;
                        }
                        GoalDecision::Stuck { text, reason } => {
                            send_json(&mut warm.ws, goal_stuck_message(&text)).await?;
                            log_live("goal_stuck", reason);
                            break;
                        }
                    }
                } else {
                    match goal_guard.pause_or_clear() {
                        GoalInterrupt::Paused => log_live("goal_pause", "interrupted"),
                        GoalInterrupt::Cleared => log_live("goal_stop", "interrupted"),
                        GoalInterrupt::None => {}
                    }
                    break;
                }
            }
        }
        let rest = transcript.trim().to_string();
        if !rest.is_empty() {
            hold(&mut held, sentence_at, Line { say: rest, draw: Vec::new(), act: Vec::new(), next: Vec::new(), task: None });
        }
        let left = crate::lock_recovering(&queue).len();
        let deadline = Instant::now() + Duration::from_secs_f64(left as f64 / f64::from(playback::RATE)) + Duration::from_secs(1);
        loop {
            if !live() {
                stop_speaking(&queue, &mut held);
                return Ok(());
            }
            let (empty, played) = {
                let q = crate::lock_recovering(&queue);
                (q.len() == 0, q.played)
            };
            release(&mut held, played, &mut |line| {
                emitted += 1;
                on_line(line);
            });
            if empty || Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        release(&mut held, u64::MAX, &mut |line| {
            emitted += 1;
            on_line(line);
        });
        tokio::time::sleep(SPEAKER_TAIL).await;
        if let Some(warm) = guard.as_mut() {
            warm.last_used = Instant::now();
        }
        return Ok(());
    }
}

/// Live models that hold a spoken conversation; transcription, translation and robotics models cannot answer a question aloud.
fn conversational(id: &str) -> bool {
    !["transcribe", "translate", "robotics"].iter().any(|word| id.contains(word))
}

/// The Gemini models that can hold a Live session, for Settings and onboarding.
#[tauri::command]
pub async fn live_models(app: AppHandle, key: Option<String>, base_url: Option<String>) -> Result<Vec<String>, String> {
    let key = crate::brain::google_live_key_for(&app, base_url.as_deref(), key.as_deref())?;
    let body: Value = crate::brain::get_json(MODELS_URL, ("x-goog-api-key", key)).await?;
    let mut models: Vec<String> = body["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["supportedGenerationMethods"].as_array().is_some_and(|methods| methods.iter().any(|x| x == "bidiGenerateContent")))
        .filter_map(|m| m["name"].as_str().map(|n| n.trim_start_matches("models/").to_string()))
        .filter(|id| conversational(id))
        .collect();
    models.sort();
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::behavior::ControlMode;

    /// Asks the real Gemini Live with the key saved in Settings: `cargo test --lib live_smoke -- --ignored`, optionally with CHARLIE_LIVE_MODEL.
    #[test]
    #[ignore = "talks to Gemini Live with the saved key"]
    fn live_smoke() {
        let dir = std::path::PathBuf::from(std::env::var("APPDATA").unwrap()).join("dev.charlie.app");
        let sealed = std::fs::read(dir.join("brain.key")).unwrap();
        let key = String::from_utf8(crate::platform::keystore::dpapi_unprotect(&sealed).unwrap()).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let model = std::env::var("CHARLIE_LIVE_MODEL").unwrap_or_else(|_| {
            let body = runtime.block_on(crate::brain::get_json(MODELS_URL, ("x-goog-api-key", key.clone()))).unwrap();
            let names: Vec<String> = body["models"].as_array().unwrap().iter().filter(|m| m["supportedGenerationMethods"].as_array().is_some_and(|x| x.iter().any(|v| v == "bidiGenerateContent"))).map(|m| m["name"].as_str().unwrap().trim_start_matches("models/").to_string()).filter(|id| conversational(id)).collect();
            println!("live models: {names:?}");
            names[0].clone()
        });
        println!("using {model}");
        // CHARLIE_LIVE_WAV asks with a 16 kHz mono recording instead of text, as hold-to-talk does.
        let wav = std::env::var("CHARLIE_LIVE_WAV").ok().filter(|path| !path.is_empty()).map(|path| {
            let bytes = std::fs::read(path).unwrap();
            let at = bytes.windows(4).position(|w| w == b"data").unwrap() + 8;
            let samples: Vec<f32> = bytes[at..].as_chunks::<2>().0.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0).collect();
            crate::companion::mic_wav(&samples, 16_000)
        });
        let question = std::env::var("CHARLIE_ASK").unwrap_or_else(|_| "Say hello in five words and circle the middle of the screen.".into());
        let text = wav.is_none().then_some(question);
        let monitor = crate::platform::monitors::active_monitor_rect().expect("monitor");
        let (jpeg, _, frame) = crate::platform::screen_capture::capture_question(monitor).expect("screen capture");
        let items = crate::act::use_items(Some(crate::act::screen_items(monitor, frame.as_ref(), &crate::act::Focus::default()))).unwrap();
        let runs: usize = std::env::var("CHARLIE_LIVE_RUNS").ok().and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
        let streamed_probe = std::env::var("CHARLIE_LIVE_STREAM").as_deref() == Ok("1") && wav.is_some();
        let mut lines = Vec::new();
        for run in 1..=runs {
            let no_hands: Option<crate::act::Hands<fn(crate::act::Status)>> = None;
            let started = Instant::now();
            lines.clear();
            if streamed_probe {
                let pcm = self::pcm(wav.as_deref().unwrap()).expect("wav pcm").0.to_vec();
                let input = TurnInput { history: Vec::new(), text: None, wav: None, jpeg: Some(jpeg.clone()), circled: None, items: Some(items.clone()), pixel_signature: None, screen: None, streamed: true, read_only: false, notices: Vec::new() };
                runtime.block_on(async {
                    let mut guard = acquire_session(&key, &model, &LiveOptions::default()).await.unwrap();
                    send_json(&mut guard.as_mut().unwrap().ws, json!({ "clientContent": { "turns": [{ "role": "user", "parts": [{ "text": items.as_str() }] }], "turnComplete": false } })).await.unwrap();
                    if let Some(jpeg) = &input.jpeg {
                        send_json(&mut guard.as_mut().unwrap().ws, picture_note(jpeg)).await.unwrap();
                    }
                    send_json(&mut guard.as_mut().unwrap().ws, json!({ "realtimeInput": { "activityStart": {} } })).await.unwrap();
                    for chunk in pcm.chunks(1280) {
                        let data = base64::engine::general_purpose::STANDARD.encode(chunk);
                        send_json(&mut guard.as_mut().unwrap().ws, json!({ "realtimeInput": { "audio": { "mimeType": "audio/pcm;rate=16000", "data": data } } })).await.unwrap();
                        tokio::time::sleep(Duration::from_millis(40)).await;
                    }
                    drop(guard);
                    let released = Instant::now();
                    ask(&key, &model, input, || true, no_hands, |line| lines.push(line)).await.unwrap();
                    println!("release to reply {} ms", released.elapsed().as_millis());
                });
            } else {
                let input = TurnInput { history: Vec::new(), text: text.clone(), wav: wav.clone(), jpeg: Some(jpeg.clone()), circled: None, items: Some(items.clone()), pixel_signature: None, screen: None, streamed: false, read_only: false, notices: Vec::new() };
                runtime.block_on(ask(&key, &model, input, || true, no_hands, |line| lines.push(line))).unwrap();
            }
            println!("run {run}: {} ms to reply", started.elapsed().as_millis());
        }
        for line in &lines {
            let named = |id: Option<usize>| id.and_then(crate::act::item_line).unwrap_or_default();
            println!("said {} chars; marks {:?}", line.say.chars().count(), line.draw.iter().map(|op| (op.kind.clone(), op.id, named(op.id), op.x, op.y)).collect::<Vec<_>>());
        }
        assert!(lines.iter().any(|l| !l.say.is_empty()));
    }

    #[test]
    fn only_conversational_live_models_are_offered() {
        assert!(conversational("gemini-4-live") && conversational("gemini-2.5-flash-native-audio-latest"));
        assert!(!conversational("gemini-3.5-transcribe-live") && !conversational("gemini-4-live-translate") && !conversational("gemini-robotics-er-2-streaming-preview"));
    }

    #[test]
    fn held_lines_wait_for_their_point_in_the_voice() {
        let line = |say: &str| Line { say: say.into(), draw: Vec::new(), act: Vec::new(), next: Vec::new(), task: None };
        let mut held: Held = [(0, line("a")), (100, line("b"))].into();
        let mut out = Vec::new();
        release(&mut held, 50, &mut |line| out.push(line.say));
        assert_eq!(out, ["a"]);
        release(&mut held, 100, &mut |line| out.push(line.say));
        assert_eq!(out, ["a", "b"]);
    }

    #[test]
    fn barge_in_drops_queued_voice_and_held_lines_at_once() {
        let queue = StdMutex::new(playback::Queue::default());
        crate::lock_recovering(&queue).push_pcm(&[0x00, 0x40].repeat(1024));
        let mut held: Held = [(100, Line { say: "later".into(), draw: Vec::new(), act: Vec::new(), next: Vec::new(), task: None })].into();
        stop_speaking(&queue, &mut held);
        let q = crate::lock_recovering(&queue);
        assert_eq!(q.len(), 0);
        assert_eq!(q.played, q.pushed, "cleared audio counts as heard");
        assert!(held.is_empty(), "held captions and marks are dropped with the voice");
    }

    #[test]
    fn sentences_are_released_as_they_finish() {
        let mut text = "Sure. The Save button is top left! It".to_string();
        assert_eq!(take_sentences(&mut text), ["Sure.", "The Save button is top left!"]);
        assert_eq!(text, "It");
        let mut version = "Version 2.5 works".to_string();
        assert!(take_sentences(&mut version).is_empty());
    }

    #[test]
    fn a_spoken_question_is_one_bracketed_turn_after_its_context() {
        let wav = crate::companion::mic_wav(&[0.1; 72_000], 48_000);
        let input = TurnInput { history: Vec::new(), text: None, wav: Some(wav), jpeg: Some(vec![1]), circled: None, items: None, pixel_signature: None, screen: None, streamed: false, read_only: false, notices: Vec::new() };
        let out = question(&input);
        assert_eq!(out[0]["clientContent"]["turns"][0]["parts"][0]["inlineData"]["mimeType"], "image/jpeg");
        assert_eq!(out[0]["clientContent"]["turnComplete"], false);
        assert!(out[1]["realtimeInput"]["activityStart"].is_object());
        assert_eq!(out[2]["realtimeInput"]["audio"]["mimeType"], "audio/pcm;rate=16000");
        assert_eq!(out.len(), 5, "screenshot, start, two chunks, end");
        assert!(out[4]["realtimeInput"]["activityEnd"].is_object());
    }

    #[test]
    fn a_typed_question_completes_its_turn() {
        let input = TurnInput { history: Vec::new(), text: Some("hi".into()), wav: None, jpeg: None, circled: None, items: None, pixel_signature: None, screen: None, streamed: false, read_only: false, notices: Vec::new() };
        let out = question(&input);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["clientContent"]["turnComplete"], true);
        assert_eq!(out[0]["clientContent"]["turns"][0]["parts"][0]["text"], "hi");
    }

    #[test]
    fn live_and_classic_schemas_share_actions_states_and_system_tool() {
        let classic = crate::brain::reply_schema();
        let classic_step = &classic["properties"]["act"]["items"];
        assert_eq!(classic_step["properties"]["action"]["enum"], json!(crate::act::ACTIONS));
        assert_eq!(classic_step["properties"]["state"]["enum"], json!(crate::act::STATES));
        for delegate in [false, true] {
            let value = setup_with("gemini-4-live", None, true, &SetupOptions { delegate, ..SetupOptions::default() });
            let tools = value["setup"]["tools"][0]["functionDeclarations"].as_array().unwrap();
            let names: Vec<&str> = tools.iter().filter_map(|tool| tool["name"].as_str()).collect();
            assert!(names.contains(&"assist") && names.contains(&"system"), "{names:?}");
            let act = tools.iter().find(|tool| tool["name"] == "act").unwrap();
            let step = &act["parameters"]["properties"]["steps"]["items"];
            assert_eq!(step["properties"]["action"]["enum"], json!(crate::act::ACTIONS));
            assert_eq!(step["properties"]["state"]["enum"], json!(crate::act::STATES));
            assert!(step["properties"].get("args").is_none(), "Gemini schema has no free-form object; Live uses dedicated tools");
            for property in ["w", "h", "color", "tolerance", "duration", "until", "steps", "then", "at", "on"] {
                assert!(step["properties"][property].is_object(), "live step schema missing {property}");
            }
            assert_eq!(step["properties"]["until"]["type"], "OBJECT");
            assert_eq!(step["properties"]["steps"]["type"], "ARRAY");
            let system = tools.iter().find(|tool| tool["name"] == "system").unwrap();
            let description = crate::system_tool::description(crate::system_tool::OPS);
            assert_eq!(system["description"], description);
            for op in crate::system_tool::OPS {
                assert!(description.contains(op), "system tool description missing {op}: {description}");
            }
            let params = &system["parameters"];
            assert_eq!(params["type"], "OBJECT");
            assert_eq!(params["required"], json!(["op"]));
            assert_eq!(params["properties"]["op"]["enum"], json!(crate::system_tool::OPS));
            for field in ["action", "state", "percent", "app", "target", "ssid", "path", "content", "mode", "text"] {
                assert!(params["properties"][field].is_object(), "system parameter missing {field}");
            }
            assert_eq!(params["properties"]["percent"]["type"], "NUMBER");
        }
    }

    #[test]
    fn non_blocking_setup_declares_behavior_and_fallback_omits_it() {
        let value = setup_with("gemini-4-live", None, true, &SetupOptions::default());
        let tools = value["setup"]["tools"][0]["functionDeclarations"].as_array().unwrap();
        for name in ["delegate", "task", "goal"] {
            let tool = tools.iter().find(|tool| tool["name"] == name).unwrap_or_else(|| panic!("missing {name}"));
            assert_eq!(tool["behavior"], "NON_BLOCKING", "{name}");
        }
        let goal = tools.iter().find(|tool| tool["name"] == "goal").unwrap();
        assert_eq!(goal["parameters"]["required"], json!(["state"]));
        assert_eq!(goal["parameters"]["properties"]["state"]["enum"], json!(["open", "step", "met", "stop"]));
        assert_eq!(goal["parameters"]["properties"]["text"]["type"], "STRING");
        assert_eq!(goal["parameters"]["properties"]["items"]["items"]["type"], "STRING");
        assert_eq!(goal["parameters"]["properties"]["done"]["type"], "INTEGER");
        assert_eq!(goal["parameters"]["properties"]["current"]["type"], "INTEGER");
        let task = tools.iter().find(|tool| tool["name"] == "task").unwrap();
        assert_eq!(task["parameters"]["required"], json!(["goal"]));
        assert_eq!(task["parameters"]["properties"]["checklist"]["items"]["type"], "STRING");
        assert_eq!(task["parameters"]["properties"]["data_needed"]["items"]["type"], "STRING");
        let delegate = tools.iter().find(|tool| tool["name"] == "delegate").unwrap();
        assert_eq!(delegate["parameters"]["required"], json!(["task", "needs_screen"]));
        assert_eq!(delegate["parameters"]["properties"]["needs_screen"]["type"], "BOOLEAN");
        let reply = tools.iter().find(|tool| tool["name"] == "delegate_reply").expect("delegate_reply declared");
        assert_eq!(reply["parameters"]["required"], json!(["job_id", "answer"]));
        assert!(reply.get("behavior").is_none(), "only delegate, task and goal are async");
        let fallback = setup_with("gemini-4-live", None, true, &SetupOptions { non_blocking: false, ..SetupOptions::default() });
        let tools = fallback["setup"]["tools"][0]["functionDeclarations"].as_array().unwrap();
        for name in ["delegate", "task", "goal"] {
            let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
            assert!(tool.get("behavior").is_none(), "fallback {name} uses blocking declarations");
        }
        assert!(non_blocking_rejected("Gemini Live setup error: Invalid JSON payload received. Unknown name \"behavior\""));
        assert!(non_blocking_rejected("Gemini Live setup error: NON_BLOCKING tool behavior is not supported"));
        assert!(!non_blocking_rejected("Gemini Live setup error: API key not valid"));
        assert!(!non_blocking_rejected("Gemini Live closed the connection during setup."));
    }

    #[test]
    fn warm_setup_asks_for_resumption_compression_and_delegate() {
        let value = setup("gemini-4-live", Some("handle-1"), false);
        let body = &value["setup"];
        assert_eq!(body["sessionResumption"]["handle"], "handle-1");
        assert!(body["contextWindowCompression"]["slidingWindow"].is_object());
        assert_eq!(body["realtimeInputConfig"]["activityHandling"], "START_OF_ACTIVITY_INTERRUPTS");
        assert_eq!(body["realtimeInputConfig"]["automaticActivityDetection"]["disabled"], true);
        assert!(body["inputAudioTranscription"].is_null(), "hold-to-talk does not stream input transcription");
        let tools = body["tools"][0]["functionDeclarations"].as_array().unwrap();
        let names: Vec<_> = tools.iter().filter_map(|tool| tool["name"].as_str()).collect();
        assert!(names.contains(&"assist") && names.contains(&"act") && names.contains(&"task") && names.contains(&"goal") && names.contains(&"delegate"), "{names:?}");
        assert!(["draw", "draw3d", "ui"].iter().all(|removed| !names.contains(removed)), "{names:?}");
        let blocks = body["tools"].as_array().unwrap();
        assert_eq!(blocks.len(), 1, "no Google Search grounding: it has its own quota and breaks connects without it");
        let assist = tools.iter().find(|tool| tool["name"] == "assist").unwrap();
        assert_eq!(
            assist["description"],
            "Local assistant on this PC: current time/date/UTC offset, timers, alarms, reminders, stopwatch, note lists, shared-bank memory recall/remember/edit/forget/undo/reflect/list documents, learn (save a lesson from the user's correction), web search/fetch, learned skills, timeline, and safe parallel exploration of unknown apps/sites. Instant, no clicking."
        );
        let params = &assist["parameters"];
        assert_eq!(params["type"], "OBJECT");
        assert_eq!(params["required"], json!(["action"]));
        let actions = params["properties"]["action"]["enum"].as_array().unwrap();
        assert_eq!(json!(crate::assist::ACTIONS), json!(actions), "assist schema enum must be the registered actions");
        for action in [
            "now", "timer", "alarm", "remind", "stopwatch", "list", "cancel", "note", "search", "recall", "remember", "learn", "forget", "edit_memory",
            "undo_memory", "reflect", "list_documents", "skills", "forget_skill", "timeline", "fetch", "explore",
        ] {
            assert!(actions.iter().any(|value| value == action), "assist action missing {action}");
        }
        for field in ["seconds", "at", "label", "text", "state", "id", "list", "tags", "offset", "limit"] {
            assert!(params["properties"][field].is_object(), "assist parameter missing {field}");
        }
        assert_eq!(params["properties"]["seconds"]["type"], "NUMBER");
        assert_eq!(params["properties"]["at"]["type"], "STRING");
        assert!(setup("m", None, false)["setup"]["sessionResumption"].as_object().is_some_and(|map| map.is_empty()));
    }

    #[test]
    fn held_lines_keep_playback_order_when_a_tool_graphic_precedes_the_first_sentence() {
        let mut held = Held::new();
        hold(&mut held, 500, Line { say: String::new(), draw: Vec::new(), act: Vec::new(), next: Vec::new(), task: None });
        hold(&mut held, 100, Line { say: "hi".into(), draw: Vec::new(), act: Vec::new(), next: Vec::new(), task: None });
        let mut said = Vec::new();
        release(&mut held, 499, &mut |line| said.push(line.say));
        assert!(said.is_empty(), "the sentence must not jump ahead of the already queued graphic");
        release(&mut held, 500, &mut |line| said.push(line.say));
        assert_eq!(said, ["", "hi"]);
        assert!(held.is_empty());
    }

    #[test]
    fn a_repeated_tool_call_id_returns_its_first_answer() {
        let mut ledger = ToolLedger::default();
        assert!(ledger.get("call-1").is_none());
        ledger.remember("call-1", json!({ "id": "call-1", "response": { "result": "shown" } }));
        assert_eq!(ledger.get("call-1").unwrap()["response"]["result"], "shown");
        ledger.remember("call-1", json!({ "id": "call-1", "response": { "result": "twice" } }));
        assert_eq!(ledger.get("call-1").unwrap()["response"]["result"], "shown");
        assert!(ledger.reserve("call-2"));
        assert!(!ledger.reserve("call-2"));
        ledger.clear_pending();
        assert!(ledger.reserve("call-2"), "interrupted calls can be answered after a resend");
        for i in 0..70 {
            ledger.remember(&format!("c{i}"), json!({ "id": i }));
        }
        assert!(ledger.get("call-1").is_none(), "ledger stays bounded");
        assert!(ledger.get("c69").is_some());
    }

    #[test]
    fn warm_session_closes_after_five_idle_minutes() {
        assert_eq!(IDLE_CLOSE, Duration::from_secs(300));
    }

    #[test]
    fn live_prompt_uses_exact_points_without_draw_instructions() {
        assert!(!PROMPT.contains("1280x720 canvas over the screenshot"));
        assert!(!PROMPT.contains("draw3d"));
        assert!(!PROMPT.contains("Live UI kit"));
        assert!(PROMPT.contains("click that exact point"));
        assert!(PROMPT.contains("save the takeaway with assist learn"), "corrections become lessons");
        assert!(PROMPT.contains("use the page's own search box, filters, tabs and sort buttons"), "sites are searched and filtered on the page, not through the address bar");
        assert!(PROMPT.contains("then answer that same question from the new screen"), "an act toward a question ends in the answer");
        assert!(PROMPT.contains("innermost thing the user is looking at"), "close it means the picture or dialog, not the window");
        assert!(PROMPT.contains("pick one and give the visible reason"), "an either-or question gets a pick, not a dodge");
        assert!(PROMPT.contains("means really show it: open it with act"), "show me acts instead of claiming it did");
        assert!(PROMPT.contains("unless an act result shows it"), "no claimed actions without an act");
        assert!(!PROMPT.contains("0..1000 across the desktop"));
        assert!(PROMPT.contains("Long, slow, many-screen jobs"));
        assert!(PROMPT.contains("call `goal` open first"));
        assert!(!PROMPT.contains("for games keep playing round after round"));
    }

    #[test]
    fn setup_sends_speech_config() {
        let both = setup_with("gemini-4-live", None, true, &SetupOptions { voice: "Puck", language: "en-US", delegate: false, ..SetupOptions::default() });
        let speech = &both["setup"]["generationConfig"]["speechConfig"];
        assert_eq!(speech["voiceConfig"]["prebuiltVoiceConfig"]["voiceName"], "Puck");
        assert_eq!(speech["languageCode"], "en-US");
        let voice_only = setup_with("gemini-4-live", None, true, &SetupOptions { voice: "Kore", ..SetupOptions::default() });
        let speech = &voice_only["setup"]["generationConfig"]["speechConfig"];
        assert_eq!(speech["voiceConfig"]["prebuiltVoiceConfig"]["voiceName"], "Kore");
        assert!(speech.get("languageCode").is_none(), "empty language stays Gemini's default");
        let language_only = setup_with("gemini-4-live", None, true, &SetupOptions { language: "fr-FR", ..SetupOptions::default() });
        let speech = &language_only["setup"]["generationConfig"]["speechConfig"];
        assert_eq!(speech["languageCode"], "fr-FR");
        assert_eq!(speech["voiceConfig"]["prebuiltVoiceConfig"]["voiceName"], setup::DEFAULT_LIVE_VOICE, "empty voice pins the default voice");
        let empty = setup_with("gemini-4-live", None, true, &SetupOptions { voice: "", language: "", ..SetupOptions::default() });
        let speech = &empty["setup"]["generationConfig"]["speechConfig"];
        assert_eq!(speech["voiceConfig"]["prebuiltVoiceConfig"]["voiceName"], setup::DEFAULT_LIVE_VOICE, "always send an explicit voice across reconnects");
        assert!(speech.get("languageCode").is_none());
    }

    #[test]
    fn setup_enables_proactivity_on_native_audio_models_with_fallback() {
        let native = setup_with("gemini-2.5-flash-native-audio-latest", None, true, &SetupOptions::default());
        assert_eq!(native["setup"]["proactivity"]["proactiveAudio"], true);
        let non_native = setup_with("gemini-4-live", None, true, &SetupOptions::default());
        assert!(non_native["setup"].get("proactivity").is_none());
        let hold = setup_with("gemini-2.5-flash-native-audio-latest", None, false, &SetupOptions::default());
        assert!(hold["setup"].get("proactivity").is_none(), "proactivity only runs in continuous hands-free mode");
        let disabled = setup_with("gemini-2.5-flash-native-audio-latest", None, true, &SetupOptions { proactive: false, ..SetupOptions::default() });
        assert!(disabled["setup"].get("proactivity").is_none());
        assert!(proactivity_rejected("Gemini Live setup error: Unknown name \"proactivity\""));
        assert!(proactivity_rejected("proactiveAudio is not supported"));
        assert!(!proactivity_rejected("API key not valid"));
    }

    #[test]
    fn live_setup_appends_capabilities_block_to_system_instruction() {
        let block = "What Charlie can use right now:\n- Memory: local memory only (Hindsight not connected) - use assist recall.";
        let value = setup_with("gemini-4-live", None, true, &SetupOptions { status_block: Some(block.into()), ..SetupOptions::default() });
        let system = value["setup"]["systemInstruction"]["parts"][0]["text"].as_str().unwrap();
        assert!(system.starts_with(PROMPT), "the Live prompt stays first");
        assert!(system.ends_with(block), "the capability block is appended at session setup");
        let gathered = setup("gemini-4-live", None, true);
        let system = gathered["setup"]["systemInstruction"]["parts"][0]["text"].as_str().unwrap();
        assert!(system.contains("What Charlie can use right now:"), "{system}");
        assert!(system.contains("use assist recall") && system.contains("use assist remember"), "{system}");
    }

    #[test]
    fn setup_uses_silence_and_sensitivity() {
        let low = setup_with("gemini-4-live", None, true, &SetupOptions { silence_ms: 700, sensitivity: "low", ..SetupOptions::default() });
        let detection = &low["setup"]["realtimeInputConfig"]["automaticActivityDetection"];
        assert_eq!(detection["endOfSpeechSensitivity"], "END_SENSITIVITY_LOW");
        assert_eq!(detection["silenceDurationMs"], 700);
        assert_eq!(detection["disabled"], false);
        assert_eq!(low["setup"]["realtimeInputConfig"]["activityHandling"], "START_OF_ACTIVITY_INTERRUPTS");
        assert!(low["setup"]["inputAudioTranscription"].is_object());
        let high = setup_with("gemini-4-live", None, true, &SetupOptions { silence_ms: 350, sensitivity: "high", ..SetupOptions::default() });
        let detection = &high["setup"]["realtimeInputConfig"]["automaticActivityDetection"];
        assert_eq!(detection["endOfSpeechSensitivity"], "END_SENSITIVITY_HIGH");
        assert_eq!(detection["silenceDurationMs"], 350);
        let hold = setup_with("gemini-4-live", None, false, &SetupOptions { silence_ms: 350, sensitivity: "high", ..SetupOptions::default() });
        let detection = &hold["setup"]["realtimeInputConfig"]["automaticActivityDetection"];
        assert_eq!(detection["disabled"], true);
        assert!(detection.get("endOfSpeechSensitivity").is_none());
        assert!(hold["setup"].get("inputAudioTranscription").is_none(), "hold mode does not stream input transcription");
        let settings = crate::brain::BrainSettings { live_silence_ms: 1000, live_sensitivity: "high".into(), live_screen: "on_ask".into(), ..Default::default() };
        let options = LiveOptions::from_settings(&settings);
        assert_eq!(options.silence_ms, 1000, "configured silence duration is honored");
        assert_eq!(options.sensitivity, "high");
        assert_eq!(options.screen, "on_ask");
    }

    #[test]
    fn act_tool_text_follows_control_mode() {
        let cases = [
            (ControlMode::Drive, vec!["real mouse and keyboard"]),
            (ControlMode::Background, vec!["ui automation", "without moving the user's mouse", "clicks only"]),
        ];
        for (mode, needles) in cases {
            let value = setup_with("gemini-4-live", None, true, &SetupOptions { control_mode: mode, ..SetupOptions::default() });
            let tools = value["setup"]["tools"][0]["functionDeclarations"].as_array().unwrap();
            let act = tools.iter().find(|tool| tool["name"] == "act").unwrap();
            let description = act["description"].as_str().unwrap().to_lowercase();
            for needle in needles {
                assert!(description.contains(needle), "{mode:?} description missing {needle:?}: {description}");
            }
        }
    }

    #[test]
    fn delegate_hidden_unless_advanced_on() {
        let hidden = setup_with("gemini-4-live", None, true, &SetupOptions { delegate: false, ..SetupOptions::default() });
        let names: Vec<_> = hidden["setup"]["tools"][0]["functionDeclarations"].as_array().unwrap().iter().filter_map(|tool| tool["name"].as_str()).collect();
        assert!(names.contains(&"act"), "{names:?}");
        assert!(!names.contains(&"delegate"), "delegate must stay hidden unless advanced delegation is on");
        let shown = setup_with("gemini-4-live", None, true, &SetupOptions { delegate: true, ..SetupOptions::default() });
        let names: Vec<_> = shown["setup"]["tools"][0]["functionDeclarations"].as_array().unwrap().iter().filter_map(|tool| tool["name"].as_str()).collect();
        assert!(names.contains(&"delegate"), "{names:?}");
        assert!(DELEGATE_UNAVAILABLE.to_lowercase().contains("not available"));
    }

    #[test]
    fn delegate_shown_when_backup_brain_configured() {
        let settings = crate::brain::BrainSettings {
            brain_kind: crate::brain::BrainKind::GeminiLive,
            provider: crate::brain::Provider::Compatible,
            base_url: "http://127.0.0.1:1234/v1".into(),
            model: "qwen".into(),
            backup_brain: Some("local".into()),
            delegate_hermes: false,
            ..Default::default()
        };
        let options = LiveOptions::from_settings(&settings);
        assert!(options.delegate);
        let setup_options = SetupOptions::from_live(&options);
        let shown = setup_with("gemini-4-live", None, true, &setup_options);
        let names: Vec<_> = shown["setup"]["tools"][0]["functionDeclarations"].as_array().unwrap().iter().filter_map(|tool| tool["name"].as_str()).collect();
        assert!(names.contains(&"delegate") && names.contains(&"delegate_reply"), "{names:?}");
    }

    #[test]
    fn resumption_updates_and_go_away_parse_both_wire_spellings() {
        assert_eq!(resumption_handle(&json!({"sessionResumptionUpdate": {"newHandle": "h-1"}})), Some("h-1"));
        assert_eq!(resumption_handle(&json!({"session_resumption_update": {"new_handle": "h-2"}})), Some("h-2"));
        assert_eq!(resumption_handle(&json!({"sessionResumptionUpdate": {"newHandle": ""}})), None);
        assert_eq!(resumption_handle(&json!({"sessionResumptionUpdate": {"newHandle": 5}})), None);
        assert_eq!(resumption_handle(&json!({"session_resumption_update": {"new_handle": null}})), None);
        assert_eq!(resumption_handle(&json!({})), None);
        assert_eq!(resumption_handle(&json!([])), None);
        assert!(go_away_frame(&json!({"goAway": {"timeLeft": "30s"}})));
        assert!(go_away_frame(&json!({"go_away": {}})));
        assert!(go_away_frame(&json!({"goAway": true})));
        assert!(!go_away_frame(&json!({"goAway": null})));
        assert!(!go_away_frame(&json!({"goAway": false})));
        assert!(!go_away_frame(&json!({"goAway": "  "})));
        assert!(!go_away_frame(&json!([])));
        assert!(!go_away_frame(&json!({})));
    }

    #[test]
    fn non_blocking_rejection_matching_is_case_insensitive_and_scoped() {
        for rejected in [
            "Unknown name \"Behavior\"",
            "NON_BLOCKING tool behavior is not supported",
            "non-blocking failed",
            "functionDeclaration invalid",
            "Function Calling unsupported",
            "tool declaration rejected",
        ] {
            assert!(non_blocking_rejected(rejected), "{rejected}");
        }
        for allowed in ["", "API key not valid", "quota exceeded", "tool was not found", "连接失败"] {
            assert!(!non_blocking_rejected(allowed), "{allowed}");
        }
        let setup = setup_with("gemini-4-live", None, true, &SetupOptions::default());
        let tools = setup["setup"]["tools"][0]["functionDeclarations"].as_array().unwrap();
        for tool in tools {
            let name = tool["name"].as_str().unwrap();
            let async_tool = matches!(name, "delegate" | "task" | "goal");
            assert_eq!(tool.get("behavior").is_some(), async_tool, "{name}");
            if async_tool {
                assert_eq!(tool["behavior"], "NON_BLOCKING", "{name}");
            }
        }
    }

    #[test]
    fn job_result_uses_original_tool_response_when_the_session_is_alive() {
        let (tx, mut rx) = mpsc::channel(8);
        let delivered = with_test_live_out(111, Some(tx), || send_job_result(111, "call-1", "delegate", "All done."));
        assert!(delivered);
        let frame = rx.try_recv().expect("tool response");
        assert_eq!(frame["toolResponse"]["functionResponses"][0]["id"], "call-1");
        assert_eq!(frame["toolResponse"]["functionResponses"][0]["response"]["result"], "All done.");
        assert_eq!(frame["toolResponse"]["functionResponses"][0]["scheduling"], "WHEN_IDLE");
        assert!(frame.get("realtimeInput").is_none());
    }

    #[test]
    fn job_result_falls_back_to_the_current_session_after_a_reconnect() {
        let (tx, mut rx) = mpsc::channel(8);
        let delivered = with_test_live_out(222, Some(tx), || send_job_result(111, "call-1", "delegate", "All done."));
        assert!(delivered, "the current session receives the result");
        let frame = rx.try_recv().expect("context turn");
        let text = frame["realtimeInput"]["text"].as_str().expect("realtime text");
        assert!(text.contains("All done."), "{text}");
        assert!(text.contains("Tell the user"), "{text}");
        assert!(frame.get("toolResponse").is_none(), "a reconnected session has no pending call to answer");
    }

    #[test]
    fn job_result_without_a_live_session_is_undelivered() {
        assert!(!with_test_live_out(0, None, || send_job_result(111, "call-1", "delegate", "All done.")));
    }

    #[test]
    fn delegate_question_uses_the_current_session_when_the_original_is_gone() {
        let (tx, mut rx) = mpsc::channel(8);
        let delivered = with_test_live_out(222, Some(tx), || {
            send_delegate_question(111, "job-1", "Run it?", &["once".into(), "deny".into()])
        });
        assert!(delivered);
        let frame = rx.try_recv().expect("question context turn");
        let text = frame["realtimeInput"]["text"].as_str().unwrap();
        assert!(text.contains("Hermes asks (job job-1): Run it?") && text.contains("Choices: once, deny"), "{text}");
    }
}

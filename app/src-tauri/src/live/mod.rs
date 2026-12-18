//! Realtime mode: a warm Gemini Live session with streamed hold-to-talk audio, held captions and marks, barge-in and task delegation to the Brain.

mod playback;
mod continuous;
mod early;
mod guards;
mod screen;
mod setup;
mod tools;
use setup::{setup, setup_with, SetupOptions};
pub(crate) use setup::LiveOptions;
pub(crate) use guards::style_name;

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::AppHandle;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, Mutex, MutexGuard};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, http::HeaderValue, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::behavior::ControlMode;
use crate::brain::{Line, TurnInput};
use crate::draw::draw_ops::RawDrawOp;
use guards::{act_result, delegate_result, log_live, SpeechGuard, DELEGATE_UNAVAILABLE};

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
pub(crate) const PROMPT: &str = concat!(include_str!("../brain/prompt_core.md"), "\n\n", include_str!("prompt.md"));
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

pub(crate) use continuous::{continuous_active, focus_continuous, interrupt_continuous, live_ready, note_continuous, pause_continuous};

/// Island pill controls for the always-listening Realtime session: pause/resume the microphone, or stop the current reply and action.
#[tauri::command]
pub fn live_set_paused(window: tauri::WebviewWindow, app: AppHandle, paused: bool) -> Result<bool, String> {
    crate::require_window(&window, &["island"])?;
    Ok(continuous::live_set_paused(&app, paused))
}

/// Island pill control for screen sharing in the hands-free Realtime session.
#[tauri::command]
pub fn live_set_screen_paused(window: tauri::WebviewWindow, app: AppHandle, paused: bool) -> Result<bool, String> {
    crate::require_window(&window, &["island"])?;
    Ok(continuous::live_set_screen_paused(&app, paused))
}

#[tauri::command]
pub fn live_stop_now(window: tauri::WebviewWindow, app: AppHandle) -> Result<(), String> {
    crate::require_window(&window, &["island"])?;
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

/// The draw tool's marks; a malformed mark is dropped without losing the rest.
fn marks(args: &Value) -> Vec<RawDrawOp> {
    args["marks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|mark| serde_json::from_value(mark.clone()).ok())
        .filter(crate::draw::draw_ops::raw_mark_is_plausible)
        .collect()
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
            parts.push(json!({ "inlineData": { "mimeType": "image/jpeg", "data": b64(jpeg) } }));
        }
        parts.extend(circled.map(|text| json!({ "text": text })));
        parts.extend(input.items.as_deref().map(|text| json!({ "text": text })));
        parts.extend(input.text.as_deref().map(|text| json!({ "text": text })));
        turns.push(json!({ "role": "user", "parts": parts }));
        return vec![json!({ "clientContent": { "turns": turns, "turnComplete": true } })];
    };
    turns.extend(input.items.as_deref().map(|text| json!({ "role": "user", "parts": [{ "text": text }] })));
    let mut out = Vec::new();
    if !turns.is_empty() {
        out.push(json!({ "clientContent": { "turns": turns, "turnComplete": false } }));
    }
    if let Some(jpeg) = &input.jpeg {
        out.push(json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": b64(jpeg) } } }));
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

/// Clears marks/scenes and remembered item-anchored groups on every overlay after an interruption or session end.
pub(crate) fn clear_graphics(app: Option<&AppHandle>) {
    crate::draw::follow::clear();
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
}

static SESSION: OnceLock<Mutex<Option<Warm>>> = OnceLock::new();
static NEXT_SESSION: AtomicU64 = AtomicU64::new(0);

fn session() -> &'static Mutex<Option<Warm>> {
    SESSION.get_or_init(|| Mutex::new(None))
}

fn absorb_control(warm: &mut Warm, frame: &Value) {
    let update = &frame["sessionResumptionUpdate"];
    let handle = update["newHandle"].as_str().or_else(|| frame["session_resumption_update"]["new_handle"].as_str());
    if let Some(handle) = handle.filter(|handle| !handle.is_empty()) {
        warm.resumption = Some(handle.to_string());
    }
    if frame.get("goAway").is_some() || frame.get("go_away").is_some() {
        warm.rotate = true;
    }
}

fn frame_of(message: Message) -> Result<Option<Value>, String> {
    match message {
        Message::Text(text) => Ok(Some(serde_json::from_str(&text).unwrap_or_default())),
        Message::Binary(bytes) => Ok(Some(serde_json::from_slice(&bytes).unwrap_or_default())),
        Message::Close(close) => Err(close.as_ref().map_or_else(|| "Gemini Live closed the connection.".into(), |c| format!("Gemini Live refused: {}", crate::brain::redact(&c.reason)))),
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

async fn open_socket(key: &str, model: &str, resumption: Option<&str>, continuous: bool, options: &LiveOptions) -> Result<Ws, String> {
    let mut request = URL.into_client_request().map_err(|e| e.to_string())?;
    request.headers_mut().insert("x-goog-api-key", HeaderValue::from_str(key.trim()).map_err(|_| "The saved key is not valid.")?);
    let (mut ws, _) = tokio::time::timeout(CONNECT_LIMIT, tokio_tungstenite::connect_async(request))
        .await
        .map_err(|_| "Gemini Live did not answer.".to_string())?
        .map_err(|e| format!("Could not reach Gemini Live: {e}"))?;
    send_json(&mut ws, setup_with(model, resumption, continuous, &SetupOptions::from_live(options))).await?;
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
            return Ok(ws);
        }
    }
}

async fn open_warm(key: &str, model: &str, resumption: Option<String>, continuous: bool, options: &LiveOptions) -> Result<Warm, String> {
    let ws = match open_socket(key, model, resumption.as_deref(), continuous, options).await {
        Ok(ws) => ws,
        Err(first) if resumption.is_some() => open_socket(key, model, None, continuous, options).await.map_err(|error| format!("{first}; {error}"))?,
        Err(error) => return Err(error),
    };
    let speaker = tauri::async_runtime::spawn_blocking(playback::Speaker::open).await.map_err(|e| e.to_string())??;
    let id = NEXT_SESSION.fetch_add(1, Ordering::AcqRel) + 1;
    Ok(Warm { id, key: key.to_string(), model: model.to_string(), options: options.clone(), ws, speaker, resumption: None, rotate: false, answered: ToolLedger::default(), last_used: Instant::now() })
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
        let mut warm = open_warm(key, model, resumption, false, options).await?;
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
    let mut warm = open_warm(key, model, resumption, false, options).await?;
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
pub(crate) fn start_hold(app: AppHandle, generation: u64, monitor: (i32, i32, u32, u32), focus: crate::act::Focus, rx: mpsc::UnboundedReceiver<Vec<i16>>) {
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

async fn run_hold(app: &AppHandle, monitor: (i32, i32, u32, u32), focus: crate::act::Focus, mut rx: mpsc::UnboundedReceiver<Vec<i16>>) -> Result<HoldInfo, String> {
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
        let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
        send_reconnecting(&mut guard, &key, &model, &options, json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } })).await?;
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
        let mut speech = SpeechGuard::new();
        let mut transcript = String::new();
        let mut sentence_at = 0u64;
        let mut after_tool = false;
        let mut ending: Option<Instant> = None;
        let mut quiet = Duration::ZERO;
        let mut emitted = 0usize;
        let mut heard_audio = false;
        let mut first_logged = false;
        loop {
            if !live() {
                stop_speaking(&queue, &mut held);
                return Ok(());
            }
            let (pushed, played) = {
                let q = crate::lock_recovering(&queue);
                (q.pushed, q.played)
            };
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
            if let Some(calls) = frame["toolCall"]["functionCalls"].as_array() {
                let mut responses = Vec::new();
                for call in calls {
                    let id = call["id"].as_str().unwrap_or_default();
                    if let Some(cached) = warm.answered.get(id) {
                        responses.push(cached);
                        continue;
                    }
                    let result = match (call["name"].as_str(), &hands) {
                        (Some("draw"), _) => {
                            let valid = marks(&call["args"]);
                            if valid.is_empty() {
                                "That draw call had no valid marks.".to_string()
                            } else {
                                hold(&mut held, pushed, Line { say: String::new(), draw: valid, act: Vec::new(), scene: Vec::new(), next: Vec::new() });
                                "shown".to_string()
                            }
                        }
                        (Some("draw3d"), _) => {
                            let recipe = call["args"].get("scene").cloned().unwrap_or_else(|| call["args"].clone());
                            match serde_json::from_value::<crate::draw::draw_ops::RawScene3d>(recipe).ok().and_then(|raw| crate::draw::draw_ops::validate_scene_3d(raw).ok()) {
                                Some(scene) => {
                                    hold(&mut held, pushed, Line { say: String::new(), draw: Vec::new(), act: Vec::new(), scene: vec![scene], next: Vec::new() });
                                    "shown".to_string()
                                }
                                None => "That 3D figure recipe was not valid.".to_string(),
                            }
                        }
                        (Some("act"), Some(hands)) => {
                            let steps = call["args"]["steps"].clone();
                            let call_id = call["id"].as_str().unwrap_or_default().to_string();
                            let call_name = call["name"].as_str().unwrap_or_default().to_string();
                            let (step_tx, mut step_rx) = mpsc::unbounded_channel::<String>();
                            let mut call_future = Box::pin(crate::act::call_with_progress(&steps, live.clone(), hands, move |line| {
                                let _ = step_tx.send(line);
                            }));
                            let report = loop {
                                while let Ok(line) = step_rx.try_recv() {
                                    let response = json!({
                                        "id": call_id,
                                        "name": call_name,
                                        "response": { "result": tools::compact_step_result(&line) },
                                    });
                                    send_json(&mut warm.ws, json!({ "toolResponse": { "functionResponses": [response] } })).await?;
                                }
                                match tokio::time::timeout(Duration::from_millis(25), call_future.as_mut()).await {
                                    Ok(result) => {
                                        let crate::act::ActResult { report: act_report, photo, .. } = result;
                                        if let Some(jpeg) = photo {
                                            let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                                            send_json(&mut warm.ws, json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } })).await?;
                                        }
                                        break act_report;
                                    }
                                    Err(_) => continue,
                                }
                            };
                            let list = tools::screen_list_part(&report);
                            if !list.is_empty() {
                                let response = json!({ "id": call_id, "name": call_name, "response": { "result": list } });
                                send_json(&mut warm.ws, json!({ "toolResponse": { "functionResponses": [response] } })).await?;
                            }
                            act_result(&report)
                        }
                        (Some("check"), _) => {
                            let args = call["args"].clone();
                            tauri::async_runtime::spawn_blocking(move || tools::check_tool_result(&args))
                                .await
                                .unwrap_or_else(|error| format!("Check failed: {error}"))
                        }
                        (Some("delegate"), _) if !options.delegate_hermes => DELEGATE_UNAVAILABLE.to_string(),
                        (Some("delegate"), _) => {
                            let task = call["args"]["task"].as_str().unwrap_or_default().trim().to_string();
                            if task.is_empty() {
                                "Delegate needs a task.".to_string()
                            } else if crate::hermes::configured() {
                                match crate::hermes::run_task(&task).await {
                                    Ok(output) => delegate_result(&[output.trim().to_string()], Ok(())),
                                    Err(error) => delegate_result(&[], Err(error)),
                                }
                            } else if let (Some(app), Some(hands)) = (app, hands.clone()) {
                                let delegate_input = TurnInput { history: input.history.clone(), text: Some(task), wav: None, jpeg: input.jpeg.clone(), circled: None, items: input.items.clone(), pixel_signature: input.pixel_signature.clone(), screen: input.screen.clone(), streamed: false, read_only: false };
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
                            } else {
                                "The Brain is not available here.".to_string()
                            }
                        }
                        _ => "That tool is not available here.".to_string(),
                    };
                    let response = json!({ "id": call["id"], "name": call["name"], "response": { "result": result } });
                    warm.answered.remember(id, response.clone());
                    responses.push(response);
                }
                send_json(&mut warm.ws, json!({ "toolResponse": { "functionResponses": responses } })).await?;
                after_tool = true;
            }
            let content = &frame["serverContent"];
            if content["modelTurn"].is_object() || content["outputTranscription"].is_object() {
                after_tool = false;
                ending = None;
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
                    if speech.accepts(&say, Instant::now()) {
                        hold(&mut held, mark, Line { say, draw: Vec::new(), act: Vec::new(), scene: Vec::new(), next: Vec::new() });
                    } else {
                        log_live("sentence_dropped", "near_duplicate");
                        crate::lock_recovering(&queue).drop_from(mark);
                    }
                    sentence_at = crate::lock_recovering(&queue).pushed;
                }
            }
            if content["interrupted"] == true {
                stop_speaking(&queue, &mut held);
                clear_graphics(app);
                transcript.clear();
                sentence_at = 0;
                after_tool = false;
                ending = None;
            }
            if content["turnComplete"] == true {
                if after_tool {
                    after_tool = false;
                    ending = Some(Instant::now() + AFTER_TOOL_WAIT);
                } else {
                    break;
                }
            }
        }
        let rest = transcript.trim().to_string();
        if !rest.is_empty() {
            if speech.accepts(&rest, Instant::now()) {
                hold(&mut held, sentence_at, Line { say: rest, draw: Vec::new(), act: Vec::new(), scene: Vec::new(), next: Vec::new() });
            } else {
                log_live("sentence_dropped", "near_duplicate");
                crate::lock_recovering(&queue).drop_from(sentence_at);
            }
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
                let input = TurnInput { history: Vec::new(), text: None, wav: None, jpeg: Some(jpeg.clone()), circled: None, items: Some(items.clone()), pixel_signature: None, screen: None, streamed: true, read_only: false };
                runtime.block_on(async {
                    let mut guard = acquire_session(&key, &model, &LiveOptions::default()).await.unwrap();
                    send_json(&mut guard.as_mut().unwrap().ws, json!({ "clientContent": { "turns": [{ "role": "user", "parts": [{ "text": items.as_str() }] }], "turnComplete": false } })).await.unwrap();
                    if let Some(jpeg) = &input.jpeg {
                        let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                        send_json(&mut guard.as_mut().unwrap().ws, json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } })).await.unwrap();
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
                let input = TurnInput { history: Vec::new(), text: text.clone(), wav: wav.clone(), jpeg: Some(jpeg.clone()), circled: None, items: Some(items.clone()), pixel_signature: None, screen: None, streamed: false, read_only: false };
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
        let line = |say: &str| Line { say: say.into(), draw: Vec::new(), act: Vec::new(), scene: Vec::new(), next: Vec::new() };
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
        let mut held: Held = [(100, Line { say: "later".into(), draw: Vec::new(), act: Vec::new(), scene: Vec::new(), next: Vec::new() })].into();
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
    fn a_bad_mark_never_costs_the_others() {
        let args = json!({ "marks": [{ "kind": "circle", "x": 10, "y": 20, "w": 30, "h": 30 }, { "kind": "sparkle" }, { "kind": "label" }, { "kind": "connect", "to_id": 2 }] });
        assert_eq!(marks(&args).len(), 2);
    }

    #[test]
    fn a_spoken_question_is_one_bracketed_turn_after_its_context() {
        let wav = crate::companion::mic_wav(&[0.1; 72_000], 48_000);
        let input = TurnInput { history: Vec::new(), text: None, wav: Some(wav), jpeg: Some(vec![1]), circled: None, items: None, pixel_signature: None, screen: None, streamed: false, read_only: false };
        let out = question(&input);
        assert_eq!(out[0]["realtimeInput"]["video"]["mimeType"], "image/jpeg");
        assert!(out[1]["realtimeInput"]["activityStart"].is_object());
        assert_eq!(out[2]["realtimeInput"]["audio"]["mimeType"], "audio/pcm;rate=16000");
        assert_eq!(out.len(), 5, "screenshot, start, two chunks, end");
        assert!(out[4]["realtimeInput"]["activityEnd"].is_object());
    }

    #[test]
    fn a_typed_question_completes_its_turn() {
        let input = TurnInput { history: Vec::new(), text: Some("hi".into()), wav: None, jpeg: None, circled: None, items: None, pixel_signature: None, screen: None, streamed: false, read_only: false };
        let out = question(&input);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["clientContent"]["turnComplete"], true);
        assert_eq!(out[0]["clientContent"]["turns"][0]["parts"][0]["text"], "hi");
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
        assert!(names.contains(&"draw") && names.contains(&"draw3d") && names.contains(&"act") && names.contains(&"delegate"), "{names:?}");
        let draw = tools.iter().find(|tool| tool["name"] == "draw").unwrap();
        let kinds = draw["parameters"]["properties"]["marks"]["items"]["properties"]["kind"]["enum"].as_array().unwrap();
        for kind in ["circle", "frame", "path", "connect", "write", "clear"] {
            assert!(kinds.iter().any(|value| value == kind), "draw schema missing {kind}");
        }
        let three = tools.iter().find(|tool| tool["name"] == "draw3d").unwrap();
        let scene_props = &three["parameters"]["properties"]["scene"]["properties"];
        assert!(scene_props["ttl_ms"].is_object() && scene_props["spin_y"].is_object() && scene_props["clear"].is_object());
        assert!(setup("m", None, false)["setup"]["sessionResumption"].as_object().is_some_and(|map| map.is_empty()));
    }

    #[test]
    fn held_lines_keep_playback_order_when_a_tool_graphic_precedes_the_first_sentence() {
        let mut held = Held::new();
        hold(&mut held, 500, Line { say: String::new(), draw: Vec::new(), act: Vec::new(), scene: Vec::new(), next: Vec::new() });
        hold(&mut held, 100, Line { say: "hi".into(), draw: Vec::new(), act: Vec::new(), scene: Vec::new(), next: Vec::new() });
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
    fn live_prompt_says_canvas() {
        assert!(PROMPT.contains("1280x720 canvas over the screenshot"));
        assert!(PROMPT.contains("never invent x,y coordinates for clicks"));
        assert!(!PROMPT.contains("0..1000 across the desktop"));
    }

    #[test]
    fn setup_sends_speech_config() {
        let both = setup_with("gemini-4-live", None, true, &SetupOptions { voice: "Puck", language: "en-US", delegate_hermes: false, ..SetupOptions::default() });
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
        assert!(speech.get("voiceConfig").is_none(), "empty voice stays Gemini's default");
        let empty = setup_with("gemini-4-live", None, true, &SetupOptions { voice: "", language: "", ..SetupOptions::default() });
        assert!(empty["setup"]["generationConfig"].get("speechConfig").is_none());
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
        assert_eq!(options.silence_ms, 1000);
        assert_eq!(options.sensitivity, "high");
        assert_eq!(options.screen, "on_ask");
    }

    #[test]
    fn act_tool_text_follows_control_mode() {
        let cases = [
            (ControlMode::Drive, vec!["real mouse and keyboard"]),
            (ControlMode::Background, vec!["ui automation", "without moving the user's mouse", "clicks only"]),
            (ControlMode::DryRun, vec!["reports only", "touches nothing"]),
            (ControlMode::Guide, vec!["tells the user what to do"]),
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
        let hidden = setup_with("gemini-4-live", None, true, &SetupOptions { delegate_hermes: false, ..SetupOptions::default() });
        let names: Vec<_> = hidden["setup"]["tools"][0]["functionDeclarations"].as_array().unwrap().iter().filter_map(|tool| tool["name"].as_str()).collect();
        assert!(names.contains(&"act") && names.contains(&"draw") && names.contains(&"draw3d"), "{names:?}");
        assert!(!names.contains(&"delegate"), "delegate must stay hidden unless advanced delegation is on");
        let shown = setup_with("gemini-4-live", None, true, &SetupOptions { delegate_hermes: true, ..SetupOptions::default() });
        let names: Vec<_> = shown["setup"]["tools"][0]["functionDeclarations"].as_array().unwrap().iter().filter_map(|tool| tool["name"].as_str()).collect();
        assert!(names.contains(&"delegate"), "{names:?}");
        assert!(DELEGATE_UNAVAILABLE.to_lowercase().contains("not available"));
    }
}

//! Hands-free Realtime: one persistent Gemini Live session listens continuously through server voice-activity detection, streams changed screen frames, and runs tool calls while the user keeps talking.

use super::*;
use crate::brain::Line;
use crate::draw::draw_ops::{build_draw3d_payload, place_on_items, validate_scene_3d, RawScene3d};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64};
use std::sync::Arc;
use tauri::Emitter;

const OWNER: &str = "live";
const SCREEN_EVERY: Duration = Duration::from_millis(500);
const ITEMS_EVERY: Duration = Duration::from_secs(3);

type Monitor = (i32, i32, u32, u32);
type Sink = early::Sink;

#[derive(Clone)]
pub(crate) struct FocusRequest {
    owner: String,
    monitor: Monitor,
    focus: crate::act::Focus,
}

struct Handle {
    key: String,
    model: String,
    session: u64,
    stop: Arc<AtomicBool>,
    interrupt: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    focus: tokio::sync::broadcast::Sender<FocusRequest>,
    note: tokio::sync::broadcast::Sender<String>,
}

static HANDLE: OnceLock<StdMutex<Option<Handle>>> = OnceLock::new();
static SESSION_ID: AtomicU64 = AtomicU64::new(1);
static TURN_ID: AtomicU32 = AtomicU32::new(1);
static USER_PAUSED: AtomicBool = AtomicBool::new(false);
static FAILURES: OnceLock<StdMutex<(u32, Option<Instant>)>> = OnceLock::new();

fn handle_slot() -> &'static StdMutex<Option<Handle>> {
    HANDLE.get_or_init(|| StdMutex::new(None))
}

fn failures() -> &'static StdMutex<(u32, Option<Instant>)> {
    FAILURES.get_or_init(|| StdMutex::new((0, None)))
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
    crate::lock_recovering(handle_slot()).as_ref().is_some_and(|handle| handle.ready.load(Ordering::Acquire))
}

/// Points the next hands-free reply at this overlay and refreshes its screen context at once (hold-to-talk in Realtime).
pub(crate) fn focus_continuous(owner: &str, monitor: Monitor, focus: crate::act::Focus) {
    if let Some(handle) = crate::lock_recovering(handle_slot()).as_ref() {
        let _ = handle.focus.send(FocusRequest { owner: owner.to_string(), monitor, focus });
    }
    // A receiver exists only while connected; a focus that arrives between reconnects is simply dropped.
}

/// Stops the current spoken reply and any acting run; the ears stay open for the next request.
pub(crate) fn interrupt_continuous() {
    if let Some(handle) = crate::lock_recovering(handle_slot()).as_ref() {
        handle.interrupt.store(true, Ordering::Release);
    }
}

/// Adds a short context note (such as a circled area) to the running hands-free session.
pub(crate) fn note_continuous(text: &str) {
    if let Some(handle) = crate::lock_recovering(handle_slot()).as_ref() {
        let _ = handle.note.send(text.to_string());
    }
}

/// Temporarily drops microphone audio while local dictation owns the mic; the Live session stays warm.
pub(crate) fn pause_continuous(paused: bool) {
    USER_PAUSED.store(paused, Ordering::Release);
    if let Some(handle) = crate::lock_recovering(handle_slot()).as_ref() {
        handle.paused.store(paused, Ordering::Release);
    }
}

/// The island pill for the always-listening Realtime session, with its pause state so the user can pause or stop it.
fn listen_state() -> Value {
    json!({ "kind": "listen", "continuous": true, "paused": USER_PAUSED.load(Ordering::Acquire), "from": OWNER })
}

pub(crate) fn live_set_paused(app: &AppHandle, paused: bool) -> bool {
    pause_continuous(paused);
    if continuous_active() {
        let _ = app.emit_to("island", "notch://state", listen_state());
    }
    paused
}

pub(crate) fn live_stop_now(app: &AppHandle) {
    interrupt_continuous();
    if continuous_active() {
        let _ = app.emit_to("island", "notch://state", listen_state());
    }
}

/// Keeps the hands-free session in step with Settings: Realtime needs a Gemini key and model; Classic stops it.
pub(crate) fn sync(app: &AppHandle) {
    let settings = crate::brain::load_settings(app);
    let realtime = settings.mode == crate::brain::Mode::Realtime;
    // Only touch the protected key material while Realtime actually needs it.
    let key = realtime.then(|| crate::brain::google_key(app)).flatten();
    let desired = realtime && key.is_some() && !settings.live_model.is_empty();
    let mut slot = crate::lock_recovering(handle_slot());
    if let Some(handle) = slot.as_ref() {
        let same = key.as_deref() == Some(handle.key.as_str()) && handle.model == settings.live_model;
        if desired && same && !handle.stop.load(Ordering::Acquire) {
            return;
        }
        handle.stop.store(true, Ordering::Release);
        *slot = None;
    }
    if !desired {
        drop(slot);
        *crate::lock_recovering(failures()) = (0, None);
        return;
    }
    let Some(key) = key else { return };
    let (count, at) = *crate::lock_recovering(failures());
    if count > 0 && at.is_some_and(|at| at.elapsed() < backoff(count)) {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let interrupt = Arc::new(AtomicBool::new(false));
    let ready = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(USER_PAUSED.load(Ordering::Acquire)));
    let (focus, _) = tokio::sync::broadcast::channel(8);
    let (note, _) = tokio::sync::broadcast::channel(8);
    let session = SESSION_ID.fetch_add(1, Ordering::AcqRel) + 1;
    *slot = Some(Handle {
        key: key.clone(),
        model: settings.live_model.clone(),
        session,
        stop: stop.clone(),
        interrupt: interrupt.clone(),
        ready: ready.clone(),
        paused: paused.clone(),
        focus: focus.clone(),
        note: note.clone(),
    });
    drop(slot);
    let app = app.clone();
    let model = settings.live_model;
    tauri::async_runtime::spawn(async move {
        let end = SessionEnd { session, ready: ready.clone(), app: Some(app.clone()) };
        let result = run_session(&app, key, model, stop, interrupt, ready, paused, focus, note).await;
        if let Err(error) = &result {
            eprintln!("charlie live: {error}");
        }
        drop(end);
        if result.is_err() {
            eprintln!("charlie live: hands-free session stopped; retrying later");
            let mut state = crate::lock_recovering(failures());
            let count = (state.0 + 1).min(5);
            *state = (count, Some(Instant::now()));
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

/// Which overlay and monitor the next reply or tool call belongs to.
#[derive(Default)]
struct OwnerState {
    pinned: Option<(String, Monitor)>,
    fresh: bool,
    current: Option<(String, Monitor)>,
}

impl OwnerState {
    /// Hold-to-talk pins the cursor's screen for the next reply.
    fn pin(&mut self, owner: String, monitor: Monitor) {
        self.pinned = Some((owner, monitor));
        self.fresh = true;
    }

    fn preview_target(&self) -> (String, Monitor) {
        let pinned = if self.fresh { self.pinned.clone() } else { None };
        pinned
            .or_else(crate::companion::cursor_overlay)
            .or_else(|| self.pinned.clone())
            .or_else(|| crate::companion::overlay_rects().into_iter().next())
            .unwrap_or_else(|| ("overlay-0".into(), (0, 0, 1920, 1080)))
    }

    /// A new reply follows the cursor's monitor unless an early tool call or push-to-talk already chose one for this turn.
    fn target(&mut self) -> (String, Monitor) {
        self.fresh = false;
        if let Some(current) = self.current.clone() {
            return current;
        }
        let picked = self.preview_target();
        self.current = Some(picked.clone());
        picked
    }

    /// Tool calls belong to the reply in progress; before it starts they preview its target without spending the pin.
    fn target_for_tool(&mut self, turn_active: bool) -> (String, Monitor) {
        if turn_active {
            if let Some(current) = self.current.clone() {
                return current;
            }
        }
        let picked = self.preview_target();
        self.current = Some(picked.clone());
        picked
    }

    /// The monitor the screen loop should watch: the active or pinned reply monitor, or None to follow the cursor.
    fn screen_monitor(&self) -> Option<Monitor> {
        self.current.as_ref().map(|(_, monitor)| *monitor).or_else(|| if self.fresh { self.pinned.as_ref().map(|(_, monitor)| *monitor) } else { None })
    }

    /// A reply ended (or was interrupted): the next one starts fresh from the cursor unless pinned again.
    fn release(&mut self) {
        self.pinned = None;
        self.fresh = false;
        self.current = None;
    }

    /// An interrupt ends the current turn but keeps a fresh push-to-talk pin that arrived with the same gesture.
    fn interrupt(&mut self) {
        self.current = None;
        if !self.fresh {
            self.pinned = None;
        }
    }
}

fn abort_tasks(tasks: &Arc<StdMutex<Vec<tokio::task::JoinHandle<()>>>>) {
    let handles: Vec<_> = std::mem::take(&mut *crate::lock_recovering(tasks));
    for handle in handles {
        handle.abort();
    }
}

#[derive(Default)]
struct SessionView {
    jpeg: Option<Vec<u8>>,
    items: Option<String>,
    monitor: Option<Monitor>,
}

struct ScreenStep {
    jpeg: Option<Vec<u8>>,
    items: Option<String>,
    signature: Vec<u8>,
    changed: bool,
}

fn screen_step(monitor: Monitor, focus: crate::act::Focus, last_signature: Vec<u8>, force: bool, items_due: bool) -> ScreenStep {
    let reading = crate::act::start_items_read();
    let started = Instant::now();
    let shot = crate::platform::screen_capture::capture_question(monitor).ok().filter(|(_, mime, _)| *mime == "image/jpeg");
    let (jpeg, frame) = shot.map_or((None, None), |(bytes, _, frame)| (Some(bytes), frame));
    let signature = frame.as_ref().map(|f| crate::frame_diff::frame_signature(&f.bgra, f.width, f.height)).unwrap_or_default();
    let visual = last_signature.is_empty() || crate::frame_diff::signature_changed(&last_signature, &signature);
    let changed = force || visual || (items_due && jpeg.is_some());
    let items = if changed && (force || items_due) {
        let items = reading.finish(monitor, frame.as_ref(), &focus);
        eprintln!("charlie live: items {} in {} ms", items.len(), started.elapsed().as_millis());
        // Keep the text for delegate/context only: background refreshes must not renumber ids while the model may be acting.
        Some(items.text)
    } else {
        None
    };
    ScreenStep { jpeg, items, signature, changed }
}

async fn send_out(sink: &Sink, value: Value) -> Result<(), String> {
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

fn finish_turn(app: &AppHandle, turn: Turn) {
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
fn emit_line(app: &AppHandle, overlay: &str, monitor: Monitor, turn: u32, index: &mut u32, line: &Line) -> Vec<RawDrawOp> {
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
    loop {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let warm = open_warm(&key, &model, resumption.clone(), true).await?;
        let Warm { ws, speaker, .. } = warm;
        let queue = speaker.queue.clone();
        let (mic_tx, mut mic_rx) = mpsc::unbounded_channel::<Vec<i16>>();
        let mic = crate::companion::mic::start_continuous(mic_tx, paused.clone())?;
        let (sink, mut stream) = ws.split();
        let sink: Sink = Arc::new(Mutex::new(sink));

        let initial_monitor = crate::lock_recovering(&owner).screen_monitor().or_else(crate::platform::monitors::active_monitor_rect).unwrap_or((0, 0, 1920, 1080));
        let initial = tauri::async_runtime::spawn_blocking(move || screen_step(initial_monitor, crate::act::Focus::default(), Vec::new(), true, true)).await;
        if let Ok(step) = initial {
            {
                let mut latest = crate::lock_recovering(&view);
                latest.jpeg = step.jpeg.clone();
                latest.items = step.items.clone();
                latest.monitor = Some(initial_monitor);
            }
            if let Some(jpeg) = &step.jpeg {
                let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                let _ = send_out(&sink, json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } })).await;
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
        let audio = tokio::spawn(async move {
            // Speakers leak Charlie's voice back into the microphone. Keep uploads quiet while the reply plays
            // so Live never hears and answers itself; Ctrl+Alt or Esc stops playback to barge in.
            let mut quiet_until = Instant::now();
            while let Some(chunk) = mic_rx.recv().await {
                if audio_stop.load(Ordering::Acquire) {
                    break;
                }
                let now = Instant::now();
                if crate::lock_recovering(&audio_queue).len() > 0 {
                    quiet_until = now + Duration::from_millis(250);
                    continue;
                }
                if now < quiet_until {
                    continue;
                }
                let bytes: Vec<u8> = chunk.iter().flat_map(|sample| sample.to_le_bytes()).collect();
                let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
                if send_out(&audio_sink, json!({ "realtimeInput": { "audio": { "mimeType": "audio/pcm;rate=16000", "data": data } } })).await.is_err() {
                    break;
                }
            }
        });
        let screen = tokio::spawn(screen_loop(sink.clone(), stop.clone(), focus_tx.subscribe(), view.clone(), owner.clone()));
        let mut note_rx = note_tx.subscribe();
        let note_sink = sink.clone();
        let note_stop = stop.clone();
        let notes = tokio::spawn(async move {
            loop {
                match note_rx.recv().await {
                    Ok(text) => {
                        if note_stop.load(Ordering::Acquire) || send_out(&note_sink, json!({ "realtimeInput": { "text": text } })).await.is_err() {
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
        )
        .await;

        screen.abort();
        notes.abort();
        cancel.store(true, Ordering::Release);
        tool_epoch.fetch_add(1, Ordering::AcqRel);
        abort_tasks(&tasks);
        crate::lock_recovering(&ledger).clear_pending();
        mic.stop();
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

async fn screen_loop(sink: Sink, stop: Arc<AtomicBool>, mut focus_rx: tokio::sync::broadcast::Receiver<FocusRequest>, view: Arc<StdMutex<SessionView>>, owner: Arc<StdMutex<OwnerState>>) {
    let mut last_signature: Vec<u8> = Vec::new();
    let mut last_items_at: Option<Instant> = None;
    let mut force = true;
    loop {
        let mut monitor_override: Option<Monitor> = None;
        let mut focus = crate::act::Focus::default();
        match tokio::time::timeout(SCREEN_EVERY, focus_rx.recv()).await {
            Ok(Ok(request)) => {
                crate::lock_recovering(&owner).pin(request.owner, request.monitor);
                monitor_override = Some(request.monitor);
                focus = request.focus;
                force = true;
            }
            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => force = true,
            _ => {}
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
        let monitor = monitor_override
            .or_else(|| crate::lock_recovering(&owner).screen_monitor())
            .or_else(crate::platform::monitors::active_monitor_rect)
            .or_else(|| crate::lock_recovering(&view).monitor)
            .unwrap_or((0, 0, 1920, 1080));
        let items_due = force || last_items_at.is_none_or(|at| at.elapsed() >= ITEMS_EVERY);
        let last_signature_clone = last_signature.clone();
        let forced = force;
        let step = match tauri::async_runtime::spawn_blocking(move || screen_step(monitor, focus, last_signature_clone, forced, items_due)).await {
            Ok(step) => step,
            Err(_) => continue,
        };
        force = false;
        if !step.changed {
            continue;
        }
        last_signature = step.signature;
        {
            let mut latest = crate::lock_recovering(&view);
            latest.monitor = Some(monitor);
            if let Some(jpeg) = &step.jpeg {
                latest.jpeg = Some(jpeg.clone());
            }
            if let Some(items) = &step.items {
                latest.items = Some(items.clone());
            }
        }
        if let Some(jpeg) = &step.jpeg {
            let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
            if send_out(&sink, json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } })).await.is_err() {
                break;
            }
        }
        if step.items.is_some() {
            // The numbered list lives in the view for delegate and tool context; it is not pushed as a user turn,
            // because Live would answer every refresh on its own.
            last_items_at = Some(Instant::now());
        }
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
    ledger: Arc<StdMutex<ToolLedger>>,
    view: Arc<StdMutex<SessionView>>,
    owner: Arc<StdMutex<OwnerState>>,
    cancel: Arc<AtomicBool>,
    tool_epoch: Arc<AtomicU64>,
    tasks: Arc<StdMutex<Vec<tokio::task::JoinHandle<()>>>>,
    turn_active: Arc<AtomicBool>,
) -> Result<ConnectionEnd, String> {
    let mut held: Held = Held::new();
    let mut transcript = String::new();
    let mut sentence_at = 0u64;
    let mut response_open = false;
    let mut speaking = false;
    let mut turn: Option<Turn> = None;
    let mut index = 0u32;
    let mut resumption: Option<String> = None;
    let mut early = early::EarlyWatch::new();
    loop {
        if stop.load(Ordering::Acquire) {
            stop_speaking(queue, &mut held);
            return Ok(ConnectionEnd::Stopped);
        }
        if interrupt.swap(false, Ordering::AcqRel) {
            stop_speaking(queue, &mut held);
            clear_graphics(Some(app));
            crate::companion::cancel_generation();
            crate::act::clear_resume();
            tool_epoch.fetch_add(1, Ordering::AcqRel);
            abort_tasks(&tasks);
            crate::lock_recovering(&ledger).clear_pending();
            transcript.clear();
            early.reset();
            response_open = false;
            if let Some(done) = turn.take() {
                finish_turn(app, done);
            }
            speaking = false;
            crate::lock_recovering(&owner).interrupt();
            turn_active.store(false, Ordering::Release);
            let _ = app.emit_to("island", "notch://state", listen_state());
        }
        early.tick(Instant::now(), sink, &stop, &tasks);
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
                let _ = app.emit_to("island", "notch://state", json!({ "kind": "speak", "caption": line.say, "from": OWNER }));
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
            if let Some(done) = turn.take() {
                finish_turn(app, done);
            }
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
            handle_tool_calls(app, sink, calls, &ledger, queue, &view, &owner, &stop, &cancel, &tool_epoch, &tasks, &turn_active, &early).await;
        }
        let content = &frame["serverContent"];
        if content.is_null() {
            continue;
        }
        if let Some(text) = content["inputTranscription"]["text"].as_str() {
            early.push(text);
        }
        if content["modelTurn"].is_object() || content["outputTranscription"].is_object() {
            response_open = true;
            speaking = true;
            if turn.is_none() {
                turn = Some(begin_turn(&owner));
                turn_active.store(true, Ordering::Release);
            }
        }
        if let Some(parts) = content["modelTurn"]["parts"].as_array() {
            for part in parts {
                if let Some(data) = part["inlineData"]["data"].as_str() {
                    let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap_or_default();
                    if !bytes.is_empty() {
                        crate::lock_recovering(queue).push_pcm(&bytes);
                    }
                }
            }
        }
        if let Some(text) = content["outputTranscription"]["text"].as_str() {
            if turn.is_none() {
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
                held.push_back((sentence_at, Line { say, draw: Vec::new(), act: Vec::new(), scene: Vec::new(), next: Vec::new() }));
                sentence_at = pushed_now;
            }
        }
        if content["interrupted"] == true {
            stop_speaking(queue, &mut held);
            clear_graphics(Some(app));
            crate::companion::cancel_generation();
            tool_epoch.fetch_add(1, Ordering::AcqRel);
            abort_tasks(&tasks);
            crate::lock_recovering(&ledger).clear_pending();
            transcript.clear();
            early.reset();
            response_open = false;
            speaking = false;
            if let Some(done) = turn.take() {
                finish_turn(app, done);
            }
            crate::lock_recovering(&owner).interrupt();
            turn_active.store(false, Ordering::Release);
            let _ = app.emit_to("island", "notch://state", listen_state());
        }
        if content["turnComplete"] == true {
            response_open = false;
            let rest = transcript.trim().to_string();
            transcript.clear();
            early.reset();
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
async fn handle_tool_calls(
    app: &AppHandle,
    sink: &Sink,
    calls: &[Value],
    ledger: &Arc<StdMutex<ToolLedger>>,
    queue: &Arc<StdMutex<playback::Queue>>,
    view: &Arc<StdMutex<SessionView>>,
    owner: &Arc<StdMutex<OwnerState>>,
    stop: &Arc<AtomicBool>,
    cancel: &Arc<AtomicBool>,
    tool_epoch: &Arc<AtomicU64>,
    tasks: &Arc<StdMutex<Vec<tokio::task::JoinHandle<()>>>>,
    turn_active: &Arc<AtomicBool>,
    early: &early::EarlyWatch,
) {
    let mut responses = Vec::new();
    let epoch = tool_epoch.load(Ordering::Acquire);
    for call in calls {
        let id = call["id"].as_str().unwrap_or_default().to_string();
        let name = call["name"].as_str().unwrap_or_default().to_string();
        let args = call["args"].clone();
        if let Some(cached) = crate::lock_recovering(ledger).get(&id) {
            responses.push(cached);
            continue;
        }
        match name.as_str() {
            "draw" => {
                let stopped = stop.load(Ordering::Acquire) || cancel.load(Ordering::Acquire);
                let valid = marks(&args);
                let result = if stopped {
                    "Stopped.".to_string()
                } else if valid.is_empty() {
                    "That draw call had no valid marks.".to_string()
                } else {
                    let (overlay, monitor) = crate::lock_recovering(owner).target_for_tool(turn_active.load(Ordering::Acquire));
                    let turn = TURN_ID.fetch_add(1, Ordering::AcqRel);
                    let line = Line { say: String::new(), draw: valid, act: Vec::new(), scene: Vec::new(), next: Vec::new() };
                    let mut index = 0;
                    if emit_line(app, &overlay, monitor, turn, &mut index, &line).is_empty() {
                        "That draw call had no valid marks.".to_string()
                    } else {
                        "shown".to_string()
                    }
                };
                let response = json!({ "id": id, "name": name, "response": { "result": result } });
                crate::lock_recovering(ledger).remember(&id, response.clone());
                responses.push(response);
            }
            "draw3d" => {
                let stopped = stop.load(Ordering::Acquire) || cancel.load(Ordering::Acquire);
                let recipe = args.get("scene").cloned().unwrap_or_else(|| args.clone());
                let validated = serde_json::from_value::<RawScene3d>(recipe).ok().and_then(|raw| validate_scene_3d(raw).ok());
                let result = if stopped {
                    "Stopped.".to_string()
                } else if let Some(scene) = validated {
                    let (overlay, monitor) = crate::lock_recovering(owner).target_for_tool(turn_active.load(Ordering::Acquire));
                    let turn = TURN_ID.fetch_add(1, Ordering::AcqRel);
                    let line = Line { say: String::new(), draw: Vec::new(), act: Vec::new(), scene: vec![scene], next: Vec::new() };
                    let mut index = 0;
                    emit_line(app, &overlay, monitor, turn, &mut index, &line);
                    "shown".to_string()
                } else {
                    "That 3D figure recipe was not valid.".to_string()
                };
                let response = json!({ "id": id, "name": name, "response": { "result": result } });
                crate::lock_recovering(ledger).remember(&id, response.clone());
                responses.push(response);
            }
            "act" => {
                if !crate::lock_recovering(ledger).reserve(&id) {
                    continue;
                }
                let steps = args["steps"].clone();
                if early.already_done(&steps, Instant::now()) {
                    let response = json!({ "id": id, "name": name, "response": { "result": "That was already done; do not repeat it." } });
                    crate::lock_recovering(ledger).remember(&id, response.clone());
                    responses.push(response);
                    continue;
                }
                let (overlay, monitor) = crate::lock_recovering(owner).target_for_tool(turn_active.load(Ordering::Acquire));
                let status = crate::companion::status_reporter(app.clone(), OWNER, Some(overlay.clone()), Some(monitor));
                let generation = crate::companion::current_generation();
                let hands = crate::act::Hands { monitor, generation, status };
                let task_sink = sink.clone();
                let task_ledger = ledger.clone();
                let task_stop = stop.clone();
                let task_cancel = cancel.clone();
                let task_epoch = tool_epoch.clone();
                let task_queue = queue.clone();
                let task_app = app.clone();
                let task_id = id.clone();
                let task_name = name.clone();
                let handle = tokio::spawn(async move {
                    let flag = task_stop.clone();
                    let cancel_flag = task_cancel.clone();
                    let epoch_flag = task_epoch.clone();
                    let live = move || {
                        !flag.load(Ordering::Acquire)
                            && !cancel_flag.load(Ordering::Acquire)
                            && epoch_flag.load(Ordering::Acquire) == epoch
                            && crate::companion::current_generation() == generation
                    };
                    let (report, photo) = crate::act::call(&steps, live, &hands).await;
                    if task_cancel.load(Ordering::Acquire) || task_epoch.load(Ordering::Acquire) != epoch {
                        return;
                    }
                    if let Some(jpeg) = photo {
                        let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                        let _ = send_out(&task_sink, json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } })).await;
                    }
                    let response = json!({ "id": task_id, "name": task_name, "response": { "result": report } });
                    crate::lock_recovering(&task_ledger).remember(&task_id, response.clone());
                    let _ = send_out(&task_sink, json!({ "toolResponse": { "functionResponses": [response] } })).await;
                    if crate::lock_recovering(&task_queue).len() == 0 && !task_stop.load(Ordering::Acquire) {
                        let _ = task_app.emit_to("island", "notch://state", listen_state());
                    }
                });
                crate::lock_recovering(tasks).push(handle);
            }
            "delegate" => {
                if !crate::lock_recovering(ledger).reserve(&id) {
                    continue;
                }
                let task = args["task"].as_str().unwrap_or_default().trim().to_string();
                let (overlay, monitor) = crate::lock_recovering(owner).target_for_tool(turn_active.load(Ordering::Acquire));
                let (jpeg, items) = {
                    let v = crate::lock_recovering(view);
                    (v.jpeg.clone(), v.items.clone())
                };
                let status = crate::companion::status_reporter(app.clone(), OWNER, Some(overlay), Some(monitor));
                let generation = crate::companion::current_generation();
                let hands = crate::act::Hands { monitor, generation, status };
                let task_sink = sink.clone();
                let task_ledger = ledger.clone();
                let task_stop = stop.clone();
                let task_cancel = cancel.clone();
                let task_epoch = tool_epoch.clone();
                let task_app = app.clone();
                let task_id = id.clone();
                let task_name = name.clone();
                let handle = tokio::spawn(async move {
                    let flag = task_stop.clone();
                    let cancel_flag = task_cancel.clone();
                    let epoch_flag = task_epoch.clone();
                    let live = move || {
                        !flag.load(Ordering::Acquire)
                            && !cancel_flag.load(Ordering::Acquire)
                            && epoch_flag.load(Ordering::Acquire) == epoch
                            && crate::companion::current_generation() == generation
                    };
                    let stopped = || task_cancel.load(Ordering::Acquire) || task_epoch.load(Ordering::Acquire) != epoch || task_stop.load(Ordering::Acquire);
                    let report = if task.is_empty() {
                        "Delegate needs a task.".to_string()
                    } else if crate::hermes::configured() {
                        match crate::hermes::run_task(&task).await {
                            Ok(_) if stopped() => return,
                            Ok(output) if output.trim().is_empty() => "Done.".to_string(),
                            Ok(output) => format!("Done. {}", output.trim()),
                            Err(_) if stopped() => return,
                            Err(error) => format!("Not done: {error}."),
                        }
                    } else if crate::brain::load_settings(&task_app).model.trim().is_empty() {
                        "Long tasks need a Classic model or Hermes. Choose a Classic model in Settings → Brain, or connect Hermes.".to_string()
                    } else {
                        // Take one fresh list and screenshot for this task, and make exactly that snapshot the one ids resolve against.
                        let fresh = tauri::async_runtime::spawn_blocking(move || {
                            let shot = crate::platform::screen_capture::capture_question(monitor).ok().filter(|(_, mime, _)| *mime == "image/jpeg");
                            let (jpeg, frame) = shot.map_or((None, None), |(bytes, _, frame)| (Some(bytes), frame));
                            let items = crate::act::use_items(Some(crate::act::screen_items(monitor, frame.as_ref(), &crate::act::Focus::default())));
                            (jpeg, items)
                        })
                        .await;
                        let (jpeg, items) = match fresh {
                            Ok((new_jpeg, new_items)) => (new_jpeg.or(jpeg), new_items.or(items)),
                            Err(_) => (jpeg, items),
                        };
                        let input = TurnInput { history: Vec::new(), text: Some(task), wav: None, jpeg, circled: None, items, streamed: false, read_only: false };
                        let mut said = Vec::new();
                        match crate::brain::turn(&task_app, input, live, hands, |line| {
                            if !line.say.is_empty() {
                                said.push(line.say);
                            }
                        })
                        .await
                        {
                            Ok(()) if stopped() => return,
                            Ok(()) if said.is_empty() => "Done.".to_string(),
                            Ok(()) => format!("Done. {}", said.join(" ")),
                            Err(_) if stopped() => return,
                            Err(error) => format!("Not done: {error}."),
                        }
                    };
                    let response = json!({ "id": task_id, "name": task_name, "response": { "result": report } });
                    crate::lock_recovering(&task_ledger).remember(&task_id, response.clone());
                    let _ = send_out(&task_sink, json!({ "toolResponse": { "functionResponses": [response] } })).await;
                });
                crate::lock_recovering(tasks).push(handle);
            }
            _ => {
                let response = json!({ "id": id, "name": name, "response": { "result": "That tool is not available here." } });
                crate::lock_recovering(ledger).remember(&id, response.clone());
                responses.push(response);
            }
        }
    }
    if !responses.is_empty() {
        let _ = send_out(sink, json!({ "toolResponse": { "functionResponses": responses } })).await;
    }
}

#[cfg(test)]
#[path = "continuous_tests.rs"]
mod tests;

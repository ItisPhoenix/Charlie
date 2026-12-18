//! Hands-free Realtime: one persistent Gemini Live session listens continuously through server voice-activity detection, streams changed screen frames, and runs tool calls while the user keeps talking.

use super::*;
use super::guards::{failure_status, log_live, reconnecting_status, Activity, EchoGate, LiveKeyCache, SpeechGuard, TurnGuard, ECHO_CANCELLATION_RUNNING};
use crate::brain::{BrainSettings, Line};
use crate::draw::draw_ops::{build_draw3d_payload, place_on_items, validate_scene_3d, RawScene3d};
use crate::platform::audio_output::{self, OutputKind, OutputTracker};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64};
use std::sync::Arc;
use tauri::Emitter;

pub(super) const OWNER: &str = "live";
const SCREEN_EVERY: Duration = Duration::from_millis(500);

type Monitor = (i32, i32, u32, u32);
pub(super) type Sink = early::Sink;

#[derive(Clone)]
pub(crate) struct FocusRequest {
    owner: String,
    monitor: Monitor,
    focus: crate::act::Focus,
}

struct Handle {
    key: String,
    model: String,
    options: LiveOptions,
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

/// The island pill for the always-listening Realtime session, with its pause state and effective output.
pub(super) fn listen_state() -> Value {
    json!({ "kind": "listen", "continuous": true, "paused": USER_PAUSED.load(Ordering::Acquire), "output": output_label(), "from": OWNER })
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

/// Keeps the hands-free session in step with Settings: Gemini Live needs a key and model; other brains stop it.
pub(crate) fn sync(app: &AppHandle) {
    let settings = crate::brain::load_settings(app);
    let realtime = settings.brain_kind == crate::brain::BrainKind::GeminiLive;
    if !realtime {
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
        slot.as_ref().map(|handle| (handle.key.clone(), handle.model.clone(), handle.options.clone(), handle.stop.load(Ordering::Acquire)))
    };
    let cache_current = crate::lock_recovering(key_cache()).is_current(revision, &settings.live_model);
    if let Some((key, model, running_options, stop)) = &running {
        if !stop && cache_current && &settings.live_model == model && &options == running_options && crate::lock_recovering(key_cache()).key().as_deref() == Some(key.as_str()) {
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
    let needed = running.as_ref().is_none_or(|(running_key, model, running_options, stop)| {
        key.as_deref() != Some(running_key.as_str()) || &settings.live_model != model || &options != running_options || *stop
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
        let result = run_session(&app, key, model, options, activity, stop, interrupt, ready, paused, focus, note).await;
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

/// Which overlay and monitor the next reply or tool call belongs to.
#[derive(Default)]
pub(super) struct OwnerState {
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
    pub(super) fn target_for_tool(&mut self, turn_active: bool) -> (String, Monitor) {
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
pub(super) struct SessionView {
    pub(super) jpeg: Option<Vec<u8>>,
    pub(super) items: Option<String>,
    monitor: Option<Monitor>,
}

struct LiveCapture {
    jpeg: Option<Vec<u8>>,
    items: Option<String>,
    screen: Option<crate::act::ScreenSummary>,
    pixels: Option<crate::frame_gate::PixelSignature>,
}

fn capture_live(monitor: Monitor, focus: crate::act::Focus) -> LiveCapture {
    let started = Instant::now();
    let reading = crate::act::start_items_read();
    let shot = crate::platform::screen_capture::capture_question(monitor).ok().filter(|(_, mime, _)| *mime == "image/jpeg");
    let (jpeg, frame) = shot.map_or((None, None), |(bytes, _, frame)| (Some(bytes), frame));
    let pixels = frame.as_ref().map(|frame| crate::frame_gate::pixel_signature(&frame.bgra, frame.width, frame.height));
    let items = reading.finish(monitor, frame.as_ref(), &focus);
    eprintln!("charlie live: items {} in {} ms", items.len(), started.elapsed().as_millis());
    let screen = Some(items.summary());
    let text = Some(items.text);
    LiveCapture { jpeg, items: text, screen, pixels }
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
    loop {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let warm = open_warm(&key, &model, resumption.clone(), true, &options).await?;
        let Warm { ws, speaker, .. } = warm;
        let queue = speaker.queue.clone();
        let (mic_tx, mut mic_rx) = mpsc::unbounded_channel::<Vec<i16>>();
        let mic = crate::companion::mic::start_continuous(mic_tx, paused.clone())?;
        let (sink, mut stream) = ws.split();
        let sink: Sink = Arc::new(Mutex::new(sink));
        let (kind, tail) = current_output();
        let output_gate = Arc::new(StdMutex::new(EchoGate::new(kind, tail, ECHO_CANCELLATION_RUNNING)));
        let guard = Arc::new(StdMutex::new(TurnGuard::new()));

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
            let step = gate.observe(crate::frame_gate::GateMode::Live, capture.pixels.as_ref(), capture.screen.as_ref(), true, bytes);
            if step.send_image {
                if let Some(jpeg) = &capture.jpeg {
                    let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                    let _ = send_out(&sink, json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } })).await;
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
        let audio = tokio::spawn(async move {
            // Speakers leak Charlie's voice back into the microphone. The gate keeps uploads closed from the first
            // model audio until turnComplete, a drained queue and the echo tail; earphones may stay open for barge-in.
            while let Some(chunk) = mic_rx.recv().await {
                if audio_stop.load(Ordering::Acquire) {
                    break;
                }
                let now = Instant::now();
                let (kind, tail) = current_output();
                let queue_len = crate::lock_recovering(&audio_queue).len();
                let open = {
                    let mut gate = crate::lock_recovering(&audio_gate);
                    gate.set_output(kind, tail, ECHO_CANCELLATION_RUNNING);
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
        let screen = tokio::spawn(screen_loop(sink.clone(), stop.clone(), focus_tx.subscribe(), view.clone(), owner.clone(), gate, activity.clone()));
        let mut note_rx = note_tx.subscribe();
        let note_sink = sink.clone();
        let note_stop = stop.clone();
        let note_guard = guard.clone();
        let notes = tokio::spawn(async move {
            loop {
                match note_rx.recv().await {
                    Ok(text) => {
                        if note_stop.load(Ordering::Acquire) {
                            break;
                        }
                        crate::lock_recovering(&note_guard).note_sent();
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
            guard.clone(),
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

async fn screen_loop(
    sink: Sink,
    stop: Arc<AtomicBool>,
    mut focus_rx: tokio::sync::broadcast::Receiver<FocusRequest>,
    view: Arc<StdMutex<SessionView>>,
    owner: Arc<StdMutex<OwnerState>>,
    mut gate: crate::frame_gate::FrameGate,
    activity: Arc<Activity>,
) {
    let mut forced_pending = false;
    loop {
        let mut monitor_override: Option<Monitor> = None;
        let mut focus = crate::act::Focus::default();
        match tokio::time::timeout(SCREEN_EVERY, focus_rx.recv()).await {
            Ok(Ok(request)) => {
                crate::lock_recovering(&owner).pin(request.owner, request.monitor);
                monitor_override = Some(request.monitor);
                focus = request.focus;
                forced_pending = true;
            }
            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => forced_pending = true,
            _ => {}
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
        if activity.paused_for_screen() {
            // Keep the gate's last observation so the next unpaused frame is compared against what was sent.
            continue;
        }
        let forced = std::mem::take(&mut forced_pending);
        let monitor = monitor_override
            .or_else(|| crate::lock_recovering(&owner).screen_monitor())
            .or_else(crate::platform::monitors::active_monitor_rect)
            .or_else(|| crate::lock_recovering(&view).monitor)
            .unwrap_or((0, 0, 1920, 1080));
        let capture = match tauri::async_runtime::spawn_blocking(move || capture_live(monitor, focus)).await {
            Ok(capture) => capture,
            Err(_) => continue,
        };
        let bytes = capture.jpeg.as_ref().map_or(0, Vec::len);
        let step = gate.observe(crate::frame_gate::GateMode::Live, capture.pixels.as_ref(), capture.screen.as_ref(), forced, bytes);
        if step.forced || step.pixels_changed || step.items_changed {
            let mut latest = crate::lock_recovering(&view);
            latest.monitor = Some(monitor);
            if let Some(jpeg) = &capture.jpeg {
                latest.jpeg = Some(jpeg.clone());
            }
            if let Some(items) = &capture.items {
                latest.items = Some(items.clone());
            }
        }
        if step.send_image {
            if let Some(jpeg) = &capture.jpeg {
                let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                if send_out(&sink, json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } })).await.is_err() {
                    break;
                }
            }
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
    options: &LiveOptions,
    activity: Arc<Activity>,
    output_gate: Arc<StdMutex<EchoGate>>,
    guard: Arc<StdMutex<TurnGuard>>,
) -> Result<ConnectionEnd, String> {
    let mut held: Held = Held::new();
    let mut speech = SpeechGuard::new();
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
            activity.set_speaking(false);
            crate::lock_recovering(&output_gate).interrupt();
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
            activity.set_speaking(false);
            crate::lock_recovering(&guard).interrupt();
            crate::lock_recovering(&output_gate).interrupt();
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
            tools::handle_tool_calls(app, sink, calls, &ledger, queue, &view, &owner, &stop, &cancel, &tool_epoch, &tasks, &turn_active, &early, options, &guard, &activity).await;
        }
        let content = &frame["serverContent"];
        if content.is_null() {
            continue;
        }
        if let Some(text) = content["inputTranscription"]["text"].as_str() {
            early.push(text);
            if !text.trim().is_empty() {
                crate::lock_recovering(&guard).user_spoke();
            }
        }
        let model_activity = content["modelTurn"].is_object() || content["outputTranscription"].is_object();
        let mut newly_muted = false;
        let muted_turn = if model_activity {
            let mut turn_guard = crate::lock_recovering(&guard);
            let was_in_turn = turn_guard.in_turn();
            let allowed = turn_guard.begin_model_turn();
            newly_muted = !allowed && !was_in_turn;
            !allowed
        } else {
            false
        };
        if newly_muted {
            log_live("turn_muted", "unprompted");
        }
        if model_activity && !muted_turn {
            response_open = true;
            speaking = true;
            activity.set_speaking(true);
            if turn.is_none() {
                turn = Some(begin_turn(&owner));
                turn_active.store(true, Ordering::Release);
            }
        }
        if !muted_turn {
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
                    if speech.accepts(&say, Instant::now()) {
                        held.push_back((mark, Line { say, draw: Vec::new(), act: Vec::new(), scene: Vec::new(), next: Vec::new() }));
                    } else {
                        log_live("sentence_dropped", "near_duplicate");
                        crate::lock_recovering(queue).drop_from(mark);
                    }
                    sentence_at = crate::lock_recovering(queue).pushed;
                }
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
            activity.set_speaking(false);
            crate::lock_recovering(&guard).interrupt();
            crate::lock_recovering(&output_gate).interrupt();
            if let Some(done) = turn.take() {
                finish_turn(app, done);
            }
            crate::lock_recovering(&owner).interrupt();
            turn_active.store(false, Ordering::Release);
            let _ = app.emit_to("island", "notch://state", listen_state());
        }
        if content["turnComplete"] == true {
            crate::lock_recovering(&guard).turn_complete();
            crate::lock_recovering(&output_gate).turn_complete();
            response_open = false;
            let rest = transcript.trim().to_string();
            transcript.clear();
            early.reset();
            if !rest.is_empty() {
                if speech.accepts(&rest, Instant::now()) {
                    held.push_back((sentence_at, Line { say: rest, draw: Vec::new(), act: Vec::new(), scene: Vec::new(), next: Vec::new() }));
                } else {
                    log_live("sentence_dropped", "near_duplicate");
                    crate::lock_recovering(queue).drop_from(sentence_at);
                }
            }
            if !speaking {
                crate::lock_recovering(&owner).release();
                turn_active.store(false, Ordering::Release);
            }
        }
    }
}

#[cfg(test)]
#[path = "continuous_tests.rs"]
mod tests;

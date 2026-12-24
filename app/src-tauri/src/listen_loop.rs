//! Background listening for text brains: local wake word, local voice activity detection, local speech-to-text, then the companion ask pipeline.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::AppHandle;

use crate::brain::BrainKind;
use crate::listen::ListenStyle;
use crate::voice::vad::{Vad, VadEvent, VadGate, DEFAULT_VAD_SILENCE_MS, VAD_FRAME_SAMPLES};
use crate::voice::wake::{WakeDetector, WAKE_CHECK_INTERVAL_MS, WAKE_RING_SAMPLES};

const SYNC_EVERY: Duration = Duration::from_millis(700);
const MAX_TURN: Duration = Duration::from_secs(20);
const TURN_POLL: Duration = Duration::from_millis(100);
const FRAME_MS: u32 = 32;
const MIN_WAKE_SAMPLES: usize = 1_600;
const RETRY_EVERY: Duration = Duration::from_secs(30);
/// After "Hey Charlie" fires, keep listening directly with VAD for this long after each turn ends.
pub(crate) const FOLLOW_UP_WINDOW: Duration = Duration::from_secs(15);
/// Pre-roll kept before VAD SpeechStart so the opening consonant is not clipped (~320 ms at 16 kHz).
const PRE_ROLL_SAMPLES: usize = 5_120;
/// Maximum duration of the Settings "Test wake word" capture.
const WAKE_TEST_MAX: Duration = Duration::from_secs(5);
const BARGE_IN_PROB_CLEAN: f32 = 0.65;
const BARGE_IN_FRAMES_CLEAN: u32 = 3;
const BARGE_IN_PROB_SPEAKERS: f32 = 0.85;
const BARGE_IN_FRAMES_SPEAKERS: u32 = 6;

static HOLD: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicU32 = AtomicU32::new(0);
static MIC_PAUSED: OnceLock<Arc<AtomicBool>> = OnceLock::new();
static WORKER: OnceLock<StdMutex<Option<Worker>>> = OnceLock::new();
static FAILURE: OnceLock<StdMutex<Option<(Instant, String)>>> = OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(0);
static CURRENT_ID: AtomicU64 = AtomicU64::new(0);

struct Worker {
    id: u64,
    stop: Arc<AtomicBool>,
    style: ListenStyle,
    brain: BrainKind,
}

fn worker_slot() -> &'static StdMutex<Option<Worker>> {
    WORKER.get_or_init(|| StdMutex::new(None))
}

fn failure_slot() -> &'static StdMutex<Option<(Instant, String)>> {
    FAILURE.get_or_init(|| StdMutex::new(None))
}

fn note_failure(app: &AppHandle, error: &str) {
    let mut failure = crate::lock_recovering(failure_slot());
    let changed = failure.as_ref().is_none_or(|(_, last)| last != error);
    *failure = Some((Instant::now(), error.to_string()));
    drop(failure);
    if changed {
        crate::notch::emit_state(app, serde_json::json!({
            "kind": "status",
            "caption": format!("Listening unavailable: {error}"),
            "error": true,
            "from": "listen",
        }));
    }
}

fn release_worker(id: u64) -> bool {
    if CURRENT_ID.load(Ordering::Acquire) != id {
        return false;
    }
    let mut slot = crate::lock_recovering(worker_slot());
    if slot.as_ref().is_some_and(|worker| worker.id == id) {
        *slot = None;
    }
    drop(slot);
    CURRENT_ID.store(0, Ordering::Release);
    true
}

fn pause_flag() -> Arc<AtomicBool> {
    MIC_PAUSED.get_or_init(|| Arc::new(AtomicBool::new(false))).clone()
}

fn refresh_pause() {
    let flag = MIC_PAUSED.get_or_init(|| Arc::new(AtomicBool::new(false)));
    // Keep the mic open while Charlie is speaking locally so VAD barge-in can interrupt TTS.
    let busy_muted = BUSY.load(Ordering::Acquire) > 0 && !crate::companion::is_speaking_local();
    flag.store(HOLD.load(Ordering::Acquire) || PAUSED.load(Ordering::Acquire) || busy_muted, Ordering::Release);
}

/// Push-to-talk or another foreground gesture owns the microphone while held.
pub(crate) fn set_hold(active: bool) {
    HOLD.store(active, Ordering::Release);
    refresh_pause();
}

/// Quiet pause for the local always-listening loop; the worker and sync loop stay warm.
pub(crate) fn set_paused(app: &AppHandle, paused: bool) {
    let style = {
        let slot = crate::lock_recovering(worker_slot());
        let Some(worker) = slot.as_ref().filter(|worker| !worker.stop.load(Ordering::Acquire)) else {
            return;
        };
        worker.style
    };
    let changed = PAUSED.swap(paused, Ordering::AcqRel) != paused;
    refresh_pause();
    if changed {
        crate::capabilities::changed(app);
        emit_listen(app, style);
    }
}

pub(crate) fn reset_paused() {
    if PAUSED.swap(false, Ordering::AcqRel) {
        refresh_pause();
    }
}

pub(crate) fn has_worker() -> bool {
    crate::lock_recovering(worker_slot()).as_ref().is_some_and(|worker| !worker.stop.load(Ordering::Acquire))
}

fn stop_worker() -> bool {
    let worker = {
        let mut slot = crate::lock_recovering(worker_slot());
        CURRENT_ID.store(0, Ordering::Release);
        slot.take()
    };
    if let Some(worker) = &worker {
        worker.stop.store(true, Ordering::Release);
    }
    worker.is_some()
}

/// Ends the local/wake loop immediately and clears its listening state.
pub(crate) fn stop_listening(app: &AppHandle) {
    if stop_worker() {
        emit_idle(app);
    }
}

/// Keeps the background loop quiet while Charlie is answering so the speaker never feeds the microphone.
pub(crate) struct Busy;

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.fetch_sub(1, Ordering::AcqRel);
        refresh_pause();
    }
}

pub(crate) fn busy() -> Busy {
    BUSY.fetch_add(1, Ordering::AcqRel);
    refresh_pause();
    Busy
}

/// Keeps background listening in step with the brain and listening style settings,
/// and periodically unloads idle ONNX models after 10 minutes unused.
pub(crate) fn start(app: AppHandle) {
    let _ = std::thread::Builder::new().name("charlie-listen-sync".into()).spawn(move || {
        let mut last_reap = Instant::now();
        loop {
            sync(&app);
            if last_reap.elapsed() >= Duration::from_secs(30) {
                last_reap = Instant::now();
                let idle = crate::voice::MODEL_IDLE_TIMEOUT;
                if crate::voice::unload_idle_stt(idle) {
                    eprintln!("charlie models: unloaded idle STT session");
                }
                if crate::tts::unload_idle_tts(idle) {
                    eprintln!("charlie models: unloaded idle TTS session");
                }
                if crate::icon_detect::unload_idle(idle) {
                    eprintln!("charlie models: unloaded idle icon detector session");
                }
                if crate::laya::unload_idle(idle) {
                    eprintln!("charlie models: unloaded idle Laya session");
                }
            }
            std::thread::sleep(SYNC_EVERY);
        }
    });
}

fn sync(app: &AppHandle) {
    let settings = crate::brain::load_settings(app);
    let installed = crate::voice::wake::installed() && crate::voice::vad::installed();
    let style = if installed { crate::listen::effective_style(settings.listen, true) } else { ListenStyle::Hold };
    let stopped = crate::listen::listening_stopped(app);
    let wanted = crate::listen::background_listen(settings.brain_kind, style, stopped) == Some(crate::listen::BackgroundListen::Local);
    let mut slot = crate::lock_recovering(worker_slot());
    if let Some(worker) = slot.as_ref() {
        if !worker.stop.load(Ordering::Acquire) && worker.style == style && worker.brain == settings.brain_kind && wanted {
            return;
        }
    }
    let had_worker = slot.is_some();
    if let Some(old) = slot.take() {
        old.stop.store(true, Ordering::Release);
    }
    CURRENT_ID.store(0, Ordering::Release);
    if !wanted {
        drop(slot);
        if had_worker {
            emit_idle(app);
        }
        return;
    }
    if let Some((at, _)) = crate::lock_recovering(failure_slot()).as_ref() {
        if at.elapsed() < RETRY_EVERY {
            return;
        }
    }
    let (detector, vad) = match WakeDetector::load().and_then(|detector| Vad::load().map(|vad| (detector, vad))) {
        Ok(models) => {
            *crate::lock_recovering(failure_slot()) = None;
            models
        }
        Err(error) => {
            eprintln!("charlie listen: {error}");
            drop(slot);
            note_failure(app, &error);
            return;
        }
    };
    let id = NEXT_ID.fetch_add(1, Ordering::AcqRel) + 1;
    let stop = Arc::new(AtomicBool::new(false));
    *slot = Some(Worker { id, stop: stop.clone(), style, brain: settings.brain_kind });
    CURRENT_ID.store(id, Ordering::Release);
    drop(slot);
    tauri::async_runtime::spawn(run(app.clone(), id, style, detector, vad, stop));
}

struct Capture {
    started: Instant,
    samples: Vec<f32>,
    frame: Vec<f32>,
    gate: VadGate,
}

impl Capture {
    fn new() -> Self {
        Self { started: Instant::now(), samples: Vec::new(), frame: Vec::new(), gate: VadGate::new(DEFAULT_VAD_SILENCE_MS) }
    }

    fn push(&mut self, chunk: &[i16], vad: &mut Vad) -> Result<bool, String> {
        let mut ended = false;
        for sample in chunk {
            let value = f32::from(*sample) / 32768.0;
            self.samples.push(value);
            self.frame.push(value);
            if self.frame.len() == VAD_FRAME_SAMPLES {
                let frame = std::mem::take(&mut self.frame);
                let probability = vad.probability(&frame)?;
                if self.gate.feed(probability, FRAME_MS) == VadEvent::SpeechEnd {
                    ended = true;
                }
            }
        }
        Ok(ended)
    }
}

fn wake_check(detector: &mut WakeDetector, ring: &mut Vec<f32>, chunk: &[i16], last_check: &mut Instant, now: Instant) -> Result<bool, String> {
    ring.extend(chunk.iter().map(|sample| f32::from(*sample) / 32768.0));
    if ring.len() > WAKE_RING_SAMPLES {
        let excess = ring.len() - WAKE_RING_SAMPLES;
        ring.drain(..excess);
    }
    if now.duration_since(*last_check) < Duration::from_millis(WAKE_CHECK_INTERVAL_MS) || ring.len() < MIN_WAKE_SAMPLES {
        return Ok(false);
    }
    *last_check = now;
    detector.is_triggered(ring)
}

fn listen_payload(style: ListenStyle, paused: bool) -> serde_json::Value {
    serde_json::json!({
        "kind": "listen",
        "continuous": true,
        "paused": paused,
        "screen_paused": false,
        "style": crate::live::style_name(style),
        "cloud_audio": false,
        "from": "listen",
    })
}

fn emit_listen(app: &AppHandle, style: ListenStyle) {
    crate::notch::emit_state(app, listen_payload(style, PAUSED.load(Ordering::Acquire)));
}

fn emit_idle(app: &AppHandle) {
    crate::notch::emit_state(app, serde_json::json!({ "kind": "idle", "from": "listen" }));
}

async fn run_turn(app: &AppHandle, capture: Capture) -> bool {
    let _busy = busy();
    crate::notch::emit_state(app, serde_json::json!({ "kind": "think", "from": "listen" }));
    if capture.samples.is_empty() {
        crate::companion::clear_pending_snapshot();
        return true;
    }
    let wav = crate::companion::mic::wav(&capture.samples, 16_000);
    match crate::brain::transcribe_wav(wav).await {
        Ok(text) if !text.trim().is_empty() => {
            let owner = crate::companion::cursor_overlay()
                .map(|(label, _)| label)
                .or_else(|| crate::companion::overlay_rects().into_iter().next().map(|(label, _)| label));
            let Some(label) = owner else {
                crate::companion::clear_pending_snapshot();
                return true;
            };
            match crate::companion::ask_inner(app.clone(), label, 0, "voice".into(), Some(text.trim().to_string()), None, None, crate::companion::AskVoice::Transcribed).await {
                Ok(()) => true,
                Err(error) => {
                    crate::companion::clear_pending_snapshot();
                    eprintln!("charlie listen: {error}");
                    crate::notch::emit_state(app, serde_json::json!({ "kind": "status", "caption": error, "error": true, "from": "listen" }));
                    false
                }
            }
        }
        Ok(_) => {
            crate::companion::clear_pending_snapshot();
            true
        }
        Err(error) => {
            crate::companion::clear_pending_snapshot();
            eprintln!("charlie listen: {error}");
            true
        }
    }
}

/// Pure: whether direct VAD speech (no wake word required) may start a Classic turn right now.
pub(crate) fn direct_vad_allowed(style: ListenStyle, now: Instant, follow_up_until: Option<Instant>) -> bool {
    match style {
        ListenStyle::Always => true,
        ListenStyle::Wake => follow_up_until.is_some_and(|until| now < until),
        ListenStyle::Hold => false,
    }
}

/// Pure: whether sustained VAD speech while Charlie speaks locally counts as barge-in.
pub(crate) fn barge_in_triggered(kind: crate::platform::audio_output::OutputKind, aec_running: bool, consecutive_high: u32) -> bool {
    if crate::platform::audio_output::voice_barge_in_allowed(kind, aec_running) || aec_running {
        consecutive_high >= BARGE_IN_FRAMES_CLEAN
    } else {
        consecutive_high >= BARGE_IN_FRAMES_SPEAKERS
    }
}

fn barge_in_prob_threshold(kind: crate::platform::audio_output::OutputKind, aec_running: bool) -> f32 {
    if crate::platform::audio_output::voice_barge_in_allowed(kind, aec_running) || aec_running {
        BARGE_IN_PROB_CLEAN
    } else {
        BARGE_IN_PROB_SPEAKERS
    }
}

/// Pure: recognizes common spoken wake-word variants for the Settings wake-word test.
pub(crate) fn matches_wake_phrase(text: &str) -> bool {
    let normalized = text
        .to_lowercase()
        .chars()
        .map(|ch| if ch.is_alphanumeric() { ch } else { ' ' })
        .collect::<String>();
    let phrase = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    [
        "hey charlie",
        "hi charlie",
        "ok charlie",
        "okay charlie",
        "charlie",
        "hey charly",
        "hey charley",
        "hey charli",
        "hey clicky",
        "hi clicky",
        "clicky",
    ]
    .iter()
    .any(|variant| phrase == *variant || phrase.starts_with(&format!("{variant} ")) || phrase.ends_with(&format!(" {variant}")))
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WakeTestResult {
    pub heard: String,
    pub matched: bool,
    pub score: f32,
}

/// Listens up to 5 s, checks the wake detector and local STT, and reports what was heard and whether it matched.
#[tauri::command]
pub async fn wake_word_test(window: tauri::WebviewWindow, app: AppHandle) -> Result<WakeTestResult, String> {
    crate::require_window(&window, &["island"])?;
    set_hold(true);
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let mut detector = WakeDetector::load().ok();
        let mut vad = Vad::load().ok();
        let (tx, rx) = tokio::sync::mpsc::channel::<Vec<i16>>(crate::companion::mic::MAX_PENDING_CHUNKS);
        let pause = Arc::new(AtomicBool::new(false));
        let mic = crate::companion::mic::start_continuous(tx, pause)?;
        let started = Instant::now();
        let mut samples: Vec<f32> = Vec::new();
        let mut frame: Vec<f32> = Vec::new();
        let mut gate = VadGate::new(DEFAULT_VAD_SILENCE_MS);
        let mut peak_score = 0.0f32;
        let mut rx = rx;
        while started.elapsed() < WAKE_TEST_MAX {
            match rx.try_recv() {
                Ok(chunk) => {
                    for s in chunk {
                        let v = f32::from(s) / 32768.0;
                        samples.push(v);
                        if let Some(vad) = vad.as_mut() {
                            frame.push(v);
                            if frame.len() == VAD_FRAME_SAMPLES {
                                let taken = std::mem::take(&mut frame);
                                if let Ok(prob) = vad.probability(&taken) {
                                    if gate.feed(prob, FRAME_MS) == VadEvent::SpeechEnd && samples.len() >= 8_000 {
                                        mic.stop();
                                        let score = detector.as_mut().and_then(|d| d.score(&samples).ok()).unwrap_or(0.0);
                                        peak_score = peak_score.max(score);
                                        let heard = if crate::voice::stt_installed() {
                                            crate::voice::transcribe_samples(&samples).unwrap_or_default()
                                        } else {
                                            String::new()
                                        };
                                        let matched = peak_score >= crate::voice::wake::WAKE_THRESHOLD || matches_wake_phrase(&heard);
                                        return Ok(WakeTestResult { heard: heard.trim().to_string(), matched, score: peak_score });
                                    }
                                }
                            }
                        }
                    }
                    if samples.len() >= MIN_WAKE_SAMPLES {
                        if let Some(d) = detector.as_mut() {
                            let tail_start = samples.len().saturating_sub(WAKE_RING_SAMPLES);
                            if let Ok(score) = d.score(&samples[tail_start..]) {
                                if score > peak_score {
                                    peak_score = score;
                                }
                            }
                        }
                    }
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => break,
            }
        }
        mic.stop();
        let heard = if !samples.is_empty() && crate::voice::stt_installed() {
            crate::voice::transcribe_samples(&samples).unwrap_or_default()
        } else {
            String::new()
        };
        let matched = peak_score >= crate::voice::wake::WAKE_THRESHOLD || matches_wake_phrase(&heard);
        let _ = app;
        Ok(WakeTestResult { heard: heard.trim().to_string(), matched, score: peak_score })
    })
    .await
    .map_err(|error| error.to_string())?;
    set_hold(false);
    outcome
}

async fn run(app: AppHandle, id: u64, style: ListenStyle, mut detector: WakeDetector, mut vad: Vad, stop: Arc<AtomicBool>) {
    if stop.load(Ordering::Acquire) {
        return;
    }
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<i16>>(crate::companion::mic::MAX_PENDING_CHUNKS);
    let mic = match crate::companion::mic::start_continuous(tx, pause_flag()) {
        Ok(mic) => mic,
        Err(error) => {
            eprintln!("charlie listen: {error}");
            if release_worker(id) {
                note_failure(&app, &error);
            }
            return;
        }
    };
    if stop.load(Ordering::Acquire) {
        mic.stop();
        return;
    }
    emit_listen(&app, style);
    let mut ring: Vec<f32> = Vec::with_capacity(WAKE_RING_SAMPLES);
    let mut last_check = Instant::now().checked_sub(Duration::from_millis(WAKE_CHECK_INTERVAL_MS)).unwrap_or_else(Instant::now);
    let mut capture: Option<Capture> = None;
    let mut idle_frame: Vec<f32> = Vec::new();
    let mut idle_gate = VadGate::new(DEFAULT_VAD_SILENCE_MS);
    let mut follow_up_until: Option<Instant> = None;
    let mut barge_frames: u32 = 0;
    let mut wake_error_logged = false;
    loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        let chunk = match tokio::time::timeout(TURN_POLL, rx.recv()).await {
            Ok(Some(chunk)) => Some(chunk),
            Ok(None) => break,
            Err(_) => None,
        };
        let speaking_local = crate::companion::is_speaking_local();
        let busy_now = BUSY.load(Ordering::Acquire) > 0;
        if HOLD.load(Ordering::Acquire) || PAUSED.load(Ordering::Acquire) || (busy_now && !speaking_local) {
            if capture.take().is_some() {
                crate::companion::clear_pending_snapshot();
            }
            ring.clear();
            idle_frame.clear();
            barge_frames = 0;
            continue;
        }
        // Barge-in: while Charlie speaks locally, sustained VAD speech (gated by echo policy) stops TTS and opens capture.
        if speaking_local {
            if let Some(chunk) = chunk.as_ref() {
                let settings = crate::brain::load_settings(&app);
                let detected_kind = crate::platform::audio_output::current_state().kind;
                let kind = match settings.audio_output.trim().to_ascii_lowercase().as_str() {
                    "earphones" => crate::platform::audio_output::OutputKind::Earphones,
                    "speakers" => crate::platform::audio_output::OutputKind::Speakers,
                    _ => detected_kind,
                };
                let aec = crate::echo::echo_cancellation_running();
                let threshold = barge_in_prob_threshold(kind, aec);
                let mut interrupt = false;
                for sample in chunk {
                    idle_frame.push(f32::from(*sample) / 32768.0);
                    if idle_frame.len() == VAD_FRAME_SAMPLES {
                        let frame = std::mem::take(&mut idle_frame);
                        if let Ok(prob) = vad.probability(&frame) {
                            if prob >= threshold {
                                barge_frames = barge_frames.saturating_add(1);
                                if barge_in_triggered(kind, aec, barge_frames) {
                                    interrupt = true;
                                    break;
                                }
                            } else {
                                barge_frames = 0;
                            }
                        }
                    }
                }
                if interrupt {
                    barge_frames = 0;
                    crate::companion::stop_active_tts();
                    let _ = crate::companion::cancel_generation();
                    crate::companion::begin_pending_snapshot();
                    let mut next_capture = Capture::new();
                    next_capture.samples.extend(chunk.iter().map(|s| f32::from(*s) / 32768.0));
                    capture = Some(next_capture);
                    ring.clear();
                    idle_frame.clear();
                    vad.reset();
                }
            }
            continue;
        }
        barge_frames = 0;
        let mut ended = false;
        let now = Instant::now();
        if let Some(chunk) = chunk {
            if let Some(active) = capture.as_mut() {
                match active.push(&chunk, &mut vad) {
                    Ok(done) => ended = done,
                    Err(error) => {
                        eprintln!("charlie listen: {error}");
                        capture = None;
                        crate::companion::clear_pending_snapshot();
                        crate::notch::emit_state(&app, serde_json::json!({ "kind": "status", "caption": error, "error": true, "from": "listen" }));
                        continue;
                    }
                }
            } else if direct_vad_allowed(crate::quiet::ear(style, crate::quiet::active(), false), now, follow_up_until) {
                ring.extend(chunk.iter().map(|sample| f32::from(*sample) / 32768.0));
                if ring.len() > PRE_ROLL_SAMPLES {
                    let excess = ring.len() - PRE_ROLL_SAMPLES;
                    ring.drain(..excess);
                }
                let mut started_speech = false;
                for sample in &chunk {
                    idle_frame.push(f32::from(*sample) / 32768.0);
                    if idle_frame.len() == VAD_FRAME_SAMPLES {
                        let frame = std::mem::take(&mut idle_frame);
                        if let Ok(prob) = vad.probability(&frame) {
                            if idle_gate.feed(prob, FRAME_MS) == VadEvent::SpeechStart {
                                started_speech = true;
                                break;
                            }
                        }
                    }
                }
                if started_speech {
                    crate::companion::begin_pending_snapshot();
                    let mut next_capture = Capture::new();
                    next_capture.samples = std::mem::take(&mut ring);
                    capture = Some(next_capture);
                    idle_frame.clear();
                }
            } else {
                match wake_check(&mut detector, &mut ring, &chunk, &mut last_check, now) {
                    Ok(true) if crate::listen::text_turn_allowed(style, true, false) => {
                        crate::companion::begin_pending_snapshot();
                        ring.clear();
                        idle_frame.clear();
                        vad.reset();
                        capture = Some(Capture::new());
                    }
                    Ok(_) => {}
                    Err(error) => {
                        if !wake_error_logged {
                            wake_error_logged = true;
                            eprintln!("charlie listen wake: {error}");
                        }
                    }
                }
            }
        }
        if capture.as_ref().is_some_and(|active| active.started.elapsed() >= MAX_TURN) {
            ended = true;
        }
        if ended {
            if let Some(done) = capture.take() {
                let keep_listening = run_turn(&app, done).await;
                if style == ListenStyle::Wake {
                    follow_up_until = Some(Instant::now() + FOLLOW_UP_WINDOW);
                }
                idle_frame.clear();
                vad.reset();
                if stop.load(Ordering::Acquire) {
                    break;
                }
                if keep_listening {
                    emit_listen(&app, style);
                }
            }
        }
    }
    mic.stop();
    if release_worker(id) {
        emit_idle(&app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_and_hold_pause_background_audio() {
        assert!(!HOLD.load(Ordering::Acquire));
        set_hold(true);
        let flag = pause_flag();
        assert!(flag.load(Ordering::Acquire));
        set_hold(false);
        assert!(!flag.load(Ordering::Acquire));
        {
            let _busy = busy();
            assert!(flag.load(Ordering::Acquire));
        }
        assert!(!flag.load(Ordering::Acquire));
    }

    #[test]
    fn local_listening_payload_is_continuous_always_listening_for_every_style() {
        let always = listen_payload(ListenStyle::Always, false);
        assert_eq!(always["kind"], "listen");
        assert_eq!(always["continuous"], true);
        assert_eq!(always["style"], "always");
        assert_eq!(always["cloud_audio"], false);
        assert_eq!(always["from"], "listen");
        assert_eq!(always["paused"], false);
        let wake_paused = listen_payload(ListenStyle::Wake, true);
        assert_eq!(wake_paused["continuous"], true);
        assert_eq!(wake_paused["style"], "wake");
        assert_eq!(wake_paused["paused"], true);
    }

    #[test]
    fn stop_worker_ends_the_local_loop_and_clears_its_state() {
        let stop = Arc::new(AtomicBool::new(false));
        *crate::lock_recovering(worker_slot()) = Some(Worker { id: 77, stop: stop.clone(), style: ListenStyle::Always, brain: BrainKind::Local });
        CURRENT_ID.store(77, Ordering::Release);
        assert!(has_worker());
        assert!(stop_worker());
        assert!(stop.load(Ordering::Acquire));
        assert!(!has_worker());
        assert_eq!(CURRENT_ID.load(Ordering::Acquire), 0);
        assert!(!stop_worker(), "a stopped loop emits idle only once");
    }

    #[test]
    fn always_listening_and_wake_follow_up_allow_direct_vad() {
        let now = Instant::now();
        assert!(direct_vad_allowed(ListenStyle::Always, now, None));
        assert!(!direct_vad_allowed(ListenStyle::Wake, now, None));
        assert!(direct_vad_allowed(ListenStyle::Wake, now, Some(now + FOLLOW_UP_WINDOW)));
        assert!(!direct_vad_allowed(ListenStyle::Wake, now + FOLLOW_UP_WINDOW, Some(now + FOLLOW_UP_WINDOW)));
        assert!(!direct_vad_allowed(ListenStyle::Hold, now, Some(now + FOLLOW_UP_WINDOW)));
    }

    #[test]
    fn barge_in_respects_echo_policy() {
        use crate::platform::audio_output::OutputKind;
        assert!(!barge_in_triggered(OutputKind::Earphones, false, 2));
        assert!(barge_in_triggered(OutputKind::Earphones, false, 3));
        assert!(barge_in_triggered(OutputKind::Speakers, true, 3));
        assert!(!barge_in_triggered(OutputKind::Speakers, false, 3));
        assert!(barge_in_triggered(OutputKind::Speakers, false, 6));
    }

    #[test]
    fn wake_phrase_variants_match_cleanly() {
        assert!(matches_wake_phrase("Hey Charlie!"));
        assert!(matches_wake_phrase("hey clicky what is this"));
        assert!(matches_wake_phrase("ok charlie open notepad"));
        assert!(!matches_wake_phrase("open notepad please"));
    }
}

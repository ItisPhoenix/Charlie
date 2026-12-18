//! Hands-free screen loop: captures the monitor for Live, gates uploads by the screen setting and explicit requests.

use base64::Engine;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use super::continuous::{send_out, SessionView, Sink};
use super::guards::{screen_paused, Activity, ScreenRequests, ScreenShare};

const SCREEN_EVERY: Duration = Duration::from_millis(100);
const FULL_CAPTURE_EVERY: Duration = Duration::from_millis(160);
const UPLOAD_EVERY: Duration = Duration::from_millis(240);

type Monitor = (i32, i32, u32, u32);

#[derive(Clone)]
pub(crate) struct FocusRequest {
    pub(super) owner: String,
    pub(super) monitor: Monitor,
    pub(super) focus: crate::act::Focus,
}

/// Which overlay and monitor the next reply or tool call belongs to.
#[derive(Default)]
pub(super) struct OwnerState {
    pinned: Option<(String, Monitor)>,
    pub(super) fresh: bool,
    pub(super) current: Option<(String, Monitor)>,
}

impl OwnerState {
    /// Hold-to-talk pins the cursor's screen for the next reply.
    pub(super) fn pin(&mut self, owner: String, monitor: Monitor) {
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
    pub(super) fn target(&mut self) -> (String, Monitor) {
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
    pub(super) fn screen_monitor(&self) -> Option<Monitor> {
        self.current.as_ref().map(|(_, monitor)| *monitor).or_else(|| if self.fresh { self.pinned.as_ref().map(|(_, monitor)| *monitor) } else { None })
    }

    /// A reply ended (or was interrupted): the next one starts fresh from the cursor unless pinned again.
    pub(super) fn release(&mut self) {
        self.pinned = None;
        self.fresh = false;
        self.current = None;
    }

    /// An interrupt ends the current turn but keeps a fresh push-to-talk pin that arrived with the same gesture.
    pub(super) fn interrupt(&mut self) {
        self.current = None;
        if !self.fresh {
            self.pinned = None;
        }
    }
}

static SCREEN_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Marks the next screen tick as an explicit look (focus, circle, typed ask or a tool need).
pub(crate) fn request_screen() {
    SCREEN_REQUESTED.store(true, Ordering::Release);
}

pub(super) struct LiveCapture {
    pub(super) jpeg: Option<Vec<u8>>,
    pub(super) items: Option<String>,
    pub(super) screen: Option<crate::act::ScreenSummary>,
    pub(super) pixels: Option<crate::frame_gate::PixelSignature>,
}

pub(super) fn capture_live(monitor: Monitor, focus: crate::act::Focus) -> LiveCapture {
    let started = Instant::now();
    match crate::platform::screen_capture::capture_monitor_observation(monitor) {
        Some(frame) => {
            let pixels = crate::frame_gate::pixel_signature(&frame.bgra, frame.width, frame.height);
            capture_live_frame(monitor, frame, pixels, focus, started)
        }
        None => capture_live_fallback(monitor, focus, started),
    }
}

/// Finishes a live capture from a frame already observed by the quick pixel check.
fn capture_live_frame(
    monitor: Monitor,
    frame: crate::platform::capture_dxgi::CapturedFrame,
    pixels: crate::frame_gate::PixelSignature,
    focus: crate::act::Focus,
    started: Instant,
) -> LiveCapture {
    let reading = crate::act::start_items_read();
    let items = reading.finish(monitor, Some(&frame), &focus);
    let count = items.len();
    let (text, screen) = crate::act::use_items_with_summary(Some(items));
    let jpeg = crate::platform::screen_capture::encode_observation_jpeg(frame);
    eprintln!("charlie live: items {} in {} ms", count, started.elapsed().as_millis());
    LiveCapture { jpeg, items: text, screen, pixels: Some(pixels) }
}

/// Old capture-question path kept for platforms or frames where a direct monitor frame is unavailable.
fn capture_live_fallback(monitor: Monitor, focus: crate::act::Focus, started: Instant) -> LiveCapture {
    let reading = crate::act::start_items_read();
    let shot = crate::platform::screen_capture::capture_question(monitor).ok().filter(|(_, mime, _)| *mime == "image/jpeg");
    let (jpeg, frame) = shot.map_or((None, None), |(bytes, _, frame)| (Some(bytes), frame));
    let pixels = frame.as_ref().map(|frame| crate::frame_gate::pixel_signature(&frame.bgra, frame.width, frame.height));
    let items = reading.finish(monitor, frame.as_ref(), &focus);
    let count = items.len();
    let (text, screen) = crate::act::use_items_with_summary(Some(items));
    eprintln!("charlie live: items {} in {} ms", count, started.elapsed().as_millis());
    LiveCapture { jpeg, items: text, screen, pixels }
}

/// Even on a still picture, refresh items every so often so accessibility-only changes are still noticed.
const UNCHANGED_FULL_EVERY: u32 = 10;

#[allow(clippy::too_many_arguments)]
pub(super) async fn screen_loop(
    sink: Sink,
    stop: Arc<AtomicBool>,
    mut focus_rx: tokio::sync::broadcast::Receiver<FocusRequest>,
    view: Arc<StdMutex<SessionView>>,
    owner: Arc<StdMutex<OwnerState>>,
    mut gate: crate::frame_gate::FrameGate,
    _activity: Arc<Activity>,
    share: ScreenShare,
) {
    let mut forced_pending = false;
    let mut unchanged_ticks = 0u32;
    let mut last_full = Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now);
    let mut last_upload = Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now);
    let mut requests = ScreenRequests::default();
    loop {
        let mut monitor_override: Option<Monitor> = None;
        let mut focus = crate::act::Focus::default();
        match tokio::time::timeout(SCREEN_EVERY, focus_rx.recv()).await {
            Ok(Ok(request)) => {
                crate::lock_recovering(&owner).pin(request.owner, request.monitor);
                monitor_override = Some(request.monitor);
                focus = request.focus;
                forced_pending = true;
                requests.request();
            }
            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => forced_pending = true,
            _ => {}
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
        if screen_paused() {
            continue;
        }
        if SCREEN_REQUESTED.swap(false, Ordering::AcqRel) {
            requests.request();
        }
        let requested = requests.take();
        let upload = share.sends(requested);
        let forced = std::mem::take(&mut forced_pending) || (requested && share.request_sends());
        let monitor = monitor_override
            .or_else(|| crate::lock_recovering(&owner).screen_monitor())
            .or_else(crate::platform::monitors::active_monitor_rect)
            .or_else(|| crate::lock_recovering(&view).monitor)
            .unwrap_or((0, 0, 1920, 1080));
        if !upload {
            let mut latest = crate::lock_recovering(&view);
            latest.monitor = Some(monitor);
            continue;
        }
        let observed = tauri::async_runtime::spawn_blocking(move || {
            crate::platform::screen_capture::capture_monitor_observation(monitor).map(|frame| {
                let pixels = crate::frame_gate::pixel_signature(&frame.bgra, frame.width, frame.height);
                (frame, pixels)
            })
        })
        .await;
        let capture = match observed {
            Ok(Some((frame, pixels))) => {
                if !forced && last_full.elapsed() < FULL_CAPTURE_EVERY {
                    continue;
                }
                if !forced && gate.pixels_unchanged(&pixels) && unchanged_ticks < UNCHANGED_FULL_EVERY {
                    unchanged_ticks += 1;
                    let _ = gate.observe(crate::frame_gate::GateMode::Live, Some(&pixels), None, false, 0);
                    continue;
                }
                unchanged_ticks = 0;
                last_full = Instant::now();
                let started = Instant::now();
                tauri::async_runtime::spawn_blocking(move || capture_live_frame(monitor, frame, pixels, focus, started)).await
            }
            Ok(None) => {
                unchanged_ticks = 0;
                let started = Instant::now();
                tauri::async_runtime::spawn_blocking(move || capture_live_fallback(monitor, focus, started)).await
            }
            Err(_) => continue,
        };
        let capture = match capture {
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
        let should_upload = last_upload.elapsed() >= UPLOAD_EVERY;
        if step.send_image && should_upload {
            last_upload = Instant::now();
            if let Some(jpeg) = &capture.jpeg {
                let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                if send_out(&sink, serde_json::json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } })).await.is_err() {
                    break;
                }
            }
        }
        if step.items_changed && should_upload {
            if let Some(items) = &capture.items {
                let text = format!(
                    "Screen controls update only; do not reply to this message, it is not a request. Current on-screen controls:\n{}",
                    items.chars().take(2500).collect::<String>()
                );
                let context = serde_json::json!({
                    "clientContent": {
                        "turns": [{ "role": "user", "parts": [{ "text": text }] }],
                        "turnComplete": false
                    }
                });
                if send_out(&sink, context).await.is_err() {
                    break;
                }
                last_upload = Instant::now();
            }
        }
    }
}

//! Hands-free screen loop: captures the monitor for Live, gates uploads by the screen setting and explicit requests.

use base64::Engine;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use super::continuous::{send_out, SessionView, Sink};
use super::guards::{screen_paused, ScreenRequests, ScreenShare};

const SCREEN_EVERY: Duration = Duration::from_millis(100);
const FULL_CAPTURE_EVERY: Duration = Duration::from_millis(250);
const UPLOAD_EVERY: Duration = Duration::from_millis(1000);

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

pub(super) fn take_screen_request() -> bool {
    SCREEN_REQUESTED.swap(false, Ordering::AcqRel)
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
            capture_live_frame(monitor, frame, pixels, focus, started, true)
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
    want_jpeg: bool,
) -> LiveCapture {
    let reading = crate::act::start_items_read();
    let items = reading.finish(monitor, Some(&frame), &focus);
    let count = items.len();
    let (text, screen) = crate::act::offer_items_with_summary(Some(items));
    let jpeg = want_jpeg.then(|| crate::platform::screen_capture::encode_observation_jpeg(frame)).flatten();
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
    let (text, screen) = crate::act::offer_items_with_summary(Some(items));
    eprintln!("charlie live: items {} in {} ms", count, started.elapsed().as_millis());
    LiveCapture { jpeg, items: text, screen, pixels }
}

#[allow(clippy::too_many_arguments)]
/// Forced looks bypass the 1 s upload throttle; changed frames wait for the next upload tick instead of being dropped.
fn upload_due(now: Instant, last_upload: Instant, forced: bool) -> bool {
    forced || now.duration_since(last_upload) >= UPLOAD_EVERY
}

async fn send_jpeg(sink: &Sink, jpeg: &[u8]) -> bool {
    let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
    send_out(sink, serde_json::json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } })).await.is_ok()
}

pub(super) async fn screen_loop(
    sink: Sink,
    stop: Arc<AtomicBool>,
    mut focus_rx: tokio::sync::broadcast::Receiver<FocusRequest>,
    view: Arc<StdMutex<SessionView>>,
    owner: Arc<StdMutex<OwnerState>>,
    mut gate: crate::frame_gate::FrameGate,
    share: ScreenShare,
) {
    let mut forced_pending = false;
    let mut last_full = Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now);
    let mut last_upload = Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now);
    let mut requests = ScreenRequests::default();
    let mut pending: Option<(Monitor, crate::platform::capture_dxgi::CapturedFrame, crate::frame_gate::PixelSignature)> = None;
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
        // The screen keeps streaming while Charlie speaks and acts, so every action is aimed at what is on screen now.
        if screen_paused() {
            continue;
        }
        if take_screen_request() {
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
        if pending.as_ref().is_some_and(|(pending_monitor, _, _)| *pending_monitor != monitor) {
            pending = None;
        }
        if forced || last_full.elapsed() >= FULL_CAPTURE_EVERY || pending.is_none() {
            last_full = Instant::now();
            let observed = tauri::async_runtime::spawn_blocking(move || {
                crate::platform::screen_capture::capture_monitor_observation_if_new(monitor).map(|frame| {
                    frame.map(|frame| {
                        let pixels = crate::frame_gate::pixel_signature(&frame.bgra, frame.width, frame.height);
                        (frame, pixels)
                    })
                })
            })
            .await;
            match observed {
                Ok(Ok(Some((frame, pixels)))) => {
                    if forced || !gate.pixels_unchanged(&pixels) {
                        pending = Some((monitor, frame, pixels));
                    } else {
                        pending = None;
                    }
                }
                Ok(Ok(None)) => {
                    if forced && pending.is_none() {
                        let captured = tauri::async_runtime::spawn_blocking(move || {
                            crate::platform::screen_capture::capture_monitor_observation(monitor).map(|frame| {
                                let pixels = crate::frame_gate::pixel_signature(&frame.bgra, frame.width, frame.height);
                                (frame, pixels)
                            })
                        })
                        .await;
                        if let Ok(Some((frame, pixels))) = captured {
                            pending = Some((monitor, frame, pixels));
                        }
                    }
                }
                Ok(Err(_)) => {
                    if forced {
                        let started = Instant::now();
                        let capture = tauri::async_runtime::spawn_blocking(move || capture_live_fallback(monitor, focus, started)).await;
                        if let Ok(capture) = capture {
                            if let Some(jpeg) = &capture.jpeg {
                                let step = gate.preview_live(capture.pixels.as_ref(), capture.screen.as_ref(), forced);
                                if step.send_image {
                                    if !send_jpeg(&sink, jpeg).await {
                                        break;
                                    }
                                    gate.commit_live_send(capture.pixels.as_ref(), capture.screen.as_ref(), &step, jpeg.len());
                                    last_upload = Instant::now();
                                    let mut latest = crate::lock_recovering(&view);
                                    latest.monitor = Some(monitor);
                                    latest.jpeg = Some(jpeg.clone());
                                    if let Some(items) = &capture.items {
                                        latest.items = Some(items.clone());
                                    }
                                }
                            }
                        }
                    }
                    continue;
                }
                Err(_) => continue,
            }
        }
        if !upload_due(Instant::now(), last_upload, forced) {
            continue;
        }
        let Some((pending_monitor, frame, pixels)) = pending.take() else { continue };
        let started = Instant::now();
        let capture = tauri::async_runtime::spawn_blocking(move || capture_live_frame(pending_monitor, frame, pixels, focus, started, true)).await;
        let capture = match capture {
            Ok(capture) => capture,
            Err(_) => continue,
        };
        let step = gate.preview_live(capture.pixels.as_ref(), capture.screen.as_ref(), forced);
        if !step.send_image {
            continue;
        }
        let Some(jpeg) = &capture.jpeg else { continue };
        if !send_jpeg(&sink, jpeg).await {
            break;
        }
        gate.commit_live_send(capture.pixels.as_ref(), capture.screen.as_ref(), &step, jpeg.len());
        last_upload = Instant::now();
        let mut latest = crate::lock_recovering(&view);
        latest.monitor = Some(pending_monitor);
        latest.jpeg = Some(jpeg.clone());
        if let Some(items) = &capture.items {
            latest.items = Some(items.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_throttle_waits_one_second_but_forced_looks_bypass_it() {
        let last = Instant::now();
        let after_200ms = last + Duration::from_millis(200);
        let after_1000ms = last + UPLOAD_EVERY;
        assert!(!upload_due(after_200ms, last, false), "a changed frame inside the throttle waits for the next tick instead of being dropped");
        assert!(upload_due(after_1000ms, last, false));
        assert!(upload_due(after_200ms, last, true), "forced looks bypass the 1 s upload throttle");
    }

    #[test]
    fn change_after_upload_survives_a_static_screen_and_forced_look_sends_within_a_second() {
        let path = std::env::temp_dir().join(format!("charlie-live-gate-{}.jsonl", uuid::Uuid::new_v4()));
        let mut gate = crate::frame_gate::FrameGate::with_log_path(2.0, path.clone());
        let (width, height) = (64u32, 36u32);
        let first_pixels = crate::frame_gate::pixel_signature(&vec![90u8; (width * height * 4) as usize], width, height);
        let screen = crate::act::ScreenSummary {
            generation: 1,
            items: vec![crate::act::ItemSnapshot { id: 1, source: "uia", role: "button", name: "Save".into(), value: String::new(), rect: (0, 0, 80, 32) }],
            focused: String::new(),
            foreground: 1,
        };
        let first = gate.preview_live(Some(&first_pixels), Some(&screen), true);
        gate.commit_live_send(Some(&first_pixels), Some(&screen), &first, 600);
        let last_upload = Instant::now();
        let mut changed_frame = vec![90u8; (width * height * 4) as usize];
        for pixel in changed_frame[..400].chunks_exact_mut(4) {
            pixel[0] = 240;
            pixel[1] = 240;
            pixel[2] = 240;
        }
        let changed = crate::frame_gate::pixel_signature(&changed_frame, width, height);
        // 200 ms after the upload the change must wait, not move the baseline; the screen is static afterwards.
        assert!(!upload_due(last_upload + Duration::from_millis(200), last_upload, false));
        let waiting = gate.preview_live(Some(&changed), Some(&screen), false);
        assert!(waiting.send_image);
        assert!(gate.preview_live(Some(&changed), Some(&screen), false).send_image, "baseline stayed on the last sent frame");
        assert!(upload_due(last_upload + UPLOAD_EVERY, last_upload, false));
        let sent = gate.preview_live(Some(&changed), Some(&screen), false);
        assert!(sent.send_image);
        gate.commit_live_send(Some(&changed), Some(&screen), &sent, 700);
        assert!(!gate.preview_live(Some(&changed), Some(&screen), false).send_image, "once sent, a still screen is unchanged");
        // A forced look within 1 s of the upload still encodes and sends the same screen.
        let forced = gate.preview_live(Some(&changed), Some(&screen), true);
        assert!(forced.send_image && forced.forced);
        assert!(upload_due(last_upload + Duration::from_millis(300), last_upload, true));
        let _ = std::fs::remove_file(path);
    }
}

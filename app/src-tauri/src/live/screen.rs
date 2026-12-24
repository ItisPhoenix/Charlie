//! Hands-free screen loop: captures the monitor for Live, gates uploads by the screen setting and explicit requests.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use super::continuous::{context_note, send_out, SessionView, Sink};
use super::guards::{screen_paused, Activity, ScreenRequests, ScreenShare};

const SCREEN_EVERY: Duration = Duration::from_millis(100);
const FULL_CAPTURE_EVERY: Duration = Duration::from_millis(250);
const UPLOAD_EVERY: Duration = Duration::from_millis(1000);
const MAX_LIVE_ITEMS: usize = 40;
const MAX_LIVE_ITEM_NAME_CHARS: usize = 60;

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
static ASKED_AT: StdMutex<Option<Instant>> = StdMutex::new(None);
/// How long after the user's last voiced sound a changed screen still belongs to the question.
const ASK_LINGER: Duration = Duration::from_millis(700);

fn user_asking() -> bool {
    crate::lock_recovering(&ASKED_AT).is_some_and(|at| at.elapsed() < ASK_LINGER)
}

/// The user is talking to Charlie: the first sound takes a fresh picture, and changes are shown until they stop.
pub(super) fn user_asks() {
    if !user_asking() {
        request_screen();
    }
    *crate::lock_recovering(&ASKED_AT) = Some(Instant::now());
}

/// Marks the next screen tick as an explicit look (focus, circle, typed ask or a tool need).
pub(crate) fn request_screen() {
    SCREEN_REQUESTED.store(true, Ordering::Release);
}

pub(super) fn take_screen_request() -> bool {
    SCREEN_REQUESTED.swap(false, Ordering::AcqRel)
}

pub(super) struct LiveItemsNote {
    pub(super) text: String,
    pub(super) signature: u64,
}

/// Below this many unchanged lines a whole list is as short as the note about what changed.
const MIN_SAME_LINES: usize = 10;

/// The control list the voice session has, so a change goes out once and only as what is different.
#[derive(Default)]
pub(super) struct SentList {
    signature: Option<u64>,
    lines: Vec<String>,
    /// The screen changed while nothing could be sent; it goes out as soon as Charlie is free, even if the screen is still by then.
    owed: bool,
}

impl SentList {
    pub(super) fn sent(note: &LiveItemsNote) -> Self {
        Self { signature: Some(note.signature), lines: note.text.lines().map(str::to_string).collect(), owed: false }
    }

    pub(super) fn signature(&self) -> Option<u64> {
        self.signature
    }

    /// The text to send for the screen as it is now, or nothing when it is the same list or Charlie is `busy`.
    fn next(&mut self, note: &LiveItemsNote, busy: bool) -> Option<String> {
        let changed = self.signature != Some(note.signature);
        self.owed = changed && busy;
        if !changed || busy {
            return None;
        }
        let before = std::mem::replace(self, Self::sent(note)).lines;
        let (kept, new): (Vec<&String>, Vec<&String>) = self.lines.iter().partition(|line| before.contains(line));
        if kept.len() < MIN_SAME_LINES || kept.len() * 5 < self.lines.len() * 4 {
            return Some(note.text.clone());
        }
        let part = |title: &str, lines: Vec<&String>| if lines.is_empty() { String::new() } else { format!("\n{title}:\n{}", lines.into_iter().map(String::as_str).collect::<Vec<_>>().join("\n")) };
        let gone = before.iter().filter(|line| !self.lines.contains(line)).collect();
        Some(format!("The screen items changed; the others are the same.{}{}", part("New", new), part("Gone", gone)))
    }
}

pub(super) struct LiveCapture {
    pub(super) jpeg: Option<Vec<u8>>,
    pub(super) items_note: Option<LiveItemsNote>,
    pub(super) raw_items: Option<crate::act::desktop::Items>,
    pub(super) screen: Option<crate::act::ScreenSummary>,
    pub(super) pixels: Option<crate::frame_gate::PixelSignature>,
}

fn focus_with_cursor(mut focus: crate::act::Focus) -> crate::act::Focus {
    if focus.cursor.is_none() {
        focus.cursor = crate::platform::traits::Clicking::cursor_position(crate::platform::traits::backend());
    }
    focus
}

fn clip_item_name(name: &str, max_chars: usize) -> String {
    let single_line: String = name
        .chars()
        .map(|ch| if matches!(ch, '\r' | '\n') { ' ' } else { ch })
        .collect();
    single_line.trim().chars().take(max_chars).collect()
}

fn rect_center(rect: (i32, i32, i32, i32)) -> (i32, i32) {
    (rect.0 + (rect.2 - rect.0) / 2, rect.1 + (rect.3 - rect.1) / 2)
}

fn point_distance(a: (i32, i32), b: (i32, i32)) -> f64 {
    f64::from(a.0 - b.0).hypot(f64::from(a.1 - b.1))
}

fn region_distance(region: (i32, i32, i32, i32), (x, y): (i32, i32)) -> f64 {
    let dx = (region.0 - x).max(x - region.2).max(0) as f64;
    let dy = (region.1 - y).max(y - region.3).max(0) as f64;
    dx.hypot(dy)
}

fn live_item_score(item: &crate::act::ItemSnapshot, focused_name: &str, focused_center: Option<(i32, i32)>, focus: &crate::act::Focus) -> i32 {
    let mut score = 0;
    if super::speech::is_interactive_role(item.role) {
        score += 30;
    }
    if !item.name.trim().is_empty() {
        score += 20;
    }
    if !focused_name.is_empty() && item.name == focused_name {
        score += 1000;
    }
    let center = rect_center(item.rect);
    let mut nearest: Option<f64> = None;
    let mut consider = |distance: f64| {
        nearest = Some(nearest.map_or(distance, |best| best.min(distance)));
    };
    if let Some(region) = focus.region {
        consider(region_distance(region, center));
    }
    if let Some(cursor) = focus.cursor {
        consider(point_distance(cursor, center));
    }
    if let Some(fc) = focused_center {
        consider(point_distance(fc, center));
    }
    if let Some(distance) = nearest {
        score += (50.0 - distance / 20.0).clamp(0.0, 50.0) as i32;
    }
    score
}

fn fnv_bytes(hash: &mut u64, bytes: &[u8]) {
    for &byte in bytes {
        *hash ^= u64::from(byte);
        *hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
}

/// Cheap FNV-1a signature over id, role and name; ignores rect moves and field values.
pub(super) fn live_items_signature(items: &[&crate::act::ItemSnapshot]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for item in items {
        fnv_bytes(&mut hash, &item.id.to_le_bytes());
        fnv_bytes(&mut hash, &[0]);
        fnv_bytes(&mut hash, item.role.as_bytes());
        fnv_bytes(&mut hash, &[0]);
        fnv_bytes(&mut hash, item.name.as_bytes());
        fnv_bytes(&mut hash, &[0x1e]);
    }
    hash
}

/// Picks up to 40 items nearest the focused control and pointer, then formats them without values.
pub(super) fn build_live_items_note(summary: &crate::act::ScreenSummary, focus: &crate::act::Focus) -> Option<LiveItemsNote> {
    if summary.items.is_empty() {
        return None;
    }
    let focused_name = summary.focused.trim();
    let focused_center = (!focused_name.is_empty())
        .then(|| {
            summary
                .items
                .iter()
                .find(|item| item.name == focused_name)
                .map(|item| rect_center(item.rect))
        })
        .flatten();
    let mut order: Vec<usize> = (0..summary.items.len()).collect();
    order.sort_by(|&a, &b| {
        let sa = live_item_score(&summary.items[a], focused_name, focused_center, focus);
        let sb = live_item_score(&summary.items[b], focused_name, focused_center, focus);
        sb.cmp(&sa).then_with(|| summary.items[a].id.cmp(&summary.items[b].id))
    });
    order.truncate(MAX_LIVE_ITEMS);
    order.sort_by_key(|&idx| summary.items[idx].id);
    let picked: Vec<&crate::act::ItemSnapshot> = order.into_iter().map(|idx| &summary.items[idx]).collect();
    let signature = live_items_signature(&picked);
    let mut text = String::from("Screen items (id role name):");
    for item in picked {
        let name = clip_item_name(&item.name, MAX_LIVE_ITEM_NAME_CHARS);
        text.push_str(&format!("\n{} {} \"{name}\"", item.id, item.role));
    }
    Some(LiveItemsNote { text, signature })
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
    let focus = focus_with_cursor(focus);
    let reading = crate::act::start_items_read();
    let items = reading.finish(monitor, Some(&frame), &focus);
    let count = items.len();
    let screen = items.summary();
    let items_note = build_live_items_note(&screen, &focus);
    let jpeg = want_jpeg.then(|| crate::platform::screen_capture::encode_observation_jpeg(frame)).flatten();
    eprintln!("charlie live: items {} in {} ms", count, started.elapsed().as_millis());
    LiveCapture { jpeg, items_note, raw_items: Some(items), screen: Some(screen), pixels: Some(pixels) }
}

/// Old capture-question path kept for platforms or frames where a direct monitor frame is unavailable.
fn capture_live_fallback(monitor: Monitor, focus: crate::act::Focus, started: Instant) -> LiveCapture {
    let focus = focus_with_cursor(focus);
    let reading = crate::act::start_items_read();
    let shot = crate::platform::screen_capture::capture_question(monitor).ok().filter(|(_, mime, _)| *mime == "image/jpeg");
    let (jpeg, frame) = shot.map_or((None, None), |(bytes, _, frame)| (Some(bytes), frame));
    let pixels = frame.as_ref().map(|frame| crate::frame_gate::pixel_signature(&frame.bgra, frame.width, frame.height));
    let items = reading.finish(monitor, frame.as_ref(), &focus);
    let count = items.len();
    let screen = items.summary();
    let items_note = build_live_items_note(&screen, &focus);
    eprintln!("charlie live: items {} in {} ms", count, started.elapsed().as_millis());
    LiveCapture { jpeg, items_note, raw_items: Some(items), screen: Some(screen), pixels }
}

#[allow(clippy::too_many_arguments)]
/// Forced looks bypass the 1 s upload throttle; changed frames wait for the next upload tick instead of being dropped.
/// `settled` is a changed screen that went still: a dialog or menu that just opened is shown at once.
fn upload_due(now: Instant, last_upload: Instant, forced: bool, settled: bool) -> bool {
    forced || settled || now.duration_since(last_upload) >= UPLOAD_EVERY
}

/// The screen as it is now, for a message that needs its own picture.
pub(super) async fn fresh_picture(view: &StdMutex<SessionView>) -> Option<Vec<u8>> {
    if screen_paused() {
        return None;
    }
    let monitor = crate::lock_recovering(view).monitor.or_else(crate::platform::monitors::active_monitor_rect)?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::platform::screen_capture::encode_observation_jpeg(crate::platform::screen_capture::capture_monitor_observation(monitor)?)
    })
    .await
    .ok()
    .flatten()
}

/// Keeps the newest picture, then promotes and silently sends changed items when Live is idle.
/// Returns `false` when the WebSocket sink failed and the loop should exit.
#[allow(clippy::too_many_arguments)]
async fn finish_upload(
    sink: &Sink,
    view: &Arc<StdMutex<SessionView>>,
    gate: &mut crate::frame_gate::FrameGate,
    activity: &Activity,
    last_upload: &mut Instant,
    list: &mut SentList,
    working: &(dyn Fn() -> bool + Send + Sync),
    monitor: Monitor,
    capture: LiveCapture,
    changed_at: Instant,
    forced: bool,
) -> bool {
    let step = gate.preview_live(capture.pixels.as_ref(), capture.screen.as_ref(), forced);
    if !step.send_image {
        let _ = crate::act::offer_items_with_summary(capture.raw_items);
        return true;
    }
    let Some(jpeg) = &capture.jpeg else {
        let _ = crate::act::offer_items_with_summary(capture.raw_items);
        return true;
    };
    gate.commit_live_send(capture.pixels.as_ref(), capture.screen.as_ref(), &step, jpeg.len());
    *last_upload = Instant::now();
    // Promote the offered list to the held list only when we actually send it, so ids stay valid for the next act.
    // A running job aims by the numbers of its last act result, so they stay as they are until it is done.
    let busy = activity.speaking() || activity.acting() || working();
    let changes = capture.items_note.as_ref().and_then(|note| list.next(note, busy));
    let item_text = if let Some(changes) = changes {
        let promoted = crate::act::use_items(capture.raw_items);
        if send_out(sink, context_note(&changes)).await.is_err() {
            return false;
        }
        super::guards::log_live("screen_list", &format!("chars={} after_ms={}", changes.len(), changed_at.elapsed().as_millis()));
        promoted
    } else {
        crate::act::offer_items_with_summary(capture.raw_items).0
    };
    let mut latest = crate::lock_recovering(view);
    latest.monitor = Some(monitor);
    latest.jpeg = Some(jpeg.clone());
    latest.shown = false;
    if let Some(items) = item_text {
        latest.items = Some(items);
    }
    if let Some(sig) = list.signature() {
        latest.items_sig = Some(sig);
    }
    true
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn screen_loop(
    sink: Sink,
    stop: Arc<AtomicBool>,
    mut focus_rx: tokio::sync::broadcast::Receiver<FocusRequest>,
    view: Arc<StdMutex<SessionView>>,
    owner: Arc<StdMutex<OwnerState>>,
    mut gate: crate::frame_gate::FrameGate,
    share: ScreenShare,
    activity: Arc<Activity>,
    mut list: SentList,
    working: impl Fn() -> bool + Send + Sync,
    resting: impl Fn() -> bool + Send + Sync,
) {
    let mut forced_pending = false;
    let mut last_full = Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now);
    let mut last_upload = Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now);
    let mut requests = ScreenRequests::default();
    // A changed screen is looked at again on the next tick; one that keeps moving, such as a video, only every `FULL_CAPTURE_EVERY`.
    let mut moving = false;
    let mut settled = false;
    let mut changed_at = Instant::now();
    let mut pending: Option<(Monitor, crate::platform::capture_dxgi::CapturedFrame, crate::frame_gate::PixelSignature)> = None;
    loop {
        // A picture costs tokens in every later turn, so the voice gets one only while it is being asked something.
        if share.request_sends() && !screen_paused() && user_asking() && !activity.speaking() && !SCREEN_REQUESTED.load(Ordering::Acquire) {
            let newest = {
                let mut latest = crate::lock_recovering(&view);
                if std::mem::replace(&mut latest.shown, true) { None } else { latest.jpeg.clone() }
            };
            if let Some(jpeg) = newest {
                if send_out(&sink, super::picture_note(&jpeg)).await.is_err() {
                    break;
                }
                super::guards::log_live("picture", &format!("bytes={}", jpeg.len()));
            }
        }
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
        // Quiet in full screen: the old picture goes too, so the next question never gets one from before.
        if resting() {
            crate::lock_recovering(&view).jpeg = None;
            pending = None;
            continue;
        }
        if take_screen_request() {
            requests.request();
        }
        let requested = requests.take();
        let upload = share.sends(requested);
        let list_due = list.owed && !activity.speaking() && !activity.acting() && !working();
        let forced = std::mem::take(&mut forced_pending) || (requested && share.request_sends()) || list_due;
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
        if forced || !moving || last_full.elapsed() >= FULL_CAPTURE_EVERY || pending.is_none() {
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
                    settled = false;
                    moving = pending.is_some();
                    if forced || !gate.pixels_unchanged(&pixels) {
                        if !moving {
                            changed_at = Instant::now();
                        }
                        pending = Some((monitor, frame, pixels));
                    } else {
                        pending = None;
                    }
                }
                Ok(Ok(None)) => {
                    settled = pending.is_some();
                    moving = false;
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
                            if !finish_upload(&sink, &view, &mut gate, &activity, &mut last_upload, &mut list, &working, monitor, capture, started, forced).await {
                                break;
                            }
                        }
                    }
                    continue;
                }
                Err(_) => continue,
            }
        }
        if !upload_due(Instant::now(), last_upload, forced, settled) {
            continue;
        }
        let Some((pending_monitor, frame, pixels)) = pending.take() else { continue };
        let started = Instant::now();
        let capture = tauri::async_runtime::spawn_blocking(move || capture_live_frame(pending_monitor, frame, pixels, focus, started, true)).await;
        let capture = match capture {
            Ok(capture) => capture,
            Err(_) => continue,
        };
        if !finish_upload(&sink, &view, &mut gate, &activity, &mut last_upload, &mut list, &working, pending_monitor, capture, changed_at, forced).await {
            break;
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
        assert!(!upload_due(after_200ms, last, false, false), "a changed frame inside the throttle waits for the next tick instead of being dropped");
        assert!(upload_due(after_1000ms, last, false, false));
        assert!(upload_due(after_200ms, last, false, true), "a dialog that opened and stands still is shown at once");
        assert!(upload_due(after_200ms, last, true, false), "forced looks bypass the 1 s upload throttle");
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
        assert!(!upload_due(last_upload + Duration::from_millis(200), last_upload, false, false));
        let waiting = gate.preview_live(Some(&changed), Some(&screen), false);
        assert!(waiting.send_image);
        assert!(gate.preview_live(Some(&changed), Some(&screen), false).send_image, "baseline stayed on the last sent frame");
        assert!(upload_due(last_upload + UPLOAD_EVERY, last_upload, false, false));
        let sent = gate.preview_live(Some(&changed), Some(&screen), false);
        assert!(sent.send_image);
        gate.commit_live_send(Some(&changed), Some(&screen), &sent, 700);
        assert!(!gate.preview_live(Some(&changed), Some(&screen), false).send_image, "once sent, a still screen is unchanged");
        // A forced look within 1 s of the upload still encodes and sends the same screen.
        let forced = gate.preview_live(Some(&changed), Some(&screen), true);
        assert!(forced.send_image && forced.forced);
        assert!(upload_due(last_upload + Duration::from_millis(300), last_upload, true, false));
        let _ = std::fs::remove_file(path);
    }

    fn snap_item(id: usize, role: &'static str, name: &str, value: &str, rect: (i32, i32, i32, i32)) -> crate::act::ItemSnapshot {
        crate::act::ItemSnapshot {
            id,
            source: "uia",
            role,
            name: name.into(),
            value: value.into(),
            rect,
        }
    }

    #[test]
    fn items_signature_ignores_rect_moves_and_values_but_detects_id_role_name_changes() {
        let a = snap_item(1, "button", "Save", "secret-1", (10, 10, 90, 40));
        let moved = snap_item(1, "button", "Save", "secret-2", (14, 13, 94, 43));
        let renamed = snap_item(1, "button", "Cancel", "", (10, 10, 90, 40));
        let re_ided = snap_item(2, "button", "Save", "", (10, 10, 90, 40));
        let re_roled = snap_item(1, "link", "Save", "", (10, 10, 90, 40));
        let base = live_items_signature(&[&a]);
        assert_eq!(base, live_items_signature(&[&moved]), "rect moves and values must not change the signature");
        assert_ne!(base, live_items_signature(&[&renamed]));
        assert_ne!(base, live_items_signature(&[&re_ided]));
        assert_ne!(base, live_items_signature(&[&re_roled]));
    }

    #[test]
    fn a_changed_list_goes_out_once_and_only_as_what_changed() {
        let note = |names: &[String]| {
            let items = names.iter().enumerate().map(|(id, name)| snap_item(id, "button", name, "", (0, 0, 10, 10))).collect();
            let summary = crate::act::ScreenSummary { generation: 1, items, focused: String::new(), foreground: 1 };
            build_live_items_note(&summary, &crate::act::Focus::default()).unwrap()
        };
        let mut names: Vec<String> = (0..20).map(|id| format!("Item {id}")).collect();
        let first = note(&names);
        let mut list = SentList::default();
        assert_eq!(list.next(&first, false).as_deref(), Some(first.text.as_str()), "the first list goes whole");
        assert_eq!(list.next(&first, false), None);

        names[19] = "Other".into();
        names.push("Save changes?".into());
        let changed = note(&names);
        assert_eq!(list.next(&changed, true), None);
        assert!(list.owed, "a change seen while Charlie is busy is not lost");
        let text = list.next(&changed, false).unwrap();
        assert!(text.contains("New:\n19 button \"Other\"\n20 button \"Save changes?\"") && text.contains("Gone:\n19 button \"Item 19\""), "{text}");
        assert!(!text.contains("Item 3") && !list.owed, "{text}");

        let page = note(&(0..20).map(|id| format!("Page {id}")).collect::<Vec<_>>());
        assert_eq!(list.next(&page, false).as_deref(), Some(page.text.as_str()), "a new page goes whole");
        list.next(&first, true);
        assert_eq!(list.next(&page, false), None);
        assert!(!list.owed, "the screen went back by itself");
    }

    #[test]
    fn items_note_caps_at_40_and_prefers_focused_and_pointer_nearest() {
        let mut items = Vec::new();
        for i in 1..=60usize {
            let x = (i as i32) * 100;
            items.push(snap_item(i, "button", &format!("Far {i}"), "", (x, 2000, x + 40, 2030)));
        }
        items.push(snap_item(61, "edit", "Focused Box", "super-secret", (50, 50, 150, 80)));
        items.push(snap_item(62, "button", "Near Focus", "", (60, 90, 140, 120)));
        items.push(snap_item(63, "button", "Near Cursor", "", (500, 500, 580, 530)));
        let summary = crate::act::ScreenSummary {
            generation: 1,
            items,
            focused: "Focused Box".into(),
            foreground: 1,
        };
        let focus = crate::act::Focus { cursor: Some((520, 510)), region: None };
        let note = build_live_items_note(&summary, &focus).expect("non-empty summary");
        let lines: Vec<&str> = note.text.lines().collect();
        assert_eq!(lines[0], "Screen items (id role name):");
        assert_eq!(lines.len(), 1 + MAX_LIVE_ITEMS, "header plus at most 40 item lines");
        assert!(note.text.contains("61 edit \"Focused Box\""));
        assert!(note.text.contains("62 button \"Near Focus\""));
        assert!(note.text.contains("63 button \"Near Cursor\""));
        assert!(!note.text.contains("super-secret"), "values must never appear in live item notes");
    }

    #[test]
    fn items_note_formats_header_and_clips_names_to_60_chars() {
        let long_name = "a".repeat(80);
        let summary = crate::act::ScreenSummary {
            generation: 1,
            items: vec![
                snap_item(7, "edit", "Password\nField", "hunter2", (0, 0, 100, 30)),
                snap_item(3, "button", &long_name, "", (0, 40, 100, 70)),
            ],
            focused: String::new(),
            foreground: 1,
        };
        let note = build_live_items_note(&summary, &crate::act::Focus::default()).expect("non-empty");
        let lines: Vec<&str> = note.text.lines().collect();
        assert_eq!(lines[0], "Screen items (id role name):");
        assert_eq!(lines[1], format!("3 button \"{}\"", "a".repeat(60)));
        assert_eq!(lines[2], "7 edit \"Password Field\"");
        assert!(!note.text.contains("hunter2"), "password values must never be included");
        assert!(build_live_items_note(&crate::act::ScreenSummary { generation: 1, items: vec![], focused: String::new(), foreground: 1 }, &crate::act::Focus::default()).is_none());
    }
}

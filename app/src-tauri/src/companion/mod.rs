//! Companion overlays: one transparent click-through window per monitor, fed by a single polling thread that is the only caller of `set_ignore_cursor_events`.

pub(crate) mod keys;
pub(crate) mod mic;
#[cfg(test)]
pub(crate) use mic::wav as mic_wav;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

use crate::brain::adapter;
use keys::{Gesture, GestureEvent};

/// Cursor and key poll period; about 120 Hz so the comet follows without visible lag.
const POLL: Duration = Duration::from_millis(8);
/// Overlay geometry is re-read this often to pick up display changes and DPI moves.
const GEOMETRY_REFRESH: Duration = Duration::from_secs(2);

static TEXT_OPEN: AtomicBool = AtomicBool::new(false);
/// The generation of the question that has acted on the PC (0: none); Esc stops it until that question ends.
static ACTING: AtomicU64 = AtomicU64::new(0);
/// Active Classic local TTS player, so Esc and voice barge-in silence it immediately.
static ACTIVE_TTS: Mutex<Option<(u64, Arc<crate::speech::SpeechPlayer>)>> = Mutex::new(None);
static ACTIVE_TTS_PLAYING: AtomicBool = AtomicBool::new(false);

pub(crate) fn is_speaking_local() -> bool {
    ACTIVE_TTS_PLAYING.load(Ordering::Acquire)
}

/// Immediately silences any active Classic local TTS playback and returns true if something was stopped.
pub(crate) fn stop_active_tts() -> bool {
    ACTIVE_TTS_PLAYING.store(false, Ordering::Release);
    if let Some((_, player)) = crate::lock_recovering(&ACTIVE_TTS).take() {
        player.stop();
        return true;
    }
    false
}

pub(crate) fn acting(generation: u64) {
    ACTING.store(generation, Ordering::Release);
}

/// Delay before emitting `control: end` after an act finishes, so back-to-back acts of one job do not flicker.
const CONTROL_END_DEBOUNCE: Duration = Duration::from_millis(1200);
static CONTROL_ACTIVE: AtomicBool = AtomicBool::new(false);
static CONTROL_END_AT: Mutex<Option<Instant>> = Mutex::new(None);
/// Windows that stay out of recordings for now even while `showInRecordings` is on: an overlay with a chat open, the notch
/// with Settings open.
static PRIVATE_WINDOWS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The `showInRecordings` choice, kept here for the paths that cannot wait for a file.
static SHOWN_IN_RECORDINGS: AtomicBool = AtomicBool::new(false);
/// How many screen watches run now. Charlie leaves every picture during one, so it never reacts to itself.
static SCREEN_WATCHES: AtomicUsize = AtomicUsize::new(0);

fn emit_control(app: &AppHandle, payload: serde_json::Value) {
    for overlay in overlays() {
        let _ = app.emit_to(&overlay.label, "companion://control", payload.clone());
    }
}

fn control_start(app: &AppHandle, action: &str) {
    *crate::lock_recovering(&CONTROL_END_AT) = None;
    CONTROL_ACTIVE.store(true, Ordering::Release);
    emit_control(app, serde_json::json!({ "kind": "start", "action": action }));
}

fn control_hand(app: &AppHandle) {
    *crate::lock_recovering(&CONTROL_END_AT) = None;
    CONTROL_ACTIVE.store(true, Ordering::Release);
    emit_control(app, serde_json::json!({ "kind": "hand" }));
}

fn control_end_now(app: &AppHandle) {
    *crate::lock_recovering(&CONTROL_END_AT) = None;
    if CONTROL_ACTIVE.swap(false, Ordering::AcqRel) {
        emit_control(app, serde_json::json!({ "kind": "end" }));
    }
}

/// Schedules `control: end` after a short grace period so sequential acts of one job stay lit.
pub(crate) fn control_act_finished() {
    if CONTROL_ACTIVE.load(Ordering::Acquire) {
        *crate::lock_recovering(&CONTROL_END_AT) = Some(Instant::now() + CONTROL_END_DEBOUNCE);
    }
}

/// Ends the control light immediately (used on stop, Esc or mouse take-back).
pub(crate) fn control_end_stopped() {
    if let Some(app) = crate::app_handle() {
        control_end_now(app);
    } else {
        *crate::lock_recovering(&CONTROL_END_AT) = None;
        CONTROL_ACTIVE.store(false, Ordering::Release);
    }
}

/// Whether a recording shows this window while `showInRecordings` is on.
fn recordable(label: &str) -> bool {
    SCREEN_WATCHES.load(Ordering::Acquire) == 0 && !crate::lock_recovering(&PRIVATE_WINDOWS).iter().any(|l| l == label)
}

/// Keeps one window out of recordings, or lets it back in.
pub(crate) fn set_private(app: &AppHandle, label: &str, private: bool) {
    {
        let mut windows = crate::lock_recovering(&PRIVATE_WINDOWS);
        windows.retain(|item| item != label);
        if private {
            windows.push(label.to_string());
        }
    }
    if SHOWN_IN_RECORDINGS.load(Ordering::Acquire) {
        apply_show_in_recordings(app, true);
    }
}

/// Applies the `showInRecordings` preference to every Charlie window. It changes only what recordings show, never what is on the screen.
pub(crate) fn apply_show_in_recordings(app: &AppHandle, show: bool) {
    use crate::platform::traits::{backend, OverlayExclude};
    SHOWN_IN_RECORDINGS.store(show, Ordering::Release);
    let overlay_backend = backend();
    let mut all_excluded = true;
    let windows = app.webview_windows();
    let (shown, hidden): (Vec<_>, Vec<_>) = crate::platform::screen_capture::protected_capture_labels(windows.keys().cloned())
        .into_iter()
        .filter_map(|label| windows.get(&label).cloned())
        .partition(|window| show && recordable(window.label()));
    // An overlay covers its whole monitor and sends the boxes of its words instead.
    let whole: Vec<_> = shown.iter().filter(|window| !window.label().starts_with("overlay-")).cloned().collect();
    crate::platform::screen_capture::set_shown_windows(&whole);
    if !show {
        crate::platform::screen_capture::forget_shown_words();
    }
    for window in &shown {
        let _ = OverlayExclude::include_window(overlay_backend, window);
    }
    for window in &hidden {
        all_excluded &= OverlayExclude::exclude_window(overlay_backend, window);
    }
    if show {
        // Never hide overlays for Charlie's own screen frames while they are intentionally visible.
        crate::platform::screen_capture::set_overlay_capture_state(false, false);
    } else {
        crate::platform::screen_capture::set_overlay_capture_state(true, all_excluded);
    }
}

/// Keeps Charlie out of every picture, recordings included, while it watches the screen for a change.
pub(crate) struct ScreenWatch(AppHandle);

impl ScreenWatch {
    /// None when Charlie is not in any picture anyway.
    pub(crate) fn begin() -> Option<Self> {
        if !SHOWN_IN_RECORDINGS.load(Ordering::Acquire) {
            return None;
        }
        let app = crate::app_handle()?.clone();
        SCREEN_WATCHES.fetch_add(1, Ordering::AcqRel);
        apply_show_in_recordings(&app, true);
        crate::platform::screen_capture::wait_for_redraw();
        Some(Self(app))
    }
}

impl Drop for ScreenWatch {
    fn drop(&mut self) {
        SCREEN_WATCHES.fetch_sub(1, Ordering::AcqRel);
        apply_show_in_recordings(&self.0, SHOWN_IN_RECORDINGS.load(Ordering::Acquire));
    }
}

/// Clears `ACTING` when its question ends, however it ends, unless a newer question has taken it.
pub(crate) struct ActingEnds(u64);

impl Drop for ActingEnds {
    fn drop(&mut self) {
        let _ = ACTING.compare_exchange(self.0, 0, Ordering::AcqRel, Ordering::Acquire);
    }
}

/// A fresh generation for acting started outside an ask (Resume), set so Esc stops it like any question's acting.
pub(crate) fn start_action() -> (u64, ActingEnds) {
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    acting(generation);
    (generation, ActingEnds(generation))
}

fn still_current(generation: u64) -> bool {
    GENERATION.load(Ordering::Acquire) == generation
}

/// The overlay under a global physical point and its full monitor rectangle.
pub(crate) fn overlay_for_point(x: i32, y: i32) -> Option<(String, (i32, i32, u32, u32))> {
    let overlay = overlays().into_iter().find(|overlay| overlay.contains_cursor(x, y))?;
    let monitor = (overlay.x, overlay.y, overlay.width, overlay.height + 1);
    Some((overlay.label, monitor))
}

/// The overlay under the cursor and its full monitor rectangle.
pub(crate) fn cursor_overlay() -> Option<(String, (i32, i32, u32, u32))> {
    let (x, y) = cursor_position()?;
    overlay_for_point(x, y)
}

/// Every overlay's label and full monitor rectangle.
pub(crate) fn overlay_rects() -> Vec<(String, (i32, i32, u32, u32))> {
    overlays().into_iter().map(|overlay| (overlay.label, (overlay.x, overlay.y, overlay.width, overlay.height + 1))).collect()
}

pub(crate) fn current_generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

/// Stops any reply or acting run that belongs to the previous generation.
pub(crate) fn cancel_generation() -> u64 {
    GENERATION.fetch_add(1, Ordering::AcqRel) + 1
}
static SAVED_FOREGROUND: AtomicIsize = AtomicIsize::new(0);
/// Per overlay, the CSS-pixel boxes of its open chat card and next-step pills; the input loop takes the pointer only while the cursor is over one.
static POINTER_CAPTURE: Mutex<Vec<(String, Vec<Region>)>> = Mutex::new(Vec::new());
static OVERLAYS: Mutex<Vec<Overlay>> = Mutex::new(Vec::new());
type MonitorLayoutEntry = (i32, i32, u32, u32, u64);
static LAST_LAYOUT: Mutex<Vec<MonitorLayoutEntry>> = Mutex::new(Vec::new());
static LAYOUT_DIRTY: AtomicBool = AtomicBool::new(false);

/// Flags overlay geometry for immediate re-sync on the input loop (used by ScaleFactorChanged).
pub(crate) fn mark_layout_dirty() {
    LAYOUT_DIRTY.store(true, Ordering::Release);
}
static LAST_AUDIO: Mutex<Option<mic::Take>> = Mutex::new(None);
/// Once per Gemini Live disconnect period, the backup notice is spoken.
static BACKUP_NOTICE: Mutex<crate::brain::adapter::DisconnectNotice> = Mutex::new(crate::brain::adapter::DisconnectNotice::new());
/// Bumped by every new gesture and by Esc, so a reply still streaming for an older ask stops.
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// The overlay a Rewind reopen gave the chat to, picked up by the input loop as the gesture owner.
static REOPENED: Mutex<Option<String>> = Mutex::new(None);
/// A screen read started on key down or wake word stays reusable for this long.
const SNAPSHOT_FRESH: Duration = Duration::from_secs(10);

type FinishSnapshot = Box<
    dyn FnOnce((i32, i32, u32, u32), Option<&crate::platform::capture_dxgi::CapturedFrame>, &crate::act::Focus) -> (Option<String>, Option<crate::act::ScreenSummary>) + Send,
>;

/// A value that can be handed over once while fresh; a stale or already used value is dropped.
struct FreshSlot<T> {
    value: Option<(Instant, T)>,
}

impl<T> Default for FreshSlot<T> {
    fn default() -> Self {
        Self { value: None }
    }
}

impl<T> FreshSlot<T> {
    fn put(&mut self, at: Instant, value: T) {
        self.value = Some((at, value));
    }

    fn take(&mut self, now: Instant, max_age: Duration) -> Option<T> {
        match self.value.take() {
            Some((at, value)) if now.saturating_duration_since(at) <= max_age => Some(value),
            _ => None,
        }
    }

    fn clear(&mut self) {
        self.value = None;
    }
}

static PENDING_SNAPSHOT: Mutex<FreshSlot<FinishSnapshot>> = Mutex::new(FreshSlot { value: None });

fn start_snapshot_read() -> FinishSnapshot {
    let reading = crate::act::start_items_read();
    Box::new(move |monitor, frame, focus| {
        let items = reading.finish(monitor, frame, focus);
        crate::act::use_items_with_summary(Some(items))
    })
}

/// Starts the numbered-item read as soon as the talk gesture or wake word arrives.
pub(crate) fn begin_pending_snapshot() {
    crate::lock_recovering(&PENDING_SNAPSHOT).put(Instant::now(), start_snapshot_read());
}

fn take_pending_snapshot() -> Option<FinishSnapshot> {
    crate::lock_recovering(&PENDING_SNAPSHOT).take(Instant::now(), SNAPSHOT_FRESH)
}

pub(crate) fn clear_pending_snapshot() {
    crate::lock_recovering(&PENDING_SNAPSHOT).clear();
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Overlay {
    pub label: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

impl Overlay {
    fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width as i32 && y < self.y + self.height as i32
    }

    /// Cursor hit test: overlays are 1 px shorter than their monitor to avoid full-screen detection,
    /// so treat the monitor's very last pixel row as inside this overlay.
    fn contains_cursor(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width as i32 && y <= self.y + self.height as i32
    }

    /// Global physical pixels to this window's CSS pixels, clamping the monitor's bottom row into the overlay.
    fn cursor_to_local(&self, x: i32, y: i32) -> (f64, f64) {
        let clamped_y = y.clamp(self.y, self.y + self.height.saturating_sub(1) as i32);
        self.to_local(x, clamped_y)
    }

    /// Global physical pixels to this window's CSS pixels.
    fn to_local(&self, x: i32, y: i32) -> (f64, f64) {
        ((x - self.x) as f64 / self.scale, (y - self.y) as f64 / self.scale)
    }

    /// This window's CSS-pixel rectangle to global physical pixels.
    fn to_global(&self, r: &Region) -> (i32, i32, u32, u32) {
        let x = self.x + (r.x * self.scale).round() as i32;
        let y = self.y + (r.y * self.scale).round() as i32;
        (x, y, (r.width * self.scale).round().max(1.0) as u32, (r.height * self.scale).round().max(1.0) as u32)
    }
}

#[derive(Debug, Clone, Copy, serde::Deserialize)]
pub struct Region {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Keeps a helper window out of the taskbar and Alt+Tab. Call before its first show.
pub(crate) fn hide_from_taskbar(window: &tauri::WebviewWindow) {
    #[cfg(windows)]
    if let Ok(hwnd) = window.hwnd() {
        let hwnd = hwnd.0 as isize;
        let _ = window.run_on_main_thread(move || crate::platform::topmost::hide_from_taskbar(hwnd));
    }
    #[cfg(not(windows))]
    let _ = window;
}

fn build_overlay_window(app: &AppHandle, label: &str, monitor: &tauri::Monitor) -> tauri::Result<bool> {
    let window = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .title("Charlie")
        .transparent(true)
        .decorations(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .focused(false)
        .visible(false)
        .build()?;
    hide_from_taskbar(&window);
    window.set_position(PhysicalPosition::new(monitor.position().x, monitor.position().y))?;
    window.set_size(overlay_size(monitor.size().width, monitor.size().height))?;
    use crate::platform::traits::{backend, OverlayExclude};
    let show = crate::notch::load_prefs(app).show_in_recordings;
    if show && recordable(label) {
        let _ = OverlayExclude::include_window(backend(), &window);
        Ok(false)
    } else {
        Ok(OverlayExclude::exclude_window(backend(), &window))
    }
}

fn monitor_layout(monitors: &[tauri::Monitor]) -> Vec<MonitorLayoutEntry> {
    monitors
        .iter()
        .map(|m| (m.position().x, m.position().y, m.size().width, m.size().height, m.scale_factor().to_bits()))
        .collect()
}

/// Resizes existing overlays and adds/removes windows when monitors or DPI change.
fn sync_overlays(app: &AppHandle, force: bool) {
    let Ok(monitors) = app.available_monitors() else { return };
    let layout = monitor_layout(&monitors);
    {
        let mut last = crate::lock_recovering(&LAST_LAYOUT);
        if !force && *last == layout {
            return;
        }
        *last = layout;
    }
    let mut topology_changed = false;
    let mut built_excluded = true;
    let mut built_any = false;
    for (index, monitor) in monitors.iter().enumerate() {
        let label = format!("overlay-{index}");
        if let Some(window) = app.get_webview_window(&label) {
            let _ = window.set_position(PhysicalPosition::new(monitor.position().x, monitor.position().y));
            let _ = window.set_size(overlay_size(monitor.size().width, monitor.size().height));
        } else if let Ok(excluded) = build_overlay_window(app, &label, monitor) {
            built_excluded &= excluded;
            built_any = true;
            topology_changed = true;
        }
    }
    for (label, window) in app.webview_windows() {
        let Some(index) = label.strip_prefix("overlay-").and_then(|s| s.parse::<usize>().ok()) else { continue };
        if index >= monitors.len() {
            let _ = window.destroy();
            topology_changed = true;
        }
    }
    if built_any {
        if crate::notch::load_prefs(app).show_in_recordings {
            crate::platform::screen_capture::set_overlay_capture_state(false, false);
        } else {
            let current = crate::platform::screen_capture::overlay_capture_excluded();
            crate::platform::screen_capture::set_overlay_capture_state(true, current && built_excluded);
        }
    }
    if topology_changed {
        #[cfg(windows)]
        keep_on_top(app);
    }
}

/// Creates one overlay per monitor and starts the input thread.
pub fn start(app: &AppHandle) -> tauri::Result<()> {
    let monitors = app.available_monitors()?;
    let mut all_excluded = true;
    for (index, monitor) in monitors.iter().enumerate() {
        let label = format!("overlay-{index}");
        all_excluded &= build_overlay_window(app, &label, monitor)?;
    }
    *crate::lock_recovering(&LAST_LAYOUT) = monitor_layout(&monitors);
    if crate::notch::load_prefs(app).show_in_recordings {
        crate::platform::screen_capture::set_overlay_capture_state(false, false);
    } else {
        crate::platform::screen_capture::set_overlay_capture_state(true, all_excluded);
    }
    refresh_overlays(app);
    let input_app = app.clone();
    std::thread::Builder::new().name("charlie-input".into()).spawn(move || input_loop(input_app))?;
    std::thread::Builder::new().name("charlie-debug".into()).spawn(debug_boxes_loop)?;
    Ok(())
}

/// One pixel short of the monitor: a topmost window covering it exactly makes Windows think a full-screen app runs, which holds back tray flyouts, Win+K and notifications.
fn overlay_size(width: u32, height: u32) -> PhysicalSize<u32> {
    PhysicalSize::new(width, height.saturating_sub(1).max(1))
}

/// The overlays first, then the Live pill, then the notch last so the notch ends on top of every Charlie window and ordinary app.
#[cfg(windows)]
pub(crate) fn keep_on_top(app: &AppHandle) {
    let mut windows: Vec<(isize, bool)> = app.webview_windows().into_iter().filter(|(label, _)| label.starts_with("overlay-")).filter_map(|(_, w)| w.hwnd().ok().map(|h| (h.0 as isize, true))).collect();
    windows.extend(app.get_webview_window("livepill").and_then(|w| w.hwnd().ok()).map(|h| (h.0 as isize, false)));
    windows.extend(app.get_webview_window("island").and_then(|w| w.hwnd().ok()).map(|h| (h.0 as isize, false)));
    crate::platform::topmost::bind(windows);
    crate::platform::topmost::reassert();
    crate::platform::topmost::spawn_watch();
}

fn refresh_overlays(app: &AppHandle) {
    let overlays = app
        .webview_windows()
        .into_iter()
        .filter(|(label, _)| label.starts_with("overlay-"))
        .filter_map(|(label, window)| {
            let position = window.outer_position().ok()?;
            let size = window.outer_size().ok()?;
            let scale = window.scale_factor().ok()?;
            Some(Overlay { label, x: position.x, y: position.y, width: size.width, height: size.height, scale })
        })
        .collect();
    *crate::lock_recovering(&OVERLAYS) = overlays;
}

fn overlays() -> Vec<Overlay> {
    crate::lock_recovering(&OVERLAYS).clone()
}

/// Capture the mouse only for the circle drag; the text box keeps keyboard focus while clicks still reach the app underneath.
fn wants_capture(gesture: Gesture) -> bool {
    matches!(gesture, Gesture::Talking)
}

/// Pure single-owner step: returns the new state to apply, or None when nothing changes; None applied means never applied yet.
fn next_capturing(applied: Option<bool>, desired: bool) -> Option<bool> {
    (Some(desired) != applied).then_some(desired)
}

/// Stores the interactive boxes of overlay `label`; an empty list releases it.
fn set_pointer_capture(captured: &mut Vec<(String, Vec<Region>)>, label: &str, regions: Vec<Region>) {
    captured.retain(|(item, _)| item != label);
    if !regions.is_empty() {
        captured.push((label.to_owned(), regions));
    }
}

/// Pure: whether the global physical cursor is over one of this overlay's interactive boxes, so the rest of the screen stays clickable.
fn cursor_over_regions(overlay: &Overlay, regions: &[Region], cursor: Option<(i32, i32)>) -> bool {
    let Some((cx, cy)) = cursor else { return false };
    regions.iter().any(|region| {
        let (x, y, w, h) = overlay.to_global(region);
        cx >= x && cy >= y && cx < x + w as i32 && cy < y + h as i32
    })
}

/// How often the debug view refreshes while it is on.
const DEBUG_BOXES_EVERY: Duration = Duration::from_millis(500);
/// How often the background loop notices the debug view being turned on or off.
const DEBUG_BOXES_OFF_EVERY: Duration = Duration::from_millis(250);

/// Refreshes what Charlie sees while the diagnostics debug view is on, without touching acting snapshots.
fn debug_boxes_loop() {
    let mut active = false;
    loop {
        if !crate::notch::debug_boxes_enabled() {
            if active {
                active = false;
                crate::act::clear_debug_summary();
            }
            std::thread::sleep(DEBUG_BOXES_OFF_EVERY);
            continue;
        }
        active = true;
        let started = Instant::now();
        let monitor = crate::platform::monitors::active_monitor_rect().unwrap_or((0, 0, 1920, 1080));
        crate::act::capture_debug_summary(monitor);
        std::thread::sleep(DEBUG_BOXES_EVERY.saturating_sub(started.elapsed()));
    }
}

/// Pure: next last-seen debug generation and whether to send boxes to the overlays.
fn debug_emit_step(enabled: bool, last: Option<u64>, current: Option<u64>) -> (Option<u64>, bool) {
    if !enabled {
        return (None, last.is_some());
    }
    match current {
        Some(generation) if Some(generation) != last => (Some(generation), true),
        _ => (last, false),
    }
}

/// Sends the current snapshot's item boxes to overlays while the diagnostics debug view is on.
fn emit_debug_items(app: &AppHandle, overlays: &[Overlay], summary: Option<&crate::act::ScreenSummary>) {
    for overlay in overlays {
        let mut items = Vec::new();
        if let Some(summary) = summary {
            for item in &summary.items {
                let (left, top, right, bottom) = item.rect;
                if right <= left || bottom <= top {
                    continue;
                }
                let center_x = (f64::from(left) + f64::from(right)) * 0.5;
                let center_y = (f64::from(top) + f64::from(bottom)) * 0.5;
                if !overlay.contains(center_x.round() as i32, center_y.round() as i32) {
                    continue;
                }
                let (x, y) = overlay.to_local(left, top);
                let width = f64::from(right - left) / overlay.scale;
                let height = f64::from(bottom - top) / overlay.scale;
                items.push(serde_json::json!({
                    "id": item.id,
                    "source": item.source,
                    "rect": { "x": x, "y": y, "width": width, "height": height },
                }));
            }
        }
        let _ = app.emit_to(&overlay.label, "companion://debug-items", serde_json::json!({ "items": items }));
    }
}

fn input_loop(app: AppHandle) {
    let start = Instant::now();
    let mut gesture = Gesture::Idle;
    let mut captured: HashMap<String, bool> = HashMap::new();
    let mut owner: Option<String> = None;
    let mut last_cursor: Option<(i32, i32)> = None;
    let mut last_refresh = Instant::now();
    let mut last_debug = Instant::now();
    let mut last_debug_gen: Option<u64> = None;
    let mut was_working = false;
    let mut esc_was = false;
    let mut last_press_seen: Option<Instant> = crate::act::input::last_press();
    let mut was_mouse_held = false;
    loop {
        let tick = Instant::now();
        let dirty = LAYOUT_DIRTY.swap(false, Ordering::AcqRel);
        if dirty || last_refresh.elapsed() >= GEOMETRY_REFRESH {
            sync_overlays(&app, dirty);
            refresh_overlays(&app);
            last_refresh = Instant::now();
        }
        let overlays = overlays();
        // The overlay is built hidden and shown without activating; keep it visible even if startup races WebView creation.
        for overlay in &overlays {
            if let Some(window) = app.get_webview_window(&overlay.label) {
                ensure_overlay_visible(&window);
            }
        }
        let cursor = cursor_position();
        if let Some((x, y)) = cursor.filter(|_| cursor != last_cursor) {
            #[cfg(windows)]
            crate::platform::topmost::pointer_moved();
            let previous = last_cursor;
            last_cursor = cursor;
            for overlay in &overlays {
                let inside = overlay.contains_cursor(x, y);
                let was_inside = previous.is_some_and(|(px, py)| overlay.contains_cursor(px, py));
                // Skip IPC for monitors the cursor was already outside.
                if !inside && !was_inside {
                    continue;
                }
                let (lx, ly) = overlay.cursor_to_local(x, y);
                let _ = app.emit_to(&overlay.label, "companion://cursor", serde_json::json!({ "x": lx, "y": ly, "inside": inside }));
            }
        }
        // Poll-based control light events so click/drag hot paths do zero IPC.
        let now_press = crate::act::input::last_press();
        if now_press != last_press_seen {
            last_press_seen = now_press;
            if now_press.is_some() && CONTROL_ACTIVE.load(Ordering::Acquire) {
                emit_control(&app, serde_json::json!({ "kind": "press" }));
            }
        }
        let now_held = crate::act::input::mouse_held();
        if now_held != was_mouse_held {
            was_mouse_held = now_held;
            if CONTROL_ACTIVE.load(Ordering::Acquire) {
                let kind = if now_held { "hold" } else { "release" };
                emit_control(&app, serde_json::json!({ "kind": kind }));
            }
        }
        if CONTROL_ACTIVE.load(Ordering::Acquire) {
            if crate::act::take_back::stopped() {
                control_end_now(&app);
            } else {
                let due = crate::lock_recovering(&CONTROL_END_AT).is_some_and(|at| Instant::now() >= at);
                if due && !crate::act::is_acting() {
                    control_end_now(&app);
                }
            }
        }
        if last_debug.elapsed() >= Duration::from_millis(250) {
            last_debug = Instant::now();
            // The pointer shows only while Charlie is in use.
            let working = is_speaking_local() || crate::live::at_work();
            if working != was_working {
                was_working = working;
                for overlay in &overlays {
                    let _ = app.emit_to(&overlay.label, "companion://working", working);
                }
            }
            let enabled = crate::notch::debug_boxes_enabled();
            let summary = if enabled { crate::act::debug_summary() } else { None };
            let current = summary.as_ref().map(|summary| summary.generation);
            let (next_gen, emit) = debug_emit_step(enabled, last_debug_gen, current);
            last_debug_gen = next_gen;
            if emit {
                emit_debug_items(&app, &overlays, summary.as_ref());
            }
        }

        let keys = keys::read(TEXT_OPEN.load(Ordering::Acquire));
        // Esc stops Charlie's hands and speech at once; the key still reaches the app, as every key does.
        let acting = ACTING.load(Ordering::Acquire);
        let esc_pressed = keys.esc && !esc_was && !crate::act::sent_keys_lately();
        if esc_pressed && stop_active_tts() {
            crate::turns::note_stop_requested();
            GENERATION.fetch_add(1, Ordering::AcqRel);
        }
        if esc_pressed && acting != 0 && acting == GENERATION.load(Ordering::Acquire) {
            crate::turns::note_stop_requested();
            GENERATION.fetch_add(1, Ordering::AcqRel);
        }
        if esc_pressed && crate::jobs::cancel_local_tasks() {
            crate::turns::note_stop_requested();
        }
        if esc_pressed && crate::live::continuous_active() {
            crate::live::interrupt_continuous("esc");
        }
        if esc_pressed {
            control_end_now(&app);
            for overlay in &overlays {
                let _ = app.emit_to(&overlay.label, "companion://ui-escape", ());
            }
        }
        esc_was = keys.esc;
        let (next, event) = keys::step(gesture, keys, start.elapsed().as_millis() as u64);
        gesture = next;
        if let Some(label) = crate::lock_recovering(&REOPENED).take() {
            owner = Some(label);
        }
        // Rewind lives in the notch, so its steps and Esc go there whichever monitor the cursor is on.
        match event {
            Some(GestureEvent::Rewind) => drop(app.emit_to("island", "notch://rewind", ())),
            Some(GestureEvent::RewindEnd) => drop(app.emit_to("island", "notch://rewind-end", ())),
            Some(GestureEvent::DictateStart) => start_dictation(&app),
            Some(GestureEvent::DictateEnd) => finish_dictation(&app),
            Some(GestureEvent::DictateCancel) => cancel_dictation(&app),
            Some(event) => {
            if matches!(event, GestureEvent::TalkStart | GestureEvent::TextOpen) {
                let (x, y) = cursor.unwrap_or_default();
                owner = overlays.iter().find(|o| o.contains(x, y)).map(|o| o.label.clone());
            }
            if let Some(label) = &owner {
                on_gesture(&app, label, event);
            }
            if matches!(event, GestureEvent::TalkEnd | GestureEvent::Cancel) {
                owner = None;
            }
            }
            None => {}
        }

        let talking = wants_capture(gesture);
        let pointer_regions = crate::lock_recovering(&POINTER_CAPTURE).clone();
        for overlay in &overlays {
            let over_ui = pointer_regions
                .iter()
                .any(|(label, regions)| label == &overlay.label && cursor_over_regions(overlay, regions, cursor));
            let wanted = talking || over_ui;
            let applied = captured.get(&overlay.label).copied();
            let Some(capture) = next_capturing(applied, wanted) else { continue };
            if let Some(window) = app.get_webview_window(&overlay.label) {
                let _ = window.set_ignore_cursor_events(!capture);
                if applied.is_none() {
                    let _ = show_without_focus(&window);
                }
            }
            captured.insert(overlay.label.clone(), capture);
        }
        captured.retain(|label, _| overlays.iter().any(|overlay| overlay.label == *label));
        std::thread::sleep(POLL.saturating_sub(tick.elapsed()));
    }
}

/// Ctrl+Win hold-to-dictate records locally and inserts into the field that already has focus.
fn start_dictation(app: &AppHandle) {
    if !crate::dictation::dictate_installed() {
        crate::notch::emit_state(app, serde_json::json!({ "kind": "hand", "caption": "Download local speech-to-text in Settings → Downloads to dictate.", "from": "dictation" }));
        return;
    }
    crate::live::pause_continuous(true);
    crate::listen_loop::set_hold(true);
    mic::start_with_stream(None);
    crate::notch::emit_state(app, serde_json::json!({ "kind": "listen", "from": "dictation" }));
}

fn finish_dictation(app: &AppHandle) {
    let Some(take) = mic::stop() else {
        crate::live::pause_continuous(false);
        crate::listen_loop::set_hold(false);
        return;
    };
    let app = app.clone();
    crate::notch::emit_state(&app, serde_json::json!({ "kind": "think", "from": "dictation" }));
    std::thread::spawn(move || {
        let outcome = take.wav().and_then(|wav| crate::dictation::dictate_wav(&wav));
        crate::live::pause_continuous(false);
        crate::listen_loop::set_hold(false);
        match outcome {
            Ok(()) => {
                crate::notch::emit_state(&app, serde_json::json!({ "kind": "idle", "from": "dictation" }));
            }
            Err(error) => {
                eprintln!("charlie dictate: {error}");
                crate::notch::emit_state(&app, serde_json::json!({ "kind": "hand", "caption": error, "from": "dictation" }));
            }
        }
    });
}

fn cancel_dictation(app: &AppHandle) {
    mic::cancel();
    crate::live::pause_continuous(false);
    crate::listen_loop::set_hold(false);
    crate::notch::emit_state(app, serde_json::json!({ "kind": "idle", "from": "dictation" }));
}

/// Gesture events go only to the overlay under the cursor when the gesture began.
fn on_gesture(app: &AppHandle, owner: &str, event: GestureEvent) {
    match event {
        GestureEvent::TalkStart => {
            let settings = crate::brain::load_settings(app);
            let live_path = crate::brain::adapter::select(&settings).live_path();
            let hands_free = live_path && crate::live::continuous_active();
            if !hands_free {
                GENERATION.fetch_add(1, Ordering::AcqRel);
            }
            crate::lock_recovering(&LAST_AUDIO).take();
            remember_foreground();
            crate::listen_loop::set_hold(true);
            let mut stream = None;
            if live_path {
                if let Some(overlay) = overlays().into_iter().find(|o| o.label == owner) {
                    let monitor = (overlay.x, overlay.y, overlay.width, overlay.height + 1);
                    let focus = crate::act::Focus { cursor: cursor_position(), region: None };
                    if crate::live::continuous_active() {
                        // Hands-free is already listening and streaming: holding the chord hushes Charlie's voice
                        // without cancelling running work or muting, and points the next reply at this screen.
                        crate::live::hush_continuous();
                        crate::live::focus_continuous(owner, monitor, focus);
                    } else {
                        let (tx, rx) = tokio::sync::mpsc::channel(crate::companion::mic::MAX_PENDING_CHUNKS);
                        crate::live::start_hold(app.clone(), GENERATION.load(Ordering::Acquire), monitor, focus, rx);
                        stream = Some(tx);
                    }
                }
            } else {
                begin_pending_snapshot();
            }
            if !hands_free {
                mic::start_with_stream(stream);
            }
        }
        GestureEvent::TextOpen => open_text(app, owner),
        GestureEvent::TalkEnd => {
            // Stopped before the event goes out, so the overlay's ask always finds this recording.
            *crate::lock_recovering(&LAST_AUDIO) = mic::stop();
            crate::listen_loop::set_hold(false);
            restore_foreground();
        }
        GestureEvent::Rewind | GestureEvent::RewindEnd | GestureEvent::DictateStart | GestureEvent::DictateEnd | GestureEvent::DictateCancel => {}
        GestureEvent::Cancel => {
            crate::turns::note_stop_requested();
            GENERATION.fetch_add(1, Ordering::AcqRel);
            crate::lock_recovering(&LAST_AUDIO).take();
            mic::cancel();
            crate::live::cancel_hold();
            clear_pending_snapshot();
            crate::listen_loop::set_hold(false);
            TEXT_OPEN.store(false, Ordering::Release);
            restore_foreground();
        }
    }
    let _ = app.emit_to(owner, "companion://gesture", event);
}

/// The text box takes the keyboard: the app that had it is remembered for Esc, and a refused focus cancels instead of leaving a box no key reaches.
fn open_text(app: &AppHandle, owner: &str) {
    GENERATION.fetch_add(1, Ordering::AcqRel);
    remember_foreground();
    TEXT_OPEN.store(true, Ordering::Release);
    if let Some(window) = app.get_webview_window(owner) {
        let (app, owner) = (app.clone(), owner.to_string());
        // The activation ladder can take seconds, so it never runs on the polling thread.
        std::thread::spawn(move || {
            if !take_focus(&window) {
                TEXT_OPEN.store(false, Ordering::Release);
                let _ = app.emit_to(&owner, "companion://gesture", GestureEvent::Cancel);
            }
        });
    }
}

/// Rewind's reopen: a past answer becomes a chat at the cursor, on the monitor the cursor is on.
pub(crate) fn reopen_chat(app: &AppHandle, ask: &str, reply: &str) -> Result<(), String> {
    let (x, y) = cursor_position().unwrap_or_default();
    let owner = overlays().into_iter().find(|o| o.contains(x, y)).map(|o| o.label).ok_or("No screen under the cursor.")?;
    app.emit_to(&owner, "companion://reopen", serde_json::json!({ "ask": ask, "reply": reply })).map_err(|e| e.to_string())?;
    open_text(app, &owner);
    *crate::lock_recovering(&REOPENED) = Some(owner);
    Ok(())
}

#[derive(Clone, serde::Serialize)]
struct Say {
    turn: u32,
    say: String,
    draw: Option<serde_json::Value>,
    next: Vec<String>,
    /// Already heard in Gemini Live's own voice, so the overlay shows it without speaking it again.
    voiced: bool,
    /// Lines from the background listener are accepted by the overlay without sharing its turn counter.
    hands_free: bool,
}

/// How one step result is presented: a verified success with no question gets only a tick; failures and asked
/// questions speak/report the result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StepFeedback {
    Tick,
    Speak(String),
    Silent,
}

pub(crate) fn step_feedback(verified_changed: bool, asked_question: bool, report: &str) -> StepFeedback {
    let report = report.trim();
    if verified_changed && !asked_question {
        return StepFeedback::Tick;
    }
    if report.is_empty() {
        StepFeedback::Silent
    } else {
        StepFeedback::Speak(report.to_string())
    }
}

/// Whether a local-command report describes a verified change (as opposed to "nothing changed").
pub(crate) fn fast_lane_verified_changed(report: &str) -> bool {
    let report = report.trim();
    (report.starts_with("Clicked ") && !report.to_ascii_lowercase().contains("nothing changed"))
        || report.starts_with("Opened ")
}

/// Emits the subtle tick cue instead of plain success speech.
pub(crate) fn emit_tick(app: &AppHandle, label: &str) {
    let _ = app.emit_to(label, "companion://tick", serde_json::json!({ "from": label }));
    crate::notch::emit_state(app, serde_json::json!({ "kind": "tick", "from": "companion" }));
}

/// Presents one local fast-lane report: silent tick on verified success unless the user asked a question,
/// otherwise the short caption/report. When Gemini Live owns the voice (`voiced = true`), the overlay shows
/// the caption without invoking local Windows TTS.
pub(crate) fn present_fast_lane(app: &AppHandle, label: &str, turn: u32, report: &str, asked_question: bool, voiced: bool) {
    let verified = fast_lane_verified_changed(report);
    match step_feedback(verified, asked_question, report) {
        StepFeedback::Tick => emit_tick(app, label),
        StepFeedback::Silent => {}
        StepFeedback::Speak(text) => {
            let spoken = crate::tts_text::spoken_step_result(&text);
            if spoken.is_empty() || !crate::tts_text::accept_shared_speech(&spoken, Instant::now()) {
                return;
            }
            let say = Say { turn, say: spoken.clone(), draw: None, next: Vec::new(), voiced: !windows_voice_speaks(voiced, crate::tts::ready()), hands_free: voiced };
            if voiced || !crate::tts::ready() {
                let _ = app.emit_to(label, "companion://say", say);
                return;
            }
            // Synthesis and playback outlast the command, so they run on their own thread.
            let (thread_app, thread_label) = (app.clone(), label.to_string());
            let _ = std::thread::Builder::new().name("charlie-report-voice".into()).spawn(move || {
                let mut voice = LocalVoice::start(thread_app.clone(), thread_label.clone(), turn, false);
                if !voice.as_mut().is_some_and(|voice| voice.speak_line(&spoken, &spoken, None, Vec::new())) {
                    let _ = thread_app.emit_to(&thread_label, "companion://say", say);
                }
                if let Some(mut voice) = voice {
                    voice.finish();
                }
            });
        }
    }
}

/// Pure: the Windows voice speaks only when no other voice does, so Charlie never changes voice between two lines.
/// With a local voice installed, a line it cannot speak is shown silently instead.
fn windows_voice_speaks(voiced_elsewhere: bool, local_voice_installed: bool) -> bool {
    !voiced_elsewhere && !local_voice_installed
}

struct LocalLine {
    caption: Option<String>,
    draw: Option<serde_json::Value>,
    next: Vec<String>,
}

/// Plays Classic lines with the local Supertonic voice, emitting each caption and its marks as its audio starts.
struct LocalVoice {
    player: Arc<crate::speech::SpeechPlayer>,
    generation: u64,
    turn: u32,
    app: AppHandle,
    label: String,
    queue: Arc<Mutex<std::collections::VecDeque<LocalLine>>>,
    done: Arc<(Mutex<bool>, std::sync::Condvar)>,
    lang: String,
    failed: bool,
    started: bool,
    hands_free: bool,
}

impl LocalVoice {
    fn start(app: AppHandle, label: String, turn: u32, hands_free: bool) -> Option<Self> {
        let (tx, rx) = std::sync::mpsc::channel();
        let player = crate::speech::SpeechPlayer::open(tx).ok()?;
        let generation = player.begin_stream();
        *crate::lock_recovering(&ACTIVE_TTS) = Some((generation, player.clone()));
        let queue = Arc::new(Mutex::new(std::collections::VecDeque::new()));
        let done = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let thread_queue = queue.clone();
        let thread_done = done.clone();
        let thread_app = app.clone();
        let thread_label = label.clone();
        let _ = std::thread::Builder::new().name("charlie-tts".into()).spawn(move || {
            while let Ok(event) = rx.recv() {
                match event {
                    crate::speech::SpeechEvent::CaptionStarted { generation: event_generation, .. } if event_generation == generation => {
                        ACTIVE_TTS_PLAYING.store(true, Ordering::Release);
                        let line = crate::lock_recovering(&thread_queue).pop_front();
                        if let Some(LocalLine { caption: Some(caption), draw, next }) = line {
                            if !caption.is_empty() || draw.is_some() {
                                let _ = thread_app.emit_to(&thread_label, "companion://say", Say { turn, say: caption, draw, next, voiced: true, hands_free });
                            }
                        }
                    }
                    crate::speech::SpeechEvent::CaptionFinished { generation: event_generation } | crate::speech::SpeechEvent::Stopped { generation: event_generation } if event_generation == generation => {
                        break;
                    }
                    _ => {}
                }
            }
            ACTIVE_TTS_PLAYING.store(false, Ordering::Release);
            let mut active = crate::lock_recovering(&ACTIVE_TTS);
            if active.as_ref().is_some_and(|(active_gen, _)| *active_gen == generation) {
                active.take();
            }
            let (lock, ready) = &*thread_done;
            *crate::lock_recovering(lock) = true;
            ready.notify_all();
        });
        Some(Self { player, generation, turn, app, label, queue, done, lang: "en".into(), failed: false, started: false, hands_free })
    }

    fn speak_line(&mut self, caption: &str, spoken: &str, draw: Option<serde_json::Value>, next: Vec<String>) -> bool {
        if self.failed {
            return false;
        }
        if spoken.trim().is_empty() {
            let _ = self.app.emit_to(&self.label, "companion://say", Say { turn: self.turn, say: caption.to_string(), draw, next, voiced: true, hands_free: self.hands_free });
            return true;
        }
        let speech = match crate::tts::synthesize_units(spoken, &self.lang) {
            Ok(speech) if !speech.units.is_empty() => speech,
            Ok(_) => return false,
            Err(error) => {
                eprintln!("charlie tts: {error}");
                self.failed = true;
                return false;
            }
        };
        for (index, unit) in speech.units.into_iter().enumerate() {
            let first = index == 0;
            crate::lock_recovering(&self.queue).push_back(LocalLine {
                caption: first.then(|| caption.to_string()),
                draw: if first { draw.clone() } else { None },
                next: if first { next.clone() } else { Vec::new() },
            });
            if let Err(error) = self.player.submit_exact(speech.rate, vec![(unit.pcm, unit.caption)], self.generation) {
                eprintln!("charlie tts: {error}");
                self.failed = true;
                return index > 0;
            }
            self.started = true;
        }
        true
    }

    fn finish(&mut self) {
        if !self.started {
            ACTIVE_TTS_PLAYING.store(false, Ordering::Release);
            let mut active = crate::lock_recovering(&ACTIVE_TTS);
            if active.as_ref().is_some_and(|(active_gen, _)| *active_gen == self.generation) {
                active.take();
            }
            return;
        }
        let _ = self.player.finish_stream(self.generation);
        let (lock, ready) = &*self.done;
        let guard = crate::lock_recovering(lock);
        let _ = ready.wait_timeout_while(guard, std::time::Duration::from_secs(120), |done| !*done);
        self.player.stop();
        ACTIVE_TTS_PLAYING.store(false, Ordering::Release);
        let mut active = crate::lock_recovering(&ACTIVE_TTS);
        if active.as_ref().is_some_and(|(active_gen, _)| *active_gen == self.generation) {
            active.take();
        }
    }

    fn cancel(&self) {
        ACTIVE_TTS_PLAYING.store(false, Ordering::Release);
        let mut active = crate::lock_recovering(&ACTIVE_TTS);
        if active.as_ref().is_some_and(|(active_gen, _)| *active_gen == self.generation) {
            active.take();
        }
        self.player.stop();
    }
}

/// Routes each reply line to marks, captions, local voice and the answer log for one ask.
struct TurnSink {
    app: AppHandle,
    label: String,
    turn: u32,
    monitor: (i32, i32, u32, u32),
    voiced: bool,
    hands_free: bool,
    generation: u64,
    asked_question: bool,
    said: Vec<crate::rewind::Said>,
    index: usize,
    local_voice: Option<LocalVoice>,
    answers: crate::tts_text::SpokenAnswers,
    ticked: bool,
}

fn repeated_filtered(text: &str, now: std::time::Instant) -> String {
    crate::tts_text::split_sentences(text)
        .into_iter()
        .filter(|sentence| crate::tts_text::accept_shared_speech(sentence, now))
        .collect::<Vec<_>>()
        .join(" ")
}

impl TurnSink {
    #[allow(clippy::too_many_arguments)]
    fn new(
        app: AppHandle,
        label: String,
        turn: u32,
        monitor: (i32, i32, u32, u32),
        voiced: bool,
        local_tts: bool,
        hands_free: bool,
        generation: u64,
        asked_question: bool,
    ) -> Self {
        let mut sink = Self {
            app,
            label,
            turn,
            monitor,
            voiced,
            hands_free,
            generation,
            asked_question,
            said: Vec::new(),
            index: 0,
            local_voice: None,
            answers: crate::tts_text::SpokenAnswers::default(),
            ticked: false,
        };
        if local_tts {
            sink.enable_local_voice();
        }
        sink
    }

    fn enable_local_voice(&mut self) {
        if self.local_voice.is_some() || !crate::tts::ready() {
            return;
        }
        let configured = crate::dictation::configured_language();
        let lang = if crate::tts::is_valid_lang(&configured) { configured } else { "en".into() };
        self.local_voice = LocalVoice::start(self.app.clone(), self.label.clone(), self.turn, self.hands_free).map(|mut voice| {
            voice.lang = lang;
            voice
        });
    }

    fn emit_caption(&self, say: String, draw: Option<serde_json::Value>, next: Vec<String>, voiced: bool) {
        let _ = self.app.emit_to(&self.label, "companion://say", Say { turn: self.turn, say, draw, next, voiced, hands_free: self.hands_free });
    }

    fn handle(&mut self, mut line: crate::brain::Line) {
        let outcome = crate::act::turn_outcome(self.generation);
        let verified_changed = crate::act::allows_success_speech(outcome);
        line.say = crate::act::gate_success_speech(&line.say, outcome);
        if self.hands_free && !line.say.trim().is_empty() {
            crate::notch::emit_state(&self.app, serde_json::json!({ "kind": "speak", "caption": line.say, "from": "listen" }));
        }
        let tick_only = verified_changed && !self.asked_question && !line.say.trim().is_empty();
        if tick_only && !self.ticked {
            self.ticked = true;
            emit_tick(&self.app, &self.label);
        }
        self.index += 1;
        crate::act::place_highlight_ops(&mut line.draw, self.monitor);
        let group = format!("turn-{}-{}", self.turn, self.index);
        let draw = crate::brain::draw_payload(line.draw.clone(), &group);
        let next = line.next.clone();
        let full_say = crate::brain::sanitize_say_text(&line.say);
        self.said.push(crate::rewind::Said { say: full_say.clone(), draw: line.draw.clone() });
        let spoken_limit = crate::tts_text::spoken_step_result(&full_say);
        let audio_allowed = !self.voiced && !tick_only && !full_say.trim().is_empty() && self.answers.allow();
        if audio_allowed {
            let spoken = repeated_filtered(&spoken_limit, std::time::Instant::now());
            if !spoken.is_empty() {
                if let Some(voice) = self.local_voice.as_mut() {
                    if voice.speak_line(&full_say, &spoken, draw.clone(), next.clone()) {
                        return;
                    }
                    // Never fall back to Windows speechSynthesis when a local voice is active: show the caption silently instead of switching voices mid-answer.
                    self.emit_caption(full_say.clone(), draw, next, true);
                    return;
                }
                let fits_full = spoken == full_say.trim();
                self.emit_caption(if fits_full { spoken } else { full_say.clone() }, draw, next, !fits_full || !windows_voice_speaks(false, crate::tts::ready()));
                return;
            }
        }
        self.emit_caption(full_say, draw, next, self.voiced || !audio_allowed);
    }

    fn announce(&mut self, say: &str) {
        self.handle(crate::brain::Line { say: say.to_string(), draw: Vec::new(), act: Vec::new(), next: Vec::new(), task: None });
    }

    fn spoke(&self) -> bool {
        self.said.iter().any(|line| !line.say.trim().is_empty())
    }

    fn finish_voice(&mut self, ok: bool, alive: bool) {
        if let Some(mut voice) = self.local_voice.take() {
            if ok && alive {
                voice.finish();
            } else {
                voice.cancel();
            }
        }
    }
}

/// Turns a held recording into WAV bytes off the async runtime threads.
async fn finish_take(take: Option<mic::Take>) -> Result<Option<Vec<u8>>, String> {
    let Some(take) = take else {
        return Ok(None);
    };
    let wav = tauri::async_runtime::spawn_blocking(move || take.wav()).await.map_err(|error| error.to_string())??;
    Ok(Some(wav))
}

/// How long a question waits for its numbered items before going without them.
const ITEMS_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);

/// Where an act status is shown: the notch's owner key and the overlay that marks a stopped field.
#[derive(Clone)]
struct StatusSink {
    from: String,
    overlay: Option<String>,
    monitor: Option<(i32, i32, u32, u32)>,
}

/// A status callback for acting runs that do not come from an overlay's ask (hands-free Live).
pub(crate) fn status_reporter(app: AppHandle, from: &str, overlay: Option<String>, monitor: Option<(i32, i32, u32, u32)>) -> impl Fn(crate::act::Status) + Clone + Send + 'static {
    let sink = StatusSink { from: from.to_string(), overlay, monitor };
    move |status| emit_status(&app, &sink, status)
}

fn emit_status(app: &AppHandle, sink: &StatusSink, status: crate::act::Status) {
    match status {
        crate::act::Status::Doing { what, light } => {
            if let Some(action) = light {
                control_start(app, &action);
            }
            crate::notch::emit_state(app, serde_json::json!({ "kind": "act", "caption": what, "from": sink.from }));
        }
        crate::act::Status::Pointer(hint) => emit_actor(app, hint),
        crate::act::Status::Ask(question) => crate::notch::emit_state(app, serde_json::json!({ "kind": "ask", "caption": question, "from": sink.from })),
        crate::act::Status::Asked => crate::notch::emit_state(app, serde_json::json!({ "kind": "asked", "from": sink.from })),
        crate::act::Status::HandBack(hand) => {
            control_hand(app);
            crate::notch::emit_state(app, serde_json::json!({ "kind": "hand", "caption": hand.why, "resume": hand.resume, "from": sink.from }));
            if let Some(at) = hand.at {
                mark_field(app, sink, at);
            }
        }
    }
}

/// Draws Charlie's own cursor on the overlay under a Background-mode target; Hands-on mode uses the control light around the real pointer instead.
fn emit_actor(app: &AppHandle, hint: crate::act::PointerHint) {
    match hint {
        crate::act::PointerHint::Clear => {
            for overlay in overlays() {
                let _ = app.emit_to(&overlay.label, "companion://actor", serde_json::json!({ "kind": "clear" }));
            }
        }
        crate::act::PointerHint::Move { at, action } => emit_actor_at(app, at, &action, "move"),
        crate::act::PointerHint::Click { at, action } => emit_actor_at(app, at, &action, "click"),
    }
}

fn emit_actor_at(app: &AppHandle, at: (i32, i32, i32, i32), action: &str, kind: &str) {
    let (cx, cy) = ((at.0 + at.2) / 2, (at.1 + at.3) / 2);
    let Some(overlay) = overlays().into_iter().find(|overlay| overlay.contains(cx, cy)) else { return };
    let (x, y) = overlay.to_local(cx, cy);
    let (left, top) = overlay.to_local(at.0, at.1);
    let width = (f64::from(at.2.saturating_sub(at.0)) / overlay.scale).max(1.0);
    let height = (f64::from(at.3.saturating_sub(at.1)) / overlay.scale).max(1.0);
    let _ = app.emit_to(
        &overlay.label,
        "companion://actor",
        serde_json::json!({
            "kind": kind,
            "x": x,
            "y": y,
            "action": action,
            "rect": { "x": left, "y": top, "width": width, "height": height },
        }),
    );
}

/// Sends an amber frame around the field that stopped Charlie to the overlay on that monitor.
fn mark_field(app: &AppHandle, sink: &StatusSink, at: (i32, i32, i32, i32)) {
    emit_point_op(app, sink, at, crate::draw::draw_ops::DrawOpKind::Frame, "amber", 4.0, 30_000, "hand-back");
}

#[allow(clippy::too_many_arguments)]
fn emit_point_op(
    app: &AppHandle,
    sink: &StatusSink,
    at: (i32, i32, i32, i32),
    kind: crate::draw::draw_ops::DrawOpKind,
    color: &str,
    line_width: f64,
    ttl_ms: u32,
    source: &str,
) {
    let (label, monitor) = match (&sink.overlay, sink.monitor) {
        (Some(label), Some(monitor)) => (label.clone(), monitor),
        _ => {
            let (cx, cy) = ((at.0 + at.2) / 2, (at.1 + at.3) / 2);
            let Some(overlay) = overlays().into_iter().find(|overlay| overlay.contains(cx, cy)) else { return };
            (overlay.label.clone(), (overlay.x, overlay.y, overlay.width, overlay.height + 1))
        }
    };
    let Some((left, top, width, height)) = crate::draw::draw_ops::physical_rect_to_canvas(at, monitor) else { return };
    use crate::draw::draw_ops::{build_draw_payload, validate_draw_ops, DrawOpKind, RawDrawOp};
    let (x, y, w, h) = match kind {
        DrawOpKind::Frame => (left, top, width, height),
        _ => (left + width / 2.0, top + height / 2.0, 0.0, 0.0),
    };
    let raw = vec![RawDrawOp {
        kind,
        x: Some(x),
        y: Some(y),
        w: (w > 0.0).then_some(w),
        h: (h > 0.0).then_some(h),
        to_x: None,
        to_y: None,
        text: None,
        element: None,
        to_element: None,
        id: None,
        to_id: None,
        color: Some(color.into()),
        fill: None,
        closed: None,
        points: None,
        line_width: Some(line_width),
        delay_ms: Some(0),
        ttl_ms: Some(ttl_ms),
    }];
    let Ok(ops) = validate_draw_ops(raw) else { return };
    let payload = build_draw_payload(&ops, source);
    let _ = app.emit_to(&label, "companion://point", payload);
}

/// Continues the paused steps in the background; true when there were steps to resume.
pub(crate) fn resume_pending(app: &AppHandle) -> bool {
    if !crate::act::has_resume() {
        return false;
    }
    let (generation, guard) = start_action();
    let status_app = app.clone();
    let ended_in_hand = Arc::new(AtomicBool::new(false));
    let flag = ended_in_hand.clone();
    let finish_app = app.clone();
    tauri::async_runtime::spawn(async move {
        let outcome = tauri::async_runtime::spawn_blocking(move || {
            crate::platform::com::on_com_thread(move || {
                let _guard = guard;
                let live = move || still_current(generation);
                let status = move |status: crate::act::Status| {
                    flag.store(matches!(status, crate::act::Status::HandBack(_)), Ordering::Release);
                    let sink = StatusSink { from: "resume".into(), overlay: None, monitor: None };
                    emit_status(&status_app, &sink, status);
                };
                crate::act::resume(&live, &status)
            })
        })
        .await;
        match outcome {
            Ok(Some(Err(error))) => eprintln!("charlie resume: {error}"),
            Err(error) => eprintln!("charlie resume: {error}"),
            _ => {}
        }
        if !ended_in_hand.load(Ordering::Acquire) {
            // A newer ask that claimed the notch owns it now, so its own state stays; otherwise this clears the resume line.
            crate::notch::emit_state(&finish_app, serde_json::json!({ "kind": "idle", "from": "resume" }));
        }
    });
    true
}

/// Continues the steps left after a take-back.
#[tauri::command]
pub async fn companion_resume(window: tauri::WebviewWindow, app: AppHandle) -> Result<bool, String> {
    crate::require_window(&window, &["island"])?;
    Ok(resume_pending(&app))
}

/// The Yes and No buttons of the question on the pill.
#[tauri::command]
pub fn companion_answer(window: tauri::WebviewWindow, yes: bool) -> Result<bool, String> {
    crate::require_window(&window, &["island"])?;
    Ok(crate::act::ask::answer(yes))
}

/// Stops Charlie's speech, marks and acting runs without asking a brain; short voice commands run locally.
pub(crate) fn stop_locally(app: &AppHandle) {
    crate::turns::note_stop_requested();
    control_end_now(app);
    let _ = cancel_generation();
    crate::jobs::cancel_local_tasks();
    crate::live::interrupt_continuous("local_stop");
    crate::act::clear_resume();
    crate::live::clear_graphics(Some(app));
    crate::turns::note_stop_halted();
}

async fn answer_command(app: &AppHandle, label: &str, turn: u32, command: crate::listen::VoiceCommand) -> Result<(), String> {
    match command {
        crate::listen::VoiceCommand::Stop => stop_locally(app),
        crate::listen::VoiceCommand::GoOn => {
            resume_pending(app);
        }
    }
    let _ = app.emit_to(label, "companion://say-end", turn);
    Ok(())
}

fn send_circle_note(label: &str, region: Region) -> Result<(), String> {
    let overlay = overlays().into_iter().find(|o| o.label == label).ok_or("Unknown overlay.")?;
    let (x, y, w, h) = overlay.to_global(&region);
    let monitor = (overlay.x, overlay.y, overlay.width, overlay.height + 1);
    let Some((cx, cy, cw, ch)) = crate::draw::draw_ops::physical_rect_to_canvas((x, y, x + w as i32, y + h as i32), monitor) else { return Ok(()); };
    crate::live::note_continuous(&format!("I circled the area x={cx:.0} y={cy:.0} w={cw:.0} h={ch:.0} on the canvas."));
    Ok(())
}

/// Sends the region the user circled while talking hands-free to the continuous Live session as context.
#[tauri::command]
pub fn live_circle(window: tauri::WebviewWindow, region: Region) -> Result<(), String> {
    send_circle_note(window.label(), region)
}

/// True while the hands-free Realtime session is connected, so a reloaded overlay knows without waiting for an event.
#[tauri::command]
pub fn live_continuous_active() -> bool {
    crate::live::continuous_active()
}

/// Largest hit-region batch one overlay may send (chat card, pills and all live UI kit item rects).
const MAX_OVERLAY_REGIONS: usize = 80;

/// Temporarily excludes this overlay window from screen recordings (e.g. while a chat card is open) even when `showInRecordings` is on.
#[tauri::command]
pub fn overlay_private(window: tauri::WebviewWindow, app: AppHandle, active: bool) -> Result<(), String> {
    if !window.label().starts_with("overlay-") {
        return Err("Not available here.".to_owned());
    }
    set_private(&app, window.label(), active);
    Ok(())
}

/// The boxes of the words this overlay shows, sent only while recordings show Charlie, so its own pictures leave them out.
#[tauri::command]
pub fn overlay_words(window: tauri::WebviewWindow, boxes: Vec<Region>) -> Result<(), String> {
    if !window.label().starts_with("overlay-") {
        return Err("Not available here.".to_owned());
    }
    let Some(overlay) = overlays().into_iter().find(|overlay| overlay.label == window.label()) else { return Ok(()) };
    let boxes = boxes
        .iter()
        .filter(|r| [r.x, r.y, r.width, r.height].iter().all(|n| n.is_finite()) && r.width > 0.0 && r.height > 0.0)
        .take(MAX_OVERLAY_REGIONS)
        .map(|r| {
            let (x, y, width, height) = overlay.to_global(r);
            (x, y, x.saturating_add(width as i32), y.saturating_add(height as i32))
        })
        .collect();
    crate::platform::screen_capture::set_shown_words(window.label(), boxes);
    Ok(())
}

/// Lets this overlay receive pointer events over its open chat card, suggestion pills and kit item rects only; the input loop applies it through the single click-through owner.
#[tauri::command]
pub fn overlay_pointer(window: tauri::WebviewWindow, regions: Vec<Region>) -> Result<(), String> {
    if !window.label().starts_with("overlay-") {
        return Err("Not available here.".to_owned());
    }
    let regions = regions.into_iter().filter(|r| r.width.is_finite() && r.height.is_finite() && r.x.is_finite() && r.y.is_finite() && r.width > 0.0 && r.height > 0.0).take(MAX_OVERLAY_REGIONS).collect();
    set_pointer_capture(&mut crate::lock_recovering(&POINTER_CAPTURE), window.label(), regions);
    Ok(())
}

/// How the incoming voice question's audio was captured.
pub(crate) enum AskVoice {
    /// The overlay path takes the push-to-talk recording (and live hold) itself.
    Take,
    /// The background listener already recorded and transcribed the speech.
    Transcribed,
}

#[tauri::command]
pub async fn companion_ask(app: AppHandle, window: tauri::WebviewWindow, turn: u32, source: String, text: Option<String>, region: Option<Region>, history: Option<Vec<crate::brain::Exchange>>) -> Result<(), String> {
    crate::require_window(&window, &["overlay-*"])?;
    ask_inner(app, window.label().to_string(), turn, source, text, region, history, AskVoice::Take).await
}

fn continue_left_text(command: crate::listen::VoiceCommand) -> Option<String> {
    match command {
        crate::listen::VoiceCommand::GoOn if !crate::act::has_resume() => crate::act::left_line()
            .filter(|line| !line.trim().is_empty())
            .map(|line| format!("Continue with what is left from your last try: {line}")),
        _ => None,
    }
}

fn brain_kind_of(adapter: adapter::Adapter) -> crate::brain::BrainKind {
    match adapter {
        adapter::Adapter::Live(_) => crate::brain::BrainKind::GeminiLive,
        adapter::Adapter::Text(brain) => brain.kind(),
    }
}

fn listen_style_of(settings: &crate::brain::BrainSettings) -> crate::listen::ListenStyle {
    crate::listen::effective_style(settings.listen, crate::voice::wake::installed())
}

fn log_fast_lane_turn(brain: crate::brain::BrainKind, listen: crate::listen::ListenStyle, action_ms: u64, act_ms: u64) {
    crate::turns::log_turn(&crate::turns::TurnTiming {
        brain,
        listen,
        fast_lane: true,
        first_action_ms: Some(action_ms),
        snapshot_ms: None,
        brain_ms: None,
        judge_ms: None,
        act_ms: Some(act_ms),
        verify_ms: None,
        stop_ms: crate::turns::take_stop_ms(),
    });
}

fn log_brain_turn(
    brain: crate::brain::BrainKind,
    listen: crate::listen::ListenStyle,
    request_started: Instant,
    snapshot_ms: Option<u64>,
    brain_ms: u64,
    metrics: crate::act::ActMetrics,
) {
    let first_action_ms = metrics
        .first_action_at
        .map(|at| at.saturating_duration_since(request_started).as_millis().min(u128::from(u64::MAX)) as u64);
    let has_actions = metrics.calls > 0;
    crate::turns::log_turn(&crate::turns::TurnTiming {
        brain,
        listen,
        fast_lane: false,
        first_action_ms,
        snapshot_ms,
        brain_ms: Some(brain_ms),
        judge_ms: has_actions.then_some(metrics.judge_ms),
        act_ms: has_actions.then_some(metrics.act_ms),
        verify_ms: has_actions.then_some(metrics.verify_ms),
        stop_ms: crate::turns::take_stop_ms(),
    });
}

/// Answers one typed or spoken question for the overlay labelled `label`; the background listener calls this with a pre-transcribed question.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn ask_inner(
    app: AppHandle,
    label: String,
    turn: u32,
    source: String,
    mut text: Option<String>,
    region: Option<Region>,
    history: Option<Vec<crate::brain::Exchange>>,
    voice: AskVoice,
) -> Result<(), String> {
    let _busy = crate::listen_loop::busy();
    let request_started = Instant::now();
    let hands_free = matches!(voice, AskVoice::Transcribed);
    if let Some(command) = text.as_deref().and_then(crate::listen::parse_voice_command) {
        if let Some(next) = continue_left_text(command) {
            text = Some(next);
        } else {
            return answer_command(&app, &label, turn, command).await;
        }
    }
    // Each spoken line goes to the asking overlay as soon as it streams in; the command resolves when the reply is complete.
    let settings = crate::brain::load_settings(&app);
    let selected = adapter::select(&settings);
    let live_ready = selected.live_path() && adapter::live_ready(&settings, crate::brain::google_key(&app).is_some()) && crate::live::live_ready();
    let backup = adapter::configured_backup(&settings);
    let live_down = adapter::backup_on_live_down(&settings, live_ready);
    let mut adapter = selected;
    let mut using_live = selected.live_path();
    if using_live {
        if let Some(choice) = &live_down {
            if !adapter::backup_request_allowed(settings.listen, &source, hands_free) {
                let _ = app.emit_to(&label, "companion://say-end", turn);
                return Ok(());
            }
            adapter = adapter::for_kind(choice.kind);
            using_live = false;
        }
    }
    if using_live && crate::live::continuous_active() {
        crate::act::clear_resume();
        // Hands-free Live already owns the mic and session: typed text and circles join it as context instead of opening a second session.
        if let Some(region) = region {
            let _ = send_circle_note(&label, region);
        }
        if source == "text" {
            if let Some(text) = text.as_deref().map(str::trim).filter(|text| !text.is_empty()) {
                // Plain commands ("switch to X", "open X", "click X") run locally at once; Live only hears the outcome.
                let typed = text.to_string();
                let local = tauri::async_runtime::spawn_blocking(move || crate::local_command::try_run(&typed)).await.ok().flatten();
                match local {
                    Some(report) => {
                        present_fast_lane(&app, &label, turn, &report, false, true);
                        crate::live::note_continuous(&format!("The user typed: {text}. Charlie already did it: {report} Do not do it again."));
                    }
                    None => crate::live::note_continuous(&format!("The user asks: {text}")),
                }
            }
        }
        let _ = app.emit_to(&label, "companion://say-end", turn);
        return Ok(());
    }
    let hold_generation = GENERATION.load(Ordering::Acquire);
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    let _acting = ActingEnds(generation);
    crate::act::begin_turn_metrics(generation);
    crate::turns::clear_stop_ms();
    let mut hold_info: Option<crate::live::HoldInfo> = None;
    let mut backup_wav: Option<Vec<u8>> = None;
    let mut wav: Option<Vec<u8>> = None;
    if source == "voice" && matches!(voice, AskVoice::Take) {
        let take = crate::lock_recovering(&LAST_AUDIO).take();
        let hold = using_live.then(|| crate::live::take_hold(hold_generation)).flatten();
        if let Some(done) = hold {
            match done.await {
                Ok(Ok(info)) => {
                    hold_info = Some(info);
                    if backup.is_some() {
                        // Kept only so a failed Live turn can still be answered by the backup text brain.
                        backup_wav = finish_take(take).await.ok().flatten();
                    }
                }
                Ok(Err(error)) if backup.is_some() => {
                    let choice = backup.as_ref().expect("checked");
                    let Some(taken) = finish_take(take).await? else {
                        return Err(error);
                    };
                    wav = Some(taken);
                    adapter = adapter::for_kind(choice.kind);
                    using_live = false;
                }
                Ok(Err(error)) => return Err(error),
                Err(_) if backup.is_some() => {
                    let choice = backup.as_ref().expect("checked");
                    let Some(taken) = finish_take(take).await? else {
                        return Err("The voice session ended before the question was ready.".into());
                    };
                    wav = Some(taken);
                    adapter = adapter::for_kind(choice.kind);
                    using_live = false;
                }
                Err(_) => return Err("The voice session ended before the question was ready.".into()),
            }
        } else {
            if selected.live_path() && !using_live {
                crate::live::cancel_hold();
            }
            let take = take.ok_or("Nothing was recorded.")?;
            wav = finish_take(Some(take)).await?;
        }
    }
    let mut text = text;
    let streamed = hold_info.is_some();
    if !using_live && text.is_none() && wav.is_some() {
        // Every text brain (including a Live backup) transcribes voice locally once, before the fast lane and the brain.
        text = Some(crate::brain::transcribe_wav(wav.take().unwrap_or_default()).await?);
    }
    if let Some(command) = text.as_deref().and_then(crate::listen::parse_voice_command) {
        if let Some(next) = continue_left_text(command) {
            text = Some(next);
        } else {
            return answer_command(&app, &label, turn, command).await;
        }
    }
    crate::act::clear_resume();
    let asked = text.clone().unwrap_or_else(|| "Spoken question".to_string());
    let question_asked = text.as_deref().is_some_and(crate::tts_text::asked_question);
    if let Some(spoken) = adapter::local_fast_lane_transcript(adapter, source.as_str(), streamed, text.as_deref()) {
        let spoken = spoken.to_string();
        let started = Instant::now();
        if let Some(local) = tauri::async_runtime::spawn_blocking(move || crate::local_command::try_run(&spoken)).await.ok().flatten() {
            let elapsed = crate::turns::elapsed_ms(started);
            let action_ms = crate::turns::elapsed_ms(request_started);
            present_fast_lane(&app, &label, turn, &local, question_asked, using_live);
            log_fast_lane_turn(brain_kind_of(adapter), listen_style_of(&settings), action_ms, elapsed);
            let _ = app.emit_to(&label, "companion://say-end", turn);
            return Ok(());
        }
    }
    let overlay = overlays().into_iter().find(|o| o.label == label).ok_or("Unknown overlay.")?;
    let circled_global = region.map(|r| overlay.to_global(&r)).map(|(x, y, w, h)| (x, y, x + w as i32, y + h as i32));
    let circled = circled_global.and_then(|rect| crate::draw::draw_ops::physical_rect_to_canvas(rect, (overlay.x, overlay.y, overlay.width, overlay.height)));
    // The overlay is one pixel short of its monitor; the screenshot is the whole monitor.
    let monitor = (overlay.x, overlay.y, overlay.width, overlay.height + 1);
    let snapshot_started = Instant::now();
    let (jpeg, items, pixel_signature, screen_summary) = match hold_info {
        Some(info) => (info.jpeg, info.items, info.pixel_signature, info.screen),
        None => {
            let reading = take_pending_snapshot().unwrap_or_else(start_snapshot_read);
            let shot = tauri::async_runtime::spawn_blocking(move || crate::platform::screen_capture::capture_question(monitor))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| eprintln!("charlie capture: {e}"))
                .ok()
                .filter(|(_, mime, _)| *mime == "image/jpeg");
            let (jpeg, frame) = shot.map_or((None, None), |(bytes, _, frame)| (Some(bytes), frame));
            let pixel_signature = frame.as_ref().map(|frame| crate::frame_gate::pixel_signature(&frame.bgra, frame.width, frame.height));
            // The numbered items the model points and clicks by; only OCR waits for the frame, and a slow read is skipped rather than holding the question up.
            let focus = crate::act::Focus { cursor: cursor_position(), region: circled_global };
            let started = std::time::Instant::now();
            let reading = tauri::async_runtime::spawn_blocking(move || reading(monitor, frame.as_ref(), &focus));
            let (items, screen) = match tokio::time::timeout(ITEMS_WAIT, reading).await {
                Ok(Ok(pair)) => pair,
                _ => (None, None),
            };
            eprintln!("charlie items: {} in {} ms", items.as_deref().map_or(0, |t| t.lines().count()), started.elapsed().as_millis());
            (jpeg, items, pixel_signature, screen)
        }
    };
    let snapshot_ms = crate::turns::elapsed_ms(snapshot_started);
    let look_mode = if using_live { crate::frame_gate::GateMode::Live } else { crate::frame_gate::GateMode::Text };
    let mut look_gate = crate::frame_gate::FrameGate::new(crate::behavior::frame_threshold());
    let look_bytes = jpeg.as_ref().map_or(0, Vec::len);
    let _ = look_gate.observe(look_mode, pixel_signature.as_ref(), screen_summary.as_ref(), true, look_bytes);
    let notices = if using_live { Vec::new() } else { crate::jobs::take_undelivered_for_classic() };
    let input = crate::brain::TurnInput { history: history.unwrap_or_default(), text, wav, jpeg, circled, items, pixel_signature, screen: screen_summary, streamed, read_only: false, notices };
    let live = move || GENERATION.load(Ordering::Acquire) == generation;
    let mut sink = TurnSink::new(
        app.clone(),
        label.clone(),
        turn,
        monitor,
        using_live,
        !using_live && adapter.uses_local_tts(),
        hands_free,
        generation,
        question_asked,
    );
    let (notch_app, from) = (app.clone(), label.clone());
    let status = move |status: crate::act::Status| {
        let sink = StatusSink { from: from.clone(), overlay: Some(from.clone()), monitor: Some(monitor) };
        emit_status(&notch_app, &sink, status);
    };
    let hands = crate::act::Hands { monitor, generation, status, capture_photo: true, priority: crate::act::ActingPriority::Interactive };
    let mut fast_lane_logged = false;
    let brain_started = Instant::now();
    let result = if using_live {
        let fallback_input = backup.as_ref().map(|_| input.clone());
        let live_result = crate::live::turn(&app, &settings.live_model, input, live.clone(), hands.clone(), |line| sink.handle(line)).await;
        match live_result {
            Ok(()) => {
                if live() {
                    crate::lock_recovering(&BACKUP_NOTICE).live_worked();
                }
                Ok(())
            }
            Err(error) if !sink.spoke() && live() => {
                if let (Some(choice), Some(mut fallback)) = (backup.as_ref(), fallback_input) {
                    eprintln!("charlie ask: {error}");
                    adapter = adapter::for_kind(choice.kind);
                    sink.voiced = false;
                    sink.enable_local_voice();
                    if let Some(notice) = crate::lock_recovering(&BACKUP_NOTICE).take(choice) {
                        sink.announce(notice);
                    }
                    if fallback.text.is_none() {
                        let recorded = fallback.wav.take().or_else(|| backup_wav.take());
                        if let Some(recorded) = recorded {
                            match crate::brain::transcribe_wav(recorded).await {
                                Ok(transcribed) => fallback.text = Some(transcribed),
                                Err(transcribe_error) => return Err(transcribe_error),
                            }
                        }
                    }
                    if fallback.text.is_none() && fallback.wav.is_none() {
                        return Err(error);
                    }
                    let fallback_question = fallback.text.as_deref().is_some_and(crate::tts_text::asked_question);
                    let fallback_started = Instant::now();
                    let local = if source == "voice" {
                        if let Some(spoken) = adapter::local_fast_lane_transcript(adapter, "voice", false, fallback.text.as_deref()) {
                            let spoken = spoken.to_string();
                            tauri::async_runtime::spawn_blocking(move || crate::local_command::try_run(&spoken)).await.ok().flatten()
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(local) = local {
                        let elapsed = crate::turns::elapsed_ms(fallback_started);
                        let action_ms = crate::turns::elapsed_ms(request_started);
                        present_fast_lane(&app, &label, turn, &local, fallback_question, false);
                        log_fast_lane_turn(brain_kind_of(adapter), listen_style_of(&settings), action_ms, elapsed);
                        fast_lane_logged = true;
                        Ok(())
                    } else {
                        fallback.notices = crate::jobs::take_undelivered_for_classic();
                        crate::brain::turn(&app, fallback, live.clone(), hands.clone(), |line| sink.handle(line)).await
                    }
                } else {
                    Err(error)
                }
            }
            Err(error) => Err(error),
        }
    } else {
        if let Some(choice) = backup.as_ref() {
            if let Some(notice) = crate::lock_recovering(&BACKUP_NOTICE).take(choice) {
                sink.announce(notice);
            }
        }
        crate::brain::turn(&app, input, live.clone(), hands, |line| sink.handle(line)).await
    };
    let alive = live();
    let brain_ms = crate::turns::elapsed_ms(brain_started);
    sink.finish_voice(result.is_ok() && alive, alive);
    if !fast_lane_logged {
        log_brain_turn(brain_kind_of(adapter), listen_style_of(&settings), request_started, Some(snapshot_ms), brain_ms, crate::act::turn_metrics(generation));
    }
    // Sent after the last line, so the overlay knows every sentence has arrived before it settles.
    let _ = app.emit_to(&label, "companion://say-end", turn);
    if let Err(error) = &result {
        eprintln!("charlie ask: {error}");
    }
    if result.is_ok() && alive {
        let reply = sink.said.iter().map(|line| line.say.as_str()).filter(|line| !line.is_empty()).collect::<Vec<_>>().join(" ");
        crate::memory::remember_chat(&asked, &reply);
        let at_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        crate::rewind::remember(&app, crate::rewind::Answer { at_ms, overlay: label.clone(), ask: asked, lines: sink.said });
    }
    result
}

#[tauri::command]
pub fn companion_text_closed(window: tauri::WebviewWindow) {
    if !window.label().starts_with("overlay-") {
        return;
    }
    TEXT_OPEN.store(false, Ordering::Release);
    restore_foreground();
}

/// Opens the existing cursor chat from the island's Ask row, on the screen under the pointer.
#[tauri::command]
pub fn companion_open_chat(window: tauri::WebviewWindow, app: AppHandle) -> Result<(), String> {
    crate::require_window(&window, &["island"])?;
    let (x, y) = cursor_position().unwrap_or_default();
    let screens = overlays();
    let owner = screens
        .iter()
        .find(|overlay| overlay.contains(x, y))
        .or_else(|| screens.first())
        .map(|overlay| overlay.label.clone())
        .ok_or("No screen is ready for chat.")?;
    on_gesture(&app, &owner, GestureEvent::TextOpen);
    Ok(())
}

#[tauri::command]
pub fn companion_perf(window: tauri::WebviewWindow, frames: u32, p50_ms: f64, p95_ms: f64, max_ms: f64) {
    // Logged so frame budgets are measured on a real machine, not claimed.
    eprintln!("charlie perf {}: {frames} frames, draw p50 {p50_ms:.2} ms, p95 {p95_ms:.2} ms, max {max_ms:.2} ms", window.label());
}

#[cfg(windows)]
fn ensure_overlay_visible(window: &tauri::WebviewWindow) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindowVisible, ShowWindow, SW_SHOWNOACTIVATE};
    if let Ok(hwnd) = window.hwnd() {
        let hwnd = hwnd.0 as _;
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        }
    }
}

#[cfg(not(windows))]
fn ensure_overlay_visible(window: &tauri::WebviewWindow) {
    if !window.is_visible().unwrap_or(true) {
        let _ = window.show();
    }
}

#[cfg(windows)]
pub(crate) fn show_without_focus(window: &tauri::WebviewWindow) -> tauri::Result<()> {
    // window.show() activates the window, which would steal focus from the user's app at launch.
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
    unsafe { ShowWindow(window.hwnd()?.0 as _, SW_SHOWNOACTIVATE) };
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn show_without_focus(window: &tauri::WebviewWindow) -> tauri::Result<()> {
    window.show()
}

#[cfg(windows)]
fn take_focus(window: &tauri::WebviewWindow) -> bool {
    window.hwnd().is_ok_and(|hwnd| crate::platform::foreground::force_foreground(hwnd.0 as isize))
}

#[cfg(not(windows))]
fn take_focus(window: &tauri::WebviewWindow) -> bool {
    window.set_focus().is_ok()
}

#[cfg(windows)]
fn cursor_position() -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut point = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut point) } != 0).then_some((point.x, point.y))
}

#[cfg(not(windows))]
fn cursor_position() -> Option<(i32, i32)> {
    None
}

#[cfg(windows)]
fn remember_foreground() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let window = unsafe { GetForegroundWindow() };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    if !window.is_null() && pid != std::process::id() {
        SAVED_FOREGROUND.store(window as isize, Ordering::Release);
    }
}

#[cfg(windows)]
fn restore_foreground() {
    // Hands focus back to the app the user was in, only if one of our overlays took it.
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, IsWindow, SetForegroundWindow};
    let saved = SAVED_FOREGROUND.swap(0, Ordering::AcqRel);
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
    if saved != 0 && pid == std::process::id() && unsafe { IsWindow(saved as _) } != 0 && unsafe { SetForegroundWindow(saved as _) } == 0 {
        std::thread::spawn(move || crate::platform::foreground::force_foreground(saved));
    }
}

#[cfg(not(windows))]
fn remember_foreground() {}

#[cfg(not(windows))]
fn restore_foreground() {}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlay() -> Overlay {
        Overlay { label: "overlay-1".into(), x: 1920, y: -200, width: 2560, height: 1440, scale: 1.5 }
    }

    #[test]
    fn the_windows_voice_never_joins_an_installed_local_voice() {
        assert!(windows_voice_speaks(false, false));
        assert!(!windows_voice_speaks(false, true));
        assert!(!windows_voice_speaks(true, false));
    }

    #[test]
    fn cursor_maps_into_each_monitors_css_pixels() {
        let o = overlay();
        assert_eq!(o.to_local(1920 + 300, -200 + 150), (200.0, 100.0));
        assert!(o.contains(1920, -200) && !o.contains(1919, 0) && !o.contains(1920 + 2560, 0));
    }

    #[test]
    fn circled_region_maps_back_to_global_physical_pixels() {
        let r = Region { x: 100.0, y: 40.0, width: 200.0, height: 0.1 };
        assert_eq!(overlay().to_global(&r), (2070, -140, 300, 1));
    }

    #[test]
    fn recordings_show_every_charlie_window_but_private_ones() {
        for label in ["overlay-7", "island", "livepill", "some-panel"] {
            assert!(recordable(label), "{label}");
        }
        crate::lock_recovering(&PRIVATE_WINDOWS).push("overlay-8".into());
        assert!(!recordable("overlay-8") && recordable("overlay-7"));
        crate::lock_recovering(&PRIVATE_WINDOWS).retain(|label| label != "overlay-8");
        assert!(ScreenWatch::begin().is_none(), "nothing to hide while recordings do not show Charlie");
    }

    #[test]
    fn only_the_circle_drag_captures_the_mouse() {
        assert!(wants_capture(Gesture::Talking));
        assert!(!wants_capture(Gesture::Text) && !wants_capture(Gesture::Idle) && !wants_capture(Gesture::Suppressed) && !wants_capture(Gesture::Pending { since_ms: 0 }));
    }

    #[test]
    fn overlays_stop_one_pixel_short_so_windows_never_sees_a_full_screen_app() {
        assert_eq!(overlay_size(1920, 1080), PhysicalSize::new(1920, 1079));
        assert_eq!(overlay_size(800, 1), PhysicalSize::new(800, 1));
    }

    #[test]
    fn capture_is_applied_only_on_change() {
        assert_eq!(next_capturing(None, false), Some(false));
        assert_eq!(next_capturing(Some(false), false), None);
        assert_eq!(next_capturing(Some(false), true), Some(true));
        assert_eq!(next_capturing(Some(true), false), Some(false));
    }

    #[test]
    fn pointer_capture_is_tracked_per_overlay_and_clears_only_its_own() {
        let card = Region { x: 10.0, y: 10.0, width: 100.0, height: 50.0 };
        let mut held = Vec::new();
        set_pointer_capture(&mut held, "overlay-0", vec![card]);
        set_pointer_capture(&mut held, "overlay-1", vec![card]);
        set_pointer_capture(&mut held, "overlay-0", vec![card]);
        let labels: Vec<&str> = held.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels, vec!["overlay-1", "overlay-0"]);
        set_pointer_capture(&mut held, "overlay-0", Vec::new());
        assert_eq!(held.len(), 1);
        set_pointer_capture(&mut held, "overlay-1", Vec::new());
        assert!(held.is_empty());
    }

    #[test]
    fn overlay_takes_the_pointer_only_over_its_own_boxes() {
        let overlay = Overlay { label: "overlay-0".into(), x: 1920, y: 0, width: 2880, height: 1620, scale: 1.5 };
        let card = [Region { x: 100.0, y: 100.0, width: 200.0, height: 80.0 }];
        assert!(cursor_over_regions(&overlay, &card, Some((1920 + 200, 160))), "inside the card (150..450, 150..270 physical)");
        assert!(!cursor_over_regions(&overlay, &card, Some((1920 + 600, 160))), "beside the card the screen stays clickable");
        assert!(!cursor_over_regions(&overlay, &card, Some((100, 160))), "another monitor");
        assert!(!cursor_over_regions(&overlay, &card, None));
        assert!(!cursor_over_regions(&overlay, &[], Some((1920 + 200, 160))));
        let kit = [
            card[0],
            Region { x: 500.0, y: 300.0, width: 180.0, height: 120.0 },
            Region { x: 900.0, y: 40.0, width: 140.0, height: 100.0 },
        ];
        assert!(cursor_over_regions(&overlay, &kit, Some((1920 + 760, 520))), "second kit rect");
        assert!(cursor_over_regions(&overlay, &kit, Some((1920 + 1400, 100))), "third kit rect");
        assert!(!cursor_over_regions(&overlay, &kit, Some((1920 + 1000, 800))), "between rects stays click-through");
    }

    #[test]
    fn success_gives_silent_tick() {
        assert_eq!(step_feedback(true, false, "Clicked Save."), StepFeedback::Tick);
        assert_eq!(step_feedback(true, true, "Clicked Save."), StepFeedback::Speak("Clicked Save.".into()));
        assert_eq!(
            step_feedback(false, false, "Clicked Save, nothing changed."),
            StepFeedback::Speak("Clicked Save, nothing changed.".into())
        );
        assert_eq!(
            step_feedback(false, true, "Clicked Save, nothing changed."),
            StepFeedback::Speak("Clicked Save, nothing changed.".into())
        );
        assert_eq!(step_feedback(false, false, "  "), StepFeedback::Silent);
        assert!(fast_lane_verified_changed("Clicked Save."));
        assert!(fast_lane_verified_changed("Opened Notepad."));
        assert!(!fast_lane_verified_changed("Clicked Save, nothing changed."));
        assert!(crate::tts_text::asked_question("Did that open Notepad?"));
        assert!(!crate::tts_text::asked_question("click Save"));
    }

    #[test]
    fn debug_boxes_emit_each_new_snapshot_and_clear_once_when_off() {
        assert_eq!(debug_emit_step(true, None, None), (None, false), "no read yet");
        assert_eq!(debug_emit_step(true, None, Some(1)), (Some(1), true), "first live read is sent");
        assert_eq!(debug_emit_step(true, Some(1), Some(1)), (Some(1), false), "same read is not resent");
        assert_eq!(debug_emit_step(true, Some(1), Some(2)), (Some(2), true), "a fresh read is sent at once");
        assert_eq!(debug_emit_step(false, Some(2), None), (None, true), "turning it off clears the boxes");
        assert_eq!(debug_emit_step(false, None, None), (None, false), "stays quiet while off");
    }

    #[test]
    fn overlay_cursor_hit_test_includes_bottom_monitor_row_and_clamps_local_y() {
        let overlay = Overlay { label: "overlay-0".into(), x: 0, y: 0, width: 1920, height: 1079, scale: 1.0 };
        assert!(!overlay.contains(500, 1079), "window itself is 1 px short");
        assert!(overlay.contains_cursor(500, 1079), "last monitor pixel row stays inside for cursor");
        assert!(!overlay.contains_cursor(500, 1080), "row below monitor is outside");
        assert!(!overlay.contains_cursor(1920, 500), "column past right edge is outside");
        assert_eq!(overlay.cursor_to_local(500, 1079), (500.0, 1078.0));
        assert_eq!(overlay.cursor_to_local(500, 1078), (500.0, 1078.0));
        let scaled = Overlay { label: "overlay-1".into(), x: 1920, y: 0, width: 2560, height: 1439, scale: 2.0 };
        assert!(scaled.contains_cursor(2000, 1439));
        assert_eq!(scaled.cursor_to_local(2000, 1439), (40.0, 719.0));
    }

    #[test]
    fn snapshot_starts_on_key_down() {
        let key_down = Instant::now();
        let mut slot: FreshSlot<&str> = FreshSlot::default();
        let mut reads = 0;
        let start = |reads: &mut usize| {
            *reads += 1;
            "numbered items"
        };
        slot.put(key_down, start(&mut reads));
        assert_eq!(reads, 1, "key down starts the read before the turn ends");
        let turn_end = key_down + Duration::from_millis(400);
        assert_eq!(slot.take(turn_end, SNAPSHOT_FRESH), Some("numbered items"), "turn end reuses the read started on key down");
        assert_eq!(slot.take(turn_end, SNAPSHOT_FRESH), None, "a pending read is handed over once");
        assert_eq!(reads, 1, "the reused read does not start another");
        slot.put(key_down, "old");
        assert_eq!(slot.take(key_down + SNAPSHOT_FRESH + Duration::from_millis(1), SNAPSHOT_FRESH), None, "a stale read is dropped");
    }
}

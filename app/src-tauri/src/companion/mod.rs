//! Companion overlays: one transparent click-through window per monitor, fed by a single polling thread that is the only caller of `set_ignore_cursor_events`.

pub(crate) mod keys;
mod mic;
#[cfg(test)]
pub(crate) use mic::wav as mic_wav;

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

use keys::{Gesture, GestureEvent};

/// Cursor and key poll period; about 120 Hz so the comet follows without visible lag.
const POLL: Duration = Duration::from_millis(8);
/// Overlay geometry is re-read this often to pick up display changes and DPI moves.
const GEOMETRY_REFRESH: Duration = Duration::from_secs(2);

static TEXT_OPEN: AtomicBool = AtomicBool::new(false);
/// The generation of the question that has acted on the PC (0: none); Esc stops it until that question ends.
static ACTING: AtomicU64 = AtomicU64::new(0);

pub(crate) fn acting(generation: u64) {
    ACTING.store(generation, Ordering::Release);
}

/// Clears `ACTING` when its question ends, however it ends, unless a newer question has taken it.
struct ActingEnds(u64);

impl Drop for ActingEnds {
    fn drop(&mut self) {
        let _ = ACTING.compare_exchange(self.0, 0, Ordering::AcqRel, Ordering::Acquire);
    }
}
static SAVED_FOREGROUND: AtomicIsize = AtomicIsize::new(0);
static OVERLAYS: Mutex<Vec<Overlay>> = Mutex::new(Vec::new());
static LAST_AUDIO: Mutex<Option<mic::Take>> = Mutex::new(None);
/// Bumped by every new gesture and by Esc, so a reply still streaming for an older ask stops.
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// The overlay a Rewind reopen gave the chat to, picked up by the input loop as the gesture owner.
static REOPENED: Mutex<Option<String>> = Mutex::new(None);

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

/// Creates one overlay per monitor and starts the input thread.
pub fn start(app: &AppHandle) -> tauri::Result<()> {
    for (index, monitor) in app.available_monitors()?.iter().enumerate() {
        let label = format!("overlay-{index}");
        let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html".into()))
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
        window.set_position(PhysicalPosition::new(monitor.position().x, monitor.position().y))?;
        window.set_size(overlay_size(monitor.size().width, monitor.size().height))?;
    }
    refresh_overlays(app);
    let app = app.clone();
    std::thread::Builder::new().name("charlie-input".into()).spawn(move || input_loop(app))?;
    Ok(())
}

/// One pixel short of the monitor: a topmost window covering it exactly makes Windows think a full-screen app runs, which holds back tray flyouts, Win+K and notifications.
fn overlay_size(width: u32, height: u32) -> PhysicalSize<u32> {
    PhysicalSize::new(width, height.saturating_sub(1).max(1))
}

/// The overlays and the notch, bottom first, for the topmost owner.
#[cfg(windows)]
pub(crate) fn keep_on_top(app: &AppHandle) {
    let mut windows: Vec<isize> = app.get_webview_window("island").and_then(|w| w.hwnd().ok()).map(|h| h.0 as isize).into_iter().collect();
    windows.extend(app.webview_windows().into_iter().filter(|(label, _)| label.starts_with("overlay-")).filter_map(|(_, w)| w.hwnd().ok().map(|h| h.0 as isize)));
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

fn input_loop(app: AppHandle) {
    let start = Instant::now();
    let mut gesture = Gesture::Idle;
    let mut captured = None;
    let mut owner: Option<String> = None;
    let mut last_cursor = None;
    let mut last_refresh = Instant::now();
    let mut esc_was = false;
    loop {
        if last_refresh.elapsed() >= GEOMETRY_REFRESH {
            refresh_overlays(&app);
            last_refresh = Instant::now();
        }
        let overlays = overlays();
        let cursor = cursor_position();
        if let Some((x, y)) = cursor.filter(|_| cursor != last_cursor) {
            last_cursor = cursor;
            for overlay in &overlays {
                let (lx, ly) = overlay.to_local(x, y);
                let _ = app.emit_to(&overlay.label, "companion://cursor", serde_json::json!({ "x": lx, "y": ly, "inside": overlay.contains(x, y) }));
            }
        }

        let keys = keys::read(TEXT_OPEN.load(Ordering::Acquire));
        // Esc stops Charlie's hands at once; the key still reaches the app, as every key does.
        let acting = ACTING.load(Ordering::Acquire);
        if keys.esc && !esc_was && acting != 0 && acting == GENERATION.load(Ordering::Acquire) && !crate::act::sent_keys_lately() {
            GENERATION.fetch_add(1, Ordering::AcqRel);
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

        if let Some(capture) = next_capturing(captured, wants_capture(gesture)) {
            for overlay in &overlays {
                if let Some(window) = app.get_webview_window(&overlay.label) {
                    let _ = window.set_ignore_cursor_events(!capture);
                    if captured.is_none() {
                        let _ = show_without_focus(&window);
                    }
                }
            }
            captured = Some(capture);
        }
        std::thread::sleep(POLL);
    }
}

/// Gesture events go only to the overlay under the cursor when the gesture began.
fn on_gesture(app: &AppHandle, owner: &str, event: GestureEvent) {
    match event {
        GestureEvent::TalkStart => {
            GENERATION.fetch_add(1, Ordering::AcqRel);
            crate::lock_recovering(&LAST_AUDIO).take();
            remember_foreground();
            mic::start();
        }
        GestureEvent::TextOpen => open_text(app, owner),
        GestureEvent::TalkEnd => {
            // Stopped before the event goes out, so the overlay's ask always finds this recording.
            *crate::lock_recovering(&LAST_AUDIO) = mic::stop();
            restore_foreground();
        }
        GestureEvent::Rewind | GestureEvent::RewindEnd => {}
        GestureEvent::Cancel => {
            GENERATION.fetch_add(1, Ordering::AcqRel);
            crate::lock_recovering(&LAST_AUDIO).take();
            mic::cancel();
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
    /// Already heard in Gemini Live's own voice, so the overlay shows it without speaking it again.
    voiced: bool,
}

/// How long a question waits for its numbered items before going without them.
const ITEMS_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);

#[tauri::command]
pub async fn companion_ask(app: AppHandle, window: tauri::WebviewWindow, turn: u32, source: String, text: Option<String>, region: Option<Region>, history: Option<Vec<crate::brain::Exchange>>) -> Result<(), String> {
    // Each spoken line goes to the asking overlay as soon as it streams in; the command resolves when the reply is complete.
    // Each ask is its own generation, so a chat follow-up stops the answer still streaming before it.
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    let _acting = ActingEnds(generation);
    let wav = match source.as_str() {
        "voice" => {
            let take = crate::lock_recovering(&LAST_AUDIO).take().ok_or("Nothing was recorded.")?;
            Some(tauri::async_runtime::spawn_blocking(move || take.wav()).await.map_err(|e| e.to_string())??)
        }
        _ => None,
    };
    let overlay = overlays().into_iter().find(|o| o.label == window.label()).ok_or("Unknown overlay.")?;
    let circled = region.and_then(|r| {
        let (x, y, w, h) = overlay.to_global(&r);
        crate::draw::draw_ops::physical_rect_to_canvas((x, y, x + w as i32, y + h as i32), (overlay.x, overlay.y, overlay.width, overlay.height))
    });
    // The overlay is one pixel short of its monitor; the screenshot is the whole monitor.
    let monitor = (overlay.x, overlay.y, overlay.width, overlay.height + 1);
    let shot = tauri::async_runtime::spawn_blocking(move || crate::platform::screen_capture::capture_question(monitor))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| eprintln!("charlie capture: {e}"))
        .ok()
        .filter(|(_, mime, _)| *mime == "image/jpeg");
    let (jpeg, frame) = shot.map_or((None, None), |(bytes, _, frame)| (Some(bytes), frame));
    // The numbered items the model points and clicks by; a slow read is skipped rather than holding the question up.
    let started = std::time::Instant::now();
    let reading = tauri::async_runtime::spawn_blocking(move || crate::act::screen_items(monitor, frame.as_ref()));
    let items = crate::act::use_items(match tokio::time::timeout(ITEMS_WAIT, reading).await {
        Ok(Ok(items)) => Some(items),
        _ => None,
    });
    eprintln!("charlie items: {} in {} ms", items.as_deref().map_or(0, |t| t.lines().count()), started.elapsed().as_millis());
    let asked = text.clone().unwrap_or_else(|| "Spoken question".to_string());
    let input = crate::brain::TurnInput { history: history.unwrap_or_default(), text, wav, jpeg, circled, items };
    let mut said = Vec::new();
    let label = window.label().to_string();
    let mut index = 0;
    let live = move || GENERATION.load(Ordering::Acquire) == generation;
    let settings = crate::brain::load_settings(&app);
    let voiced = settings.mode == crate::brain::Mode::Realtime;
    let on_line = |mut line: crate::brain::Line| {
        index += 1;
        crate::draw::draw_ops::place_on_items(&mut line.draw, monitor, crate::act::item_rect);
        said.push(crate::rewind::Said { say: line.say.clone(), draw: line.draw.clone() });
        let draw = crate::brain::draw_payload(line.draw, &format!("turn-{turn}-{index}"));
        let _ = app.emit_to(&label, "companion://say", Say { turn, say: line.say, draw, voiced });
    };
    let (notch_app, from) = (app.clone(), label.clone());
        let status = move |status: crate::act::Status| {
            let (kind, caption) = match status {
                crate::act::Status::Doing(what) => ("act", what),
                crate::act::Status::HandBack(why) => ("hand", why),
            };
            let _ = notch_app.emit_to("island", "notch://state", serde_json::json!({ "kind": kind, "caption": caption, "from": from }));
        };
    let hands = crate::act::Hands { monitor, generation, status };
    let result = if voiced { crate::live::turn(&app, &settings.live_model, input, live, hands, on_line).await } else { crate::brain::turn(&app, input, live, hands, on_line).await };
    // Sent after the last line, so the overlay knows every sentence has arrived before it settles.
    let _ = app.emit_to(&label, "companion://say-end", turn);
    if let Err(error) = &result {
        eprintln!("charlie ask: {error}");
    }
    if result.is_ok() && live() {
        let at_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        crate::rewind::remember(&app, crate::rewind::Answer { at_ms, overlay: label.clone(), ask: asked, lines: said });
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

#[tauri::command]
pub fn companion_perf(window: tauri::WebviewWindow, frames: u32, p50_ms: f64, p95_ms: f64, max_ms: f64) {
    // Logged so frame budgets are measured on a real machine, not claimed.
    eprintln!("charlie perf {}: {frames} frames, draw p50 {p50_ms:.2} ms, p95 {p95_ms:.2} ms, max {max_ms:.2} ms", window.label());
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
}

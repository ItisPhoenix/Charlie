//! The notch: the island window hangs from the top centre of the primary monitor and is resized to whatever the page shows, so it never covers more of the screen than its own shape.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize};

const LABEL: &str = "island";
const PREFS_FILE: &str = "ui.json";
/// The window that had focus before Settings opened, so Esc can hand it back.
static BEFORE_SETTINGS: AtomicIsize = AtomicIsize::new(0);
/// Cached debug-view switch so background loops never poll ui.json on disk.
static DEBUG_BOXES: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)] #[serde(rename_all = "lowercase")]
pub enum Place {
    #[default]
    Cursor,
    Notch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)] #[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
    System,
}

/// Closed island style: the classic clock or the thin minimized line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ClosedStyle {
    #[default]
    Clock,
    Line,
}

impl<'de> Deserialize<'de> for ClosedStyle {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct StyleVisitor;
        impl serde::de::Visitor<'_> for StyleVisitor {
            type Value = ClosedStyle;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("clock or line")
            }
            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<ClosedStyle, E> {
                Ok(match value.trim().to_ascii_lowercase().as_str() {
                    "line" | "mini" | "minimized" => ClosedStyle::Line,
                    _ => ClosedStyle::Clock,
                })
            }
            fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<ClosedStyle, E> {
                Ok(if value { ClosedStyle::Line } else { ClosedStyle::Clock })
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<ClosedStyle, E> {
                Ok(ClosedStyle::Clock)
            }
        }
        deserializer.deserialize_any(StyleVisitor)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "StoredUiPrefs", rename_all = "camelCase")]
pub struct UiPrefs {
    /// Where spoken sentences are shown: beside the comet, or scrolling through the notch pill.
    pub captions: Place,
    /// Where Ctrl+Alt+Space opens the chat: beside the cursor, or under the notch.
    pub chat: Place,
    /// The soft tail behind the comet.
    pub trail: bool,
    /// Keeps the last answers on this PC so Rewind can step back through them.
    pub rewind: bool,
    /// Look of the island, notch, overlays and Settings.
    pub theme: Theme,
    /// Settings → Island: the closed island as the classic clock or the minimized line.
    pub closed_style: ClosedStyle,
    /// Settings → Island: use the roomier player while media is active on the Now tab.
    pub expand_player: bool,
    /// Settings → Diagnostics: draw every snapshot item box with its source and id on the overlay.
    pub debug_boxes: bool,
    /// Settings → Island: see-through glass for the notch and island.
    pub glass_notch: bool,
    /// Settings → Island: swap object3d figures for real free-licence models when online.
    pub real3d: bool,
    /// Settings → Island: show blurred cover art behind the island while media plays.
    pub ambient_art: bool,
    /// Settings → Island: show the comet and control light in screen recordings (overlays only).
    pub show_in_recordings: bool,
    /// Last dragged top-left of the floating Live controls pill, in physical pixels.
    pub live_pill_pos: Option<(i32, i32)>,
    /// Always listening was stopped by the user; stays stopped until started again.
    pub listening_stopped: bool,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct StoredUiPrefs {
    captions: Place,
    chat: Place,
    trail: bool,
    rewind: bool,
    theme: Theme,
    #[serde(alias = "idleStyle", alias = "closed_style", alias = "idle_style")]
    closed_style: Option<ClosedStyle>,
    /// Legacy boolean form of the closed style; true was the minimized line.
    minimized: Option<bool>,
    expand_player: bool,
    debug_boxes: bool,
    glass_notch: bool,
    real3d: bool,
    ambient_art: bool,
    show_in_recordings: bool,
    live_pill_pos: Option<(i32, i32)>,
    #[serde(alias = "listening_stopped")]
    listening_stopped: bool,
}

impl Default for StoredUiPrefs {
    fn default() -> Self {
        Self {
            captions: Place::Cursor,
            chat: Place::Cursor,
            trail: true,
            rewind: true,
            theme: Theme::Dark,
            closed_style: None,
            minimized: None,
            expand_player: false,
            debug_boxes: false,
            glass_notch: false,
            real3d: true,
            ambient_art: true,
            show_in_recordings: false,
            live_pill_pos: None,
            listening_stopped: false,
        }
    }
}

impl From<StoredUiPrefs> for UiPrefs {
    fn from(stored: StoredUiPrefs) -> Self {
        let closed_style = stored.closed_style.unwrap_or(if stored.minimized.unwrap_or(false) {
            ClosedStyle::Line
        } else {
            ClosedStyle::Clock
        });
        Self {
            captions: stored.captions,
            chat: stored.chat,
            trail: stored.trail,
            rewind: stored.rewind,
            theme: stored.theme,
            closed_style,
            expand_player: stored.expand_player,
            debug_boxes: stored.debug_boxes,
            glass_notch: stored.glass_notch,
            real3d: stored.real3d,
            ambient_art: stored.ambient_art,
            show_in_recordings: stored.show_in_recordings,
            live_pill_pos: stored.live_pill_pos,
            listening_stopped: stored.listening_stopped,
        }
    }
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            captions: Place::Cursor,
            chat: Place::Cursor,
            trail: true,
            rewind: true,
            theme: Theme::Dark,
            closed_style: ClosedStyle::Clock,
            expand_player: false,
            debug_boxes: false,
            glass_notch: false,
            real3d: true,
            ambient_art: true,
            show_in_recordings: false,
            live_pill_pos: None,
            listening_stopped: false,
        }
    }
}

/// Places the notch and shows it without taking focus from the user's app.
pub fn start(app: &AppHandle) {
    DEBUG_BOXES.store(load_prefs(app).debug_boxes, Ordering::Release);
    let Some(window) = app.get_webview_window(LABEL) else { return };
    // The notch must not appear in its own screen frames; its clock and animations would look like constant change.
    crate::platform::screen_capture::exclude_window_from_capture(&window);
    // A missing notch must not stop the rest of Charlie from starting. It never activates on a click; only Settings takes the keyboard.
    set_no_activate(&window, true);
    crate::companion::hide_from_taskbar(&window);
    #[cfg(windows)]
    if let Ok(hwnd) = window.hwnd() {
        crate::platform::foreground::set_notch_window(hwnd.0 as isize);
    }
    if let Err(error) = place(&window, 208.0, 36.0).and_then(|()| crate::companion::show_without_focus(&window)) {
        eprintln!("charlie notch: {error}");
    }
}

/// Left edge, in physical pixels, that centres a window of `width` logical pixels on a monitor.
fn centred_x(monitor_x: i32, monitor_width: u32, width: f64, scale: f64) -> i32 {
    monitor_x + ((f64::from(monitor_width) - width * scale) / 2.0).round() as i32
}

/// Sizes and centres in the primary monitor's own scale, moving first so a DPI change on the move cannot rescale the size.
fn place(window: &tauri::WebviewWindow, width: f64, height: f64) -> tauri::Result<()> {
    let Some(monitor) = window.primary_monitor()? else { return Ok(()) };
    let scale = monitor.scale_factor();
    window.set_position(PhysicalPosition::new(centred_x(monitor.position().x, monitor.size().width, width, scale), monitor.position().y))?;
    window.set_size(PhysicalSize::new((width * scale).round() as u32, (height * scale).round() as u32))
}

fn valid_size(width: f64, height: f64) -> bool {
    (1.0..=2000.0).contains(&width) && (1.0..=2000.0).contains(&height)
}

/// Pure: Charlie lives in the tray only, so Settings never takes a taskbar button.
pub(crate) fn settings_skip_taskbar(_open: bool) -> bool {
    true
}

/// Grows the notch into Settings, for the tray menu and a second launch.
pub fn open_settings(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_skip_taskbar(settings_skip_taskbar(true));
        let _ = take_focus(&window);
    }
    let _ = app.emit_to(LABEL, "notch://settings", ());
}

pub(crate) fn set_no_activate(window: &tauri::WebviewWindow, on: bool) {
    #[cfg(windows)]
    if let Ok(hwnd) = window.hwnd() {
        crate::platform::foreground::set_no_activate(hwnd.0 as isize, on);
    }
    #[cfg(not(windows))]
    let _ = (window, on);
}

/// Settings needs the keyboard; the foreground ladder gets it past the Windows focus lock and remembers whose it was.
#[cfg(windows)]
fn take_focus(window: &tauri::WebviewWindow) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let Ok(hwnd) = window.hwnd() else { return false };
    set_no_activate(window, false);
    let before = unsafe { GetForegroundWindow() } as isize;
    if before != hwnd.0 as isize {
        BEFORE_SETTINGS.store(before, Ordering::Relaxed);
    }
    crate::platform::foreground::force_foreground(hwnd.0 as isize)
}

#[cfg(not(windows))]
fn take_focus(window: &tauri::WebviewWindow) -> bool {
    window.set_focus().is_ok()
}

/// Pure: only return focus when closing Settings if Settings itself still holds foreground and the prior window is alive and unminimized.
pub(crate) fn should_give_back_focus(
    give_back: bool,
    before_hwnd: isize,
    current_foreground: isize,
    notch_hwnd: isize,
    before_valid: bool,
    before_minimized: bool,
) -> bool {
    give_back
        && before_hwnd != 0
        && before_hwnd != notch_hwnd
        && current_foreground == notch_hwnd
        && before_valid
        && !before_minimized
}

/// The page opens or closes Settings; on Esc the keyboard goes back to the app that had it only if Settings still holds focus.
#[tauri::command]
pub fn notch_focus(window: tauri::WebviewWindow, open: bool, give_back: bool) -> Result<bool, String> {
    crate::require_window(&window, &[LABEL])?;
    let _ = window.set_skip_taskbar(settings_skip_taskbar(open));
    // Settings holds keys and accounts, so it stays out of recordings while it is open.
    crate::companion::set_private(window.app_handle(), LABEL, open);
    if open {
        return Ok(take_focus(&window));
    }
    set_no_activate(&window, true);
    let before = BEFORE_SETTINGS.swap(0, Ordering::Relaxed);
    #[cfg(windows)]
    if give_back && before != 0 {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsIconic, IsWindow};
        let notch_hwnd = window.hwnd().map(|h| h.0 as isize).unwrap_or(0);
        let current = unsafe { GetForegroundWindow() } as isize;
        let valid = unsafe { IsWindow(before as HWND) } != 0;
        let minimized = valid && unsafe { IsIconic(before as HWND) } != 0;
        if should_give_back_focus(give_back, before, current, notch_hwnd, valid, minimized) {
            crate::platform::foreground::restore_foreground(before);
        }
    }
    Ok(true)
}

#[tauri::command]
pub fn notch_resize(window: tauri::WebviewWindow, width: f64, height: f64) -> Result<(), String> {
    crate::require_window(&window, &[LABEL])?;
    if !valid_size(width, height) {
        return Err("The notch cannot be that size.".into());
    }
    place(&window, width, height).map_err(|e| e.to_string())
}

pub(crate) fn load_prefs(app: &AppHandle) -> UiPrefs {
    crate::brain::data_dir(app)
        .ok()
        .and_then(|dir| std::fs::read(dir.join(PREFS_FILE)).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Sends a notch state to the island or routes a listening-session status/error to the floating pill while visible.
pub(crate) fn emit_state(app: &AppHandle, payload: serde_json::Value) {
    match crate::livepill::on_state(app, &payload) {
        crate::livepill::StateRoute::Forward => {
            let _ = app.emit_to(LABEL, "notch://state", &payload);
        }
        crate::livepill::StateRoute::Pill(replacement) => {
            if let Some(state) = replacement {
                let _ = app.emit_to(LABEL, "notch://state", &state);
            }
        }
    }
}

#[tauri::command]
pub fn ui_prefs(app: AppHandle) -> UiPrefs {
    load_prefs(&app)
}

pub(crate) fn debug_boxes_enabled() -> bool {
    DEBUG_BOXES.load(Ordering::Acquire)
}

/// Writes shared prefs and applies the side effects every save needs.
pub(crate) fn save_prefs(app: &AppHandle, prefs: &UiPrefs) -> Result<(), String> {
    let previous = load_prefs(app);
    let real3d_changed = previous.real3d != prefs.real3d;
    let recordings_changed = previous.show_in_recordings != prefs.show_in_recordings;
    let path = crate::brain::data_dir(app)?.join(PREFS_FILE);
    let bytes = serde_json::to_vec_pretty(prefs).map_err(|e| e.to_string())?;
    crate::platform::keystore::atomic_write(&path, &bytes).map_err(|e| format!("{e:?}"))?;
    DEBUG_BOXES.store(prefs.debug_boxes, Ordering::Release);
    if !prefs.rewind {
        crate::rewind::forget(app);
    }
    if recordings_changed {
        crate::companion::apply_show_in_recordings(app, prefs.show_in_recordings);
    }
    // Every window reads the same choices, so a change applies at once in the overlays and the notch.
    app.emit("ui://prefs", prefs).map_err(|e| e.to_string())?;
    if real3d_changed {
        crate::capabilities::changed(app);
    }
    Ok(())
}

/// Persists the user's Stop state; starting clears it again.
pub(crate) fn set_listening_stopped(app: &AppHandle, stopped: bool) -> Result<(), String> {
    let mut prefs = load_prefs(app);
    if prefs.listening_stopped == stopped {
        return Ok(());
    }
    prefs.listening_stopped = stopped;
    save_prefs(app, &prefs)?;
    crate::tray::refresh(app);
    Ok(())
}

#[tauri::command]
pub fn ui_prefs_save(window: tauri::WebviewWindow, app: AppHandle, mut prefs: UiPrefs) -> Result<(), String> {
    crate::require_window(&window, &[LABEL, "onboarding"])?;
    let saved = load_prefs(&app);
    // The floating Live pill and listening lifecycle own these; Settings saves must not reset them to stale copies.
    prefs.live_pill_pos = saved.live_pill_pos;
    prefs.listening_stopped = saved.listening_stopped;
    save_prefs(&app, &prefs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notch_is_centred_in_physical_pixels() {
        assert_eq!(centred_x(0, 1920, 200.0, 1.0), 860);
        assert_eq!(centred_x(0, 2560, 200.0, 1.5), 1130);
        assert_eq!(centred_x(-1920, 1920, 360.0, 1.0), -1920 + 780);
    }

    #[test]
    fn sizes_outside_the_screen_range_or_not_numbers_are_refused() {
        assert!(valid_size(200.0, 34.0));
        assert!(valid_size(2000.0, 1.0));
        for (w, h) in [(0.0, 34.0), (2001.0, 34.0), (200.0, f64::NAN), (f64::INFINITY, 34.0)] {
            assert!(!valid_size(w, h), "{w}x{h}");
        }
    }

    #[test]
    fn prefs_default_to_cursor_captions_with_a_trail_and_tolerate_missing_fields() {
        assert_eq!(
            UiPrefs::default(),
            UiPrefs {
                captions: Place::Cursor,
                chat: Place::Cursor,
                trail: true,
                rewind: true,
                theme: Theme::Dark,
                closed_style: ClosedStyle::Clock,
                expand_player: false,
                debug_boxes: false,
                glass_notch: false,
                real3d: true,
                ambient_art: true,
                show_in_recordings: false,
                live_pill_pos: None,
                listening_stopped: false,
            }
        );
        let parsed: UiPrefs = serde_json::from_str(r#"{"captions":"notch","expandPlayer":true}"#).unwrap();
        assert_eq!(parsed, UiPrefs { captions: Place::Notch, expand_player: true, ..UiPrefs::default() });
        let migrated: UiPrefs = serde_json::from_str(r#"{"minimized":true}"#).unwrap();
        assert_eq!(migrated.closed_style, ClosedStyle::Line, "legacy minimized=true loads as the minimized line");
        let legacy_false: UiPrefs = serde_json::from_str(r#"{"minimized":false}"#).unwrap();
        assert_eq!(legacy_false.closed_style, ClosedStyle::Clock);
        for (legacy, expected) in [("clock", ClosedStyle::Clock), ("pill", ClosedStyle::Clock), ("mini", ClosedStyle::Line), ("line", ClosedStyle::Line), ("minimized", ClosedStyle::Line)] {
            let parsed: UiPrefs = serde_json::from_str(&format!(r#"{{"closedStyle":"{legacy}"}}"#)).unwrap();
            assert_eq!(parsed.closed_style, expected, "{legacy}");
        }
        let saved = serde_json::to_value(UiPrefs { closed_style: ClosedStyle::Line, ..UiPrefs::default() }).unwrap();
        assert_eq!(saved["closedStyle"], serde_json::json!("line"));
    }

    #[test]
    fn listening_stopped_persists_and_accepts_snake_case() {
        assert!(!UiPrefs::default().listening_stopped);
        for json in [r#"{"listeningStopped":true}"#, r#"{"listening_stopped":true}"#] {
            let parsed: UiPrefs = serde_json::from_str(json).unwrap();
            assert!(parsed.listening_stopped, "{json}");
        }
        let saved = serde_json::to_value(UiPrefs { listening_stopped: true, ..UiPrefs::default() }).unwrap();
        assert_eq!(saved["listeningStopped"], serde_json::json!(true));
    }

    #[test]
    fn real3d_is_on_by_default_and_round_trips() {
        assert!(UiPrefs::default().real3d);
        let missing: UiPrefs = serde_json::from_str("{}").unwrap();
        assert!(missing.real3d);
        let off: UiPrefs = serde_json::from_str(r#"{"real3d":false}"#).unwrap();
        assert!(!off.real3d);
        let saved = serde_json::to_value(UiPrefs { real3d: false, ..UiPrefs::default() }).unwrap();
        assert_eq!(saved["real3d"], serde_json::json!(false));
    }

    #[test]
    fn glass_notch_is_off_by_default_and_round_trips() {
        assert!(!UiPrefs::default().glass_notch);
        let parsed: UiPrefs = serde_json::from_str(r#"{"glassNotch":true}"#).unwrap();
        assert!(parsed.glass_notch);
        let saved = serde_json::to_value(UiPrefs { glass_notch: true, ..UiPrefs::default() }).unwrap();
        assert_eq!(saved["glassNotch"], serde_json::json!(true));
    }

    #[test]
    fn theme_system_round_trips_while_dark_stays_the_default() {
        assert_eq!(Theme::default(), Theme::Dark);
        assert_eq!(serde_json::to_string(&Theme::System).unwrap(), "\"system\"");
        let parsed: UiPrefs = serde_json::from_str(r#"{"theme":"system"}"#).unwrap();
        assert_eq!(parsed.theme, Theme::System);
        let legacy: UiPrefs = serde_json::from_str(r#"{"theme":"light"}"#).unwrap();
        assert_eq!(legacy.theme, Theme::Light);
    }

    #[test]
    fn debug_boxes_off_by_default() {
        assert!(!UiPrefs::default().debug_boxes);
        let missing: UiPrefs = serde_json::from_str("{}").unwrap();
        assert!(!missing.debug_boxes);
        let saved = serde_json::to_value(UiPrefs { debug_boxes: true, ..UiPrefs::default() }).unwrap();
        assert_eq!(saved["debugBoxes"], serde_json::json!(true));
        let parsed: UiPrefs = serde_json::from_str(r#"{"debugBoxes":true}"#).unwrap();
        assert!(parsed.debug_boxes);
    }

    #[test]
    fn ambient_art_defaults_on_and_round_trips() {
        assert!(UiPrefs::default().ambient_art);
        let missing: UiPrefs = serde_json::from_str("{}").unwrap();
        assert!(missing.ambient_art);
        let saved = serde_json::to_value(UiPrefs { ambient_art: false, ..UiPrefs::default() }).unwrap();
        assert_eq!(saved["ambientArt"], serde_json::json!(false));
        let parsed: UiPrefs = serde_json::from_str(r#"{"ambientArt":false}"#).unwrap();
        assert!(!parsed.ambient_art);
    }

    #[test]
    fn show_in_recordings_defaults_off_and_round_trips() {
        assert!(!UiPrefs::default().show_in_recordings);
        let missing: UiPrefs = serde_json::from_str("{}").unwrap();
        assert!(!missing.show_in_recordings);
        let saved = serde_json::to_value(UiPrefs { show_in_recordings: true, ..UiPrefs::default() }).unwrap();
        assert_eq!(saved["showInRecordings"], serde_json::json!(true));
        let parsed: UiPrefs = serde_json::from_str(r#"{"showInRecordings":true}"#).unwrap();
        assert!(parsed.show_in_recordings);
    }

    #[test]
    fn settings_never_takes_a_taskbar_button() {
        assert!(settings_skip_taskbar(true));
        assert!(settings_skip_taskbar(false));
    }

    #[test]
    fn folding_settings_never_steals_focus_from_another_app() {
        // Normal close while Settings still holds foreground returns focus to the prior window.
        assert!(should_give_back_focus(true, 100, 200, 200, true, false));
        // User opened LM Studio (hwnd 300) after Settings: do not restore hwnd 100.
        assert!(!should_give_back_focus(true, 100, 300, 200, true, false));
        // Disabled, missing, self, destroyed or minimized prior windows are skipped.
        assert!(!should_give_back_focus(false, 100, 200, 200, true, false));
        assert!(!should_give_back_focus(true, 0, 200, 200, true, false));
        assert!(!should_give_back_focus(true, 200, 200, 200, true, false));
        assert!(!should_give_back_focus(true, 100, 200, 200, false, false));
        assert!(!should_give_back_focus(true, 100, 200, 200, true, true));
    }

    #[test]
    fn live_pill_position_round_trips_and_defaults_to_none() {
        assert_eq!(UiPrefs::default().live_pill_pos, None);
        let missing: UiPrefs = serde_json::from_str("{}").unwrap();
        assert_eq!(missing.live_pill_pos, None);
        let parsed: UiPrefs = serde_json::from_str(r#"{"livePillPos":[120,340]}"#).unwrap();
        assert_eq!(parsed.live_pill_pos, Some((120, 340)));
        let saved = serde_json::to_value(UiPrefs { live_pill_pos: Some((-40, 90)), ..UiPrefs::default() }).unwrap();
        assert_eq!(saved["livePillPos"], serde_json::json!([-40, 90]));
    }
}

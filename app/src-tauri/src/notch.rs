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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] #[serde(default, rename_all = "camelCase")]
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
    #[serde(default)]
    pub theme: Theme,
    /// Settings → Island: keep the closed island as the quiet, minimal time pill.
    #[serde(default)]
    pub minimized: bool,
    /// Settings → Island: use the roomier player while media is active on the Now tab.
    #[serde(default)]
    pub expand_player: bool,
    /// Settings → Diagnostics: draw every snapshot item box with its source and id on the overlay.
    #[serde(default)]
    pub debug_boxes: bool,
    /// Settings → Island: see-through glass for the notch and island.
    #[serde(default)]
    pub glass_notch: bool,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self { captions: Place::Cursor, chat: Place::Cursor, trail: true, rewind: true, theme: Theme::Dark, minimized: false, expand_player: false, debug_boxes: false, glass_notch: false }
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

/// Grows the notch into Settings, for the tray menu and a second launch.
pub fn open_settings(app: &AppHandle) {
    // The page asks for the keyboard itself (notch_focus) once Settings is drawn.
    let _ = app.emit_to(LABEL, "notch://settings", ());
}

fn set_no_activate(window: &tauri::WebviewWindow, on: bool) {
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

/// The page opens or closes Settings; on Esc the keyboard goes back to the app that had it, a click elsewhere already moved it.
#[tauri::command]
pub fn notch_focus(window: tauri::WebviewWindow, open: bool, give_back: bool) -> Result<bool, String> {
    crate::require_window(&window, &[LABEL])?;
    if open {
        return Ok(take_focus(&window));
    }
    set_no_activate(&window, true);
    let before = BEFORE_SETTINGS.swap(0, Ordering::Relaxed);
    #[cfg(windows)]
    if give_back && before != 0 {
        crate::platform::foreground::force_foreground(before);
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

#[tauri::command]
pub fn ui_prefs(app: AppHandle) -> UiPrefs {
    load_prefs(&app)
}

pub(crate) fn debug_boxes_enabled() -> bool {
    DEBUG_BOXES.load(Ordering::Acquire)
}

#[tauri::command]
pub fn ui_prefs_save(window: tauri::WebviewWindow, app: AppHandle, prefs: UiPrefs) -> Result<(), String> {
    crate::require_window(&window, &[LABEL, "onboarding"])?;
    let path = crate::brain::data_dir(&app)?.join(PREFS_FILE);
    let bytes = serde_json::to_vec_pretty(&prefs).map_err(|e| e.to_string())?;
    crate::platform::keystore::atomic_write(&path, &bytes).map_err(|e| format!("{e:?}"))?;
    DEBUG_BOXES.store(prefs.debug_boxes, Ordering::Release);
    if !prefs.rewind {
        crate::rewind::forget(&app);
    }
    // Every window reads the same choices, so a change applies at once in the overlays and the notch.
    app.emit("ui://prefs", &prefs).map_err(|e| e.to_string())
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
            UiPrefs { captions: Place::Cursor, chat: Place::Cursor, trail: true, rewind: true, theme: Theme::Dark, minimized: false, expand_player: false, debug_boxes: false, glass_notch: false }
        );
        let parsed: UiPrefs = serde_json::from_str(r#"{"captions":"notch","expandPlayer":true}"#).unwrap();
        assert_eq!(parsed, UiPrefs { captions: Place::Notch, expand_player: true, ..UiPrefs::default() });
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
}

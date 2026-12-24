//! Windows backend: adapts the existing Win32 implementations behind the
//! platform traits without changing their behaviour.

use std::time::Duration;

use super::capture_dxgi::{self, CapturedFrame};
use super::keystore::{self, KeyLifecycleError};
use super::screen_capture::{self, CapturedPhoto};
use super::traits::{
    Capture, Clicking, HeldControl, HotkeySpec, HotkeyState, Hotkeys, MonitorRect,
    OverlayExclude, OverlayExcludePolicy, PlatformBackend, PointerButton, Secrets, Seeing,
    Snapshot, SnapshotRequest,
};

pub(crate) struct WindowsBackend;

fn mouse_button(button: PointerButton) -> crate::act::input::MouseButton {
    use crate::act::input::MouseButton;
    match button {
        PointerButton::Left => MouseButton::Left,
        PointerButton::Right => MouseButton::Right,
        PointerButton::Middle => MouseButton::Middle,
    }
}

impl PlatformBackend for WindowsBackend {
    fn name(&self) -> &'static str {
        "windows"
    }
}

impl Seeing for WindowsBackend {
    fn snapshot(&self, request: SnapshotRequest) -> Result<Snapshot, String> {
        crate::act::desktop::windows_snapshot(request)
    }

    fn focused_descriptor(&self) -> String {
        crate::act::desktop::windows_focused_descriptor()
    }
}

impl Clicking for WindowsBackend {
    fn cursor_position(&self) -> Option<(i32, i32)> {
        crate::act::input::windows_cursor_position()
    }

    fn send_mouse(
        &self,
        nx: u32,
        ny: u32,
        button: Option<PointerButton>,
        double: bool,
    ) -> Result<(), String> {
        crate::act::input::send_mouse_native_windows(
            nx,
            ny,
            button.map(mouse_button),
            double,
        )
    }

    fn send_drag(
        &self,
        path: &[(u32, u32)],
        button: PointerButton,
        hold: &[String],
        stop: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let modifiers = crate::act::input::drag_modifier_vks(hold)
            .ok_or_else(|| "hold accepts distinct ctrl, alt or shift".to_string())?;
        crate::act::input::send_drag_native_windows(
            path,
            mouse_button(button),
            &modifiers,
            stop,
        )
    }

    fn send_text(
        &self,
        text: &str,
        pace: Duration,
        real_keys: bool,
        stop: &dyn Fn() -> bool,
    ) -> Result<usize, usize> {
        crate::act::input::send_text_paced_windows(text, pace, real_keys, stop)
    }

    fn send_chord(&self, keys: &[String]) -> Result<(), String> {
        let vks = crate::act::input::global_hotkey_vks(keys)?;
        crate::act::input::send_chord_native_windows(&vks)
    }

    fn hold_keys(&self, vks: &[u16]) -> Result<(), String> {
        crate::act::input::hold_keys_windows(vks)
    }

    fn release_controls(&self, controls: &[HeldControl]) {
        let controls: Vec<crate::act::input::HeldControl> = controls
            .iter()
            .map(|control| match control {
                HeldControl::Key(key) => crate::act::input::HeldControl::Key(*key),
                HeldControl::Button(button) => {
                    crate::act::input::HeldControl::Mouse(mouse_button(*button))
                }
            })
            .collect();
        crate::act::input::send_control_releases_windows(&controls);
    }
}

impl Capture for WindowsBackend {
    fn capture_question(
        &self,
        monitor: MonitorRect,
    ) -> Result<(Vec<u8>, &'static str, Option<CapturedFrame>), String> {
        screen_capture::windows_capture_question(monitor)
    }

    fn capture_monitor_frame(&self, monitor: MonitorRect) -> Result<(Vec<u8>, &'static str), String> {
        screen_capture::windows_capture_monitor_frame(monitor)
    }

    fn capture_desktop_png(&self) -> Result<CapturedPhoto, String> {
        screen_capture::windows_capture_desktop_png()
    }

    fn capture_window_fast(&self, window_id: u64) -> Result<CapturedPhoto, String> {
        screen_capture::windows_capture_window_fast(window_id)
    }

    fn capture_window_png(&self, window_id: u64) -> Result<CapturedPhoto, String> {
        screen_capture::windows_capture_window_png(window_id)
    }

    fn capture_window_region_png(&self, hwnd: usize) -> Result<CapturedPhoto, String> {
        screen_capture::windows_capture_window_region_png(hwnd)
    }

    fn capture_screen_region_png(
        &self,
        region_x: i32,
        region_y: i32,
        width: i32,
        height: i32,
    ) -> Result<CapturedPhoto, String> {
        screen_capture::windows_capture_screen_region_png(region_x, region_y, width, height)
    }

    fn capture_monitor_bgra(&self, monitor: Option<MonitorRect>) -> Result<CapturedFrame, String> {
        capture_dxgi::windows_capture_monitor_bgra(monitor)
    }

    fn capture_monitor_bgra_fresh(
        &self,
        monitor: Option<MonitorRect>,
        timeout_ms: u32,
    ) -> Result<CapturedFrame, String> {
        capture_dxgi::windows_capture_monitor_bgra_fresh(monitor, timeout_ms)
    }

    fn virtual_screen_rect(&self) -> (i32, i32, i32, i32) {
        screen_capture::windows_virtual_screen_rect()
    }

    fn prewarm(&self) -> Result<(), String> {
        capture_dxgi::windows_prewarm_active_monitor()
    }
}

impl Hotkeys for WindowsBackend {
    fn read_state(&self, text_open: bool) -> HotkeyState {
        let keys = crate::companion::keys::read_windows(text_open);
        HotkeyState {
            ctrl: keys.ctrl,
            alt: keys.alt,
            shift: keys.shift,
            win: keys.win,
            space: keys.space,
            z: keys.z,
            esc: keys.esc,
            other: keys.other,
            text_open: keys.text_open,
        }
    }

    fn register_global(&self, _shortcuts: &[HotkeySpec]) -> Result<Vec<String>, String> {
        Err("global shortcut registration is not used on Windows; gestures are polled".into())
    }

    fn activated_shortcuts(&self) -> Vec<String> {
        Vec::new()
    }
}

impl Secrets for WindowsBackend {
    fn protect(&self, plaintext: &[u8]) -> Result<Vec<u8>, KeyLifecycleError> {
        keystore::windows_dpapi_protect(plaintext)
    }

    fn unprotect(&self, sealed: &[u8]) -> Result<Vec<u8>, KeyLifecycleError> {
        keystore::windows_dpapi_unprotect(sealed)
    }
}

impl OverlayExclude for WindowsBackend {
    fn policy(&self) -> OverlayExcludePolicy {
        OverlayExcludePolicy::NativeExclusion
    }

    fn exclude_window(&self, window: &tauri::WebviewWindow) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
        };
        let Ok(hwnd) = window.hwnd() else { return false };
        unsafe { SetWindowDisplayAffinity(hwnd.0 as _, WDA_EXCLUDEFROMCAPTURE) != 0 }
    }

    fn include_window(&self, window: &tauri::WebviewWindow) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SetWindowDisplayAffinity, WDA_NONE,
        };
        let Ok(hwnd) = window.hwnd() else { return false };
        unsafe { SetWindowDisplayAffinity(hwnd.0 as _, WDA_NONE) != 0 }
    }

    fn set_capture_state(&self, wanted: bool, native_excluded: bool) {
        screen_capture::set_overlay_capture_state_storage(wanted, native_excluded);
    }

    fn capture_wanted(&self) -> bool {
        screen_capture::overlay_capture_wanted_storage()
    }

    fn capture_excluded(&self) -> bool {
        screen_capture::overlay_capture_excluded_storage()
    }
}

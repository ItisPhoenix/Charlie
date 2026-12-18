//! Fallback backend for platforms without a native implementation (and for
//! trait tests). Every operation returns a clear unavailable error or a safe
//! default; nothing panics.

use std::time::Duration;

use super::capture_dxgi::CapturedFrame;
use super::keystore::KeyLifecycleError;
use super::screen_capture::CapturedPhoto;
use super::traits::{
    Capture, Clicking, HeldControl, HotkeySpec, HotkeyState, Hotkeys, MonitorRect,
    OverlayExclude, OverlayExcludePolicy, PlatformBackend, PointerButton, Secrets, Seeing,
    Snapshot, SnapshotRequest,
};

pub(crate) struct StubBackend;

const CAPTURE_UNAVAILABLE: &str = "screen capture is not available on this platform";
const INPUT_UNAVAILABLE: &str = "input is not available on this platform";

impl PlatformBackend for StubBackend {
    fn name(&self) -> &'static str {
        "stub"
    }
}

impl Seeing for StubBackend {
    fn snapshot(&self, _request: SnapshotRequest) -> Result<Snapshot, String> {
        Err("accessibility snapshots are not available on this platform".into())
    }

    fn focused_descriptor(&self) -> String {
        String::new()
    }
}

impl Clicking for StubBackend {
    fn cursor_position(&self) -> Option<(i32, i32)> {
        None
    }

    fn send_mouse(
        &self,
        _nx: u32,
        _ny: u32,
        _button: Option<PointerButton>,
        _double: bool,
    ) -> Result<(), String> {
        Err(format!("pointer {INPUT_UNAVAILABLE}"))
    }

    fn send_drag(
        &self,
        _path: &[(u32, u32)],
        _button: PointerButton,
        _hold: &[String],
        _stop: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        Err("pointer drag is not available on this platform".into())
    }

    fn send_text(
        &self,
        _text: &str,
        _pace: Duration,
        _real_keys: bool,
        _stop: &dyn Fn() -> bool,
    ) -> Result<usize, usize> {
        Err(0)
    }

    fn send_chord(&self, _keys: &[String]) -> Result<(), String> {
        Err(format!("keyboard {INPUT_UNAVAILABLE}"))
    }

    fn release_controls(&self, _controls: &[HeldControl]) {}
}

impl Capture for StubBackend {
    fn capture_question(
        &self,
        _monitor: MonitorRect,
    ) -> Result<(Vec<u8>, &'static str, Option<CapturedFrame>), String> {
        Err(CAPTURE_UNAVAILABLE.into())
    }

    fn capture_monitor_frame(&self, _monitor: MonitorRect) -> Result<(Vec<u8>, &'static str), String> {
        Err(CAPTURE_UNAVAILABLE.into())
    }

    fn capture_desktop_png(&self) -> Result<CapturedPhoto, String> {
        Err(CAPTURE_UNAVAILABLE.into())
    }

    fn capture_window_fast(&self, _window_id: u64) -> Result<CapturedPhoto, String> {
        Err(CAPTURE_UNAVAILABLE.into())
    }

    fn capture_window_png(&self, _window_id: u64) -> Result<CapturedPhoto, String> {
        Err(CAPTURE_UNAVAILABLE.into())
    }

    fn capture_window_region_png(&self, _hwnd: usize) -> Result<CapturedPhoto, String> {
        Err(CAPTURE_UNAVAILABLE.into())
    }

    fn capture_screen_region_png(
        &self,
        _region_x: i32,
        _region_y: i32,
        _width: i32,
        _height: i32,
    ) -> Result<CapturedPhoto, String> {
        Err(CAPTURE_UNAVAILABLE.into())
    }

    fn capture_monitor_bgra(&self, _monitor: Option<MonitorRect>) -> Result<CapturedFrame, String> {
        Err(CAPTURE_UNAVAILABLE.into())
    }

    fn capture_monitor_bgra_fresh(
        &self,
        _monitor: Option<MonitorRect>,
        _timeout_ms: u32,
    ) -> Result<CapturedFrame, String> {
        Err(CAPTURE_UNAVAILABLE.into())
    }

    fn virtual_screen_rect(&self) -> (i32, i32, i32, i32) {
        (0, 0, 0, 0)
    }

    fn prewarm(&self) -> Result<(), String> {
        Err(CAPTURE_UNAVAILABLE.into())
    }
}

impl Hotkeys for StubBackend {
    fn read_state(&self, text_open: bool) -> HotkeyState {
        HotkeyState {
            text_open,
            ..HotkeyState::default()
        }
    }

    fn register_global(&self, _shortcuts: &[HotkeySpec]) -> Result<Vec<String>, String> {
        Err("global shortcuts are not available on this platform".into())
    }

    fn activated_shortcuts(&self) -> Vec<String> {
        Vec::new()
    }
}

impl Secrets for StubBackend {
    fn protect(&self, _plaintext: &[u8]) -> Result<Vec<u8>, KeyLifecycleError> {
        Err(KeyLifecycleError::UnsupportedPlatform)
    }

    fn unprotect(&self, _sealed: &[u8]) -> Result<Vec<u8>, KeyLifecycleError> {
        Err(KeyLifecycleError::UnsupportedPlatform)
    }
}

impl OverlayExclude for StubBackend {
    fn policy(&self) -> OverlayExcludePolicy {
        OverlayExcludePolicy::Unsupported
    }

    fn exclude_window(&self, _window: &tauri::WebviewWindow) -> bool {
        false
    }

    fn set_capture_state(&self, _wanted: bool, _native_excluded: bool) {}

    fn capture_wanted(&self) -> bool {
        false
    }

    fn capture_excluded(&self) -> bool {
        false
    }
}

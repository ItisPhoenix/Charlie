//! Platform seams used by the app: accessibility snapshots, pointer and key
//! input, screen capture, global hotkeys, secret storage and overlay
//! exclusion. Each native backend implements all six object-safe traits; the
//! rest of the app talks to the selected backend through these traits.

use std::time::Duration;

use super::capture_dxgi::CapturedFrame;
use super::keystore::KeyLifecycleError;
use super::screen_capture::CapturedPhoto;

pub(crate) type MonitorRect = (i32, i32, u32, u32);

/// Where an accessibility snapshot should be read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SnapshotTarget {
    Front,
    Window(isize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SnapshotRequest {
    pub target: SnapshotTarget,
}

impl SnapshotRequest {
    pub(crate) fn front() -> Self {
        Self {
            target: SnapshotTarget::Front,
        }
    }

    pub(crate) fn window(window: isize) -> Self {
        Self {
            target: SnapshotTarget::Window(window),
        }
    }
}

/// One accessibility item in platform-neutral form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SnapshotElement {
    pub role: &'static str,
    pub name: String,
    pub value: String,
    pub rect: (i32, i32, i32, i32),
    pub window: isize,
    pub window_title: String,
    pub runtime_id: Option<String>,
    pub password: bool,
    pub enabled: bool,
    pub offscreen: bool,
}

/// Accessibility tree snapshot for one window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub window: isize,
    pub title: String,
    pub process: String,
    pub elements: Vec<SnapshotElement>,
}

pub(crate) trait Seeing: Send + Sync {
    fn snapshot(&self, request: SnapshotRequest) -> Result<Snapshot, String>;
    fn focused_descriptor(&self) -> String;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PointerButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeldControl {
    Key(u16),
    Button(PointerButton),
}

pub(crate) trait Clicking: Send + Sync {
    fn cursor_position(&self) -> Option<(i32, i32)>;
    fn send_mouse(
        &self,
        nx: u32,
        ny: u32,
        button: Option<PointerButton>,
        double: bool,
    ) -> Result<(), String>;
    fn send_drag(
        &self,
        path: &[(u32, u32)],
        button: PointerButton,
        hold: &[String],
        stop: &dyn Fn() -> bool,
    ) -> Result<(), String>;
    fn send_text(
        &self,
        text: &str,
        pace: Duration,
        real_keys: bool,
        stop: &dyn Fn() -> bool,
    ) -> Result<usize, usize>;
    fn send_chord(&self, keys: &[String]) -> Result<(), String>;
    fn release_controls(&self, controls: &[HeldControl]);
}

pub(crate) trait Capture: Send + Sync {
    fn capture_question(
        &self,
        monitor: MonitorRect,
    ) -> Result<(Vec<u8>, &'static str, Option<CapturedFrame>), String>;
    fn capture_monitor_frame(&self, monitor: MonitorRect) -> Result<(Vec<u8>, &'static str), String>;
    fn capture_desktop_png(&self) -> Result<CapturedPhoto, String>;
    fn capture_window_fast(&self, window_id: u64) -> Result<CapturedPhoto, String>;
    fn capture_window_png(&self, window_id: u64) -> Result<CapturedPhoto, String>;
    fn capture_window_region_png(&self, hwnd: usize) -> Result<CapturedPhoto, String>;
    fn capture_screen_region_png(
        &self,
        region_x: i32,
        region_y: i32,
        width: i32,
        height: i32,
    ) -> Result<CapturedPhoto, String>;
    fn capture_monitor_bgra(&self, monitor: Option<MonitorRect>) -> Result<CapturedFrame, String>;
    fn capture_monitor_bgra_fresh(
        &self,
        monitor: Option<MonitorRect>,
        timeout_ms: u32,
    ) -> Result<CapturedFrame, String>;
    fn virtual_screen_rect(&self) -> (i32, i32, i32, i32);
    fn prewarm(&self) -> Result<(), String>;
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct HotkeyState {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub space: bool,
    pub z: bool,
    pub esc: bool,
    pub other: bool,
    pub text_open: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HotkeySpec {
    pub id: String,
    pub description: String,
    pub preferred_trigger: Option<String>,
}

pub(crate) trait Hotkeys: Send + Sync {
    fn read_state(&self, text_open: bool) -> HotkeyState;
    fn register_global(&self, shortcuts: &[HotkeySpec]) -> Result<Vec<String>, String>;
    fn activated_shortcuts(&self) -> Vec<String>;
}

pub(crate) trait Secrets: Send + Sync {
    fn protect(&self, plaintext: &[u8]) -> Result<Vec<u8>, KeyLifecycleError>;
    fn unprotect(&self, sealed: &[u8]) -> Result<Vec<u8>, KeyLifecycleError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OverlayExcludePolicy {
    NativeExclusion,
    HideForFrame,
    Unsupported,
}

pub(crate) trait OverlayExclude: Send + Sync {
    fn policy(&self) -> OverlayExcludePolicy;
    fn exclude_window(&self, window: &tauri::WebviewWindow) -> bool;
    /// Makes a window visible to screen capture (`WDA_NONE` on Windows). Returns true on success.
    fn include_window(&self, _window: &tauri::WebviewWindow) -> bool {
        false
    }
    fn set_capture_state(&self, wanted: bool, native_excluded: bool);
    fn capture_wanted(&self) -> bool;
    fn capture_excluded(&self) -> bool;
}

pub(crate) trait PlatformBackend:
    Seeing + Clicking + Capture + Hotkeys + Secrets + OverlayExclude
{
    fn name(&self) -> &'static str;
}

#[cfg(windows)]
pub(crate) fn backend() -> &'static dyn PlatformBackend {
    use super::windows_backend::WindowsBackend;

    static BACKEND: WindowsBackend = WindowsBackend;
    &BACKEND
}

#[cfg(target_os = "linux")]
pub(crate) fn backend() -> &'static dyn PlatformBackend {
    use super::linux_backend::LinuxBackend;

    static BACKEND: LinuxBackend = LinuxBackend;
    &BACKEND
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) fn backend() -> &'static dyn PlatformBackend {
    use super::stub_backend::StubBackend;

    static BACKEND: StubBackend = StubBackend;
    &BACKEND
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_traits_have_stubs() {
        use crate::platform::stub_backend::StubBackend;

        let stub = StubBackend;
        assert_eq!(PlatformBackend::name(&stub), "stub");

        let seeing: &dyn Seeing = &stub;
        match seeing.snapshot(SnapshotRequest::front()) {
            Err(error) => assert!(error.contains("not available on this platform"), "{error}"),
            Ok(_) => panic!("stub snapshot must fail"),
        }
        assert!(seeing.focused_descriptor().is_empty());

        let clicking: &dyn Clicking = &stub;
        assert_eq!(clicking.cursor_position(), None);
        assert!(clicking
            .send_mouse(0, 0, Some(PointerButton::Left), false)
            .unwrap_err()
            .contains("not available on this platform"));
        assert!(clicking
            .send_drag(&[(0, 0)], PointerButton::Left, &[], &|| false)
            .unwrap_err()
            .contains("not available on this platform"));
        assert_eq!(clicking.send_text("x", Duration::ZERO, false, &|| false), Err(0));
        assert!(clicking
            .send_chord(&["ctrl".into(), "c".into()])
            .unwrap_err()
            .contains("not available on this platform"));
        clicking.release_controls(&[HeldControl::Key(0x11)]);

        let capture: &dyn Capture = &stub;
        assert!(capture.capture_question((0, 0, 1, 1)).is_err());
        assert!(capture.capture_monitor_frame((0, 0, 1, 1)).is_err());
        assert!(capture.capture_desktop_png().is_err());
        assert!(capture.capture_window_fast(1).is_err());
        assert!(capture.capture_window_png(1).is_err());
        assert!(capture.capture_window_region_png(1).is_err());
        assert!(capture.capture_screen_region_png(0, 0, 1, 1).is_err());
        assert!(capture.capture_monitor_bgra(None).is_err());
        assert!(capture.capture_monitor_bgra_fresh(None, 0).is_err());
        assert_eq!(capture.virtual_screen_rect(), (0, 0, 0, 0));
        assert!(capture.prewarm().is_err());

        let hotkeys: &dyn Hotkeys = &stub;
        assert_eq!(hotkeys.read_state(true), HotkeyState { text_open: true, ..HotkeyState::default() });
        assert!(hotkeys
            .register_global(&[HotkeySpec {
                id: "talk".into(),
                description: "Talk".into(),
                preferred_trigger: None,
            }])
            .unwrap_err()
            .contains("not available on this platform"));
        assert!(hotkeys.activated_shortcuts().is_empty());

        let secrets: &dyn Secrets = &stub;
        assert!(matches!(
            secrets.protect(b"secret"),
            Err(KeyLifecycleError::UnsupportedPlatform)
        ));
        assert!(matches!(
            secrets.unprotect(b"sealed"),
            Err(KeyLifecycleError::UnsupportedPlatform)
        ));

        let overlay: &dyn OverlayExclude = &stub;
        assert_eq!(overlay.policy(), OverlayExcludePolicy::Unsupported);
        assert!(!overlay.capture_wanted());
        assert!(!overlay.capture_excluded());
        overlay.set_capture_state(true, true);
        assert!(!overlay.capture_wanted());
        assert!(!overlay.capture_excluded());
    }

    #[test]
    fn ci_matrix_lists_three_os() {
        let workflow = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.github/workflows/ci.yml");
        let text = std::fs::read_to_string(&workflow)
            .unwrap_or_else(|error| panic!("read {}: {error}", workflow.display()));
        assert!(text.contains("matrix"), "CI workflow must use a matrix");
        for runner in ["windows-latest", "ubuntu-latest", "macos-latest"] {
            assert!(text.contains(runner), "CI workflow must run on {runner}");
        }
    }
}

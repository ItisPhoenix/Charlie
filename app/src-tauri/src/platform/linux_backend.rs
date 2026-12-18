//! Linux backend plus the pure AT-SPI role mapper and capture policy. The
//! mapper and policy compile on every platform so their tests run everywhere;
//! the D-Bus, X11 and PipeWire implementations are Linux-only.

use super::traits::SnapshotElement;
#[cfg(target_os = "linux")]
use super::linux;

/// Map an AT-SPI2 role name to one of Charlie's snapshot roles. Unnamed
/// structure is omitted, mirroring the Windows UI Automation mapper.
pub(crate) fn map_atspi_role(role_name: &str, named: bool) -> Option<&'static str> {
    let role = role_name.trim().to_ascii_lowercase().replace(['_', '-'], " ");
    match role.as_str() {
        "push button" | "button" | "toggle button" => Some("button"),
        "push button menu" => Some("splitbutton"),
        "check box" | "checkbox" | "check menu item" => Some("checkbox"),
        "combo box" | "combobox" => Some("combobox"),
        "entry" | "password text" | "date editor" | "spin button" | "text entry" => Some("edit"),
        "link" | "hyperlink" => Some("link"),
        "list item" | "listitem" => Some("listitem"),
        "menu item" | "menuitem" | "tearoff menu item" => Some("menuitem"),
        "radio button" | "radio menu item" | "radio" => Some("radio"),
        "slider" | "dial" | "scroll bar" => Some("slider"),
        "page tab" | "tab" => Some("tab"),
        "tree item" | "treeitem" => Some("treeitem"),
        "table cell" | "column header" | "row header" | "tree table cell" => Some("item"),
        "text" | "label" | "static" | "accelerator label" | "caption" => named.then_some("text"),
        "icon" | "image" | "animation" | "desktop icon" => named.then_some("image"),
        "document web"
        | "document frame"
        | "document text"
        | "document spreadsheet"
        | "document presentation"
        | "document email"
        | "document" => named.then_some("document"),
        "grouping"
        | "panel"
        | "filler"
        | "frame"
        | "dialog"
        | "window"
        | "scroll pane"
        | "viewport"
        | "layered pane"
        | "root pane"
        | "split pane"
        | "tool bar"
        | "page tab list"
        | "list"
        | "menu"
        | "menu bar"
        | "table"
        | "tree"
        | "tree table" => named.then_some("group"),
        _ => None,
    }
}

/// Raw item read from AT-SPI before role mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawAtspiElement {
    pub role_name: String,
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

/// Pure AT-SPI item to snapshot item conversion.
pub(crate) fn map_atspi_element(raw: RawAtspiElement) -> Option<SnapshotElement> {
    let named = !raw.name.trim().is_empty();
    let role = map_atspi_role(&raw.role_name, named)?;
    if !named && raw.value.is_empty() && role != "edit" {
        return None;
    }
    Some(SnapshotElement {
        role,
        name: raw.name,
        value: raw.value,
        rect: raw.rect,
        window: raw.window,
        window_title: raw.window_title,
        runtime_id: raw.runtime_id,
        password: raw.password,
        enabled: raw.enabled,
        offscreen: raw.offscreen,
    })
}

/// Linux display server that owns the capture path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinuxSessionKind {
    Wayland,
    X11,
}

/// Capture overlay exclusion on Linux: Wayland portals cannot exclude a
/// window, and X11 root screenshots also include every mapped window, so the
/// companion hides its overlays for the capture frame on both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinuxCapturePolicy {
    HideOverlaysForFrame,
}

pub(crate) fn linux_capture_policy(_session: LinuxSessionKind) -> LinuxCapturePolicy {
    LinuxCapturePolicy::HideOverlaysForFrame
}

pub(crate) fn capture_hides_overlay(wayland: bool) -> bool {
    let session = if wayland {
        LinuxSessionKind::Wayland
    } else {
        LinuxSessionKind::X11
    };
    linux_capture_policy(session) == LinuxCapturePolicy::HideOverlaysForFrame
}

#[cfg(target_os = "linux")]
pub(crate) struct LinuxBackend;

#[cfg(target_os = "linux")]
impl super::traits::PlatformBackend for LinuxBackend {
    fn name(&self) -> &'static str {
        "linux"
    }
}

#[cfg(target_os = "linux")]
impl super::traits::Seeing for LinuxBackend {
    fn snapshot(&self, request: super::traits::SnapshotRequest) -> Result<super::traits::Snapshot, String> {
        linux::seeing::snapshot(request)
    }

    fn focused_descriptor(&self) -> String {
        linux::seeing::focused_descriptor()
    }
}

#[cfg(target_os = "linux")]
impl super::traits::Clicking for LinuxBackend {
    fn cursor_position(&self) -> Option<(i32, i32)> {
        linux::input::cursor_position()
    }

    fn send_mouse(
        &self,
        nx: u32,
        ny: u32,
        button: Option<super::traits::PointerButton>,
        double: bool,
    ) -> Result<(), String> {
        linux::input::send_mouse(nx, ny, button, double)
    }

    fn send_drag(
        &self,
        path: &[(u32, u32)],
        button: super::traits::PointerButton,
        hold: &[String],
        stop: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        linux::input::send_drag(path, button, hold, stop)
    }

    fn send_text(
        &self,
        text: &str,
        pace: std::time::Duration,
        real_keys: bool,
        stop: &dyn Fn() -> bool,
    ) -> Result<usize, usize> {
        linux::input::send_text(text, pace, real_keys, stop)
    }

    fn send_chord(&self, keys: &[String]) -> Result<(), String> {
        linux::input::send_chord(keys)
    }

    fn release_controls(&self, controls: &[super::traits::HeldControl]) {
        linux::input::release_controls(controls)
    }
}

#[cfg(target_os = "linux")]
impl super::traits::Capture for LinuxBackend {
    fn capture_question(
        &self,
        monitor: super::traits::MonitorRect,
    ) -> Result<(Vec<u8>, &'static str, Option<super::capture_dxgi::CapturedFrame>), String> {
        linux::capture::capture_question(monitor)
    }

    fn capture_monitor_frame(
        &self,
        monitor: super::traits::MonitorRect,
    ) -> Result<(Vec<u8>, &'static str), String> {
        linux::capture::capture_monitor_frame(monitor)
    }

    fn capture_desktop_png(&self) -> Result<super::screen_capture::CapturedPhoto, String> {
        linux::capture::capture_desktop_png()
    }

    fn capture_window_fast(&self, _window_id: u64) -> Result<super::screen_capture::CapturedPhoto, String> {
        linux::capture::window_capture_unavailable()
    }

    fn capture_window_png(&self, _window_id: u64) -> Result<super::screen_capture::CapturedPhoto, String> {
        linux::capture::window_capture_unavailable()
    }

    fn capture_window_region_png(&self, _hwnd: usize) -> Result<super::screen_capture::CapturedPhoto, String> {
        linux::capture::window_capture_unavailable()
    }

    fn capture_screen_region_png(
        &self,
        region_x: i32,
        region_y: i32,
        width: i32,
        height: i32,
    ) -> Result<super::screen_capture::CapturedPhoto, String> {
        linux::capture::capture_screen_region_png(region_x, region_y, width, height)
    }

    fn capture_monitor_bgra(
        &self,
        monitor: Option<super::traits::MonitorRect>,
    ) -> Result<super::capture_dxgi::CapturedFrame, String> {
        linux::capture::capture_monitor_bgra(&monitor)
    }

    fn capture_monitor_bgra_fresh(
        &self,
        monitor: Option<super::traits::MonitorRect>,
        _timeout_ms: u32,
    ) -> Result<super::capture_dxgi::CapturedFrame, String> {
        linux::capture::capture_monitor_bgra(&monitor)
    }

    fn virtual_screen_rect(&self) -> (i32, i32, i32, i32) {
        linux::capture::virtual_screen_rect()
    }

    fn prewarm(&self) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(target_os = "linux")]
impl super::traits::Hotkeys for LinuxBackend {
    fn read_state(&self, text_open: bool) -> super::traits::HotkeyState {
        linux::hotkeys::read_state(text_open)
    }

    fn register_global(&self, shortcuts: &[super::traits::HotkeySpec]) -> Result<Vec<String>, String> {
        linux::hotkeys::register_global(shortcuts)
    }

    fn activated_shortcuts(&self) -> Vec<String> {
        linux::hotkeys::activated_shortcuts()
    }
}

#[cfg(target_os = "linux")]
impl super::traits::Secrets for LinuxBackend {
    fn protect(&self, plaintext: &[u8]) -> Result<Vec<u8>, super::keystore::KeyLifecycleError> {
        linux::secrets::protect(plaintext)
    }

    fn unprotect(&self, sealed: &[u8]) -> Result<Vec<u8>, super::keystore::KeyLifecycleError> {
        linux::secrets::unprotect(sealed)
    }
}

#[cfg(target_os = "linux")]
impl super::traits::OverlayExclude for LinuxBackend {
    fn policy(&self) -> super::traits::OverlayExcludePolicy {
        super::traits::OverlayExcludePolicy::HideForFrame
    }

    fn exclude_window(&self, _window: &tauri::WebviewWindow) -> bool {
        false
    }

    fn set_capture_state(&self, wanted: bool, _native_excluded: bool) {
        super::screen_capture::set_overlay_capture_state_storage(wanted, false);
    }

    fn capture_wanted(&self) -> bool {
        super::screen_capture::overlay_capture_wanted_storage()
    }

    fn capture_excluded(&self) -> bool {
        super::screen_capture::overlay_capture_excluded_storage()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_snapshot_maps_atspi_roles() {
        assert_eq!(map_atspi_role("push button", true), Some("button"));
        assert_eq!(map_atspi_role("check box", true), Some("checkbox"));
        assert_eq!(map_atspi_role("combo box", true), Some("combobox"));
        assert_eq!(map_atspi_role("entry", true), Some("edit"));
        assert_eq!(map_atspi_role("password text", true), Some("edit"));
        assert_eq!(map_atspi_role("link", true), Some("link"));
        assert_eq!(map_atspi_role("list item", true), Some("listitem"));
        assert_eq!(map_atspi_role("menu item", true), Some("menuitem"));
        assert_eq!(map_atspi_role("radio button", true), Some("radio"));
        assert_eq!(map_atspi_role("slider", true), Some("slider"));
        assert_eq!(map_atspi_role("page tab", true), Some("tab"));
        assert_eq!(map_atspi_role("tree item", true), Some("treeitem"));
        assert_eq!(map_atspi_role("table cell", true), Some("item"));
        assert_eq!(map_atspi_role("label", true), Some("text"));
        assert_eq!(map_atspi_role("image", true), Some("image"));
        assert_eq!(map_atspi_role("document web", true), Some("document"));
        assert_eq!(map_atspi_role("panel", true), Some("group"));
        assert_eq!(map_atspi_role("panel", false), None);
        assert_eq!(map_atspi_role("push button menu", true), Some("splitbutton"));
        assert_eq!(map_atspi_role("mystery role", true), None);

        let element = map_atspi_element(RawAtspiElement {
            role_name: "push button".into(),
            name: "Save".into(),
            value: String::new(),
            rect: (10, 20, 100, 50),
            window: 7,
            window_title: "Editor".into(),
            runtime_id: Some("/org/a11y/atspi/accessible/3".into()),
            password: false,
            enabled: true,
            offscreen: false,
        })
        .expect("named button maps");
        assert_eq!(element.role, "button");
        assert_eq!(element.name, "Save");
        assert_eq!(element.rect, (10, 20, 100, 50));

        assert!(map_atspi_element(RawAtspiElement {
            role_name: "filler".into(),
            name: String::new(),
            value: String::new(),
            rect: (0, 0, 0, 0),
            window: 0,
            window_title: String::new(),
            runtime_id: None,
            password: false,
            enabled: true,
            offscreen: false,
        })
        .is_none());
    }

    #[test]
    fn linux_capture_hides_overlay() {
        assert!(capture_hides_overlay(true), "Wayland cannot exclude overlays, so hide them");
        assert!(capture_hides_overlay(false), "X11 screenshots include mapped overlays, so hide them");
        assert_eq!(
            linux_capture_policy(LinuxSessionKind::Wayland),
            LinuxCapturePolicy::HideOverlaysForFrame
        );
        assert_eq!(
            linux_capture_policy(LinuxSessionKind::X11),
            LinuxCapturePolicy::HideOverlaysForFrame
        );
    }
}

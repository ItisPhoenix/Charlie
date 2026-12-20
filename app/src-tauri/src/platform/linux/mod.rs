//! Linux live platform implementations: AT-SPI2 accessibility, XDG desktop
//! portals (ScreenCast and GlobalShortcuts), PipeWire frames, X11 input and
//! capture, and Secret Service secrets.

pub(crate) mod capture;
pub(crate) mod hotkeys;
pub(crate) mod input;
pub(crate) mod secrets;
pub(crate) mod seeing;

use std::future::Future;

use super::linux_backend::LinuxSessionKind;

pub(crate) fn session_kind() -> LinuxSessionKind {
    let wayland_display = std::env::var_os("WAYLAND_DISPLAY")
        .map(|value| !value.is_empty())
        .unwrap_or(false);
    let session_type = std::env::var("XDG_SESSION_TYPE")
        .map(|value| value.eq_ignore_ascii_case("wayland"))
        .unwrap_or(false);
    if wayland_display || session_type {
        LinuxSessionKind::Wayland
    } else {
        LinuxSessionKind::X11
    }
}

pub(crate) fn is_wayland() -> bool {
    session_kind() == LinuxSessionKind::Wayland
}

/// Run an async portal/accessibility operation on a worker thread so callers
/// never nest async runtimes.
pub(crate) fn block_on<F, T>(future: F) -> Result<T, String>
where
    F: Future<Output = Result<T, String>> + Send + 'static,
    T: Send + 'static,
{
    std::thread::spawn(move || tauri::async_runtime::block_on(future))
        .join()
        .map_err(|_| "portal operation panicked".to_string())?
}

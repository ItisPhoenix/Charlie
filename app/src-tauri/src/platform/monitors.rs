//! Monitor geometry, DPI and work-area helpers.
//!
//! Tauri exposes monitor positions, sizes and scale factors. The usable work area
//! (excluding the taskbar) is read from Win32 so the floating character is always
//! clamped to a rectangle the user can actually reach, including monitors with
//! negative virtual-desktop coordinates.

use tauri::{AppHandle, Manager, Monitor};

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    pub id: String,
    pub name: String,
    pub scale_factor: f64,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub work_x: i32,
    pub work_y: i32,
    pub work_width: u32,
    pub work_height: u32,
    pub primary: bool,
}

pub fn monitor_id(monitor: &Monitor) -> String {
    monitor
        .name()
        .map(|name| name.to_string())
        .unwrap_or_else(|| {
            format!(
                "{}x{}+{}+{}",
                monitor.size().width,
                monitor.size().height,
                monitor.position().x,
                monitor.position().y
            )
        })
}

#[cfg(not(windows))]
fn work_area(monitor: &Monitor) -> (i32, i32, u32, u32) {
    (
        monitor.position().x,
        monitor.position().y,
        monitor.size().width,
        monitor.size().height,
    )
}

#[cfg(windows)]
fn work_area(monitor: &Monitor) -> (i32, i32, u32, u32) {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };

    let point = POINT {
        x: monitor.position().x + (monitor.size().width as i32 / 2),
        y: monitor.position().y + (monitor.size().height as i32 / 2),
    };
    unsafe {
        let handle = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        if handle.is_null() {
            return (
                monitor.position().x,
                monitor.position().y,
                monitor.size().width,
                monitor.size().height,
            );
        }
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(handle, &mut info) == 0 {
            return (
                monitor.position().x,
                monitor.position().y,
                monitor.size().width,
                monitor.size().height,
            );
        }
        let rect = info.rcWork;
        (
            rect.left,
            rect.top,
            (rect.right - rect.left).max(1) as u32,
            (rect.bottom - rect.top).max(1) as u32,
        )
    }
}

/// The process's DPI awareness mode, for the startup log and self-test.
#[cfg(windows)]
pub(crate) fn dpi_awareness_label() -> &'static str {
    #[link(name = "user32")]
    extern "system" {
        fn GetThreadDpiAwarenessContext() -> isize;
        fn AreDpiAwarenessContextsEqual(a: isize, b: isize) -> i32;
    }
    const PER_MONITOR_AWARE_V2: isize = -4;
    let context = unsafe { GetThreadDpiAwarenessContext() };
    if unsafe { AreDpiAwarenessContextsEqual(context, PER_MONITOR_AWARE_V2) } != 0 {
        "PER_MONITOR_AWARE_V2"
    } else {
        "not PER_MONITOR_AWARE_V2"
    }
}

#[cfg(not(windows))]
pub(crate) fn dpi_awareness_label() -> &'static str {
    "per-monitor-v2 unavailable on this platform"
}

pub fn list_monitors(app: &AppHandle) -> Vec<MonitorInfo> {
    let labels = crate::platform::screen_capture::overlay_labels(app.webview_windows().into_keys());
    let window = match labels.first().and_then(|label| app.get_webview_window(label.as_str())) {
        Some(window) => window,
        None => return Vec::new(),
    };
    let primary = window
        .primary_monitor()
        .ok()
        .flatten()
        .map(|monitor| monitor_id(&monitor));
    let mut monitors = Vec::new();
    if let Ok(list) = window.available_monitors() {
        for monitor in list {
            let id = monitor_id(&monitor);
            let (work_x, work_y, work_width, work_height) = work_area(&monitor);
            monitors.push(MonitorInfo {
                primary: primary.as_deref() == Some(id.as_str()),
                id,
                name: monitor
                    .name()
                    .map(|name| name.to_string())
                    .unwrap_or_else(|| "Display".to_string()),
                scale_factor: monitor.scale_factor(),
                x: monitor.position().x,
                y: monitor.position().y,
                width: monitor.size().width,
                height: monitor.size().height,
                work_x,
                work_y,
                work_width,
                work_height,
            });
        }
    }
    monitors
}

pub fn resolve_monitor(app: &AppHandle, id: &Option<String>) -> Option<MonitorInfo> {
    let monitors = list_monitors(app);
    if let Some(target) = id {
        if let Some(found) = monitors.iter().find(|monitor| &monitor.id == target) {
            return Some(found.clone());
        }
    }
    monitors
        .iter()
        .find(|monitor| monitor.primary)
        .cloned()
        .or_else(|| monitors.first().cloned())
}

/// Usable work area of the primary monitor for app-level windows.
pub(crate) fn primary_work_area(app: &AppHandle) -> Option<(i32, i32, u32, u32)> {
    let monitor = app.primary_monitor().ok().flatten()?;
    Some(work_area(&monitor))
}

/// Usable work area of the monitor the window's primary monitor sits on.
pub(crate) fn primary_work_area_for(window: &tauri::WebviewWindow) -> Option<(i32, i32, u32, u32)> {
    let monitor = window.primary_monitor().ok().flatten()?;
    Some(work_area(&monitor))
}

/// Physical bounds of the monitor under the mouse cursor (where the companion is), falling back to the foreground window's monitor.
pub(crate) fn active_monitor_rect() -> Option<(i32, i32, u32, u32)> {
    cursor_monitor_rect().or_else(front_monitor_rect)
}

#[cfg(windows)]
fn monitor_rect(monitor: windows_sys::Win32::Graphics::Gdi::HMONITOR) -> Option<(i32, i32, u32, u32)> {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if monitor.is_null() || unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    let rect = info.rcMonitor;
    Some((rect.left, rect.top, (rect.right - rect.left).max(1) as u32, (rect.bottom - rect.top).max(1) as u32))
}

/// Physical bounds of the monitor containing `(x, y)`; `None` when unavailable or off-screen.
#[cfg(windows)]
pub(crate) fn monitor_rect_for_point(x: i32, y: i32) -> Option<(i32, i32, u32, u32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONULL};
    monitor_rect(unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL) })
}

#[cfg(not(windows))]
pub(crate) fn monitor_rect_for_point(_x: i32, _y: i32) -> Option<(i32, i32, u32, u32)> {
    None
}

#[cfg(windows)]
pub(crate) fn cursor_monitor_rect() -> Option<(i32, i32, u32, u32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut point = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut point) } == 0 {
        return None;
    }
    monitor_rect(unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) })
}

#[cfg(windows)]
pub(crate) fn front_monitor_rect() -> Option<(i32, i32, u32, u32)> {
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTOPRIMARY};
    monitor_rect(unsafe { MonitorFromWindow(front_window()?, MONITOR_DEFAULTTOPRIMARY) })
}

/// The user's front window: the foreground one, or the next real window below when our own window has focus.
#[cfg(windows)]
pub(crate) fn front_window() -> Option<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible, GWL_EXSTYLE, GW_HWNDNEXT, GW_OWNER, WS_EX_TOOLWINDOW,
    };
    let usable = |hwnd: windows_sys::Win32::Foundation::HWND| unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        pid != std::process::id()
            && IsWindowVisible(hwnd) != 0
            && IsIconic(hwnd) == 0
            && GetWindowTextLengthW(hwnd) > 0
            && GetWindow(hwnd, GW_OWNER).is_null()
            && (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW) == 0
    };
    let mut hwnd = unsafe { GetForegroundWindow() };
    for _ in 0..64 {
        if hwnd.is_null() || usable(hwnd) {
            break;
        }
        hwnd = unsafe { GetWindow(hwnd, GW_HWNDNEXT) };
    }
    (!hwnd.is_null()).then_some(hwnd)
}

/// Whether the user's front window hides everything else on its monitor.
#[cfg(windows)]
pub(crate) fn front_is_full_screen() -> bool {
    front_window().is_some_and(is_full_screen)
}

/// The desktop and other shell surfaces do not count.
#[cfg(windows)]
fn is_full_screen(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONULL};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowLongW, GetWindowRect, GWL_STYLE, WS_CAPTION};
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    if super::topmost::is_shell(hwnd) || unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return false;
    }
    let window = (rect.left, rect.top, (rect.right - rect.left).max(0) as u32, (rect.bottom - rect.top).max(0) as u32);
    let titled = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32 & WS_CAPTION == WS_CAPTION;
    monitor_rect(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) }).is_some_and(|monitor| crate::quiet::fills(window, monitor, titled))
}

#[cfg(not(windows))]
pub(crate) fn front_is_full_screen() -> bool {
    false
}

#[cfg(not(windows))]
pub(crate) fn cursor_monitor_rect() -> Option<(i32, i32, u32, u32)> {
    None
}

#[cfg(not(windows))]
pub(crate) fn front_monitor_rect() -> Option<(i32, i32, u32, u32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_real_window_is_full_screen_only_without_a_title_bar() {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
        use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, GetShellWindow, WS_OVERLAPPEDWINDOW, WS_POPUP};
        let Some((x, y, width, height)) = monitor_rect(unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }) else { return };
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // The window is never shown.
        let check = |style, height: u32| unsafe {
            let hwnd = CreateWindowExW(0, class.as_ptr(), std::ptr::null(), style, x, y, width as i32, height as i32, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            assert!(!hwnd.is_null());
            let full = is_full_screen(hwnd);
            DestroyWindow(hwnd);
            full
        };
        assert!(check(WS_POPUP, height));
        assert!(!check(WS_POPUP, height - 1));
        assert!(!check(WS_OVERLAPPEDWINDOW, height));
        let desktop = unsafe { GetShellWindow() };
        assert!(desktop.is_null() || !is_full_screen(desktop), "the desktop is not an app");
    }

    #[test]
    fn dpi_awareness_is_per_monitor_aware_v2() {
        #[cfg(windows)]
        assert_eq!(dpi_awareness_label(), "PER_MONITOR_AWARE_V2");
        #[cfg(not(windows))]
        assert!(!dpi_awareness_label().is_empty());
    }
}

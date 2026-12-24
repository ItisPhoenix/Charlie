use std::time::Duration;

use super::{foreground, Step};

/// Which steps depend on the last element list — and therefore on the window that list was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WindowBinding {
    None,
    Listed,
}

/// Pure: x/y coordinate steps aim at whatever the desktop photo shows and may cross windows or monitors.
/// Element ids and keyboard input without a coordinate target need the window the list came from.
pub(super) fn window_binding(step: &Step) -> WindowBinding {
    let named = step.name.is_some();
    let listed = match step.action.as_str() {
        "click" | "double_click" | "right_click" | "scroll" => step.id.is_some() || named,
        "drag" => step.id.is_some() || step.to_id.is_some() || named || step.to_name.is_some(),
        "type" => step.id.is_some() || named,
        "key" => true,
        _ => false,
    };
    if listed {
        WindowBinding::Listed
    } else {
        WindowBinding::None
    }
}

/// Where the last-list snapshot moves after a coordinate action may have changed the foreground window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ForegroundSync {
    Keep,
    Adopt(isize),
    Clear,
}

/// Pure: keep the list only if the same usable window is still in front; otherwise start an empty snapshot
/// for the new foreground (keyboard may continue there, ids must be re-read) or drop it when Charlie is in front.
pub(super) fn foreground_sync(
    previous_window: Option<isize>,
    foreground: isize,
    foreground_is_charlie: bool,
) -> ForegroundSync {
    let usable = foreground != 0 && !foreground_is_charlie;
    match (previous_window.filter(|window| *window != 0), usable) {
        (Some(previous), true) if previous == foreground => ForegroundSync::Keep,
        (_, true) => ForegroundSync::Adopt(foreground),
        (_, false) => ForegroundSync::Clear,
    }
}

/// Pure: whether the foreground window is the app window under the coordinate click.
pub(super) fn click_alignment(click_root: Option<isize>, foreground: isize) -> bool {
    match click_root.filter(|root| *root != 0) {
        Some(root) => root == foreground,
        None => false,
    }
}

/// Pure: coordinate typing may proceed only when the click landed on and focused one app window, never Charlie's own.
pub(super) fn click_target_verdict(
    click_root: Option<isize>,
    foreground: isize,
    foreground_is_charlie: bool,
) -> Result<(), &'static str> {
    if foreground == 0 || foreground_is_charlie {
        return Err("the click did not focus an app window, so nothing was typed; look again");
    }
    if click_alignment(click_root, foreground) {
        Ok(())
    } else {
        Err("the click did not focus the app window at that spot, so nothing was typed; look again")
    }
}

/// Pure: whether a listed-window step may act now. `fg` is the foreground window, `listed` the window the last list was read from.
pub(super) fn same_window_verdict(
    fg: isize,
    fg_is_charlie: bool,
    listed: Option<isize>,
) -> Result<(), &'static str> {
    match listed {
        None => Err("there is no element list yet; look first"),
        Some(_) if fg_is_charlie => Err("Charlie's own window is in front"),
        Some(window) if window != fg => Err("a different window came to the front since the last list; look again"),
        Some(_) => Ok(()),
    }
}

/// Wait for a click on another window to activate that window (bounded), so the following snapshot and
/// keyboard steps see the settled foreground rather than racing activation.
pub(super) fn settle_foreground_after_click(before: isize, click_root: Option<isize>) {
    let target = click_root.filter(|root| *root != 0 && *root != before);
    let Some(target) = target else {
        std::thread::sleep(Duration::from_millis(40));
        return;
    };
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(25));
        if foreground() == target {
            std::thread::sleep(Duration::from_millis(25));
            return;
        }
    }
}

/// The app windows on the screen, highest first, skipping click-through overlays (including Charlie's own overlay).
#[cfg(windows)]
pub(super) fn windows_from_top() -> Vec<(isize, (i32, i32, i32, i32))> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    };
    unsafe extern "system" fn visit(hwnd: HWND, param: LPARAM) -> i32 {
        let found = &mut *(param as *mut Vec<(isize, (i32, i32, i32, i32))>);
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == std::process::id() || window_is_click_through(hwnd as isize) {
            return 1;
        }
        let mut rect: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut rect) != 0 {
            found.push((hwnd as isize, (rect.left, rect.top, rect.right, rect.bottom)));
        }
        1
    }
    let mut found = Vec::new();
    unsafe { EnumWindows(Some(visit), &mut found as *mut Vec<_> as LPARAM) };
    found
}

#[cfg(not(windows))]
pub(super) fn windows_from_top() -> Vec<(isize, (i32, i32, i32, i32))> {
    Vec::new()
}

/// Pure: the highest of these windows that covers a point.
pub(super) fn highest_at(windows: &[(isize, (i32, i32, i32, i32))], x: i32, y: i32) -> Option<isize> {
    windows.iter().find(|(_, (left, top, right, bottom))| x >= *left && x < *right && y >= *top && y < *bottom).map(|(window, _)| *window)
}

/// Top-level app window covering a screen pixel,
/// so coordinate typing verifies against the app that actually receives the click.
#[cfg(windows)]
pub(super) fn root_window_at_point(px: i32, py: i32) -> Option<isize> {
    highest_at(&windows_from_top(), px, py)
}

#[cfg(not(windows))]
pub(super) fn root_window_at_point(_px: i32, _py: i32) -> Option<isize> {
    None
}

#[cfg(windows)]
pub(super) fn window_is_click_through(hwnd: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW, GWL_EXSTYLE, WS_EX_TRANSPARENT,
    };
    hwnd != 0 && unsafe { (GetWindowLongW(hwnd as _, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT) != 0 }
}

#[cfg(not(windows))]
pub(super) fn window_is_click_through(_hwnd: isize) -> bool {
    false
}

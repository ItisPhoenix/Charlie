//! Single owner of Charlie's topmost z-order, ported from Charlie Buddy.
//!
//! `always_on_top` only holds at creation: clicking the taskbar or another topmost window lifts it above the overlays, and the comet
//! then slides under it. An ordinary app coming to the foreground re-promotes the bound windows (while the shell, a tray menu or a flyout is in front Charlie steps under it, since a window above them blocks their pointer input) without activating, moving or resizing them, so
//! click-through and focus stay as they are. Out-of-context WinEvent hook on its own message thread: no input hook, no polling.

use std::sync::Mutex;

/// Bound windows, promoted in order, so the last one ends on top.
static WINDOWS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

/// Sets the windows to keep on top, bottom first.
pub fn bind(windows: Vec<isize>) {
    *crate::lock_recovering(&WINDOWS) = windows;
}

/// Lifts every visible bound window back to the top of the topmost band, without activating it.
pub fn reassert() {
    place(windows_sys::Win32::UI::WindowsAndMessaging::HWND_TOPMOST);
}

/// Steps below every topmost window (the shell's included) while staying above ordinary apps.
fn step_down() {
    place(windows_sys::Win32::UI::WindowsAndMessaging::HWND_NOTOPMOST);
}

fn place(after: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindow, IsWindowVisible, SetWindowPos, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE};
    for hwnd in crate::lock_recovering(&WINDOWS).iter().copied() {
        unsafe {
            if IsWindow(hwnd as _) != 0 && IsWindowVisible(hwnd as _) != 0 {
                SetWindowPos(hwnd as _, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }
}

/// Shell surfaces the user is working in: the taskbar, tray overflow, Start, quick settings and other flyouts.
const SHELL_CLASSES: &[&str] = &["Shell_TrayWnd", "Shell_SecondaryTrayWnd", "NotifyIconOverflowWindow", "TopLevelWindowForOverflowXamlIsland", "Windows.UI.Core.CoreWindow", "XamlExplorerHostIslandWindow", "Progman", "WorkerW", "#32768"];

/// The Windows 11 taskbar, tray overflow and flyouts read the pointer through their own input stack, which a transparent topmost window above them blocks; so Charlie steps under the shell while it is in use and only an ordinary app coming forward lifts it back.
fn should_lift(visible: bool, class: &str, in_menu: bool) -> bool {
    visible && !in_menu && !SHELL_CLASSES.contains(&class)
}

unsafe extern "system" fn on_foreground(_hook: windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK, _event: u32, window: windows_sys::Win32::Foundation::HWND, _object: i32, _child: i32, thread: u32, _time: u32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetGUIThreadInfo, IsWindowVisible, GUITHREADINFO, GUI_INMENUMODE, GUI_POPUPMENUMODE, GUI_SYSTEMMENUMODE};
    let mut name = [0u16; 64];
    let length = GetClassNameW(window, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
    let class = String::from_utf16_lossy(&name[..length]);
    let mut info: GUITHREADINFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    let in_menu = GetGUIThreadInfo(thread, &mut info) != 0 && info.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE) != 0;
    if should_lift(IsWindowVisible(window) != 0, &class, in_menu) {
        reassert();
    } else {
        step_down();
    }
}

/// True when the foreground window is an ordinary app surface Charlie may safely sit above
/// (not one of the shell's taskbar/tray/flyout surfaces and not an open window menu).
fn foreground_is_clear() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO, GUI_INMENUMODE, GUI_POPUPMENUMODE, GUI_SYSTEMMENUMODE,
    };
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return true;
    }
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) }.max(0) as usize;
    let class = String::from_utf16_lossy(&name[..length]);
    let mut process = 0u32;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, &mut process) };
    let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    let in_menu = unsafe { GetGUIThreadInfo(thread, &mut info) } != 0 && info.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE) != 0;
    should_lift(true, &class, in_menu)
}

/// Watches foreground changes in other processes and re-promotes after each one; a slow tick also lifts back above
/// apps that set themselves topmost or go fullscreen without a new foreground event, while still staying under the shell.
pub fn spawn_watch() {
    use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent};
    use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, TranslateMessage, EVENT_SYSTEM_FOREGROUND, MSG, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS};
    let spawned = std::thread::Builder::new().name("charlie-topmost".into()).spawn(|| unsafe {
        let hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, std::ptr::null_mut(), Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        if hook.is_null() {
            eprintln!("charlie topmost: the foreground hook was refused");
            return;
        }
        let mut message: MSG = std::mem::zeroed();
        // Out-of-context hooks deliver through this thread's message loop.
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        UnhookWinEvent(hook);
    });
    if let Err(error) = spawned {
        eprintln!("charlie topmost: {error}");
    }
    let tick = std::thread::Builder::new().name("charlie-topmost-tick".into()).spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_millis(700));
        if foreground_is_clear() {
            reassert();
        }
    });
    if let Err(error) = tick {
        eprintln!("charlie topmost tick: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::should_lift;

    #[test]
    fn only_an_ordinary_visible_app_coming_forward_lifts_charlie() {
        assert!(should_lift(true, "Chrome_WidgetWin_1", false));
        for shell in ["Shell_TrayWnd", "TopLevelWindowForOverflowXamlIsland", "Windows.UI.Core.CoreWindow", "#32768"] {
            assert!(!should_lift(true, shell, false), "{shell}");
        }
        assert!(!should_lift(false, "TrayOwner", false), "a hidden tray owner showing its menu");
        assert!(!should_lift(true, "Notepad", true), "an app in menu mode");
    }
}

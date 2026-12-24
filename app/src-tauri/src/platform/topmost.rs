//! Single owner of Charlie's topmost z-order, ported from Charlie Buddy.
//!
//! `always_on_top` only holds at creation: clicking the taskbar or another topmost window lifts it above the overlays, and the comet
//! then slides under it. An ordinary app coming to the foreground re-promotes every bound window without activating, moving or resizing it,
//! so click-through and focus stay as they are. While the shell, a tray menu or a flyout is in front, only the full-monitor overlays
//! step under it (a transparent window above them blocks their pointer input); the floating pill and notch are re-lifted so they stay on top.
//! Hovering the taskbar opens window previews without bringing the shell to the front, so the pointer counts too: over a shell surface
//! the overlays step down at once, and only the slow tick or an app coming forward lifts them again.
//! Out-of-context WinEvent hook on its own message thread: no input hook, no polling.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// Bound windows, promoted in order, so the last one ends on top.
/// The flag is true for full-monitor overlays that must step below shell surfaces.
static WINDOWS: Mutex<Vec<(isize, bool)>> = Mutex::new(Vec::new());

/// Whether the full-monitor overlays are under the shell now.
static STEPPED_DOWN: AtomicBool = AtomicBool::new(false);

/// Pure: the extended style that keeps a window out of the taskbar and Alt+Tab.
fn off_taskbar(style: u32) -> u32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{WS_EX_APPWINDOW, WS_EX_TOOLWINDOW};
    (style & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW
}

/// tao gives every window the "always on the taskbar" style again on each show or style change, and its skip-taskbar only
/// removes the button once; correcting the style as it is set is what lasts.
unsafe extern "system" fn keep_off_taskbar(hwnd: windows_sys::Win32::Foundation::HWND, message: u32, wparam: usize, lparam: isize, _id: usize, _data: usize) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, STYLESTRUCT, WM_STYLECHANGING};
    if message == WM_STYLECHANGING && wparam as i32 == GWL_EXSTYLE && lparam != 0 {
        let change = &mut *(lparam as *mut STYLESTRUCT);
        change.styleNew = off_taskbar(change.styleNew);
    }
    windows_sys::Win32::UI::Shell::DefSubclassProc(hwnd, message, wparam, lparam)
}

/// Keeps one of Charlie's helper windows out of the taskbar and Alt+Tab for good. Call on the window's own thread.
pub fn hide_from_taskbar(hwnd: isize) {
    use windows_sys::Win32::UI::Shell::SetWindowSubclass;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE};
    unsafe {
        if SetWindowSubclass(hwnd as _, Some(keep_off_taskbar), 1, 0) == 0 {
            eprintln!("charlie topmost: a window could not be kept off the taskbar");
        }
        SetWindowLongPtrW(hwnd as _, GWL_EXSTYLE, GetWindowLongPtrW(hwnd as _, GWL_EXSTYLE));
    }
}

/// Sets the windows to keep on top, bottom first, with whether each steps aside for shell surfaces.
pub fn bind(windows: Vec<(isize, bool)>) {
    *crate::lock_recovering(&WINDOWS) = windows;
}

/// Splits bound windows into `(step_down, stay_top)` in their original bottom-first order.
/// When `lift_all` is true (ordinary app in front), every window goes in `stay_top` and none step down.
fn partition_windows(windows: &[(isize, bool)], lift_all: bool) -> (Vec<isize>, Vec<isize>) {
    let mut down = Vec::new();
    let mut up = Vec::new();
    for &(hwnd, steps_aside) in windows {
        if !lift_all && steps_aside {
            down.push(hwnd);
        } else {
            up.push(hwnd);
        }
    }
    (down, up)
}

/// Lifts every visible bound window back to the top of the topmost band, without activating it. While the pointer is on a
/// shell surface the overlays stay under it.
pub fn reassert() {
    if pointer_on_shell() {
        step_down();
        return;
    }
    STEPPED_DOWN.store(false, Ordering::Release);
    let windows = crate::lock_recovering(&WINDOWS).clone();
    let (_, up) = partition_windows(&windows, true);
    place(&up, windows_sys::Win32::UI::WindowsAndMessaging::HWND_TOPMOST);
}

/// Steps overlays below shell surfaces while re-lifting windows that never step aside.
fn step_down() {
    STEPPED_DOWN.store(true, Ordering::Release);
    use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_NOTOPMOST, HWND_TOPMOST};
    let windows = crate::lock_recovering(&WINDOWS).clone();
    let (down, up) = partition_windows(&windows, false);
    place(&down, HWND_NOTOPMOST);
    place(&up, HWND_TOPMOST);
}

/// Lifts only the windows that never step aside (used on ticks while the shell is in front).
fn lift_staying() {
    let windows = crate::lock_recovering(&WINDOWS).clone();
    let (_, up) = partition_windows(&windows, false);
    place(&up, windows_sys::Win32::UI::WindowsAndMessaging::HWND_TOPMOST);
}

fn place(hwnds: &[isize], after: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindow, IsWindowVisible, SetWindowPos, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE};
    for &hwnd in hwnds {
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

/// Pure: whether a window under the pointer is the shell's. The desktop itself takes clicks through the overlays.
/// Whether a window belongs to the shell, the desktop included.
pub(crate) fn is_shell(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) }.max(0) as usize;
    SHELL_CLASSES.contains(&String::from_utf16_lossy(&name[..length]).as_str())
}

fn is_shell_surface(class: &str) -> bool {
    SHELL_CLASSES.contains(&class) && !matches!(class, "Progman" | "WorkerW")
}

/// Whether the pointer is on the taskbar, a window preview, a flyout or a menu. The overlays are click-through, so Windows
/// answers with what is under them.
fn pointer_on_shell() -> bool {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GetClassNameW, GetCursorPos, WindowFromPoint, GA_ROOT};
    let mut at = POINT { x: 0, y: 0 };
    let mut name = [0u16; 64];
    let length = unsafe {
        if GetCursorPos(&mut at) == 0 {
            return false;
        }
        GetClassNameW(GetAncestor(WindowFromPoint(at), GA_ROOT), name.as_mut_ptr(), name.len() as i32)
    };
    is_shell_surface(&String::from_utf16_lossy(&name[..length.max(0) as usize]))
}

/// Called whenever the pointer moved: takes the overlays out of the way before the user can click.
pub fn pointer_moved() {
    if !STEPPED_DOWN.load(Ordering::Acquire) && pointer_on_shell() {
        step_down();
    }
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
/// Starts once: it is called again whenever a monitor is added or removed.
pub fn spawn_watch() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(start_watch);
}

fn start_watch() {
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
        } else {
            lift_staying();
        }
    });
    if let Err(error) = tick {
        eprintln!("charlie topmost tick: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::{hide_from_taskbar, is_shell_surface, partition_windows, should_lift};

    #[test]
    fn a_hovered_taskbar_or_window_preview_counts_as_the_shell_and_the_desktop_does_not() {
        for shell in ["Shell_TrayWnd", "XamlExplorerHostIslandWindow", "#32768"] {
            assert!(is_shell_surface(shell), "{shell}");
        }
        for other in ["Progman", "WorkerW", "Chrome_WidgetWin_1", ""] {
            assert!(!is_shell_surface(other), "{other}");
        }
    }

    #[test]
    fn a_window_set_back_onto_the_taskbar_stays_off_it() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP};
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        unsafe {
            let null = std::ptr::null_mut();
            let hwnd = CreateWindowExW(WS_EX_APPWINDOW, class.as_ptr(), std::ptr::null(), WS_POPUP, 0, 0, 10, 10, null, null, null, std::ptr::null());
            assert!(!hwnd.is_null());
            hide_from_taskbar(hwnd as isize);
            let style = || GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            assert_eq!(style() & (WS_EX_APPWINDOW | WS_EX_TOOLWINDOW), WS_EX_TOOLWINDOW);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (WS_EX_APPWINDOW | WS_EX_NOACTIVATE) as isize);
            assert_eq!(style() & (WS_EX_APPWINDOW | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE), WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE);
            DestroyWindow(hwnd);
        }
    }

    #[test]
    fn only_an_ordinary_visible_app_coming_forward_lifts_charlie() {
        assert!(should_lift(true, "Chrome_WidgetWin_1", false));
        for shell in ["Shell_TrayWnd", "TopLevelWindowForOverflowXamlIsland", "Windows.UI.Core.CoreWindow", "#32768"] {
            assert!(!should_lift(true, shell, false), "{shell}");
        }
        assert!(!should_lift(false, "TrayOwner", false), "a hidden tray owner showing its menu");
        assert!(!should_lift(true, "Notepad", true), "an app in menu mode");
    }

    #[test]
    fn partition_windows_keeps_pill_and_notch_on_top_when_shell_is_in_front() {
        let windows = [(10, true), (20, true), (30, false), (40, false)];
        assert_eq!(partition_windows(&windows, true), (vec![], vec![10, 20, 30, 40]));
        assert_eq!(partition_windows(&windows, false), (vec![10, 20], vec![30, 40]));
        assert_eq!(partition_windows(&[], false), (vec![], vec![]));
    }
}

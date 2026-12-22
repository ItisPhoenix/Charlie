//! Foreground activation ladder ported from Charlie Buddy: SetForegroundWindow alone loses to the Windows foreground lock, so escalate and verify.

#[cfg(not(windows))]
pub fn force_foreground(_hwnd: isize) -> bool {
    false
}

#[cfg(not(windows))]
pub fn restore_foreground(_hwnd: isize) -> bool {
    false
}

#[cfg(not(windows))]
pub fn allow_foreground_for_any() {}

#[cfg(not(windows))]
pub fn verify_foreground(_hwnd: isize) -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_no_activate(_hwnd: isize, _on: bool) {}

#[cfg(windows)]
mod win {
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::keybd_event;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow,
    GetWindowThreadProcessId, IsIconic, IsWindow, SetForegroundWindow, ShowWindow,
    SwitchToThisWindow, SW_RESTORE, SW_SHOW,
};

const VK_MENU: u8 = 0x12;
const KEYEVENTF_KEYUP: u32 = 0x0002;

fn is_foreground(hwnd: HWND) -> bool {
    (unsafe { GetForegroundWindow() }) == hwnd
}

/// Poll briefly: Windows applies activation asynchronously.
fn wait_foreground(hwnd: HWND, timeout_ms: u64) -> bool {
    let start = std::time::Instant::now();
    loop {
        if is_foreground(hwnd) {
            return true;
        }
        if start.elapsed().as_millis() as u64 >= timeout_ms {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

/// Bring one exact window to the foreground and verify it. Returns false when Windows still refuses, so callers can report the truth.
pub fn force_foreground(hwnd: isize) -> bool {
    if hwnd == 0 || unsafe { IsWindow(hwnd as HWND) } == 0 {
        return false;
    }
    let hwnd = hwnd as HWND;
    if is_foreground(hwnd) {
        return true;
    }
    if unsafe { IsIconic(hwnd) } != 0 {
        unsafe { ShowWindow(hwnd, SW_RESTORE) };
    } else {
        unsafe { ShowWindow(hwnd, SW_SHOW) };
    }

    // 1. Windows lets the app that sent the last input take the foreground. A mouse event that moves nothing counts as
    // input and touches nothing, so this usually works at once.
    crate::act::input::send_empty_input();
    unsafe { SetForegroundWindow(hwnd) };
    if wait_foreground(hwnd, 150) {
        return true;
    }

    // 2. Taskbar activation path. This is allowed without owning the foreground.
    unsafe { SwitchToThisWindow(hwnd, 1) };
    if wait_foreground(hwnd, 250) {
        return true;
    }

    // 3. Input-queue handshake with both the current foreground thread and the target thread, then the full activation sequence.
    for _ in 0..3 {
        let foreground = unsafe { GetForegroundWindow() };
        let foreground_thread = if foreground != std::ptr::null_mut() {
            unsafe { GetWindowThreadProcessId(foreground, std::ptr::null_mut()) }
        } else {
            0
        };
        let target_thread = unsafe { GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) };
        let current_thread = unsafe { GetCurrentThreadId() };
        let mut attached: Vec<u32> = Vec::new();
        for thread in [foreground_thread, target_thread] {
            if thread != 0
                && thread != current_thread
                && !attached.contains(&thread)
                && unsafe { AttachThreadInput(current_thread, thread, 1) } != 0
            {
                attached.push(thread);
            }
        }
        unsafe {
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
        }
        for thread in attached {
            unsafe {
                AttachThreadInput(current_thread, thread, 0);
            }
        }
        if wait_foreground(hwnd, 150) {
            return true;
        }
    }

    // 4. A synthetic ALT press marks Charlie as having received input, which releases the foreground lock for the next call.
    unsafe {
        keybd_event(VK_MENU, 0, 0, 0);
        keybd_event(VK_MENU, 0, KEYEVENTF_KEYUP, 0);
        SetForegroundWindow(hwnd);
    }
    if wait_foreground(hwnd, 500) {
        return true;
    }

    // 5. Final taskbar activation after the input event.
    unsafe { SwitchToThisWindow(hwnd, 1) };
    wait_foreground(hwnd, 500)
}
/// Returns focus softly without SwitchToThisWindow, SW_RESTORE or synthetic Alt presses so other windows are never minimized or reordered.
pub fn restore_foreground(hwnd: isize) -> bool {
    if hwnd == 0 || unsafe { IsWindow(hwnd as HWND) } == 0 || unsafe { IsIconic(hwnd as HWND) } != 0 {
        return false;
    }
    unsafe { SetForegroundWindow(hwnd as HWND) != 0 }
}

/// Lets the app a launch starts take the foreground, so it does not open behind the current window.
pub fn allow_foreground_for_any() {
    use windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
    const ASFW_ANY: u32 = u32::MAX;
    unsafe {
        AllowSetForegroundWindow(ASFW_ANY);
    }
}

/// Confirm the requested window stays foreground briefly, without stealing focus again if the owner switches away.
pub fn verify_foreground(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    let hwnd = hwnd as HWND;
    let start = std::time::Instant::now();
    loop {
        if unsafe { IsWindow(hwnd) } == 0 || unsafe { IsIconic(hwnd) } != 0 || !is_foreground(hwnd) {
            return false;
        }
        if start.elapsed() >= std::time::Duration::from_millis(300) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

/// Sets or clears WS_EX_NOACTIVATE directly, so a click never makes the window foreground. Done here rather than through tao, whose style refresh would also hide a window it believes is hidden.
pub fn set_no_activate(hwnd: isize, on: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_NOACTIVATE};
    let style = unsafe { GetWindowLongPtrW(hwnd as HWND, GWL_EXSTYLE) };
    let next = if on { style | WS_EX_NOACTIVATE as isize } else { style & !(WS_EX_NOACTIVATE as isize) };
    if next != style {
        unsafe { SetWindowLongPtrW(hwnd as HWND, GWL_EXSTYLE, next) };
    }
}
}

#[cfg(windows)]
pub use win::{allow_foreground_for_any, force_foreground, restore_foreground, set_no_activate, verify_foreground};

/// The notch window. It is left out of screen frames, so the model aims at what lies under it.
static NOTCH: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

pub fn set_notch_window(hwnd: isize) {
    NOTCH.store(hwnd, std::sync::atomic::Ordering::Release);
}

/// Pure: whether a physical point falls inside a window rectangle (left, top, right, bottom).
fn inside(rect: (i32, i32, i32, i32), (x, y): (i32, i32)) -> bool {
    x >= rect.0 && x < rect.2 && y >= rect.1 && y < rect.3
}

/// Runs `send` with the notch letting mouse input fall through when `point` is under it, so Charlie's click reaches
/// the app beneath instead of the notch. The user's own clicks on the notch are unaffected outside this moment.
#[cfg(windows)]
pub fn through_notch<T>(point: (i32, i32), send: impl FnOnce() -> T) -> T {
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, GetWindowRect, IsWindowVisible, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_LAYERED, WS_EX_TRANSPARENT};
    let hwnd = NOTCH.load(std::sync::atomic::Ordering::Acquire);
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let covered = hwnd != 0
        && unsafe { IsWindowVisible(hwnd as HWND) } != 0
        && unsafe { GetWindowRect(hwnd as HWND, &mut rect) } != 0
        && inside((rect.left, rect.top, rect.right, rect.bottom), point);
    if !covered {
        return send();
    }
    let style = unsafe { GetWindowLongPtrW(hwnd as HWND, GWL_EXSTYLE) };
    unsafe { SetWindowLongPtrW(hwnd as HWND, GWL_EXSTYLE, style | (WS_EX_TRANSPARENT | WS_EX_LAYERED) as isize) };
    let result = send();
    // Windows hit-tests queued input a moment after SendInput returns; restore only once it has landed.
    std::thread::sleep(std::time::Duration::from_millis(80));
    unsafe { SetWindowLongPtrW(hwnd as HWND, GWL_EXSTYLE, style) };
    result
}

#[cfg(not(windows))]
pub fn through_notch<T>(_point: (i32, i32), send: impl FnOnce() -> T) -> T {
    send()
}

#[cfg(test)]
mod notch_tests {
    #[test]
    fn only_points_under_the_notch_pass_through() {
        let notch = (800, 0, 1120, 40);
        assert!(super::inside(notch, (960, 20)));
        assert!(!super::inside(notch, (960, 40)), "the row below the notch is not covered");
        assert!(!super::inside(notch, (100, 20)));
    }
}

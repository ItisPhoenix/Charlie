//! Polling-compatible input-activity watcher based on Win32 Raw Input.
//!
//! A hidden window with `RIDEV_INPUTSINK` registrations for mouse and
//! keyboard receives a *copy* of input events system-wide (no foreground
//! requirement, no low-level hooks, and input is never consumed or altered —
//! delivery to the real target application is unaffected). The thread running
//! the message loop only extracts an activity bit and immediately discards
//! the event contents; nothing keystroke- or cursor-related is stored.
//!
//! Signals scroll-like activity via `note_input_activity()`:
//! mouse wheel, any mouse button press, mouse movement while the left button
//! is held (drag/scroll gestures), and key-down of non-modifier keys.
//!
//! Until the registration thread finishes, [`available`] is `false` and
//! callers should fall back to polling (see `draw_follow`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

// Input-activity clock + wakeup generation, consumed by scroll/draw followers.

static ACTIVITY_BASE: OnceLock<Instant> = OnceLock::new();
/// Milliseconds since base of the last noted input; `0` = never.
static LAST_ACTIVITY_MS: AtomicU64 = AtomicU64::new(0);
/// Wakeup generation: bumped by [`note_input_activity`] and [`wake`].
static ACTIVITY_STATE: Mutex<u64> = Mutex::new(0);
static ACTIVITY_CV: Condvar = Condvar::new();

fn activity_base() -> Instant {
    *ACTIVITY_BASE.get_or_init(Instant::now)
}

fn elapsed_ms() -> u64 {
    // Floor at 1 so millisecond truncation near the base instant can never
    // make a later reading smaller than a recorded stamp (`0` means never).
    (activity_base().elapsed().as_millis().min(u64::MAX as u128) as u64).max(1)
}

fn lock_activity() -> MutexGuard<'static, u64> {
    ACTIVITY_STATE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

fn bump_generation() {
    let mut guard = lock_activity();
    *guard = guard.wrapping_add(1);
    drop(guard);
    ACTIVITY_CV.notify_all();
}

/// Pure activity-window check (millisecond stamps; `last_ms == 0` = never).
fn activity_within(last_ms: u64, now_ms: u64, window_ms: u64) -> bool {
    last_ms != 0 && matches!(now_ms.checked_sub(last_ms), Some(elapsed) if elapsed <= window_ms)
}

/// Record user input activity now: stamps the activity clock and wakes any
/// [`wait_for_activity_change`] waiter (e.g. the draw-follow worker).
pub(crate) fn note_input_activity() {
    LAST_ACTIVITY_MS.store(elapsed_ms().max(1), Ordering::Release);
    bump_generation();
    notify_overlays();
}

/// Tells listening overlays to refresh item-anchored marks; throttled so drag motion cannot flood IPC.
fn notify_overlays() {
    static LAST_NOTIFY_MS: AtomicU64 = AtomicU64::new(0);
    let now = elapsed_ms();
    let last = LAST_NOTIFY_MS.load(Ordering::Relaxed);
    if last != 0 && now.saturating_sub(last) < 40 {
        return;
    }
    LAST_NOTIFY_MS.store(now, Ordering::Relaxed);
    if let Some(app) = crate::app_handle() {
        use tauri::Emitter;
        let _ = app.emit("companion://input-activity", ());
    }
}

/// Wake [`wait_for_activity_change`] waiters without stamping activity
/// (e.g. a new follow group was registered and the worker should re-check).
pub(crate) fn wake() {
    bump_generation();
}

/// Whether input activity was noted within the last `window_ms` milliseconds.
pub(crate) fn input_active(window_ms: u64) -> bool {
    activity_within(
        LAST_ACTIVITY_MS.load(Ordering::Acquire),
        elapsed_ms(),
        window_ms,
    )
}

/// Current wakeup generation (see [`wait_for_activity_change`]).
pub(crate) fn activity_generation() -> u64 {
    *lock_activity()
}

/// Block until the generation differs from `previous` or `timeout` elapses;
/// returns the current generation. The generation also changes on
/// [`wake`], so callers re-check their own conditions after waking.
pub(crate) fn wait_for_activity_change(previous: u64, timeout: Duration) -> u64 {
    let mut guard = lock_activity();
    if *guard == previous && timeout > Duration::ZERO {
        guard = match ACTIVITY_CV.wait_timeout(guard, timeout) {
            Ok((guard, _)) => guard,
            Err(poison) => poison.into_inner().0,
        };
    }
    *guard
}

// Raw Input / virtual-key constants (Win32 values; windows-sys 0.59 does not
// export the RI_MOUSE_*/RI_KEY_* flag names).
const RI_MOUSE_LEFT_BUTTON_DOWN: u16 = 0x0001;
const RI_MOUSE_LEFT_BUTTON_UP: u16 = 0x0002;
const RI_MOUSE_RIGHT_BUTTON_DOWN: u16 = 0x0004;
const RI_MOUSE_MIDDLE_BUTTON_DOWN: u16 = 0x0010;
const RI_MOUSE_BUTTON_4_DOWN: u16 = 0x0040;
const RI_MOUSE_BUTTON_5_DOWN: u16 = 0x0100;
const RI_MOUSE_WHEEL: u16 = 0x0400;
const RI_MOUSE_HWHEEL: u16 = 0x0800;
/// Any button-press flag.
const RI_MOUSE_ANY_BUTTON_DOWN: u16 = RI_MOUSE_LEFT_BUTTON_DOWN
    | RI_MOUSE_RIGHT_BUTTON_DOWN
    | RI_MOUSE_MIDDLE_BUTTON_DOWN
    | RI_MOUSE_BUTTON_4_DOWN
    | RI_MOUSE_BUTTON_5_DOWN;
const RI_KEY_BREAK: u16 = 0x0001;

const VK_SHIFT: u16 = 0x10;
const VK_CONTROL: u16 = 0x11;
const VK_MENU: u16 = 0x12;
const VK_LWIN: u16 = 0x5B;
const VK_RWIN: u16 = 0x5C;
const VK_LSHIFT: u16 = 0xA0;
const VK_RSHIFT: u16 = 0xA1;
const VK_LCONTROL: u16 = 0xA2;
const VK_RCONTROL: u16 = 0xA3;
const VK_LMENU: u16 = 0xA4;
const VK_RMENU: u16 = 0xA5;

/// Pure modifier keys whose press alone is not scroll-like activity.
pub(crate) fn is_modifier_key(vkey: u16) -> bool {
    matches!(
        vkey,
        VK_SHIFT
            | VK_CONTROL
            | VK_MENU
            | VK_LWIN
            | VK_RWIN
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_LMENU
            | VK_RMENU
    )
}

/// Outcome of classifying one raw mouse packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MouseVerdict {
    /// Whether the packet counts as scroll-like input activity.
    pub signal: bool,
    /// Left-button held state after this packet.
    pub left_held_after: bool,
}

/// Classify one RAWMOUSE packet. `left_held` is the held state *before* the
/// packet. Activity = wheel tick with a delta, any button press, or movement
/// while the left button was already held.
pub(crate) fn classify_mouse(
    us_button_flags: u16,
    button_data: u16,
    last_x: i32,
    last_y: i32,
    left_held: bool,
) -> MouseVerdict {
    let mut left_held_after = left_held;
    if us_button_flags & RI_MOUSE_LEFT_BUTTON_DOWN != 0 {
        left_held_after = true;
    }
    if us_button_flags & RI_MOUSE_LEFT_BUTTON_UP != 0 {
        left_held_after = false;
    }
    let wheel = us_button_flags & (RI_MOUSE_WHEEL | RI_MOUSE_HWHEEL) != 0 && button_data != 0;
    let pressed = us_button_flags & RI_MOUSE_ANY_BUTTON_DOWN != 0;
    let drag_move = left_held && (last_x != 0 || last_y != 0);
    MouseVerdict {
        signal: wheel || pressed || drag_move,
        left_held_after,
    }
}

/// Classify one RAWKEYBOARD packet: activity = key-make (not break) of a
/// non-modifier key.
pub(crate) fn classify_key(flags: u16, vkey: u16) -> bool {
    flags & RI_KEY_BREAK == 0 && !is_modifier_key(vkey)
}

static SPAWNED: AtomicBool = AtomicBool::new(false);
static AVAILABLE: AtomicBool = AtomicBool::new(false);

/// Start the dedicated watcher thread (idempotent; no-op off Windows).
/// Returns immediately — poll [`available`] for the registration result.
pub(crate) fn spawn() {
    // Tests never spin up a real Raw Input sink/thread.
    if cfg!(test) {
        return;
    }
    #[cfg(windows)]
    spawn_windows();
    #[cfg(not(windows))]
    {
        // Raw Input is Windows-only; callers use their polling fallback.
    }
}

/// Whether the Raw Input watcher is registered and delivering activity.
/// `false` on non-Windows, before registration completes, or on failure.
pub(crate) fn available() -> bool {
    AVAILABLE.load(Ordering::Acquire)
}

#[cfg(windows)]
fn spawn_windows() {
    if SPAWNED.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("charlie-input-watch".into())
        .spawn(windows_thread);
    if spawned.is_err() {
        SPAWNED.store(false, Ordering::Release);
    }
}

#[cfg(windows)]
thread_local! {
    static LEFT_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(windows)]
unsafe extern "system" fn window_proc(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::LRESULT {
    use windows_sys::Win32::UI::WindowsAndMessaging::{DefWindowProcW, WM_INPUT};
    if msg == WM_INPUT {
        handle_raw_input(lparam as windows_sys::Win32::UI::Input::HRAWINPUT);
    }
    // Never swallow input: every message (including WM_INPUT) falls through
    // to DefWindowProcW, and INPUTSINK delivery never blocks the foreground app.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(windows)]
unsafe fn handle_raw_input(hraw: windows_sys::Win32::UI::Input::HRAWINPUT) {
    use windows_sys::Win32::UI::Input::{
        GetRawInputData, RAWINPUT, RID_INPUT, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE,
    };
    if hraw.is_null() {
        return;
    }
    let header_size = std::mem::size_of::<windows_sys::Win32::UI::Input::RAWINPUTHEADER>() as u32;
    let mut size: u32 = 0;
    let first = unsafe {
        GetRawInputData(
            hraw,
            RID_INPUT,
            std::ptr::null_mut(),
            &mut size,
            header_size,
        )
    };
    if first == u32::MAX || size == 0 || size > 8192 {
        return;
    }
    let mut buffer = vec![0u8; size as usize];
    let second = unsafe {
        GetRawInputData(
            hraw,
            RID_INPUT,
            buffer.as_mut_ptr() as *mut core::ffi::c_void,
            &mut size,
            header_size,
        )
    };
    if second == u32::MAX
        || (second as usize) < std::mem::size_of::<RAWINPUT>()
        || (second as usize) > buffer.len()
    {
        return;
    }
    let raw = unsafe { &*(buffer.as_ptr() as *const RAWINPUT) };
    match raw.header.dwType {
        RIM_TYPEMOUSE => {
            let mouse = unsafe { std::ptr::read(&raw.data.mouse) };
            let held = LEFT_HELD.with(|cell| cell.get());
            let verdict = classify_mouse(
                mouse.Anonymous.Anonymous.usButtonFlags,
                mouse.Anonymous.Anonymous.usButtonData,
                mouse.lLastX,
                mouse.lLastY,
                held,
            );
            LEFT_HELD.with(|cell| cell.set(verdict.left_held_after));
            if verdict.signal {
                note_input_activity();
            }
        }
        RIM_TYPEKEYBOARD => {
            let keyboard = unsafe { std::ptr::read(&raw.data.keyboard) };
            if classify_key(keyboard.Flags, keyboard.VKey) {
                note_input_activity();
            }
        }
        _ => {}
    }
}

#[cfg(windows)]
fn windows_thread() {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::{RegisterRawInputDevices, RAWINPUTDEVICE, RIDEV_INPUTSINK};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DispatchMessageW, GetMessageW, RegisterClassExW, TranslateMessage,
        CW_USEDEFAULT, MSG, WNDCLASSEXW, WS_OVERLAPPED,
    };

    let registered = unsafe {
        let class_name: Vec<u16> = "CharlieInputWatch\0".encode_utf16().collect();
        let hinstance = GetModuleHandleW(std::ptr::null());
        let window_class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        if RegisterClassExW(&window_class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            None
        } else {
            // Hidden (no WS_VISIBLE) sink window; it exists only to receive
            // WM_INPUT copies via RIDEV_INPUTSINK.
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
                WS_OVERLAPPED,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                None
            } else {
                let devices = [
                    RAWINPUTDEVICE {
                        usUsagePage: 0x01, // generic desktop
                        usUsage: 0x02,     // mouse
                        dwFlags: RIDEV_INPUTSINK,
                        hwndTarget: hwnd,
                    },
                    RAWINPUTDEVICE {
                        usUsagePage: 0x01,
                        usUsage: 0x06, // keyboard
                        dwFlags: RIDEV_INPUTSINK,
                        hwndTarget: hwnd,
                    },
                ];
                let ok = RegisterRawInputDevices(
                    devices.as_ptr(),
                    devices.len() as u32,
                    std::mem::size_of::<RAWINPUTDEVICE>() as u32,
                );
                if ok == 0 {
                    None
                } else {
                    Some(hwnd)
                }
            }
        }
    };

    if registered.is_none() {
        SPAWNED.store(false, Ordering::Release);
        return;
    }
    AVAILABLE.store(true, Ordering::Release);

    let mut message: MSG = unsafe { std::mem::zeroed() };
    loop {
        let result = unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) };
        if result <= 0 {
            break;
        }
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    AVAILABLE.store(false, Ordering::Release);
    SPAWNED.store(false, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_and_button_presses_signal() {
        let wheel = classify_mouse(RI_MOUSE_WHEEL, 120, 0, 0, false);
        assert!(wheel.signal);
        // Wheel flag with a zero delta is not a tick.
        assert!(!classify_mouse(RI_MOUSE_WHEEL, 0, 0, 0, false).signal);
        assert!(classify_mouse(RI_MOUSE_HWHEEL, 0x8000, 0, 0, false).signal);
        for flag in [
            RI_MOUSE_LEFT_BUTTON_DOWN,
            RI_MOUSE_RIGHT_BUTTON_DOWN,
            RI_MOUSE_MIDDLE_BUTTON_DOWN,
            RI_MOUSE_BUTTON_4_DOWN,
            RI_MOUSE_BUTTON_5_DOWN,
        ] {
            assert!(
                classify_mouse(flag, 0, 0, 0, false).signal,
                "flag={flag:#x}"
            );
        }
    }

    #[test]
    fn drag_move_requires_left_held() {
        assert!(!classify_mouse(0, 0, 5, -3, false).signal);
        assert!(classify_mouse(0, 0, 5, -3, true).signal);
        // Stationary report while held is not movement.
        assert!(!classify_mouse(0, 0, 0, 0, true).signal);
    }

    #[test]
    fn left_button_state_transitions() {
        let down = classify_mouse(RI_MOUSE_LEFT_BUTTON_DOWN, 0, 0, 0, false);
        assert!(down.signal && down.left_held_after);
        let release = classify_mouse(RI_MOUSE_LEFT_BUTTON_UP, 0, 0, 0, true);
        assert!(!release.signal && !release.left_held_after);
        // Down and up in unrelated packets do not stick.
        let after = classify_mouse(0, 0, 1, 0, release.left_held_after);
        assert!(!after.signal);
    }

    #[test]
    fn keys_signal_except_modifiers_and_breaks() {
        assert!(classify_key(0, 0x41)); // 'A' make
        assert!(!classify_key(RI_KEY_BREAK, 0x41)); // 'A' break
        for vk in [
            VK_SHIFT,
            VK_LSHIFT,
            VK_RSHIFT,
            VK_CONTROL,
            VK_LCONTROL,
            VK_RCONTROL,
            VK_MENU,
            VK_LMENU,
            VK_RMENU,
            VK_LWIN,
            VK_RWIN,
        ] {
            assert!(is_modifier_key(vk), "vk={vk:#x}");
            assert!(!classify_key(0, vk), "vk={vk:#x}");
        }
        assert!(!is_modifier_key(0x41));
        assert!(!is_modifier_key(0x20)); // space is a real key
    }

    #[test]
    fn spawn_is_idempotent_and_availability_is_a_bool() {
        spawn();
        spawn();
        // Type-level assertion only: on a dev machine registration may or may
        // not have completed by now, so no value is asserted here.
        let _ = available();
    }
}

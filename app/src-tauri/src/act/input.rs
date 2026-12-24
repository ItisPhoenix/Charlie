//! Real mouse and keyboard input through SendInput, ported from Charlie Buddy's executor; every mouse click first checks that the user has not taken the mouse back.

/// Pause between typed characters.
pub(crate) const TYPE_PACE: std::time::Duration = std::time::Duration::from_millis(8);
/// Fast bursts make editors such as the WinUI Notepad drop and repeat characters.
pub(crate) const NOTEPAD_PACE: std::time::Duration = std::time::Duration::from_millis(20);

/// Virtual key and Shift for one character from a `VkKeyScanExW` result (pure); None when the layout has no plain or Shift key for it (Ctrl/Alt chords, AltGr, dead keys), so the caller sends it as unicode.
fn key_for_scan(scan: i16) -> Option<(u16, bool)> {
    if scan == -1 {
        return None;
    }
    let vk = (scan as u16) & 0xFF;
    let state = ((scan as u16) >> 8) & 0xFF;
    if state & !1 != 0 {
        return None;
    }
    Some((vk, state & 1 == 1))
}

/// Type one character at a time, pausing `pace` between them (caller verified the target is foreground: SendInput is global input; Err carries the characters inserted before a failure, never retried as if unsent). Characters on the foreground window's keyboard layout go as real key presses (Shift held when needed): the WinUI Notepad drops unicode key packets even when paced. Anything else (emoji, accents off the layout) goes as unicode. Charlie's cursor follows the caret.
#[cfg(windows)]
pub(crate) fn send_text_paced_windows(text: &str, pace: std::time::Duration, real_keys: bool, stop: &dyn Fn() -> bool) -> Result<usize, usize> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardLayout, MapVirtualKeyExW, SendInput, VkKeyScanExW, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
        KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let layout = unsafe { GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), std::ptr::null_mut())) };
    let key = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: unsafe { MapVirtualKeyExW(u32::from(vk), MAPVK_VK_TO_VSC, layout) } as u16,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let mut typed = 0usize;
    for (index, character) in text.chars().filter(|c| *c != '\r').enumerate() {
        if index > 0 {
            std::thread::sleep(pace);
        }
        if stop() {
            return Err(typed);
        }
        let planned = match character {
            _ if !real_keys => None,
            '\n' => Some((0x0D, false)),
            '\t' => Some((0x09, false)),
            c if c.len_utf16() == 1 => key_for_scan(unsafe { VkKeyScanExW(c as u16, layout) }),
            _ => None,
        };
        let mut inputs = Vec::with_capacity(4);
        if let Some((vk, shift)) = planned {
            if shift { inputs.push(key(0x10, false)); }
            inputs.push(key(vk, false));
            inputs.push(key(vk, true));
            if shift { inputs.push(key(0x10, true)); }
        } else {
            let mut units = [0u16; 2];
            for unit in character.encode_utf16(&mut units).iter() {
                for flags in [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP] {
                    inputs.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: 0, wScan: *unit, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
                    });
                }
            }
        }
        let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) } as usize;
        if sent != inputs.len() {
            // A partial batch may have left Shift or the key itself down; release both before reporting.
            if let Some((vk, shift)) = planned {
                let mut ups = vec![key(vk, true)];
                if shift {
                    ups.push(key(0x10, true));
                }
                let _ = unsafe { SendInput(ups.len() as u32, ups.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
            }
            return Err(typed);
        }
        typed += 1;
    }
    Ok(typed)
}

pub(crate) fn send_text_paced(
    text: &str,
    pace: std::time::Duration,
    real_keys: bool,
    stop: &dyn Fn() -> bool,
) -> Result<usize, usize> {
    super::stages::timed(super::stages::Stage::Act, || {
        use crate::platform::traits::{backend, Clicking};
        Clicking::send_text(backend(), text, pace, real_keys, stop)
    })
}

/// Pure: whether a key list holds a modifier, so it is one shortcut (ctrl+tab) rather than separate keys.
pub(crate) fn has_modifier(keys: &[String]) -> bool {
    keys.iter().any(|key| modifier_vk(key).is_some())
}

/// Modifier name to virtual-key code (pure). Names follow the Live
/// key-action vocabulary plus the driver's own aliases.
fn modifier_vk(name: &str) -> Option<u16> {
    match name.to_ascii_lowercase().as_str() {
        "ctrl" | "control" => Some(0x11),
        "shift" => Some(0x10),
        "alt" | "option" | "opt" => Some(0x12),
        "win" | "windows" | "cmd" | "command" | "meta" | "super" => Some(0x5B),
        _ => None,
    }
}

/// Non-modifier key name to virtual-key code (pure).
fn key_vk(name: &str) -> Option<u16> {
    let lowered = name.to_ascii_lowercase();
    let named = match lowered.as_str() {
        "enter" | "return" => Some(0x0D),
        "escape" | "esc" => Some(0x1B),
        "tab" => Some(0x09),
        "space" => Some(0x20),
        "backspace" => Some(0x08),
        "delete" | "del" => Some(0x2E),
        "insert" | "ins" => Some(0x2D),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "pageup" | "pgup" => Some(0x21),
        "pagedown" | "pgdn" => Some(0x22),
        "arrowup" | "up" => Some(0x26),
        "arrowdown" | "down" => Some(0x28),
        "arrowleft" | "left" => Some(0x25),
        "arrowright" | "right" => Some(0x27),
        "printscreen" => Some(0x2C),
        "volumeup" => Some(0xAF),
        "volumedown" => Some(0xAE),
        "volumemute" => Some(0xAD),
        _ => None,
    };
    if let Some(vk) = named {
        return Some(vk);
    }
    if let Some(n) = lowered.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        if (1..=12).contains(&n) && lowered == format!("f{n}") {
            return Some(0x6F + n);
        }
    }
    let mut chars = lowered.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphabetic() => Some(c.to_ascii_uppercase() as u16),
        (Some(c), None) if c.is_ascii_digit() => Some(c as u16),
        // ponytail: US-layout OEM codes; other layouts may map these keys differently.
        (Some(c), None) => match c {
            ';' => Some(0xBA),
            '=' => Some(0xBB),
            ',' => Some(0xBC),
            '-' => Some(0xBD),
            '.' => Some(0xBE),
            '/' => Some(0xBF),
            '`' => Some(0xC0),
            '[' => Some(0xDB),
            '\\' => Some(0xDC),
            ']' => Some(0xDD),
            '\'' => Some(0xDE),
            _ => None,
        },
        _ => None,
    }
}

/// Chord keys (`["ctrl", "shift", "t"]`) to ordered VK codes (pure):
/// one or more distinct modifiers first, exactly one non-modifier last.
/// Anything else returns `None` and the caller falls back to the driver.
fn chord_vks(keys: &[String]) -> Option<Vec<u16>> {
    if keys.len() < 2 {
        return None;
    }
    let (modifiers, last) = keys.split_at(keys.len() - 1);
    let mut vks: Vec<u16> = Vec::with_capacity(keys.len());
    for modifier in modifiers {
        let vk = modifier_vk(modifier)?;
        if vks.contains(&vk) {
            return None;
        }
        vks.push(vk);
    }
    vks.push(key_vk(&last[0])?);
    Some(vks)
}

/// Pure: virtual keys that sit on the extended part of a real keyboard (arrows, the navigation block, right-hand
/// modifiers, Win and Apps keys, numpad divide).
fn extended_vk(vk: u16) -> bool {
    matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5C | 0x5D | 0x6F | 0xA3 | 0xA5 | 0x90)
}

/// Send one VK chord (downs in order, ups reversed) as a single batched
/// `SendInput`. Caller must have verified the target is the foreground
/// window (SendInput is global input), like `send_text_paced`.
#[cfg(windows)]
pub(crate) fn send_chord_native_windows(vks: &[u16]) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC,
    };
    // The scan code and extended flag a real keyboard sends: without them browsers report an empty `event.code`
    // for arrows and similar keys, and web games ignore the press.
    let make_input = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16,
                dwFlags: (if up { KEYEVENTF_KEYUP } else { 0 }) | (if extended_vk(vk) { KEYEVENTF_EXTENDEDKEY } else { 0 }),
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    // Downs, a short hold, then ups in reverse: a press and release in the same instant is dropped by some games.
    let downs: Vec<INPUT> = vks.iter().map(|vk| make_input(*vk, false)).collect();
    let ups: Vec<INPUT> = vks.iter().rev().map(|vk| make_input(*vk, true)).collect();
    let send = |batch: &[INPUT]| unsafe { SendInput(batch.len() as u32, batch.as_ptr(), std::mem::size_of::<INPUT>() as i32) } as usize;
    let mut sent = send(&downs);
    if sent == downs.len() {
        std::thread::sleep(std::time::Duration::from_millis(30));
        sent += send(&ups);
    }
    let inputs_len = downs.len() + ups.len();
    if sent == inputs_len {
        Ok(())
    } else {
        // Compensating key-ups: a partial batch may have pressed a
        // modifier whose key-up never landed; releasing everything is a
        // harmless no-op for keys that were never pressed.
        if sent > 0 {
            let ups: Vec<INPUT> = vks.iter().rev().map(|vk| make_input(*vk, true)).collect();
            let _ = unsafe {
                SendInput(
                    ups.len() as u32,
                    ups.as_ptr(),
                    std::mem::size_of::<INPUT>() as i32,
                )
            };
        }
        Err("key chord was not fully sent".to_string())
    }
}

/// Whole virtual desktop in physical pixels (all monitors; origin may be
/// negative when a secondary monitor sits left/above the primary).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VirtualScreen {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

pub(crate) fn virtual_screen() -> Option<VirtualScreen> {
    let (x, y, width, height) = crate::platform::screen_capture::virtual_screen_rect();
    if width <= 0 || height <= 0 {
        return None;
    }
    Some(VirtualScreen {
        x,
        y,
        width: width as u32,
        height: height as u32,
    })
}

/// Screen fraction (0..=1 over the whole virtual desktop, as seen in a
/// full-desktop photo) to physical pixels (pure; clamps to the rect).
pub(crate) fn screen_fraction_to_pixel(fx: f64, fy: f64, vs: VirtualScreen) -> (i32, i32) {
    let clamp01 = |v: f64| v.clamp(0.0, 1.0);
    let px = vs.x + (clamp01(fx) * f64::from(vs.width.saturating_sub(1))).round() as i32;
    let py = vs.y + (clamp01(fy) * f64::from(vs.height.saturating_sub(1))).round() as i32;
    (px, py)
}

/// Physical pixels to SendInput absolute-normalized coordinates
/// (0..=65535 over the virtual desktop; pure, clamped).
/// Windows maps `MOUSEEVENTF_VIRTUALDESK` value `n` back to
/// `origin + floor(n * span / 65536)`, so aiming at the pixel centre avoids
/// landing 1 px left/up from truncation.
pub(crate) fn normalized_absolute(px: i32, py: i32, vs: VirtualScreen) -> (u32, u32) {
    let normalize = |p: i32, origin: i32, span: u32| -> u32 {
        if span <= 1 {
            return 0;
        }
        let relative = (p - origin).clamp(0, span as i32 - 1) as i64;
        let span = i64::from(span);
        (((2 * relative + 1) * 65536) / (2 * span)).clamp(0, 65535) as u32
    };
    (
        normalize(px, vs.x, vs.width),
        normalize(py, vs.y, vs.height),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MouseButton {
    Left,
    Right,
    Middle,
}

/// Move the real system cursor to normalized absolute coordinates, then
/// optionally click. Double-clicks send the second down/up pair as its
/// own batch after a short gap so targets observe a real interval. A
/// partial insert that landed a button-down gets best-effort
/// compensating button-ups.
#[cfg(windows)]
pub(crate) fn send_mouse_native_windows(
    nx: u32,
    ny: u32,
    button: Option<MouseButton>,
    double: bool,
) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
        MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
        MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT,
    };
    // Coordinates ride only on the MOVE event; button events carry 0,0.
    let make_mouse = |flags: u32| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: if flags & MOUSEEVENTF_MOVE != 0 {
                    nx as i32
                } else {
                    0
                },
                dy: if flags & MOUSEEVENTF_MOVE != 0 {
                    ny as i32
                } else {
                    0
                },
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: OWN_INPUT_MARK,
            },
        },
    };
    let (down, up) = match button {
        Some(MouseButton::Left) => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        Some(MouseButton::Right) => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        Some(MouseButton::Middle) => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        None => (0, 0),
    };
    // One event per batch, paced like a hand: the move, a short hover, the press, a hold, the release. A
    // zero-length click is ignored by some apps and games.
    let mut batches: Vec<Vec<INPUT>> = vec![vec![make_mouse(
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
    )]];
    if button.is_some() {
        batches.push(vec![make_mouse(down)]);
        batches.push(vec![make_mouse(up)]);
        if double {
            batches.push(vec![make_mouse(down)]);
            batches.push(vec![make_mouse(up)]);
        }
    }
    let send_batch = |batch: &[INPUT]| -> usize {
        unsafe {
            SendInput(
                batch.len() as u32,
                batch.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            ) as usize
        }
    };
    let mut down_inserted = false;
    for (index, batch) in batches.iter().enumerate() {
        if index > 0 {
            let gap = mouse_gap_ms(index, !PRESS_NOW.load(std::sync::atomic::Ordering::Acquire));
            if gap > 0 {
                std::thread::sleep(std::time::Duration::from_millis(gap));
            }
        }
        let sent = send_batch(batch);
        // Odd batches (1, 3) are the presses.
        if button.is_some() && index % 2 == 1 {
            down_inserted |= sent >= 1;
            *crate::lock_recovering(&LAST_PRESS) = Some(std::time::Instant::now());
        }
        if sent != batch.len() {
            if down_inserted {
                let ups = [make_mouse(up), make_mouse(up)];
                let _ = send_batch(&ups);
            }
            return Err("mouse input was not fully sent".to_string());
        }
    }
    Ok(())
}

// ponytail: one process-wide flag, fine while one acting lock runs one click at a time.
static PRESS_NOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static LAST_PRESS: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
/// True while Charlie holds a mouse button down (e.g. during a drag); lock-free for the input loop.
static MOUSE_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Runs a click with no hover before the press: a reaction to a screen watch must land at once.
pub(crate) fn without_hover<T>(click: impl FnOnce() -> T) -> T {
    PRESS_NOW.store(true, std::sync::atomic::Ordering::Release);
    let result = click();
    PRESS_NOW.store(false, std::sync::atomic::Ordering::Release);
    result
}

/// When the last mouse button press was sent.
pub(crate) fn last_press() -> Option<std::time::Instant> {
    *crate::lock_recovering(&LAST_PRESS)
}

/// True while Charlie holds a mouse button down during a drag.
pub(crate) fn mouse_held() -> bool {
    MOUSE_HELD.load(std::sync::atomic::Ordering::Acquire)
}

/// Pure: pause before mouse batch `index` (1 press, 2 release, 3 second press, 4 second release); a reaction
/// press (`hover` false) follows the move at once.
fn mouse_gap_ms(index: usize, hover: bool) -> u64 {
    match index {
        1 if !hover => 0,
        1 => 20,
        3 => 60,
        _ => 45,
    }
}

pub(crate) fn mouse_fraction_valid(fx: f64, fy: f64) -> bool {
    fx.is_finite() && fy.is_finite() && (0.0..=1.0).contains(&fx) && (0.0..=1.0).contains(&fy)
}

/// `dwExtraInfo` marker on the mouse input Charlie injects, so any hook can tell its own moves from the user's.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const OWN_INPUT_MARK: usize = 0x4348_4152;

/// Shortest comet flight, matching the overlay's flightDuration.
pub(crate) const TRAVEL_MIN_MS: u64 = 50;
/// Longest comet flight: Charlie's own cursor travel never outlasts it.
pub(crate) const TRAVEL_MAX_MS: u64 = 90;
/// Moves per travel: enough to follow the curve, few enough to stay inside the flight.
pub(crate) const TRAVEL_POINTS: usize = 6;

/// Pure: flight duration for a travel distance in pixels, matching the overlay comet's 50-90 ms.
pub(crate) fn travel_ms(distance: f64) -> u64 {
    (TRAVEL_MIN_MS as f64 + distance.max(0.0) * 0.04).clamp(TRAVEL_MIN_MS as f64, TRAVEL_MAX_MS as f64).round() as u64
}

/// The real cursor's ride with the comet: the points it passes and the whole flight time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Travel {
    pub points: Vec<(i32, i32)>,
    pub total_ms: u64,
}

impl Travel {
    /// When point `index` is due, in ms from the start: the comet spends its time evenly along the eased path.
    pub(crate) fn due_ms(&self, index: usize) -> u64 {
        if self.points.len() <= 1 {
            return 0;
        }
        (u128::from(self.total_ms) * index as u128 / (self.points.len() - 1) as u128) as u64
    }
}

/// Pure: the comet's lifted quadratic Bezier from `from` to `to` (midpoint lifted 20% of the distance,
/// eased in and out, exactly as the overlay flies it) sampled as real cursor moves inside the flight,
/// clamped inside `bounds` when provided so the path never leaves the virtual screen.
pub(crate) fn travel_plan(from: (i32, i32), to: (i32, i32), bounds: Option<VirtualScreen>) -> Travel {
    let distance = f64::from(to.0 - from.0).hypot(f64::from(to.1 - from.1));
    let control = (
        (f64::from(from.0) + f64::from(to.0)) / 2.0,
        (f64::from(from.1) + f64::from(to.1)) / 2.0 - distance * 0.2,
    );
    let steps = TRAVEL_POINTS - 1;
    let mut points = Vec::with_capacity(TRAVEL_POINTS);
    for index in 0..=steps {
        let eased = ease_in_out(index as f64 / steps as f64);
        let rest = 1.0 - eased;
        let x = (rest * rest * f64::from(from.0) + 2.0 * rest * eased * control.0 + eased * eased * f64::from(to.0)).round() as i32;
        let y = (rest * rest * f64::from(from.1) + 2.0 * rest * eased * control.1 + eased * eased * f64::from(to.1)).round() as i32;
        let point = match bounds {
            Some(vs) => (
                x.clamp(vs.x, vs.x.saturating_add(vs.width.saturating_sub(1) as i32)),
                y.clamp(vs.y, vs.y.saturating_add(vs.height.saturating_sub(1) as i32)),
            ),
            None => (x, y),
        };
        points.push(point);
    }
    Travel { points, total_ms: travel_ms(distance) }
}

/// Pure: smoothstep ease in and out, the overlay comet's flight easing.
fn ease_in_out(t: f64) -> f64 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn cursor_position() -> Option<(i32, i32)> {
    #[cfg(windows)]
    {
        windows_cursor_position()
    }
    #[cfg(not(windows))]
    {
        use crate::platform::traits::{backend, Clicking};
        Clicking::cursor_position(backend())
    }
}

/// A mouse event that moves and presses nothing: it only marks Charlie as the last app to send input.
#[cfg(windows)]
pub(crate) fn send_empty_input() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT};
    let event = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: 0, time: 0, dwExtraInfo: OWN_INPUT_MARK } },
    };
    unsafe { SendInput(1, &event, std::mem::size_of::<INPUT>() as i32) };
}

/// One marked move of Charlie's own cursor travel.
#[cfg(windows)]
fn send_travel_move(nx: u32, ny: u32) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT,
    };
    let event = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: nx as i32,
                dy: ny as i32,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: OWN_INPUT_MARK,
            },
        },
    };
    let sent = unsafe { SendInput(1, &event, std::mem::size_of::<INPUT>() as i32) };
    if sent == 1 { Ok(()) } else { Err("mouse move was not sent".to_string()) }
}

#[cfg(not(windows))]
fn send_travel_move(nx: u32, ny: u32) -> Result<(), String> {
    use crate::platform::traits::{backend, Clicking};
    Clicking::send_mouse(backend(), nx, ny, None, false)
}

/// Closer than this the cursor is already on the target.
const AT_TARGET: i32 = 4;

/// In Hands on mode, rides the real cursor along the comet's flight to a target pixel before the
/// press. Every move is Charlie's own input: marked in `dwExtraInfo` and recorded as placed, so the
/// mouse take-back ignores it and still stops on the user's own movement.
pub(crate) fn travel_cursor_to(px: i32, py: i32, stop: &dyn Fn() -> bool) -> Result<(), String> {
    let Some(from) = cursor_position() else { return Ok(()) };
    if (from.0 - px).abs() <= AT_TARGET && (from.1 - py).abs() <= AT_TARGET {
        return Ok(());
    }
    let Some(vs) = virtual_screen() else { return Ok(()) };
    let travel = travel_plan(from, (px, py), Some(vs));
    let started = std::time::Instant::now();
    // The first point is where the cursor already is; only the rest are real moves.
    for (index, point) in travel.points.iter().enumerate().skip(1) {
        if stop() {
            return Err("stopped".into());
        }
        // The user may have taken the pointer since Charlie's last move.
        super::take_back::check()?;
        let due = std::time::Duration::from_millis(travel.due_ms(index));
        let elapsed = started.elapsed();
        if due > elapsed {
            std::thread::sleep(due - elapsed);
        }
        let (nx, ny) = normalized_absolute(point.0, point.1, vs);
        super::take_back::landing(point.0, point.1);
        send_travel_move(nx, ny)?;
        let actual = cursor_position().unwrap_or(*point);
        super::take_back::settled(actual, *point);
        crate::fast_lane::note_programmatic_pointer(actual.0, actual.1);
    }
    Ok(())
}

fn pointer_button(button: MouseButton) -> crate::platform::traits::PointerButton {
    use crate::platform::traits::PointerButton;
    match button {
        MouseButton::Left => PointerButton::Left,
        MouseButton::Right => PointerButton::Right,
        MouseButton::Middle => PointerButton::Middle,
    }
}

/// One-syscall cursor read-back after a native mouse send.
fn cursor_at(px: i32, py: i32) -> bool {
    use crate::platform::traits::{backend, Clicking};
    Clicking::cursor_position(backend()).is_some_and(|(x, y)| (x - px).abs() <= 2 && (y - py).abs() <= 2)
}

#[cfg(windows)]
pub(crate) fn windows_cursor_position() -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut point = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut point) } != 0).then_some((point.x, point.y))
}

/// Every move Charlie makes is recorded, so only the user's own movement reads as taking the mouse back.
fn verified_mouse_send(result: Result<(), String>, px: i32, py: i32) -> Result<(), String> {
    match result {
        Ok(()) if cursor_at(px, py) => {
            super::take_back::placed(px, py);
            Ok(())
        }
        Ok(()) => Err("mouse move could not be verified".to_string()),
        Err(error) => Err(error),
    }
}

/// Move the real cursor to a virtual-desktop fraction (0..=1).
pub(crate) fn mouse_move_screen(fx: f64, fy: f64) -> Result<(), String> {
    if !mouse_fraction_valid(fx, fy) {
        return Err("mouse fractions must be finite numbers from 0 to 1".to_string());
    }
    let vs = virtual_screen().ok_or_else(|| "virtual screen metrics unavailable".to_string())?;
    let (px, py) = screen_fraction_to_pixel(fx, fy, vs);
    let (nx, ny) = normalized_absolute(px, py, vs);
    use crate::platform::traits::{backend, Clicking};
    verified_mouse_send(super::stages::timed(super::stages::Stage::Act, || Clicking::send_mouse(backend(), nx, ny, None, false)), px, py)
}

/// Click physical screen pixels with the real cursor, chosen button.
pub(crate) fn mouse_click_pixels_button(
    px: i32,
    py: i32,
    button: MouseButton,
    double: bool,
) -> Result<(), String> {
    let vs = virtual_screen().ok_or_else(|| "virtual screen metrics unavailable".to_string())?;
    let (nx, ny) = normalized_absolute(px, py, vs);
    super::take_back::check()?;
    use crate::platform::traits::{backend, Clicking};
    let sent = super::stages::timed(super::stages::Stage::Act, || {
        crate::platform::foreground::through_notch((px, py), || Clicking::send_mouse(backend(), nx, ny, Some(pointer_button(button)), double))
    });
    verified_mouse_send(sent, px, py)
}

/// Pure: canonical hotkey key names; Windows/Super/Meta/Cmd and Option/common short aliases map to canonical names.
fn normalize_hotkey_keys(keys: &[String]) -> Vec<String> {
    keys.iter()
        .map(|key| match key.trim().to_ascii_lowercase().replace(['_', ' '], "").as_str() {
            "meta" | "windows" | "#" | "super" | "cmd" | "command" | "start" => "win".to_owned(),
            "option" | "opt" => "alt".to_owned(),
            "esc" => "escape".to_owned(),
            "del" => "delete".to_owned(),
            "ins" => "insert".to_owned(),
            "pgup" => "pageup".to_owned(),
            "pgdn" | "pgdown" => "pagedown".to_owned(),
            "return" => "enter".to_owned(),
            other => other.to_owned(),
        })
        .collect()
}

/// Global shortcut keys to VK codes (pure): distinct modifiers then one key, or a single key (Win alone opens Start).
pub(crate) fn global_hotkey_vks(keys: &[String]) -> Result<Vec<u16>, String> {
    let names = normalize_hotkey_keys(keys);
    if names.is_empty() || names.len() > 4 {
        return Err("a shortcut has 1 to 4 keys".to_owned());
    }
    let is_win = |name: &String| name == "win";
    let has = |name: &str| names.iter().any(|n| n == name);
    if has("win") && (has("r") || has("x")) {
        return Err("Win+R and Win+X are blocked: run commands with system op command".to_owned());
    }
    if names.len() == 1 {
        return if is_win(&names[0]) {
            Ok(vec![0x5B])
        } else {
            key_vk(&names[0])
                .map(|vk| vec![vk])
                .ok_or_else(|| format!("unsupported key: {}", names[0]))
        };
    }
    chord_vks(&names).ok_or_else(|| {
        "use distinct ctrl, alt, shift or win modifiers followed by exactly one key".to_owned()
    })
}

/// Press a global shortcut into whatever window is in front, exactly like the owner pressing it.
pub(crate) fn send_global_hotkey(keys: &[String]) -> Result<(), String> {
    super::keys_sent();
    use crate::platform::traits::{backend, Clicking};
    let normalized = normalize_hotkey_keys(keys);
    let sent = super::stages::timed(super::stages::Stage::Act, || Clicking::send_chord(backend(), &normalized));
    super::keys_sent();
    sent
}

/// Modifier names held during a drag (pure): distinct ctrl, alt or shift.
pub(crate) fn drag_modifier_vks(hold: &[String]) -> Option<Vec<u16>> {
    let mut vks = Vec::with_capacity(hold.len());
    for name in hold {
        let vk = match name.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => 0x11,
            "alt" => 0x12,
            "shift" => 0x10,
            _ => return None,
        };
        if vks.contains(&vk) {
            return None;
        }
        vks.push(vk);
    }
    Some(vks)
}

const DRAG_STEPS: u32 = 20;

/// A key or mouse button currently held down by Charlie's input batch, so a stop can release everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeldControl {
    Key(u16),
    Mouse(MouseButton),
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct HeldInputs {
    controls: Vec<HeldControl>,
}

impl HeldInputs {
    pub(crate) fn press_key(&mut self, vk: u16) {
        if !self.controls.contains(&HeldControl::Key(vk)) {
            self.controls.push(HeldControl::Key(vk));
        }
    }

    pub(crate) fn press_mouse(&mut self, button: MouseButton) {
        if !self.controls.contains(&HeldControl::Mouse(button)) {
            self.controls.push(HeldControl::Mouse(button));
        }
    }

    /// Drains every held control in release order (last pressed first).
    pub(crate) fn release(&mut self) -> Vec<HeldControl> {
        let mut controls = std::mem::take(&mut self.controls);
        controls.reverse();
        controls
    }
}

/// How often a held input wait checks the stop flag: well inside the 100 ms stop-release budget.
pub(crate) const STOP_SLICE: std::time::Duration = std::time::Duration::from_millis(15);

/// Waits while inputs are held, waking in short slices. On stop it releases everything immediately and returns Err.
/// Injectable sleep and release callbacks keep the timing/stop contract testable without sending real input.
pub(crate) fn hold_with_stop(
    held: &mut HeldInputs,
    duration: std::time::Duration,
    stop: &dyn Fn() -> bool,
    mut sleep: impl FnMut(std::time::Duration),
    mut send_release: impl FnMut(&[HeldControl]) -> bool,
) -> Result<(), String> {
    let mut remaining = duration;
    loop {
        if stop() {
            let released = held.release();
            if !released.is_empty() {
                let _ = send_release(&released);
            }
            return Err("stopped".into());
        }
        if remaining.is_zero() {
            return Ok(());
        }
        let slice = remaining.min(STOP_SLICE);
        sleep(slice);
        remaining = remaining.saturating_sub(slice);
    }
}

/// Controls Charlie currently holds down across a slow batch; only these are released on stop.
static HELD_GLOBAL: std::sync::Mutex<HeldInputs> = std::sync::Mutex::new(HeldInputs { controls: Vec::new() });

/// Safety net for stop paths: releases only the modifiers and mouse buttons Charlie's input batches left down.
pub(crate) fn release_held_inputs() {
    MOUSE_HELD.store(false, std::sync::atomic::Ordering::Release);
    let controls = crate::lock_recovering(&HELD_GLOBAL).release();
    if controls.is_empty() {
        return;
    }
    use crate::platform::traits::{backend, Clicking};
    let controls: Vec<crate::platform::traits::HeldControl> = controls
        .into_iter()
        .map(|control| match control {
            HeldControl::Key(key) => crate::platform::traits::HeldControl::Key(key),
            HeldControl::Mouse(button) => crate::platform::traits::HeldControl::Button(pointer_button(button)),
        })
        .collect();
    Clicking::release_controls(backend(), &controls);
}

/// Runs `press` while ctrl, shift or alt is down, and lets go afterwards whatever happened.
pub(crate) fn holding(keys: &[String], press: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    struct LetGo;
    impl Drop for LetGo {
        fn drop(&mut self) {
            release_held_inputs();
        }
    }
    let vks = drag_modifier_vks(keys).ok_or("hold accepts distinct ctrl, alt or shift")?;
    if vks.is_empty() {
        return press();
    }
    let _let_go = LetGo;
    vks.iter().for_each(|vk| crate::lock_recovering(&HELD_GLOBAL).press_key(*vk));
    use crate::platform::traits::{backend, Clicking};
    Clicking::hold_keys(backend(), &vks)?;
    press()
}

#[cfg(windows)]
pub(crate) fn hold_keys_windows(vks: &[u16]) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT};
    let downs: Vec<INPUT> = vks
        .iter()
        .map(|vk| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: *vk, wScan: 0, dwFlags: 0, time: 0, dwExtraInfo: 0 } } })
        .collect();
    let sent = unsafe { SendInput(downs.len() as u32, downs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    if sent as usize == downs.len() { Ok(()) } else { Err("the key to hold was not sent".into()) }
}

#[cfg(windows)]
pub(crate) fn send_control_releases_windows(controls: &[HeldControl]) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTUP,
        MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTUP, MOUSEINPUT,
    };
    let key = |vk: u16| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: KEYEVENTF_KEYUP, time: 0, dwExtraInfo: 0 },
        },
    };
    let mouse = |flags: u32| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    };
    let mut inputs: Vec<INPUT> = controls
        .iter()
        .map(|control| match control {
            HeldControl::Key(vk) => key(*vk),
            HeldControl::Mouse(MouseButton::Right) => mouse(MOUSEEVENTF_RIGHTUP),
            HeldControl::Mouse(MouseButton::Middle) => mouse(MOUSEEVENTF_MIDDLEUP),
            HeldControl::Mouse(MouseButton::Left) => mouse(MOUSEEVENTF_LEFTUP),
        })
        .collect();
    if inputs.is_empty() {
        return;
    }
    unsafe {
        SendInput(inputs.len() as u32, inputs.as_mut_ptr(), std::mem::size_of::<INPUT>() as i32);
    }
}

/// Drag with the real cursor between two physical desktop pixels, checking `stop` in short slices and releasing held keys and buttons immediately.
pub(crate) fn mouse_drag_pixels_checked(
    start: (i32, i32),
    end: (i32, i32),
    button: MouseButton,
    hold: &[String],
    stop: &dyn Fn() -> bool,
) -> Result<(), String> {
    if button == MouseButton::Middle {
        return Err("drag uses the left or right button".to_string());
    }
    drag_modifier_vks(hold).ok_or("hold accepts distinct ctrl, alt or shift")?;
    let vs = virtual_screen().ok_or_else(|| "virtual screen metrics unavailable".to_string())?;
    let path: Vec<(u32, u32)> = (0..=DRAG_STEPS)
        .map(|i| {
            let t = f64::from(i) / f64::from(DRAG_STEPS);
            let px = start.0 + (f64::from(end.0 - start.0) * t).round() as i32;
            let py = start.1 + (f64::from(end.1 - start.1) * t).round() as i32;
            normalized_absolute(px, py, vs)
        })
        .collect();
    use crate::platform::traits::{backend, Clicking};
    verified_mouse_send(
        Clicking::send_drag(backend(), &path, pointer_button(button), hold, stop),
        end.0,
        end.1,
    )
}

#[cfg(windows)]
pub(crate) fn send_drag_native_windows(path: &[(u32, u32)], button: MouseButton, modifiers: &[u16], stop: &dyn Fn() -> bool) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
        MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
        MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT,
    };
    let mouse = |flags: u32, (nx, ny): (u32, u32)| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: nx as i32,
                dy: ny as i32,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: OWN_INPUT_MARK,
            },
        },
    };
    let key = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let send = |inputs: &[INPUT]| -> bool {
        let sent = unsafe {
            SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32)
        };
        sent as usize == inputs.len()
    };
    let (down, up) = match button {
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
    };
    let moving = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    let release_controls = |controls: &[HeldControl]| -> bool {
        MOUSE_HELD.store(false, std::sync::atomic::Ordering::Release);
        let _ = crate::lock_recovering(&HELD_GLOBAL).release();
        let mut ups = Vec::with_capacity(controls.len());
        for control in controls {
            match control {
                HeldControl::Key(vk) => ups.push(key(*vk, true)),
                HeldControl::Mouse(button) => {
                    let flag = match button {
                        MouseButton::Right => MOUSEEVENTF_RIGHTUP,
                        _ => MOUSEEVENTF_LEFTUP,
                    };
                    ups.push(mouse(flag, (0, 0)));
                }
            }
        }
        !ups.is_empty() && send(&ups)
    };
    let vs = virtual_screen();
    let to_px = |(nx, ny): (u32, u32)| -> Option<(i32, i32)> {
        vs.map(|vs| (
            vs.x + ((u64::from(nx) * u64::from(vs.width)) / 65536) as i32,
            vs.y + ((u64::from(ny) * u64::from(vs.height)) / 65536) as i32,
        ))
    };
    let (first, rest) = path.split_first().ok_or("drag path is empty")?;
    if let Some((px, py)) = to_px(*first) {
        super::take_back::landing(px, py);
    }
    let mut press: Vec<INPUT> = vec![mouse(moving, *first)];
    press.extend(modifiers.iter().map(|vk| key(*vk, false)));
    press.push(mouse(down, (0, 0)));
    if !send(&press) {
        let mut all = HeldInputs::default();
        all.press_mouse(button);
        for vk in modifiers {
            all.press_key(*vk);
        }
        let released = all.release();
        release_controls(&released);
        return Err("drag could not start".to_string());
    }
    if let Some(intended) = to_px(*first) {
        let actual = cursor_position().unwrap_or(intended);
        super::take_back::settled(actual, intended);
        crate::fast_lane::note_programmatic_pointer(actual.0, actual.1);
    }
    let mut held = HeldInputs::default();
    held.press_mouse(button);
    for vk in modifiers {
        held.press_key(*vk);
    }
    {
        let mut global = crate::lock_recovering(&HELD_GLOBAL);
        global.press_mouse(button);
        for vk in modifiers {
            global.press_key(*vk);
        }
    }
    MOUSE_HELD.store(true, std::sync::atomic::Ordering::Release);
    let release_held = |held: &mut HeldInputs| {
        let released = held.release();
        if !released.is_empty() {
            release_controls(&released);
        }
    };
    // Shell drag-and-drop needs time to start its drag loop, steady movement, and a hover over the drop target before release.
    if hold_with_stop(
        &mut held,
        std::time::Duration::from_millis(150),
        stop,
        std::thread::sleep,
        |controls| release_controls(controls),
    )
    .is_err()
    {
        return Err("stopped".to_string());
    }
    for point in rest {
        if stop() {
            release_held(&mut held);
            return Err("stopped".to_string());
        }
        if let Some((px, py)) = to_px(*point) {
            super::take_back::landing(px, py);
        }
        if !send(&[mouse(moving, *point)]) {
            release_held(&mut held);
            return Err("drag movement was not fully sent".to_string());
        }
        if let Some(intended) = to_px(*point) {
            let actual = cursor_position().unwrap_or(intended);
            super::take_back::settled(actual, intended);
            crate::fast_lane::note_programmatic_pointer(actual.0, actual.1);
        }
        if hold_with_stop(
            &mut held,
            std::time::Duration::from_millis(25),
            stop,
            std::thread::sleep,
            |controls| release_controls(controls),
        )
        .is_err()
        {
            return Err("stopped".to_string());
        }
    }
    if hold_with_stop(
        &mut held,
        std::time::Duration::from_millis(200),
        stop,
        std::thread::sleep,
        |controls| release_controls(controls),
    )
    .is_err()
    {
        return Err("stopped".to_string());
    }
    if let Some(last) = rest.last() {
        send(&[mouse(moving, *last)]);
    }
    if hold_with_stop(
        &mut held,
        std::time::Duration::from_millis(150),
        stop,
        std::thread::sleep,
        |controls| release_controls(controls),
    )
    .is_err()
    {
        return Err("stopped".to_string());
    }
    let mut finish = vec![mouse(up, (0, 0))];
    finish.extend(modifiers.iter().rev().map(|vk| key(*vk, true)));
    let _ = held.release();
    let sent_finish = send(&finish);
    MOUSE_HELD.store(false, std::sync::atomic::Ordering::Release);
    let _ = crate::lock_recovering(&HELD_GLOBAL).release();
    if !sent_finish {
        let mut all = HeldInputs::default();
        all.press_mouse(button);
        for vk in modifiers {
            all.press_key(*vk);
        }
        let released = all.release();
        release_controls(&released);
        return Err("drag release was not fully sent".to_string());
    }
    Ok(())
}

/// Process-wide executor for `windows_screen_act`, so element numbers resolve against the observed snapshot until its TTL.

#[cfg(test)]
mod tests {
    #[test]
    fn reaction_press_follows_the_move_at_once_other_clicks_hover() {
        assert_eq!(super::mouse_gap_ms(1, false), 0);
        assert_eq!(super::mouse_gap_ms(1, true), 20);
        assert_eq!(super::mouse_gap_ms(2, false), 45, "the press is still held before release");
    }

    #[test]
    fn travel_rides_the_comet_curve_within_the_flight_budget() {
        let travel = super::travel_plan((0, 100), (400, 100), None);
        assert_eq!(travel.points.len(), super::TRAVEL_POINTS, "a few moves, not a hundred");
        assert_eq!(travel.points.first(), Some(&(0, 100)), "starts where the cursor is");
        assert_eq!(travel.points.last(), Some(&(400, 100)), "ends exactly on the target");
        assert_eq!(travel.total_ms, super::travel_ms(400.0));
        assert_eq!(travel.due_ms(0), 0);
        assert_eq!(travel.due_ms(travel.points.len() - 1), travel.total_ms, "the last point lands on the flight time");
        assert!((1..travel.points.len()).all(|index| travel.due_ms(index - 1) <= travel.due_ms(index)), "time only moves forward");
        // Points ride the lifted Bezier: above the straight line, inside the 20% lift envelope.
        assert!(travel.points[2].1 < 100, "lifted above the line: {:?}", travel.points[2]);
        assert!(travel.points.iter().all(|point| (0..=400).contains(&point.0) && (20..=100).contains(&point.1)), "{:?}", travel.points);
        // Duration matches the overlay comet: 50 ms floor, 0.04 ms per px, 90 ms cap.
        assert_eq!(super::travel_ms(0.0), super::TRAVEL_MIN_MS);
        assert_eq!(super::travel_ms(1.0), super::TRAVEL_MIN_MS);
        assert_eq!(super::travel_ms(400.0), 66);
        assert_eq!(super::travel_ms(10_000.0), super::TRAVEL_MAX_MS);
        // A target under the cursor plans a still flight on one spot.
        let still = super::travel_plan((7, 9), (7, 9), None);
        assert!(still.points.iter().all(|point| *point == (7, 9)), "{still:?}");
    }

    #[test]
    fn travel_plan_clamps_lifted_arc_inside_virtual_screen() {
        let vs = super::VirtualScreen { x: 0, y: 0, width: 1920, height: 1080 };
        let unclamped = super::travel_plan((1400, 120), (500, 20), None);
        assert!(unclamped.points.iter().any(|p| p.1 < 0), "without bounds the lift passes above y=0: {:?}", unclamped.points);
        let clamped = super::travel_plan((1400, 120), (500, 20), Some(vs));
        assert!(
            clamped.points.iter().all(|&(x, y)| (0..1920).contains(&x) && (0..1080).contains(&y)),
            "every point stays on screen: {:?}",
            clamped.points
        );
        assert_eq!(clamped.points.first(), Some(&(1400, 120)));
        assert_eq!(clamped.points.last(), Some(&(500, 20)));
    }

    #[test]
    fn arrows_and_navigation_keys_are_extended_like_a_real_keyboard() {
        for vk in [0x25u16, 0x26, 0x27, 0x28, 0x2E, 0x24, 0x23] {
            assert!(super::extended_vk(vk), "{vk:#x}");
        }
        for vk in [0x41u16, 0x0D, 0x20, 0x11, 0x10] {
            assert!(!super::extended_vk(vk), "{vk:#x}");
        }
    }

    use super::*;

    fn lcg(state: &mut u64) -> u64 {
        *state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *state >> 11
    }

    #[test]
    fn key_for_scan_takes_plain_and_shift_keys_only() {
        assert_eq!(key_for_scan(0x0041), Some((0x41, false)));
        assert_eq!(key_for_scan(0x0141), Some((0x41, true)));
        assert_eq!(key_for_scan(0x0641), None);
        assert_eq!(key_for_scan(-1), None);
    }

    #[test]
    fn global_hotkeys_map_shortcuts_and_block_run_boxes() {
        let keys = |list: &[&str]| list.iter().map(|k| (*k).to_owned()).collect::<Vec<_>>();
        assert_eq!(global_hotkey_vks(&keys(&["win", "d"])), Ok(vec![0x5B, 0x44]));
        assert_eq!(global_hotkey_vks(&keys(&["alt", "tab"])), Ok(vec![0x12, 0x09]));
        assert_eq!(global_hotkey_vks(&keys(&["meta", "shift", "s"])), Ok(vec![0x5B, 0x10, 0x53]));
        assert_eq!(global_hotkey_vks(&keys(&["ctrl", "shift", "escape"])), Ok(vec![0x11, 0x10, 0x1B]));
        assert_eq!(global_hotkey_vks(&keys(&["win"])), Ok(vec![0x5B]));
        assert_eq!(global_hotkey_vks(&keys(&["printscreen"])), Ok(vec![0x2C]));
        assert_eq!(global_hotkey_vks(&keys(&["alt", "f4"])), Ok(vec![0x12, 0x73]));
        for blocked in [&["win", "r"][..], &["win", "x"], &["Windows", "R"], &["win", "shift", "r"]] {
            assert!(global_hotkey_vks(&keys(blocked)).unwrap_err().contains("blocked"), "{blocked:?}");
        }
        for bad in [&[][..], &["ctrl"], &["d", "win"], &["ctrl", "ctrl", "c"], &["win", "f13"], &["a", "b", "c", "d", "e"]] {
            assert!(global_hotkey_vks(&keys(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn win_aliases_are_normalized_like_win() {
        let keys = |list: &[&str]| list.iter().map(|k| (*k).to_owned()).collect::<Vec<_>>();
        let expected = global_hotkey_vks(&keys(&["win", "d"]));
        assert_eq!(global_hotkey_vks(&keys(&["#", "d"])), expected);
        for alias in ["super", "cmd", "command", "start", "meta", "windows", "SUPER"] {
            assert_eq!(global_hotkey_vks(&keys(&[alias, "d"])), expected, "{alias}");
        }
    }

    #[test]
    fn drag_modifiers_are_distinct_ctrl_alt_shift() {
        let names = |list: &[&str]| list.iter().map(|k| (*k).to_owned()).collect::<Vec<_>>();
        assert_eq!(drag_modifier_vks(&names(&[])), Some(vec![]));
        assert_eq!(drag_modifier_vks(&names(&["Shift", "ctrl"])), Some(vec![0x10, 0x11]));
        assert_eq!(drag_modifier_vks(&names(&["win"])), None);
        assert_eq!(drag_modifier_vks(&names(&["alt", "alt"])), None);
    }

    #[test]
    fn key_aliases_map_to_expected_virtual_keys() {
        let owned = |keys: &[&str]| keys.iter().map(|k| (*k).to_string()).collect::<Vec<_>>();
        assert_eq!(global_hotkey_vks(&owned(&["esc"])), Ok(vec![0x1B]));
        assert_eq!(global_hotkey_vks(&owned(&["escape"])), Ok(vec![0x1B]));
        assert_eq!(global_hotkey_vks(&owned(&["return"])), Ok(vec![0x0D]));
        assert_eq!(global_hotkey_vks(&owned(&["del"])), Ok(vec![0x2E]));
        assert_eq!(global_hotkey_vks(&owned(&["ins"])), Ok(vec![0x2D]));
        assert_eq!(global_hotkey_vks(&owned(&["pgup"])), Ok(vec![0x21]));
        for name in ["pgdn", "pgdown", "page_down", "Page Down"] {
            assert_eq!(global_hotkey_vks(&owned(&[name])), Ok(vec![0x22]), "{name}");
        }
        assert_eq!(global_hotkey_vks(&owned(&["win"])), Ok(vec![0x5B]));
        assert_eq!(global_hotkey_vks(&owned(&["cmd"])), Ok(vec![0x5B]));
        assert_eq!(global_hotkey_vks(&owned(&["cmd", "c"])), Ok(vec![0x5B, 0x43]));
        assert_eq!(global_hotkey_vks(&owned(&["option", "arrowup"])), Ok(vec![0x12, 0x26]));
        assert_eq!(global_hotkey_vks(&owned(&["arrowdown"])), Ok(vec![0x28]));
        assert_eq!(global_hotkey_vks(&owned(&["arrowleft"])), Ok(vec![0x25]));
        assert_eq!(global_hotkey_vks(&owned(&["arrowright"])), Ok(vec![0x27]));
    }

    #[test]
    fn chord_vks_maps_modifiers_and_keys() {
        let owned = |keys: &[&str]| keys.iter().map(|k| (*k).to_string()).collect::<Vec<_>>();
        assert_eq!(chord_vks(&owned(&["ctrl", "v"])), Some(vec![0x11, 0x56]));
        assert_eq!(
            chord_vks(&owned(&["ctrl", "shift", "t"])),
            Some(vec![0x11, 0x10, 0x54])
        );
        assert_eq!(
            chord_vks(&owned(&["alt", "arrowleft"])),
            Some(vec![0x12, 0x25])
        );
        assert_eq!(
            chord_vks(&owned(&["control", "enter"])),
            Some(vec![0x11, 0x0D])
        );
        assert_eq!(chord_vks(&owned(&["ctrl", "5"])), Some(vec![0x11, 0x35]));
        // No modifier, duplicate modifier, two non-modifiers, unknown key:
        // all fall back to the driver path.
        assert_eq!(chord_vks(&owned(&["v"])), None);
        assert_eq!(chord_vks(&owned(&["ctrl", "ctrl", "v"])), None);
        assert_eq!(chord_vks(&owned(&["ctrl", "v", "c"])), None);
        assert_eq!(chord_vks(&owned(&["ctrl", "hyper"])), None);
        assert_eq!(chord_vks(&owned(&["ctrl"])), None);
        assert_eq!(chord_vks(&[]), None);
    }

    #[test]
    fn mouse_fraction_conversion_covers_virtual_desktop() {
        // Dual-monitor virtual desktop with a negative origin.
        let vs = VirtualScreen {
            x: -1920,
            y: 0,
            width: 3840,
            height: 1080,
        };
        assert_eq!(screen_fraction_to_pixel(0.0, 0.0, vs), (-1920, 0));
        assert_eq!(screen_fraction_to_pixel(1.0, 1.0, vs), (1919, 1079));
        assert_eq!(screen_fraction_to_pixel(0.5, 0.5, vs), (0, 540));
        // Out-of-range clamps to the rect edges.
        assert_eq!(screen_fraction_to_pixel(2.0, -1.0, vs), (1919, 0));
        let centre_n = |rel: i64, span: u32| -> u32 {
            (((2 * rel + 1) * 65536) / (2 * i64::from(span))).clamp(0, 65535) as u32
        };
        assert_eq!(normalized_absolute(-1920, 0, vs), (centre_n(0, vs.width), centre_n(0, vs.height)));
        let max_x = centre_n(i64::from(vs.width) - 1, vs.width);
        let max_y = centre_n(i64::from(vs.height) - 1, vs.height);
        assert_eq!(normalized_absolute(1919, 1079, vs), (max_x, max_y));
        assert_eq!(normalized_absolute(0, 540, vs).0, 32776);
        assert_eq!(normalized_absolute(99999, -50, vs), (max_x, centre_n(0, vs.height)));
        assert!(mouse_fraction_valid(0.0, 1.0));
        assert!(!mouse_fraction_valid(1.5, 0.0));
        assert!(!mouse_fraction_valid(f64::NAN, 0.0));
    }

    #[test]
    fn normalized_absolute_round_trips_every_pixel_under_windows_inverse() {
        for span in [1366u32, 1920, 2560, 3840, 5120] {
            let origin = -(span as i32 / 2);
            let vs = VirtualScreen {
                x: origin,
                y: origin,
                width: span,
                height: span,
            };
            for relative in 0..span {
                let px = origin + relative as i32;
                let (nx, ny) = normalized_absolute(px, px, vs);
                assert!(nx <= 65535 && ny <= 65535, "span {span} relative {relative}: ({nx},{ny})");
                let recovered_x = ((u64::from(nx) * u64::from(span)) / 65536) as u32;
                let recovered_y = ((u64::from(ny) * u64::from(span)) / 65536) as u32;
                assert_eq!(recovered_x, relative, "x mismatch at span {span} relative {relative} (n={nx})");
                assert_eq!(recovered_y, relative, "y mismatch at span {span} relative {relative} (n={ny})");
            }
        }
    }

    #[test]
    fn screen_fraction_and_normalized_sweeps_stay_in_range() {
        let screens = [
            VirtualScreen {
                x: -1920,
                y: 0,
                width: 3840,
                height: 1080,
            },
            VirtualScreen {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            VirtualScreen {
                x: 100,
                y: -50,
                width: 7,
                height: 3,
            },
        ];
        let mut state = 0x1234_5678_9abc_def0u64;
        for _ in 0..2000 {
            let fx = (lcg(&mut state) % 1001) as f64 / 1000.0;
            let fy = (lcg(&mut state) % 1001) as f64 / 1000.0;
            for vs in screens {
                let (px, py) = screen_fraction_to_pixel(fx, fy, vs);
                assert!(
                    px >= vs.x && px <= vs.x + (vs.width.saturating_sub(1) as i32),
                    "px {px} inside {:?} at ({fx},{fy})",
                    (vs.x, vs.width)
                );
                assert!(
                    py >= vs.y && py <= vs.y + (vs.height.saturating_sub(1) as i32),
                    "py {py} inside {:?} at ({fx},{fy})",
                    (vs.y, vs.height)
                );
                let (nx, ny) = normalized_absolute(px, py, vs);
                assert!(nx <= 65535 && ny <= 65535, "normalized range: ({nx},{ny})");
            }
        }
        // Corner round-trip: last pixel maps back to the last pixel under the Windows inverse.
        let vs = screens[0];
        let (px, py) = screen_fraction_to_pixel(1.0, 1.0, vs);
        let (nx, ny) = normalized_absolute(px, py, vs);
        assert_eq!(vs.x + ((u64::from(nx) * u64::from(vs.width)) / 65536) as i32, px);
        assert_eq!(vs.y + ((u64::from(ny) * u64::from(vs.height)) / 65536) as i32, py);
    }

    #[test]
    fn chord_vks_invariants_over_generated_chords() {
        let modifiers = ["ctrl", "shift", "alt", "win"];
        let mut state = 0x0bad_5eed_dead_beefu64;
        for _ in 0..500 {
            // Random modifier subset, sometimes with alias/duplicates.
            let mut keys: Vec<String> = Vec::new();
            for m in modifiers {
                if lcg(&mut state) % 2 == 0 {
                    keys.push(m.to_string());
                }
            }
            if keys.is_empty() {
                continue;
            }
            let base = keys.clone();
            keys.push("v".to_string());
            let mapped = chord_vks(&keys);
            let vks = mapped.expect("distinct modifiers + key must map");
            assert_eq!(vks.len(), keys.len());
            let mods = &vks[..vks.len() - 1];
            let distinct: std::collections::HashSet<u16> = mods.iter().copied().collect();
            assert_eq!(distinct.len(), mods.len(), "modifiers distinct: {keys:?}");
            assert!(
                mods.iter().all(|vk| [0x11, 0x10, 0x12, 0x5B].contains(vk)),
                "modifier prefix domain: {keys:?} -> {vks:?}"
            );
            assert_eq!(*vks.last().unwrap(), 0x56, "last key is V");
            // Alias duplicate (ctrl/control) and exact duplicate reject.
            let mut aliased = vec!["ctrl".to_string(), "control".to_string(), "v".to_string()];
            if base.contains(&"ctrl".to_string()) {
                aliased.clear();
                aliased.extend(base.iter().cloned());
                aliased.push("ctrl".to_string());
                aliased.push("v".to_string());
            }
            assert_eq!(chord_vks(&aliased), None, "duplicate modifier: {aliased:?}");
        }
        // Structural rejections.
        assert_eq!(chord_vks(&[]), None);
        assert_eq!(
            chord_vks(&["v".to_string()]),
            None,
            "bare key is not a chord"
        );
        assert_eq!(
            chord_vks(&["ctrl".to_string(), "shift".to_string()]),
            None,
            "modifier as final key rejects"
        );
        assert_eq!(
            chord_vks(&["v".to_string(), "ctrl".to_string()]),
            None,
            "key-first order rejects"
        );
        assert_eq!(
            chord_vks(&["ctrl".to_string(), "banana".to_string()]),
            None,
            "unknown multi-char key rejects"
        );
        // Letter/digit VK sweep: case-insensitive single chars.
        for c in 'a'..='z' {
            assert_eq!(key_vk(&c.to_string()), Some(c.to_ascii_uppercase() as u16));
            assert_eq!(
                key_vk(&c.to_ascii_uppercase().to_string()),
                Some(c.to_ascii_uppercase() as u16)
            );
        }
        for d in '0'..='9' {
            assert_eq!(key_vk(&d.to_string()), Some(d as u16));
        }
        assert_eq!(key_vk("é"), None, "non-ASCII single char rejects");
        assert_eq!(key_vk("/"), Some(0xBF), "YouTube's search shortcut");
        assert_eq!(key_vk("!"), None);
        assert_eq!(key_vk(""), None);
        assert_eq!(modifier_vk("CTRL"), modifier_vk("ctrl"));
        assert_eq!(modifier_vk("Windows"), Some(0x5B));
    }

    #[test]
    fn stop_releases_keys_within_100ms() {
        let started = std::time::Instant::now();
        let stop_at = started + std::time::Duration::from_millis(15);
        let stop = || std::time::Instant::now() >= stop_at;
        let mut held = HeldInputs::default();
        held.press_mouse(MouseButton::Left);
        held.press_key(0x11);
        held.press_key(0x10);
        let mut released: Vec<HeldControl> = Vec::new();
        let mut sends = 0usize;
        let outcome = hold_with_stop(
            &mut held,
            std::time::Duration::from_secs(5),
            &stop,
            |slice| std::thread::sleep(slice),
            |controls| {
                sends += 1;
                released.extend_from_slice(controls);
                true
            },
        );
        let elapsed = started.elapsed();
        assert_eq!(outcome, Err("stopped".into()));
        assert!(elapsed < std::time::Duration::from_millis(100), "stop took {elapsed:?}");
        assert_eq!(sends, 1, "all held controls release in one batch");
        assert!(held.controls.is_empty(), "no control stays held after stop");
        for control in [
            HeldControl::Mouse(MouseButton::Left),
            HeldControl::Key(0x11),
            HeldControl::Key(0x10),
        ] {
            assert!(released.contains(&control), "missing release of {control:?}: {released:?}");
        }
        let mut unstopped = HeldInputs::default();
        unstopped.press_key(0x41);
        let mut completed_release = false;
        let done = hold_with_stop(
            &mut unstopped,
            std::time::Duration::from_millis(1),
            &|| false,
            |_| {},
            |_| {
                completed_release = true;
                true
            },
        );
        assert_eq!(done, Ok(()));
        assert!(!completed_release, "a completed hold releases in its own finish path");
    }
}

//! Linux input: XTest through `x11rb` on X11. Wayland input needs a
//! RemoteDesktop portal/EIS session and reports a clear unavailable error.

use std::time::Duration;

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    ConnectionExt as _, Window, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, KEY_PRESS_EVENT,
    KEY_RELEASE_EVENT, MOTION_NOTIFY_EVENT,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::platform::linux::is_wayland;
use crate::platform::traits::{HeldControl, PointerButton};

const WAYLAND_INPUT_UNAVAILABLE: &str =
    "Wayland pointer and keyboard input is not available without a RemoteDesktop portal/EIS session";

struct X11Input {
    connection: RustConnection,
    root: Window,
    width: u16,
    height: u16,
    min_keycode: u8,
    keysyms_per_keycode: usize,
    keysyms: Vec<u32>,
}

impl X11Input {
    fn connect() -> Result<Self, String> {
        let (connection, screen) = x11rb::connect(None)
            .map_err(|error| format!("X11 display unavailable: {error}"))?;
        let setup = connection.setup();
        let screen = setup
            .roots
            .get(screen)
            .ok_or_else(|| "X11 screen unavailable".to_string())?;
        let count = setup
            .max_keycode
            .saturating_sub(setup.min_keycode)
            .saturating_add(1);
        let reply = connection
            .get_keyboard_mapping(setup.min_keycode, count)
            .map_err(|error| format!("X11 keyboard mapping failed: {error}"))?
            .reply()
            .map_err(|error| format!("X11 keyboard mapping failed: {error}"))?;
        Ok(Self {
            root: screen.root,
            width: screen.width_in_pixels,
            height: screen.height_in_pixels,
            min_keycode: setup.min_keycode,
            keysyms_per_keycode: reply.keysyms_per_keycode.max(1) as usize,
            keysyms: reply.keysyms,
            connection,
        })
    }

    fn sync(&self) -> Result<(), String> {
        self.connection
            .sync()
            .map_err(|error| format!("X11 input failed: {error}"))
    }

    fn keycode_for(&self, keysym: u32) -> Option<(u8, bool)> {
        for keycode in self.min_keycode..=255 {
            let base = usize::from(keycode - self.min_keycode) * self.keysyms_per_keycode;
            let slot = self
                .keysyms
                .get(base..base + self.keysyms_per_keycode)?;
            if let Some(position) = slot.iter().position(|candidate| *candidate == keysym) {
                if position <= 1 {
                    return Some((keycode, position == 1));
                }
            }
        }
        None
    }

    fn fake_key(&self, keycode: u8, press: bool) -> Result<(), String> {
        let kind = if press {
            KEY_PRESS_EVENT
        } else {
            KEY_RELEASE_EVENT
        };
        self.connection
            .xtest_fake_input(kind, keycode, x11rb::CURRENT_TIME, self.root, 0, 0, 0)
            .map_err(|error| format!("XTest key failed: {error}"))?;
        Ok(())
    }

    fn tap_key(&self, keycode: u8, shift: bool) -> Result<(), String> {
        let shift_code = if shift {
            self.keycode_for(0xffe1).map(|(code, _)| code)
        } else {
            None
        };
        if let Some(shift_code) = shift_code {
            if let Err(error) = self.fake_key(shift_code, true) {
                let _ = self.sync();
                return Err(error);
            }
        }
        let pressed = self.fake_key(keycode, true);
        let released = if pressed.is_ok() {
            self.fake_key(keycode, false)
        } else {
            Ok(())
        };
        if pressed.is_err() || released.is_err() {
            let _ = self.fake_key(keycode, false);
        }
        if let Some(shift_code) = shift_code {
            let _ = self.fake_key(shift_code, false);
        }
        let key_result = match (pressed, released) {
            (Err(error), _) => Err(error),
            (Ok(()), Err(error)) => Err(error),
            (Ok(()), Ok(())) => Ok(()),
        };
        let synced = self.sync();
        match (key_result, synced) {
            (Err(error), _) => Err(error),
            (Ok(()), Err(error)) => Err(error),
            (Ok(()), Ok(())) => Ok(()),
        }
    }

    fn move_to_normalized(&self, nx: u32, ny: u32) -> Result<(i16, i16), String> {
        let width = i32::from(self.width.max(1));
        let height = i32::from(self.height.max(1));
        let x = ((i64::from(nx) * i64::from(width - 1)) / 65535) as i16;
        let y = ((i64::from(ny) * i64::from(height - 1)) / 65535) as i16;
        self.connection
            .xtest_fake_input(
                MOTION_NOTIFY_EVENT,
                0,
                x11rb::CURRENT_TIME,
                self.root,
                x,
                y,
                0,
            )
            .map_err(|error| format!("XTest motion failed: {error}"))?;
        Ok((x, y))
    }

    fn button_code(button: PointerButton) -> u8 {
        match button {
            PointerButton::Left => 1,
            PointerButton::Right => 3,
            PointerButton::Middle => 2,
        }
    }

    fn fake_button(&self, button: PointerButton, press: bool) -> Result<(), String> {
        let kind = if press {
            BUTTON_PRESS_EVENT
        } else {
            BUTTON_RELEASE_EVENT
        };
        self.connection
            .xtest_fake_input(
                kind,
                Self::button_code(button),
                x11rb::CURRENT_TIME,
                self.root,
                0,
                0,
                0,
            )
            .map_err(|error| format!("XTest button failed: {error}"))?;
        Ok(())
    }
}

fn require_x11() -> Result<(), String> {
    if is_wayland() {
        Err(WAYLAND_INPUT_UNAVAILABLE.to_string())
    } else {
        Ok(())
    }
}

pub(crate) fn cursor_position() -> Option<(i32, i32)> {
    if is_wayland() {
        return None;
    }
    let input = X11Input::connect().ok()?;
    let reply = input
        .connection
        .query_pointer(input.root)
        .ok()?
        .reply()
        .ok()?;
    Some((i32::from(reply.root_x), i32::from(reply.root_y)))
}

pub(crate) fn send_mouse(
    nx: u32,
    ny: u32,
    button: Option<PointerButton>,
    double: bool,
) -> Result<(), String> {
    require_x11()?;
    let input = X11Input::connect()?;
    input.move_to_normalized(nx, ny)?;
    if let Some(button) = button {
        input.fake_button(button, true)?;
        if let Err(error) = input.fake_button(button, false) {
            let _ = input.fake_button(button, false);
            let _ = input.sync();
            return Err(error);
        }
        if double {
            std::thread::sleep(Duration::from_millis(40));
            if let Err(error) = input.fake_button(button, true) {
                let _ = input.sync();
                return Err(error);
            }
            if let Err(error) = input.fake_button(button, false) {
                let _ = input.fake_button(button, false);
                let _ = input.sync();
                return Err(error);
            }
        }
    }
    input.sync()
}

fn modifier_keysym(name: &str) -> Option<u32> {
    match name.trim().to_ascii_lowercase().as_str() {
        "ctrl" | "control" => Some(0xffe3),
        "shift" => Some(0xffe1),
        "alt" => Some(0xffe9),
        "win" | "windows" | "meta" => Some(0xffeb),
        _ => None,
    }
}

fn key_keysym(name: &str) -> Option<u32> {
    let lowered = name.trim().to_ascii_lowercase();
    let named = match lowered.as_str() {
        "enter" | "return" => 0xff0d,
        "escape" => 0xff1b,
        "tab" => 0xff09,
        "space" => 0x20,
        "backspace" => 0xff08,
        "delete" => 0xffff,
        "home" => 0xff50,
        "end" => 0xff57,
        "pageup" => 0xff55,
        "pagedown" => 0xff56,
        "arrowup" | "up" => 0xff52,
        "arrowdown" | "down" => 0xff54,
        "arrowleft" | "left" => 0xff51,
        "arrowright" | "right" => 0xff53,
        "printscreen" => 0xff61,
        _ => {
            if let Some(number) = lowered.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
                if (1..=12).contains(&number) && lowered == format!("f{number}") {
                    return Some(0xffbe + (number - 1));
                }
            }
            let mut chars = lowered.chars();
            return match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_alphanumeric() => Some(c as u32),
                (Some(c), None) => match c {
                    ';' => Some(0x3b),
                    '=' => Some(0x3d),
                    ',' => Some(0x2c),
                    '-' => Some(0x2d),
                    '.' => Some(0x2e),
                    '/' => Some(0x2f),
                    '`' => Some(0x60),
                    '[' => Some(0x5b),
                    '\\' => Some(0x5c),
                    ']' => Some(0x5d),
                    '\'' => Some(0x27),
                    _ => None,
                },
                _ => None,
            };
        }
    };
    Some(named)
}

pub(crate) fn send_chord(keys: &[String]) -> Result<(), String> {
    crate::act::input::global_hotkey_vks(keys)?;
    require_x11()?;
    if keys.is_empty() {
        return Err("key chord input unavailable".to_string());
    }
    let input = X11Input::connect()?;
    let mut resolved: Vec<(u8, bool)> = Vec::with_capacity(keys.len());
    let modifiers = &keys[..keys.len() - 1];
    for modifier in modifiers {
        let keysym = modifier_keysym(modifier)
            .ok_or_else(|| "key chord needs distinct ctrl, alt, shift or win modifiers".to_string())?;
        let code = input
            .keycode_for(keysym)
            .map(|(code, _)| code)
            .ok_or_else(|| format!("keyboard layout has no key for {modifier}"))?;
        if resolved.iter().any(|(existing, _)| *existing == code) {
            return Err("key chord has duplicate modifiers".to_string());
        }
        resolved.push((code, false));
    }
    let final_key = keys
        .last()
        .and_then(|name| key_keysym(name))
        .ok_or_else(|| format!("unsupported key: {}", keys.last().cloned().unwrap_or_default()))?;
    let (code, shift) = input
        .keycode_for(final_key)
        .ok_or_else(|| format!("keyboard layout has no key for {}", keys.last().cloned().unwrap_or_default()))?;
    resolved.push((code, shift));
    let shift_code = if shift {
        input.keycode_for(0xffe1).map(|(code, _)| code)
    } else {
        None
    };
    let mut pressed: Vec<u8> = Vec::new();
    if let Some(shift_code) = shift_code {
        if let Err(error) = input.fake_key(shift_code, true) {
            let _ = input.sync();
            return Err(error);
        }
        pressed.push(shift_code);
    }
    for (keycode, _) in &resolved {
        if let Err(error) = input.fake_key(*keycode, true) {
            for held in pressed.iter().rev() {
                let _ = input.fake_key(*held, false);
            }
            let _ = input.sync();
            return Err(error);
        }
        pressed.push(*keycode);
    }
    let mut release_error = None;
    for held in pressed.iter().rev() {
        if let Err(error) = input.fake_key(*held, false) {
            release_error.get_or_insert(error);
        }
    }
    let synced = input.sync();
    match (release_error, synced) {
        (Some(error), _) => Err(error),
        (None, Err(error)) => Err(error),
        (None, Ok(())) => Ok(()),
    }
}

fn keysym_for_char(c: char) -> Option<u32> {
    match c {
        '\n' => Some(0xff0d),
        '\t' => Some(0xff09),
        ' ' => Some(0x20),
        c if c.is_ascii() => Some(c as u32),
        c => Some(0x0100_0000 | c as u32),
    }
}

pub(crate) fn send_text(
    text: &str,
    pace: Duration,
    _real_keys: bool,
    stop: &dyn Fn() -> bool,
) -> Result<usize, usize> {
    if require_x11().is_err() {
        return Err(0);
    }
    let input = match X11Input::connect() {
        Ok(input) => input,
        Err(_) => return Err(0),
    };
    let mut typed = 0usize;
    for (index, character) in text.chars().filter(|c| *c != '\r').enumerate() {
        if index > 0 {
            std::thread::sleep(pace);
        }
        if stop() {
            return Err(typed);
        }
        let Some(keysym) = keysym_for_char(character) else {
            return Err(typed);
        };
        let Some((keycode, shift)) = input.keycode_for(keysym) else {
            return Err(typed);
        };
        if input.tap_key(keycode, shift).is_err() {
            return Err(typed);
        }
        typed += character.len_utf16();
    }
    Ok(typed)
}

fn release_x11_controls(
    input: &X11Input,
    keys: &[u8],
    button: Option<PointerButton>,
) -> Result<(), String> {
    let mut first_error = None;
    if let Some(button) = button {
        if let Err(error) = input.fake_button(button, false) {
            first_error = Some(error);
        }
    }
    for keycode in keys.iter().rev() {
        if let Err(error) = input.fake_key(*keycode, false) {
            first_error.get_or_insert(error);
        }
    }
    let synced = input.sync();
    match (first_error, synced) {
        (Some(error), _) => Err(error),
        (None, Err(error)) => Err(error),
        (None, Ok(())) => Ok(()),
    }
}

fn best_effort_release(input: &X11Input, keys: &[u8], button: Option<PointerButton>) {
    let _ = release_x11_controls(input, keys, button);
}

fn vk_keysym(vk: u16) -> Option<u32> {
    match vk {
        0x10 | 0xA0 | 0xA1 => Some(0xffe1),
        0x11 | 0xA2 | 0xA3 => Some(0xffe3),
        0x12 | 0xA4 | 0xA5 => Some(0xffe9),
        0x5B | 0x5C => Some(0xffeb),
        0x30..=0x39 => Some(u32::from(vk)),
        0x41..=0x5A => Some(u32::from(vk) + 32),
        0x70..=0x7B => Some(0xffbe + u32::from(vk - 0x70)),
        _ => None,
    }
}

pub(crate) fn send_drag(
    path: &[(u32, u32)],
    button: PointerButton,
    hold: &[String],
    stop: &dyn Fn() -> bool,
) -> Result<(), String> {
    crate::act::input::drag_modifier_vks(hold)
        .ok_or("hold accepts distinct ctrl, alt or shift")?;
    require_x11()?;
    let input = X11Input::connect()?;
    let mut pressed_keys: Vec<u8> = Vec::new();
    for modifier in hold {
        let Some(keysym) = modifier_keysym(modifier) else {
            best_effort_release(&input, &pressed_keys, None);
            return Err("hold accepts distinct ctrl, alt or shift".to_string());
        };
        let Some((code, _)) = input.keycode_for(keysym) else {
            best_effort_release(&input, &pressed_keys, None);
            return Err(format!("keyboard layout has no key for {modifier}"));
        };
        if let Err(error) = input.fake_key(code, true) {
            best_effort_release(&input, &pressed_keys, None);
            return Err(error);
        }
        pressed_keys.push(code);
    }
    let Some((first, rest)) = path.split_first() else {
        best_effort_release(&input, &pressed_keys, None);
        return Err("drag path is empty".to_string());
    };
    if let Err(error) = input.move_to_normalized(first.0, first.1) {
        best_effort_release(&input, &pressed_keys, None);
        return Err(error);
    }
    if let Err(error) = input.fake_button(button, true) {
        best_effort_release(&input, &pressed_keys, None);
        return Err(error);
    }
    for point in rest {
        if stop() {
            best_effort_release(&input, &pressed_keys, Some(button));
            return Err("stopped".to_string());
        }
        if let Err(error) = input.move_to_normalized(point.0, point.1) {
            best_effort_release(&input, &pressed_keys, Some(button));
            return Err(error);
        }
        if let Err(error) = input.sync() {
            best_effort_release(&input, &pressed_keys, Some(button));
            return Err(error);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    if stop() {
        best_effort_release(&input, &pressed_keys, Some(button));
        return Err("stopped".to_string());
    }
    release_x11_controls(&input, &pressed_keys, Some(button))
}

pub(crate) fn release_controls(controls: &[HeldControl]) {
    if is_wayland() || controls.is_empty() {
        return;
    }
    let Ok(input) = X11Input::connect() else { return };
    for control in controls {
        match control {
            HeldControl::Button(button) => {
                let _ = input.fake_button(*button, false);
            }
            HeldControl::Key(vk) => {
                if let Some(keysym) = vk_keysym(*vk) {
                    if let Some((keycode, _)) = input.keycode_for(keysym) {
                        let _ = input.fake_key(keycode, false);
                    }
                }
            }
        }
    }
    let _ = input.sync();
}

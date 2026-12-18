//! Talk/text gesture state machine over polled keys: hold Ctrl+Alt to talk, Ctrl+Alt+Space for text, Ctrl+Alt+Z to rewind, Esc cancels; nothing is hooked or swallowed.

/// Milliseconds the bare Ctrl+Alt chord must be held before talking starts.
pub(crate) const TALK_HOLD_MS: u64 = 150;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Keys {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub space: bool,
    pub z: bool,
    pub esc: bool,
    /// Any other non-mouse key is down.
    pub other: bool,
    /// The overlay still shows the text bubble.
    pub text_open: bool,
}

impl Keys {
    fn chord(&self) -> bool {
        self.ctrl && self.alt && !self.shift && !self.win
    }

    fn dictate_chord(&self) -> bool {
        self.ctrl && self.win && !self.alt && !self.shift
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gesture {
    Idle,
    Pending { since_ms: u64 },
    DictatePending { since_ms: u64 },
    Talking,
    Dictating,
    Text,
    /// Ctrl+Alt held after Z; each new press of Z steps further back.
    Rewinding { z_held: bool },
    /// Ignore everything until Ctrl and Alt are both released.
    Suppressed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum GestureEvent {
    TalkStart,
    TalkEnd,
    TextOpen,
    Cancel,
    Rewind,
    RewindEnd,
    DictateStart,
    DictateEnd,
    DictateCancel,
}

/// Ctrl+Alt+<other key> belongs to another app's shortcut, so it never starts talking.
pub(crate) fn step(gesture: Gesture, keys: Keys, now_ms: u64) -> (Gesture, Option<GestureEvent>) {
    use Gesture::*;
    use GestureEvent::*;
    match gesture {
        Idle | Pending { .. } if keys.chord() && keys.space => (Text, Some(TextOpen)),
        // Rewind can open the chat without the Ctrl+Alt+Space gesture; it is still the text box.
        Idle if keys.text_open => (Text, None),
        Idle | Pending { .. } if keys.chord() && keys.z => (Rewinding { z_held: true }, Some(Rewind)),
        Idle | Pending { .. } if keys.chord() && keys.other => (Suppressed, None),
        Idle | Pending { .. } if keys.dictate_chord() && keys.other => (Suppressed, None),
        Idle if keys.chord() => (Pending { since_ms: now_ms }, None),
        Idle if keys.dictate_chord() => (DictatePending { since_ms: now_ms }, None),
        Idle => (Idle, None),
        Pending { .. } if !keys.chord() => (Idle, None),
        Pending { since_ms } if now_ms.saturating_sub(since_ms) >= TALK_HOLD_MS => (Talking, Some(TalkStart)),
        Pending { .. } => (gesture, None),
        DictatePending { .. } if !keys.dictate_chord() => (Idle, None),
        DictatePending { .. } if keys.other => (Suppressed, None),
        DictatePending { since_ms } if now_ms.saturating_sub(since_ms) >= TALK_HOLD_MS => (Dictating, Some(DictateStart)),
        DictatePending { .. } => (gesture, None),
        Talking if keys.esc || keys.other => (Suppressed, Some(Cancel)),
        Talking if keys.chord() && keys.space => (Text, Some(TextOpen)),
        Talking if !keys.chord() => (Idle, Some(TalkEnd)),
        Talking => (Talking, None),
        Dictating if keys.esc || keys.other => (Suppressed, Some(DictateCancel)),
        Dictating if keys.dictate_chord() => (Dictating, None),
        Dictating => (Idle, Some(DictateEnd)),
        Rewinding { .. } if keys.esc => (Suppressed, Some(RewindEnd)),
        Rewinding { .. } if !keys.chord() => if keys.ctrl || keys.alt { (Suppressed, None) } else { (Idle, None) },
        Rewinding { z_held: false } if keys.z => (Rewinding { z_held: true }, Some(Rewind)),
        Rewinding { .. } => (Rewinding { z_held: keys.z }, None),
        Text if keys.esc => (Suppressed, Some(Cancel)),
        Text if keys.text_open => (Text, None),
        Text | Suppressed if keys.ctrl || keys.alt || keys.win => (Suppressed, None),
        Text | Suppressed => (Idle, None),
    }
}

#[cfg(windows)]
pub(crate) fn read_windows(text_open: bool) -> Keys {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    let down = |vk: i32| unsafe { GetAsyncKeyState(vk) } < 0;
    // AltGr arrives as LCtrl+RAlt; that exact pair is typing, not the chord (ponytail: also drops a deliberate LCtrl+RAlt, check the layout if anyone asks).
    let altgr = down(0xA2) && down(0xA5) && !down(0xA3) && !down(0xA4);
    let ctrl = !altgr && (down(0xA2) || down(0xA3));
    let alt = !altgr && (down(0xA4) || down(0xA5));
    let mut keys = Keys {
        ctrl,
        alt,
        shift: down(0xA0) || down(0xA1),
        win: down(0x5B) || down(0x5C),
        space: down(0x20),
        z: down(0x5A),
        esc: down(0x1B),
        other: false,
        text_open,
    };
    // Scanning every key only while a chord is held keeps idle polling to a handful of reads.
    if (ctrl && alt) || (ctrl && keys.win) {
        keys.other = (0x08..=0xFE).filter(|vk| !is_ignored_vk(*vk)).any(down);
    }
    keys
}

pub(crate) fn read(text_open: bool) -> Keys {
    use crate::platform::traits::{backend, Hotkeys};
    let state = Hotkeys::read_state(backend(), text_open);
    Keys {
        ctrl: state.ctrl,
        alt: state.alt,
        shift: state.shift,
        win: state.win,
        space: state.space,
        z: state.z,
        esc: state.esc,
        other: state.other,
        text_open: state.text_open,
    }
}

/// Mouse buttons, modifiers, Caps Lock, Space, Z and Esc are part of the gesture, not "other" keys.
fn is_ignored_vk(vk: i32) -> bool {
    matches!(vk, 0x01..=0x06 | 0x10..=0x12 | 0x14 | 0x1B | 0x20 | 0x5A | 0x5B | 0x5C | 0xA0..=0xA5 | 0xFF)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Gesture::*;
    use GestureEvent::*;

    const CHORD: Keys = Keys { ctrl: true, alt: true, shift: false, win: false, space: false, z: false, esc: false, other: false, text_open: false };
    const DICTATE: Keys = Keys { ctrl: true, alt: false, shift: false, win: true, space: false, z: false, esc: false, other: false, text_open: false };
    const NONE: Keys = Keys { ctrl: false, alt: false, shift: false, win: false, space: false, z: false, esc: false, other: false, text_open: false };

    fn run(frames: &[(Keys, u64)]) -> Vec<GestureEvent> {
        let mut gesture = Idle;
        let mut events = Vec::new();
        for (keys, at) in frames {
            let (next, event) = step(gesture, *keys, *at);
            gesture = next;
            events.extend(event);
        }
        events
    }

    #[test]
    fn holding_the_chord_talks_and_release_ends() {
        assert_eq!(run(&[(CHORD, 0), (CHORD, 100), (CHORD, 160), (NONE, 900)]), vec![TalkStart, TalkEnd]);
    }

    #[test]
    fn a_quick_tap_never_talks() {
        assert!(run(&[(CHORD, 0), (CHORD, 80), (NONE, 120)]).is_empty());
    }

    #[test]
    fn another_apps_ctrl_alt_shortcut_never_talks() {
        let t = Keys { other: true, ..CHORD };
        assert!(run(&[(CHORD, 0), (t, 50), (t, 400), (CHORD, 600), (NONE, 700)]).is_empty());
    }

    #[test]
    fn shift_or_win_with_the_chord_is_not_the_chord() {
        assert!(run(&[(Keys { shift: true, ..CHORD }, 0), (Keys { shift: true, ..CHORD }, 400)]).is_empty());
        assert!(run(&[(Keys { win: true, ..CHORD }, 0), (Keys { win: true, ..CHORD }, 400)]).is_empty());
    }

    #[test]
    fn space_opens_the_text_bubble_until_it_closes() {
        let space = Keys { space: true, text_open: true, ..CHORD };
        let open = Keys { text_open: true, ..NONE };
        let events = run(&[(CHORD, 0), (space, 40), (open, 300), (open, 2000), (NONE, 2100), (CHORD, 2200), (CHORD, 2400)]);
        assert_eq!(events, vec![TextOpen, TalkStart]);
    }

    #[test]
    fn escape_cancels_talking_and_waits_for_release() {
        let esc = Keys { esc: true, ..CHORD };
        assert_eq!(run(&[(CHORD, 0), (CHORD, 200), (esc, 300), (CHORD, 400), (CHORD, 900), (NONE, 1000)]), vec![TalkStart, Cancel]);
    }

    #[test]
    fn escape_always_leaves_the_text_box_even_if_it_never_opened() {
        let space = Keys { space: true, text_open: true, ..CHORD };
        let stuck = Keys { text_open: true, ..NONE };
        let esc = Keys { esc: true, text_open: true, ..NONE };
        assert_eq!(run(&[(space, 0), (stuck, 5000), (esc, 5100), (NONE, 5200)]), vec![TextOpen, Cancel]);
    }

    #[test]
    fn mouse_buttons_are_part_of_the_circle_gesture() {
        assert!(is_ignored_vk(0x01) && is_ignored_vk(0x02));
        assert!(!is_ignored_vk(0x54));
    }

    #[test]
    fn each_tap_of_z_with_the_chord_held_steps_back_once() {
        let z = Keys { z: true, ..CHORD };
        let events = run(&[(CHORD, 0), (z, 40), (z, 80), (CHORD, 120), (z, 160), (CHORD, 400), (NONE, 500), (CHORD, 600), (CHORD, 900)]);
        assert_eq!(events, vec![Rewind, Rewind, TalkStart]);
        let esc = Keys { esc: true, ..CHORD };
        assert_eq!(run(&[(Keys { z: true, ..CHORD }, 0), (esc, 50), (NONE, 90)]), vec![Rewind, RewindEnd]);
    }

    #[test]
    fn a_chat_opened_by_rewind_is_the_text_box() {
        let open = Keys { text_open: true, ..NONE };
        let held = Keys { text_open: true, ..CHORD };
        assert!(run(&[(open, 0), (held, 10), (held, 400)]).is_empty());
        assert_eq!(run(&[(open, 0), (Keys { esc: true, text_open: true, ..NONE }, 10)]), vec![Cancel]);
    }

    #[test]
    fn holding_ctrl_win_dictates_and_release_ends() {
        assert_eq!(run(&[(DICTATE, 0), (DICTATE, 100), (DICTATE, 160), (NONE, 900)]), vec![DictateStart, DictateEnd]);
        assert!(run(&[(DICTATE, 0), (DICTATE, 80), (NONE, 120)]).is_empty());
        let other = Keys { other: true, ..DICTATE };
        assert!(run(&[(DICTATE, 0), (other, 50), (other, 400), (DICTATE, 600), (NONE, 700)]).is_empty());
        let esc = Keys { esc: true, ..DICTATE };
        assert_eq!(run(&[(DICTATE, 0), (DICTATE, 200), (esc, 300), (DICTATE, 400), (NONE, 600)]), vec![DictateStart, DictateCancel]);
        assert!(run(&[(Keys { alt: true, ..DICTATE }, 0), (Keys { alt: true, ..DICTATE }, 400)]).is_empty());
    }
}

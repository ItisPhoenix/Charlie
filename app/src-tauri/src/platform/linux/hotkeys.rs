//! Global shortcuts: registration through the XDG GlobalShortcuts portal and
//! X11 query-keymap polling for push-to-talk chords.

use std::cell::RefCell;
use std::sync::Mutex;

use ashpd::desktop::global_shortcuts::{BindShortcutsOptions, GlobalShortcuts, NewShortcut};
use ashpd::desktop::Session;
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use crate::platform::linux::block_on;
use crate::platform::traits::{HotkeySpec, HotkeyState};

struct HeldShortcuts {
    _proxy: GlobalShortcuts,
    _session: Session<GlobalShortcuts>,
}

static SHORTCUTS: Mutex<Option<HeldShortcuts>> = Mutex::new(None);

pub(crate) fn register_global(shortcuts: &[HotkeySpec]) -> Result<Vec<String>, String> {
    if shortcuts.is_empty() {
        return Ok(Vec::new());
    }
    let shortcuts = shortcuts.to_vec();
    block_on(async move {
        let proxy = GlobalShortcuts::new()
            .await
            .map_err(|error| format!("GlobalShortcuts portal unavailable: {error}"))?;
        let session = proxy
            .create_session(Default::default())
            .await
            .map_err(|error| format!("GlobalShortcuts session failed: {error}"))?;
        let requested: Vec<NewShortcut> = shortcuts
            .iter()
            .map(|shortcut| {
                NewShortcut::new(shortcut.id.as_str(), shortcut.description.as_str())
                    .preferred_trigger(shortcut.preferred_trigger.as_deref())
            })
            .collect();
        let request = proxy
            .bind_shortcuts(&session, &requested, None, BindShortcutsOptions::default())
            .await
            .map_err(|error| format!("GlobalShortcuts bind failed: {error}"))?;
        let bound = request
            .response()
            .map_err(|error| format!("GlobalShortcuts bind refused: {error}"))?;
        let ids = bound
            .shortcuts()
            .iter()
            .map(|shortcut| shortcut.id().to_string())
            .collect();
        *crate::lock_recovering(&SHORTCUTS) = Some(HeldShortcuts {
            _proxy: proxy,
            _session: session,
        });
        Ok(ids)
    })
}

/// Portal Activated signals are not drained yet; the polled chord reader
/// below is what drives the push-to-talk gestures.
pub(crate) fn activated_shortcuts() -> Vec<String> {
    Vec::new()
}

thread_local! {
    static X11_KEYMAP: RefCell<Option<X11Keymap>> = const { RefCell::new(None) };
}

struct X11Keymap {
    connection: RustConnection,
    min_keycode: u8,
    keysyms_per_keycode: usize,
    keysyms: Vec<u32>,
}

impl X11Keymap {
    fn connect() -> Option<Self> {
        let (connection, screen) = x11rb::connect(None).ok()?;
        let (min_keycode, reply) = {
            let setup = connection.setup();
            setup.roots.get(screen)?;
            let count = setup
                .max_keycode
                .checked_sub(setup.min_keycode)?
                .checked_add(1)?;
            let reply = connection
                .get_keyboard_mapping(setup.min_keycode, count)
                .ok()?
                .reply()
                .ok()?;
            (setup.min_keycode, reply)
        };
        Some(Self {
            connection,
            min_keycode,
            keysyms_per_keycode: reply.keysyms_per_keycode.max(1) as usize,
            keysyms: reply.keysyms,
        })
    }

    fn keysyms_for(&self, keycode: u8) -> &[u32] {
        let index = usize::from(keycode.saturating_sub(self.min_keycode))
            .saturating_mul(self.keysyms_per_keycode);
        self.keysyms
            .get(index..index.saturating_add(self.keysyms_per_keycode))
            .unwrap_or(&[])
    }
}

fn is_modifier_keysym(keysym: u32) -> bool {
    matches!(
        keysym,
        0xffe1..=0xffec | 0xfe03 | 0xff7e | 0xff7f
    )
}

fn state_from_pressed_keys(keymap: &X11Keymap, keys: &[u8; 32], text_open: bool) -> HotkeyState {
    let mut state = HotkeyState {
        text_open,
        ..HotkeyState::default()
    };
    for keycode in 8u8..=255 {
        let byte = usize::from(keycode / 8);
        let bit = 1u8 << (keycode % 8);
        if keys.get(byte).is_none_or(|pressed| pressed & bit == 0) {
            continue;
        }
        let keysyms = keymap.keysyms_for(keycode);
        if keysyms.is_empty() {
            continue;
        }
        let has = |wanted: u32| keysyms.contains(&wanted);
        if has(0xffe3) || has(0xffe4) {
            state.ctrl = true;
        }
        if has(0xffe9) || has(0xffea) {
            state.alt = true;
        }
        if has(0xffe1) || has(0xffe2) {
            state.shift = true;
        }
        if has(0xffeb) || has(0xffec) || has(0xffe7) || has(0xffe8) {
            state.win = true;
        }
        if keysyms.iter().any(|keysym| is_modifier_keysym(*keysym)) {
            continue;
        }
        if has(0x20) {
            state.space = true;
        } else if has(0x7a) || has(0x5a) {
            state.z = true;
        } else if has(0xff1b) {
            state.esc = true;
        } else {
            state.other = true;
        }
    }
    state
}

pub(crate) fn read_state(text_open: bool) -> HotkeyState {
    if crate::platform::linux::is_wayland() {
        return HotkeyState {
            text_open,
            ..HotkeyState::default()
        };
    }
    X11_KEYMAP
        .with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.is_none() {
                *slot = X11Keymap::connect();
            }
            let keymap = slot.as_ref()?;
            let reply = keymap.connection.query_keymap().ok()?.reply().ok()?;
            Some(state_from_pressed_keys(keymap, &reply.keys, text_open))
        })
        .unwrap_or(HotkeyState {
            text_open,
            ..HotkeyState::default()
        })
}

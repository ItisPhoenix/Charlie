"""Dedicated Charlie push-to-talk binding.

Input only: it calls the existing VoiceEngine capture methods and never plans,
transcribes remotely, or executes an action itself.
"""
from __future__ import annotations

import ctypes
import logging
import sys
import threading
from typing import Callable, Optional

logger = logging.getLogger("charlie.ptt")

_MODIFIERS = frozenset({"ctrl", "shift", "alt", "win"})
# Fluid Voice owns middle mouse and Right Alt. Charlie must never take them.
_RESERVED_KEYS = frozenset({"middle", "ralt", "right_alt", "altgr", "alt_gr"})
_VK = {
    "ctrl": 0x11, "shift": 0x10, "alt": 0x12, "win": 0x5B,
    "space": 0x20, "enter": 0x0D, "esc": 0x1B, "tab": 0x09,
    "backspace": 0x08, "delete": 0x2E, "alt_gr": 0xA5,
    # Recognised so detect_conflicts can name the Fluid-reserved chord.
    "middle": 0x04, "ralt": 0xA5, "right_alt": 0xA5, "altgr": 0xA5,
}
_MOD_FLAG = {"alt": 0x1, "ctrl": 0x2, "shift": 0x4, "win": 0x8}


def parse_hotkey(value: str) -> tuple[frozenset[str], str]:
    """Parse 'ctrl+shift+space' into modifiers and exactly one action key."""
    parts = [part.strip().lower() for part in value.replace("-", "+").split("+") if part.strip()]
    modifiers = frozenset(part for part in parts if part in _MODIFIERS)
    keys = [part for part in parts if part not in _MODIFIERS]
    if len(keys) != 1 or len(set(parts)) != len(parts):
        raise ValueError(f"invalid hotkey: {value!r}")
    key = keys[0]
    if key not in _VK and not (len(key) == 1 and key.isalnum()):
        raise ValueError(f"unsupported hotkey key: {key!r}")
    return modifiers, key


def _vk_for(key: str) -> int:
    if key in _VK:
        return _VK[key]
    if len(key) == 1 and key.isalnum():
        return ord(key.upper())
    if key.startswith("f") and key[1:].isdigit() and 1 <= int(key[1:]) <= 24:
        return 0x6F + int(key[1:])
    raise ValueError(f"unsupported hotkey key: {key!r}")


def _windows_registration_conflict(hotkey: str) -> Optional[str]:
    """Ask the OS whether this chord is already reserved globally.

    Only RegisterHotKey-based reservations are visible here; low-level hooks
    (including some push-to-talk tools) cannot be enumerated safely.
    """
    if sys.platform != "win32":
        return None
    try:
        modifiers, key = parse_hotkey(hotkey)
        flags = 0
        for name in modifiers:
            flags |= _MOD_FLAG[name]
        user32 = ctypes.windll.user32
        hotkey_id = 0x5A00 + (sum(ord(char) for char in hotkey) % 0x200)
        if not user32.RegisterHotKey(None, hotkey_id, flags, _vk_for(key)):
            return "already registered globally by another application"
        user32.UnregisterHotKey(None, hotkey_id)
    except Exception as exc:
        return f"conflict preflight failed: {type(exc).__name__}"
    return None


def detect_conflicts(hotkey: str, *, panic_hotkey: Optional[str] = None) -> list[str]:
    """Refuse reserved or occupied chords before installing a listener."""
    try:
        modifiers, key = parse_hotkey(hotkey)
    except ValueError as exc:
        return [str(exc)]
    conflicts: list[str] = []
    if key in _RESERVED_KEYS or "middle" in modifiers:
        conflicts.append("reserved for Fluid Voice push-to-talk")
    if panic_hotkey and parse_hotkey(panic_hotkey) == (modifiers, key):
        conflicts.append("reserved for Charlie's desktop panic hotkey")
    occupied = _windows_registration_conflict(hotkey)
    if occupied:
        conflicts.append(occupied)
    return conflicts


class PushToTalk:
    """Hold-to-record/release-to-send on a dedicated configurable chord."""

    def __init__(
        self,
        hotkey: str,
        *,
        on_press: Callable[[], None],
        on_release: Callable[[], None],
        on_cancel: Optional[Callable[[], None]] = None,
        cancel_hotkey: Optional[str] = None,
        panic_hotkey: Optional[str] = None,
    ) -> None:
        self.hotkey = hotkey
        self.modifiers, self.key = parse_hotkey(hotkey)
        self._cancel = parse_hotkey(cancel_hotkey) if cancel_hotkey else None
        self._on_press = on_press
        self._on_release = on_release
        self._on_cancel = on_cancel
        self._pressed: set[str] = set()
        self._active = False
        self._cancel_fired = False
        self._lock = threading.Lock()
        self._listener = None
        self.conflicts = detect_conflicts(hotkey, panic_hotkey=panic_hotkey)
        if self._cancel:
            self.conflicts.extend(
                f"cancel {conflict}" for conflict in
                detect_conflicts(cancel_hotkey or "", panic_hotkey=panic_hotkey)
            )

    @staticmethod
    def _key_name(key) -> Optional[str]:
        from pynput.keyboard import Key, KeyCode

        if isinstance(key, KeyCode):
            char = key.char
            if char == " ":
                return "space"
            return char.lower() if char and len(char) == 1 else None
        if not isinstance(key, Key):
            return None
        aliases = {
            "ctrl": "ctrl", "ctrl_l": "ctrl", "ctrl_r": "ctrl",
            "shift": "shift", "shift_l": "shift", "shift_r": "shift",
            "alt": "alt", "alt_l": "alt", "alt_r": "alt", "cmd": "win",
            # alt_gr stays reserved: never normalise it into a shortcut modifier.
            "space": "space", "enter": "enter", "esc": "esc", "tab": "tab",
            "backspace": "backspace", "delete": "delete",
        }
        name = getattr(key, "name", "")
        if name in aliases:
            return aliases[name]
        if name.startswith("f") and name[1:].isdigit():
            return name
        return None

    def _matches(self, chord: tuple[frozenset[str], str]) -> bool:
        modifiers, key = chord
        return key in self._pressed and modifiers.issubset(self._pressed)

    def _on_key_press(self, key) -> None:
        name = self._key_name(key)
        if name is None:
            return
        with self._lock:
            self._pressed.add(name)
            if self._cancel and not self._cancel_fired and self._matches(self._cancel):
                self._cancel_fired = True
                self._active = False
                callback = self._on_cancel
            elif self._matches((self.modifiers, self.key)) and not self._active:
                self._active = True
                callback = self._on_press
            else:
                callback = None
        if callback is not None:
            logger.info("push-to-talk press | hotkey=%s", self.hotkey)
            try:
                callback()
            except Exception:
                logger.exception("push-to-talk press callback failed")

    def _on_key_release(self, key) -> None:
        name = self._key_name(key)
        if name is None:
            return
        with self._lock:
            self._pressed.discard(name)
            if self._cancel and (name == self._cancel[1] or name in self._cancel[0]):
                self._cancel_fired = False
            if self._active and not self._matches((self.modifiers, self.key)):
                self._active = False
                callback = self._on_release
            else:
                callback = None
        if callback is not None:
            logger.info("push-to-talk release | hotkey=%s", self.hotkey)
            try:
                callback()
            except Exception:
                logger.exception("push-to-talk release callback failed")

    def start(self) -> bool:
        """Install the key listener. Returns False when the chord is unsafe."""
        if self.conflicts:
            logger.error("push-to-talk binding refused | hotkey=%s | conflicts=%s",
                         self.hotkey, self.conflicts)
            return False
        from pynput.keyboard import Listener

        self._listener = Listener(on_press=self._on_key_press, on_release=self._on_key_release)
        self._listener.start()
        logger.info("push-to-talk armed | hotkey=%s | cancel=%s", self.hotkey, self._cancel)
        return True

    def stop(self) -> None:
        if self._listener is not None:
            self._listener.stop()
            self._listener = None
        with self._lock:
            was_active = self._active
            self._active = False
            self._pressed.clear()
        if was_active:
            try:
                self._on_release()
            except Exception:
                logger.exception("push-to-talk release on stop failed")

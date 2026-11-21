"""Top-level window enumeration and management via user32.

Perception (which windows exist, what's their content) stays in uia.py;
this module only answers "what windows exist" and focuses/moves/resizes
them by title substring. hwnds are session-transient -- always re-enumerate,
never cache one across calls.
"""

import ctypes
import ctypes.wintypes
import logging
import re
import sys
import time
from typing import Dict, List, Optional

import psutil

logger = logging.getLogger("charlie.desktop.windows")

# ctypes.windll only exists on win32 (backend CI job runs on ubuntu-latest,
# see .github/workflows/ci.yml); guard so importing this module never raises
# there, mirroring charlie/desktop/__init__.py's DESKTOP_AVAILABLE pattern.
_user32 = ctypes.windll.user32 if sys.platform == "win32" else None
_kernel32 = ctypes.windll.kernel32 if sys.platform == "win32" else None

try:
    import pyautogui
    _HAS_PYAUTOGUI = True
except Exception:  # pyautogui also raises on headless Linux (no X display), not just ImportError
    _HAS_PYAUTOGUI = False

_SW_MINIMIZE, _SW_MAXIMIZE, _SW_RESTORE = 6, 3, 9
_WM_CLOSE = 0x0010


def _enum_raw() -> List[tuple]:
    """(hwnd, title, is_visible) for every top-level window."""
    out: List[tuple] = []

    @ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.wintypes.HWND, ctypes.wintypes.LPARAM)
    def cb(hwnd, _lparam):
        length = _user32.GetWindowTextLengthW(hwnd)
        buf = ctypes.create_unicode_buffer(length + 1)
        _user32.GetWindowTextW(hwnd, buf, length + 1)
        out.append((hwnd, buf.value, bool(_user32.IsWindowVisible(hwnd))))
        return True

    _user32.EnumWindows(cb, 0)
    return out


def list_windows() -> List[Dict]:
    return [{"hwnd": h, "title": t} for h, t, vis in _enum_raw() if vis and t]


def _title_tokens(value: str) -> tuple[str, ...]:
    return tuple(match.group(0).casefold() for match in re.finditer(r"[a-z0-9]+(?:\+\+|#)?", value or "", re.I))


def find_window_matches(title_query: str) -> List[Dict]:
    """Match one exact title or a whole-word phrase, preserving similar names."""
    query = _title_tokens(title_query)
    if not query:
        return []
    windows = list_windows()
    exact = [window for window in windows if window["title"].casefold() == title_query.strip().casefold()]
    if exact:
        return exact
    matches = []
    for window in windows:
        title = _title_tokens(str(window.get("title") or ""))
        if any(title[index:index + len(query)] == query for index in range(len(title) - len(query) + 1)):
            matches.append(window)
    return matches


def find_window(title_substr: str) -> Optional[Dict]:
    needle = title_substr.lower()
    for w in list_windows():
        if needle in w["title"].lower():
            return w
    return None


def find_window_identity(title_substr: str) -> Optional[Dict]:
    """Return one visible window with its native handle and owning PID."""
    window = find_window(title_substr)
    if window is None:
        return None
    return window_identity(window["hwnd"], window["title"])


def window_identity(hwnd: int, title: str = "") -> Optional[Dict]:
    """Resolve one observed HWND to its current owner and process identity."""
    if _user32 is None or not _user32.IsWindow(hwnd):
        return None
    pid = ctypes.wintypes.DWORD()
    _user32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
    try:
        process = psutil.Process(pid.value)
        return {
            "hwnd": int(hwnd),
            "window_id": int(hwnd),
            "title": title,
            "pid": int(pid.value),
            "process_name": process.name(),
            "executable": process.exe(),
            "create_time": process.create_time(),
        }
    except (psutil.Error, OSError):
        return None


def top_window_identity() -> Optional[Dict]:
    """Return the topmost visible titled window with a live owning process."""
    for hwnd, title, visible in _enum_raw():
        if visible and title:
            identity = window_identity(hwnd, title)
            if identity is not None:
                return identity
    return None


def window_target_is_current(target: Dict) -> bool:
    """Reject stale/reused HWNDs and PIDs before they reach Cua input."""
    identity = window_identity(
        int(target.get("window_id") or target.get("hwnd") or 0),
        str(target.get("title") or ""),
    )
    return bool(
        identity
        and identity["pid"] == int(target.get("pid") or 0)
        and abs(identity["create_time"] - float(target.get("create_time") or 0)) < 0.01
    )


def list_window_identities() -> List[Dict]:
    """Every visible titled window with re-resolved owner identity (background included)."""
    identities: List[Dict] = []
    for hwnd, title, visible in _enum_raw():
        if not visible or not title:
            continue
        identity = window_identity(hwnd, title)
        if identity is not None:
            identities.append(identity)
    return identities


def match_window_target(name: str) -> Dict:
    """Match one app label to windows by verified identity, refusing ambiguity.

    Result: {state: matched|not_found|ambiguous|invalid, windows:[identity,...]}.
    Whole-token title matching avoids 'Calc' matching 'Calculator Plus'.
    """
    clean = (name or "").strip()
    if not clean or len(clean) > 120 or any(c in clean for c in ('\\', '/', ';', '|', '`', '$', '\n', '\r', '\x00')):
        return {"state": "invalid", "windows": []}
    tokens = _title_tokens(clean)
    if not tokens:
        return {"state": "invalid", "windows": []}
    exact: List[Dict] = []
    partial: List[Dict] = []
    for identity in list_window_identities():
        title_tokens = _title_tokens(identity.get("title") or "")
        if not title_tokens:
            continue
        if tuple(title_tokens) == tokens:
            exact.append(identity)
        elif any(title_tokens[i:i + len(tokens)] == tokens for i in range(len(title_tokens) - len(tokens) + 1)):
            partial.append(identity)
    windows = exact or partial
    if not windows:
        return {"state": "not_found", "windows": []}
    if len(windows) > 1:
        return {"state": "ambiguous", "windows": windows[:8]}
    return {"state": "matched", "windows": windows}


def window_handle_destroyed(hwnd: int, target: Optional[Dict] = None) -> tuple[bool, str]:
    """Authoritative Win32 evidence that the exact HWND was destroyed.

    Disappearing from visible-window enumeration is not proof: a window can be
    hidden, reparented or still alive behind a dialog. IsWindow is the API that
    answers whether the handle itself still exists.
    """
    if _user32 is None:
        return False, "win32 unavailable"
    if not _user32.IsWindow(hwnd):
        return True, ""
    if target is not None:
        identity = window_identity(hwnd, str(target.get("title") or ""))
        if (identity is None
                or int(identity.get("pid") or 0) != int(target.get("pid") or 0)
                or abs(float(identity.get("create_time") or 0) - float(target.get("create_time") or 0)) >= 0.01):
            return False, "window handle was reused by a different window"
    return False, "target window handle still alive after WM_CLOSE (hidden or an unsaved-work dialog may block)"


def close_window_by_identity(target: Dict, timeout_s: float = 1.5) -> Dict:
    """Gracefully close one revalidated window; verify the exact HWND was destroyed.

    Never kills a process. A surviving handle is reported as 'blocked' so an
    unsaved-work dialog is never dismissed automatically.
    """
    result = {"closed": False, "blocked": False, "stale": False, "focus_restored": False,
              "error": "", "target": {}}
    if _user32 is None:
        result["error"] = "win32 unavailable"
        return result
    if not window_target_is_current(target):
        result["stale"] = True
        result["error"] = "stale window target"
        return result
    hwnd = int(target.get("window_id") or target.get("hwnd") or 0)
    result["target"] = {"hwnd": hwnd, "pid": int(target.get("pid") or 0),
                        "title": str(target.get("title") or ""),
                        "process_name": str(target.get("process_name") or "")}
    foreground_before = _user32.GetForegroundWindow()
    was_foreground = foreground_before == hwnd
    if not _user32.PostMessageW(hwnd, _WM_CLOSE, 0, 0):
        result["error"] = "WM_CLOSE could not be posted"
        return result
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        destroyed, why = window_handle_destroyed(hwnd, target)
        if destroyed:
            result["closed"] = True
            if was_foreground and foreground_before:
                logger.info("Closed foreground window '%s'; previous focus retained", target.get("title"))
            logger.info("Closed window by identity hwnd=%s pid=%s (IsWindow=0)", hwnd, target.get("pid"))
            return result
        if "reused" in why:
            result["stale"] = True
            result["error"] = why
            return result
        time.sleep(0.05)
    result["blocked"] = True
    result["error"] = "target window handle still alive after WM_CLOSE; an unsaved-work dialog may block (nothing confirmed closed)"
    logger.warning("Close by identity not confirmed for hwnd=%s pid=%s", hwnd, target.get("pid"))
    return result


def window_rect(hwnd: int) -> Optional[Dict[str, int]]:
    if _user32 is None or not _user32.IsWindow(hwnd):
        return None
    rect = ctypes.wintypes.RECT()
    if not _user32.GetWindowRect(hwnd, ctypes.byref(rect)):
        return None
    return {
        "x": int(rect.left),
        "y": int(rect.top),
        "width": int(rect.right - rect.left),
        "height": int(rect.bottom - rect.top),
    }


def window_display_state(hwnd: int) -> str:
    if _user32 is None or not _user32.IsWindow(hwnd):
        return "closed"
    if _user32.IsIconic(hwnd):
        return "minimized"
    if _user32.IsZoomed(hwnd):
        return "maximized"
    return "normal"


def focus_window(title_substr: str) -> str:
    w = find_window(title_substr)
    if w is None:
        return f"Error: no window matching '{title_substr}'."
    hwnd = w["hwnd"]
    _user32.ShowWindow(hwnd, _SW_RESTORE)
    ok = bool(_user32.SetForegroundWindow(hwnd))
    if not ok:
        # AttachThreadInput shares foreground input state -- Windows otherwise blocks cross-process focus steals.
        fg_thread = _user32.GetWindowThreadProcessId(_user32.GetForegroundWindow(), None)
        current_thread = _kernel32.GetCurrentThreadId()
        can_attach = bool(fg_thread) and fg_thread != current_thread
        attached = can_attach and _user32.AttachThreadInput(current_thread, fg_thread, True)
        try:
            _user32.BringWindowToTop(hwnd)
            ok = bool(_user32.SetForegroundWindow(hwnd))
        finally:
            if attached:
                _user32.AttachThreadInput(current_thread, fg_thread, False)
        if not ok and _HAS_PYAUTOGUI:
            pyautogui.press("alt")
            ok = bool(_user32.SetForegroundWindow(hwnd))
    verified = _user32.GetForegroundWindow() == hwnd
    if verified:
        return f"Focused window: {w['title']} (verified)."
    if ok:
        return f"Focused window: {w['title']} (requested; foreground not confirmed)."
    logger.warning("Could not bring '%s' to foreground.", w["title"])
    return f"Warning: could not bring '{w['title']}' to foreground."


_VERIFY_STATE = {
    "minimize": lambda user32, hwnd: bool(user32.IsIconic(hwnd)),
    "maximize": lambda user32, hwnd: bool(user32.IsZoomed(hwnd)),
    "restore": lambda user32, hwnd: not user32.IsIconic(hwnd) and not user32.IsZoomed(hwnd),
}


def manage_window(title_substr: str, action: str) -> str:
    w = find_window(title_substr)
    if w is None:
        return f"Error: no window matching '{title_substr}'."
    ops = {"minimize": _SW_MINIMIZE, "maximize": _SW_MAXIMIZE, "restore": _SW_RESTORE}
    if action in ops:
        _user32.ShowWindow(w["hwnd"], ops[action])
        verified = _VERIFY_STATE[action](_user32, w["hwnd"])
        tag = " (verified)" if verified else " (state unconfirmed)"
        return f"{action.capitalize()}d: {w['title']}{tag}."
    if action == "close":
        _user32.PostMessageW(w["hwnd"], _WM_CLOSE, 0, 0)
        return (
            f"Sent close to: {w['title']}. WM_CLOSE is asynchronous (a save-changes dialog "
            "may block it) -- call desktop_windows again to confirm it actually closed."
        )
    return f"Error: unknown action '{action}'. Valid: minimize, maximize, restore, close."


def manage_window_by_identity(target: Dict, action: str) -> str:
    """Use the native state API on one revalidated HWND after CUA cannot apply it."""
    ops = {"minimize": _SW_MINIMIZE, "maximize": _SW_MAXIMIZE, "restore": _SW_RESTORE}
    if action not in ops:
        return f"Error: unknown action '{action}'. Valid: minimize, maximize, restore."
    if not window_target_is_current(target):
        return "Refused: the exact window target is stale."
    hwnd = int(target.get("window_id") or target.get("hwnd") or 0)
    _user32.ShowWindow(hwnd, ops[action])
    verified = _VERIFY_STATE[action](_user32, hwnd)
    tag = " (verified)" if verified else " (state unconfirmed)"
    return f"{action.capitalize()}d: {target.get('title') or ''}{tag}."


def close_window_and_verify(title_substr: str, timeout_s: float = 1.5) -> bool:
    """Close one resolved visible window and verify its exact HWND disappeared."""
    if _user32 is None:
        return False
    window = find_window(title_substr)
    if window is None:
        return False
    hwnd = window["hwnd"]
    if not _user32.PostMessageW(hwnd, _WM_CLOSE, 0, 0):
        return False

    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        if not any(item["hwnd"] == hwnd for item in list_windows()):
            logger.info("Closed window '%s' (hwnd=%s, verified)", window["title"], hwnd)
            return True
        time.sleep(0.05)
    logger.warning("Window '%s' (hwnd=%s) remained after close request", window["title"], hwnd)
    return False


def get_foreground_window() -> Optional[Dict]:
    """Currently focused top-level window: hwnd, title, pid, process_name.

    process_name is None (not a raised error) if psutil can't resolve it --
    e.g. the process exited between the win32 call and the lookup -- the
    hwnd/title/pid are still useful to a caller on their own.
    """
    if _user32 is None:
        return None
    hwnd = _user32.GetForegroundWindow()
    if not hwnd:
        return None
    length = _user32.GetWindowTextLengthW(hwnd)
    buf = ctypes.create_unicode_buffer(length + 1)
    _user32.GetWindowTextW(hwnd, buf, length + 1)
    pid = ctypes.wintypes.DWORD()
    _user32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
    process_name = None
    try:
        process_name = psutil.Process(pid.value).name()
    except Exception:
        logger.debug("Could not resolve process name for pid %s", pid.value, exc_info=True)
    return {"hwnd": hwnd, "title": buf.value, "pid": pid.value, "process_name": process_name}


def move_resize_window(title_substr: str, x: int, y: int, width: int, height: int) -> str:
    w = find_window(title_substr)
    if w is None:
        return f"Error: no window matching '{title_substr}'."
    _user32.MoveWindow(w["hwnd"], x, y, width, height, True)
    return f"Moved '{w['title']}' to ({x},{y}) size {width}x{height}."

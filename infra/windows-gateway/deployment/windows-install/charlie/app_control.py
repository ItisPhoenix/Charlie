"""Deterministic app discovery/launch/focus for the Windows device gateway.

Thin integration over charlie.desktop.apps and the native executor. Names are
validated as app labels only; paths and shell/command text are rejected so this
entry point cannot be used as an arbitrary command runner.
"""
from __future__ import annotations

import argparse
import json
import re
import sys
import time
from typing import Any, Optional

_LABEL = re.compile(r"^[A-Za-z0-9][A-Za-z0-9 .&'_+-]{0,119}$")

# A title match alone is not app identity. These are the verified executables for
# the supported Windows Calculator variants (classic calc.exe, packaged CalculatorApp.exe).
_CALC_EXECUTABLES = frozenset({"calc.exe", "calculatorapp.exe"})
_APP_EXECUTABLES = {
    "calculator": _CALC_EXECUTABLES,
    "calc": _CALC_EXECUTABLES,
}


def _verify_app_identity(name: str, target: dict) -> tuple[bool, str, str]:
    """Bind an appClose target to the labelled app's executable, failing closed."""
    expected = _APP_EXECUTABLES.get(str(name).strip().casefold())
    if expected is None:
        return True, "", ""
    observed = set()
    for key in ("executable", "process_name"):
        value = str(target.get(key) or "").strip().casefold()
        if value:
            observed.add(value.replace("\\", "/").rsplit("/", 1)[-1])
    if not observed:
        return False, "identity_unverified", "no executable identity for target window"
    if not (observed & expected):
        return False, "wrong_app", "target executable is not a verified " + str(name) + " variant: " + ",".join(sorted(observed))[:200]
    return True, "", ""


def _invalid(name: str) -> bool:
    return not name or not _LABEL.match(name) or len(name) > 120


def _resolution(name: str):
    from charlie.desktop.apps import resolve_local_app

    return resolve_local_app(name)


def _result(name: str, state: str, resolution=None, error: str = "",
            focus_verified: Optional[bool] = None) -> dict:
    _OK_STATES = {"found", "launched", "focused", "verified", "closed", "listed",
                  "minimized", "maximized", "restored"}
    out: dict[str, Any] = {"ok": state in _OK_STATES,
                           "name": name, "state": state}
    if resolution is not None:
        out["source"] = resolution.source
        out["window_title"] = resolution.window_title or ""
        if resolution.candidates:
            out["candidates"] = list(resolution.candidates[:8])
    if focus_verified is not None:
        out["focus_verified"] = focus_verified
    if error:
        out["error"] = error[:300]
    return out


def _bring_to_front(title: str) -> bool:
    """Raise the window and confirm it is the real foreground window."""
    from charlie.desktop.windows import focus_window

    return "verified" in str(focus_window(title))


def discover(name: str) -> dict:
    if _invalid(name):
        return _result(name, "invalid", error="app label contains disallowed characters")
    resolution = _resolution(name)
    if resolution is None:
        return _result(name, "not_found")
    if resolution.candidates:
        return _result(name, "ambiguous", resolution)
    return _result(name, "found", resolution)


def launch(name: str) -> dict:
    if _invalid(name):
        return _result(name, "invalid", error="app label contains disallowed characters")
    resolution = _resolution(name)
    if resolution is None:
        return _result(name, "not_found")
    if resolution.candidates:
        return _result(name, "ambiguous", resolution)

    from charlie.desktop.apps import launch_and_verify

    state = "focused" if resolution.window_title else "launched"
    if not launch_and_verify(resolution):
        return _result(name, "failed", resolution, error="launch could not be verified")
    observed = _resolution(name)
    if observed is None or not observed.window_title:
        return _result(name, "failed", resolution, error="no window after launch")
    focused = _bring_to_front(observed.window_title)
    return _result(name, state, observed, focus_verified=focused)


def focus(name: str) -> dict:
    if _invalid(name):
        return _result(name, "invalid", error="app label contains disallowed characters")
    resolution = _resolution(name)
    if resolution is None:
        return _result(name, "not_found")
    if resolution.candidates:
        return _result(name, "ambiguous", resolution)
    if not resolution.window_title:
        return launch(name)
    from charlie.desktop.windows import find_window

    focused = _bring_to_front(resolution.window_title)
    observed = find_window(resolution.window_title)
    if not observed:
        return _result(name, "failed", resolution, error="window could not be focused")
    return _result(name, "focused", resolution, focus_verified=focused)


def verify(name: str) -> dict:
    if _invalid(name):
        return _result(name, "invalid", error="app label contains disallowed characters")
    resolution = _resolution(name)
    if resolution is None:
        return _result(name, "not_found")
    if resolution.candidates:
        return _result(name, "ambiguous", resolution)
    if not resolution.window_title:
        return _result(name, "not_visible", resolution)
    return _result(name, "verified", resolution)


def close(name: str) -> dict:
    """Gracefully close one identity-verified background/foreground app window."""
    if _invalid(name):
        return _result(name, "invalid", error="app label contains disallowed characters")
    from charlie.desktop.windows import (
        match_window_target, close_window_by_identity, window_identity, window_target_is_current,
    )

    match = match_window_target(name)
    if match["state"] == "ambiguous":
        result = _result(name, "ambiguous", error="multiple matching windows; refusing")
        result["candidates"] = [w.get("title") for w in match["windows"]]
        return result
    if match["state"] == "not_found":
        return _result(name, "not_found")
    if match["state"] != "matched":
        return _result(name, "invalid", error="app label could not be resolved")
    matched = match["windows"][0]
    # Re-resolve the live identity at close time; a title match is never enough
    # for a Calculator-scoped grant (another app may title a window "Calculator").
    target = window_identity(int(matched.get("hwnd") or matched.get("window_id") or 0),
                             str(matched.get("title") or ""))
    if target is None or not window_target_is_current(target):
        return _result(name, "stale", error="window identity changed before close")
    verified, refusal, error = _verify_app_identity(name, target)
    if not verified:
        result = _result(name, refusal, error=error)
        result["observed_process"] = str(target.get("process_name") or "")
        return result
    outcome = close_window_by_identity(target)
    if outcome["stale"]:
        return _result(name, "stale", error=outcome["error"])
    if outcome["closed"]:
        return _result(name, "closed", focus_verified=outcome["focus_restored"])
    return _result(name, "blocked", error=outcome["error"])


def window_list(name: str = "") -> dict:
    """List visible titled windows with identity (empty label lists all)."""
    from charlie.desktop.windows import list_window_identities, _title_tokens

    windows = list_window_identities()
    if name.strip():
        needle = _title_tokens(name)
        windows = [w for w in windows
                   if any(_title_tokens(w.get("title") or "")[i:i + len(needle)] == needle
                          for i in range(len(_title_tokens(w.get("title") or "")) - len(needle) + 1))]
    return {"ok": True, "name": name, "state": "listed", "windows": windows[:32],
            "count": len(windows)}


def window_manage(name: str, action: str) -> dict:
    """Minimize/maximize/restore one identity-verified window, then verify Win32 state."""
    valid = {"minimize", "maximize", "restore"}
    if action not in valid:
        return _result(name, "invalid", error="unsupported window action")
    from charlie.desktop.windows import (
        match_window_target, window_target_is_current, window_display_state,
        _user32, _SW_MINIMIZE, _SW_MAXIMIZE, _SW_RESTORE,
    )

    match = match_window_target(name)
    if match["state"] == "ambiguous":
        return _result(name, "ambiguous", error="multiple matching windows; refusing")
    if match["state"] != "matched":
        return _result(name, "not_found")
    target = match["windows"][0]
    # Revalidate pid + create_time, not just handle liveness (stale/wrong-target refusal).
    if not window_target_is_current(target):
        return _result(name, "stale", error="window identity changed")
    hwnd = int(target.get("hwnd") or target.get("window_id") or 0)
    expected = {"minimize": "minimized", "maximize": "maximized", "restore": "normal"}[action]
    _user32.ShowWindow(hwnd, {"minimize": _SW_MINIMIZE, "maximize": _SW_MAXIMIZE,
                              "restore": _SW_RESTORE}[action])
    # ShowWindow returning is not proof of outcome; read the observed Win32 state back.
    deadline = time.monotonic() + 0.5
    observed = window_display_state(hwnd)
    while observed != expected and time.monotonic() < deadline:
        time.sleep(0.05)
        observed = window_display_state(hwnd)
    if observed != expected:
        return _result(name, "unconfirmed", error=f"window state is {observed}, expected {expected}")
    result = _result(name, action + "d")
    result["verified_state"] = observed
    return result


_ACTIONS = {"discover": discover, "launch": launch, "focus": focus, "verify": verify,
            "close": close, "windowList": window_list, "windowManage": window_manage}


def main(argv: Optional[list[str]] = None) -> int:
    parser = argparse.ArgumentParser(prog="charlie.app_control", allow_abbrev=False)
    parser.add_argument("action", choices=sorted(_ACTIONS))
    parser.add_argument("name")
    args = parser.parse_args(argv)
    result = _ACTIONS[args.action](args.name)
    print(json.dumps(result, ensure_ascii=False, separators=(",", ":")))
    return 0 if result["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())

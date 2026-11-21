"""Phase 5.3 computer-control regression tests.

TEST/MOCK only: fake window enumerations, no real windows, no shell, no kill.
"""
from __future__ import annotations

from unittest.mock import Mock, patch

import pytest

from charlie import app_control
from charlie.desktop import windows as w
from charlie.device_gateway import APP_METHODS, APP_READ_METHODS, APP_WRITE_METHODS


def identity(title, hwnd, pid, proc, create=1000.0):
    return {"hwnd": hwnd, "window_id": hwnd, "title": title, "pid": pid,
            "process_name": proc, "executable": f"C:\\Apps\\{proc}", "create_time": create}


CALC = identity("Calculator", 101, 2001, "CalculatorApp.exe")
BRAVE = identity("News - Brave", 202, 3001, "brave.exe")
SETTINGS_A = identity("Settings", 303, 4001, "SystemSettings.exe")
SETTINGS_B = identity("Settings", 404, 4002, "ApplicationFrameHost.exe")


@pytest.fixture
def enum(monkeypatch):
    state = {"windows": [CALC, BRAVE], "closed": set()}

    def fake_enumerate():
        return [(x["hwnd"], x["title"], True) for x in state["windows"] if x["hwnd"] not in state["closed"]]

    def fake_identity(hwnd, title=""):
        for item in state["windows"]:
            if item["hwnd"] == hwnd and hwnd not in state["closed"]:
                return dict(item)
        return None

    monkeypatch.setattr(w, "_enum_raw", fake_enumerate)
    monkeypatch.setattr(w, "window_identity", fake_identity)
    return state


class FakeUser32:
    def __init__(self, state):
        self.state = state
        self.posted = []

    def IsWindow(self, hwnd):
        return hwnd not in self.state["closed"] and any(x["hwnd"] == hwnd for x in self.state["windows"])

    def PostMessageW(self, hwnd, msg, wparam, lparam):
        self.posted.append((hwnd, msg))
        self.state["closed"].add(hwnd)
        return True

    def GetForegroundWindow(self):
        return BRAVE["hwnd"]

    def ShowWindow(self, hwnd, action):
        return True

    def IsIconic(self, hwnd):
        return False

    def IsZoomed(self, hwnd):
        return False


class ManagingUser32(FakeUser32):
    """user32 double that only changes state when ShowWindow actually applies it."""

    def __init__(self, state, initial="normal"):
        super().__init__(state)
        self.states = {CALC["hwnd"]: initial}
        self.shown = []

    def ShowWindow(self, hwnd, action):
        self.shown.append((hwnd, action))
        self.states[hwnd] = {
            w._SW_MINIMIZE: "minimized", w._SW_MAXIMIZE: "maximized",
            w._SW_RESTORE: "normal",
        }.get(action, self.states.get(hwnd, "normal"))
        return True

    def IsIconic(self, hwnd):
        return self.states.get(hwnd) == "minimized"

    def IsZoomed(self, hwnd):
        return self.states.get(hwnd) == "maximized"


# --- discovery / identity ---------------------------------------------------

def test_background_window_enumerated(enum):
    found = w.match_window_target("Calculator")
    assert found["state"] == "matched"
    assert found["windows"][0]["pid"] == CALC["pid"]


def test_foreground_change_does_not_hide_background_target(enum, monkeypatch):
    monkeypatch.setattr(w, "get_foreground_window", lambda: BRAVE)
    found = w.match_window_target("Calculator")
    assert found["state"] == "matched"


def test_similar_titles_do_not_cross_match(enum):
    enum["windows"].append(identity("Calculator Plus", 505, 5001, "CalcPlus.exe"))
    found = w.match_window_target("Calculator")
    assert found["state"] == "matched"
    assert found["windows"][0]["hwnd"] == CALC["hwnd"]


def test_duplicate_instances_are_ambiguous(enum):
    enum["windows"].append(identity("Calculator", 606, 6001, "CalculatorApp.exe"))
    found = w.match_window_target("Calculator")
    assert found["state"] == "ambiguous"
    assert len(found["windows"]) == 2


def test_same_title_different_process_is_ambiguous(enum):
    enum["windows"] = [SETTINGS_A, SETTINGS_B]
    found = w.match_window_target("Settings")
    assert found["state"] == "ambiguous"


def test_stale_handle_rejected(enum):
    state = {"hwnd": CALC["hwnd"], "pid": CALC["pid"], "create_time": 1.0, "title": "Calculator"}
    identity = w.window_identity(CALC["hwnd"], "Calculator")
    state["create_time"] = identity["create_time"] + 5
    assert w.window_target_is_current(state) is False


def test_wrong_process_rejected(enum):
    state = {"hwnd": CALC["hwnd"], "pid": 9999, "create_time": CALC["create_time"], "title": "Calculator"}
    assert w.window_target_is_current(state) is False


# --- close semantics --------------------------------------------------------

def test_graceful_close_verifies_hwn_disappeared(enum, monkeypatch):
    user32 = FakeUser32(enum)
    monkeypatch.setattr(w, "_user32", user32)
    result = w.close_window_by_identity(dict(CALC))
    assert result["closed"] is True
    assert user32.posted == [(CALC["hwnd"], w._WM_CLOSE)]
    assert CALC["hwnd"] in enum["closed"]


def test_close_blocked_by_unsaved_work_dialog(enum, monkeypatch):
    class Blocking(FakeUser32):
        def PostMessageW(self, hwnd, msg, wparam, lparam):
            self.posted.append((hwnd, msg))
            return True  # message accepted, window remains

    monkeypatch.setattr(w, "_user32", Blocking(enum))
    result = w.close_window_by_identity(dict(CALC), timeout_s=0.05)
    assert result["closed"] is False
    assert result["blocked"] is True
    assert "unsaved-work" in result["error"]


def test_close_never_kills_process(enum, monkeypatch):
    user32 = FakeUser32(enum)
    monkeypatch.setattr(w, "_user32", user32)
    w.close_window_by_identity(dict(CALC))
    assert all(msg == w._WM_CLOSE for _, msg in user32.posted)


def test_close_preserves_foreground_focus_when_closing_background(enum, monkeypatch):
    monkeypatch.setattr(w, "_user32", FakeUser32(enum))
    result = w.close_window_by_identity(dict(CALC))
    assert result["closed"] is True
    assert BRAVE["hwnd"] not in enum["closed"]


# --- app_control layer ------------------------------------------------------

def test_app_control_close_background_app(enum, monkeypatch):
    monkeypatch.setattr(w, "_user32", FakeUser32(enum))
    result = app_control.close("Calculator")
    assert result["state"] == "closed"
    assert result["ok"] is True


def test_app_control_refuses_ambiguous_close(enum, monkeypatch):
    enum["windows"].append(identity("Calculator", 606, 6001, "CalculatorApp.exe"))
    monkeypatch.setattr(w, "_user32", FakeUser32(enum))
    result = app_control.close("Calculator")
    assert result["state"] == "ambiguous"
    assert enum["closed"] == set()


def test_app_control_window_list_includes_background(enum):
    result = app_control.window_list()
    titles = [x["title"] for x in result["windows"]]
    assert "Calculator" in titles and "News - Brave" in titles


def test_app_control_invalid_label_rejected(enum):
    result = app_control.close("calc; rm -rf /")
    assert result["state"] == "invalid"


# --- gateway allowlist ------------------------------------------------------

def test_gateway_methods_classified():
    assert "appClose" in APP_METHODS
    assert "appClose" in APP_WRITE_METHODS
    assert "appClose" not in APP_READ_METHODS
    assert "windowList" in APP_READ_METHODS
    assert "windowManage" in APP_WRITE_METHODS


# --- windowManage outcome verification --------------------------------------

@pytest.mark.parametrize("action,initial,expected", [
    ("minimize", "normal", "minimized"),
    ("maximize", "normal", "maximized"),
    ("restore", "maximized", "normal"),
])
def test_window_manage_verifies_observed_state(enum, monkeypatch, action, initial, expected):
    user32 = ManagingUser32(enum, initial=initial)
    monkeypatch.setattr(w, "_user32", user32)
    result = app_control.window_manage("Calculator", action)
    assert result["ok"] is True
    assert result["state"] == action + "d"
    assert result["verified_state"] == expected
    assert len(user32.shown) == 1


def test_window_manage_unconfirmed_when_state_unchanged(enum, monkeypatch):
    class NoOp(FakeUser32):
        def ShowWindow(self, hwnd, action):
            return True  # returns success but observed state never changes

    monkeypatch.setattr(w, "_user32", NoOp(enum))
    result = app_control.window_manage("Calculator", "minimize")
    assert result["ok"] is False
    assert result["state"] == "unconfirmed"
    assert "expected minimized" in result["error"]


def test_window_manage_refuses_stale_target(enum, monkeypatch):
    user32 = ManagingUser32(enum)
    monkeypatch.setattr(w, "_user32", user32)
    monkeypatch.setattr(w, "window_target_is_current", lambda target: False)
    result = app_control.window_manage("Calculator", "minimize")
    assert result["state"] == "stale"
    assert result["ok"] is False
    assert user32.shown == []


def test_window_manage_refuses_ambiguous_target(enum, monkeypatch):
    enum["windows"].append(identity("Calculator", 606, 6001, "CalculatorApp.exe"))
    user32 = ManagingUser32(enum)
    monkeypatch.setattr(w, "_user32", user32)
    result = app_control.window_manage("Calculator", "minimize")
    assert result["state"] == "ambiguous"
    assert user32.shown == []


# --- appClose application identity (defect 1 regression) --------------------

@pytest.mark.parametrize("proc,exe", [
    ("CalculatorApp.exe", r"C:\Program Files\WindowsApps\Microsoft.WindowsCalculator_11.0\CalculatorApp.exe"),
    ("calc.exe", r"C:\Windows\System32\calc.exe"),
])
def test_app_close_accepts_verified_calculator_variants(enum, monkeypatch, proc, exe):
    target = identity("Calculator", 101, 2001, proc)
    target["executable"] = exe
    enum["windows"] = [target]
    user32 = FakeUser32(enum)
    monkeypatch.setattr(w, "_user32", user32)
    result = app_control.close("Calculator")
    assert result["ok"] is True
    assert result["state"] == "closed"
    assert user32.posted == [(101, w._WM_CLOSE)]


def test_app_close_refuses_other_app_window_titled_calculator(enum, monkeypatch):
    target = identity("Calculator", 777, 9001, "notepad.exe")
    target["executable"] = r"C:\Windows\System32\notepad.exe"
    enum["windows"] = [target]
    user32 = FakeUser32(enum)
    monkeypatch.setattr(w, "_user32", user32)
    result = app_control.close("Calculator")
    assert result["ok"] is False
    assert result["state"] in {"wrong_app", "identity_unverified"}
    assert user32.posted == [], "no WM_CLOSE may be sent to an unverified application"


def test_app_close_fails_closed_when_executable_unknown(enum, monkeypatch):
    target = identity("Calculator", 888, 9002, "")
    target["executable"] = ""
    enum["windows"] = [target]
    user32 = FakeUser32(enum)
    monkeypatch.setattr(w, "_user32", user32)
    result = app_control.close("Calculator")
    assert result["ok"] is False
    assert user32.posted == []


# --- close verification must use Win32 evidence (defect 2 regression) --------

def test_close_not_reported_success_when_hwnd_still_alive(enum, monkeypatch):
    class HiddenAliveUser32(FakeUser32):
        def PostMessageW(self, hwnd, msg, wparam, lparam):
            self.posted.append((hwnd, msg))
            return True  # message accepted, window still alive (possibly hidden)

        def IsWindow(self, hwnd):
            return True  # authoritative Win32 evidence: handle not destroyed

    user32 = HiddenAliveUser32(enum)
    monkeypatch.setattr(w, "_user32", user32)

    def enumerating():
        # Visually gone from enumeration, but the HWND still exists.
        if user32.posted:
            return []
        return [(x["hwnd"], x["title"], True) for x in enum["windows"]]

    monkeypatch.setattr(w, "_enum_raw", enumerating)
    result = w.close_window_by_identity(dict(CALC), timeout_s=0.05)
    assert result["closed"] is False
    assert result.get("blocked") or result.get("unconfirmed")
    assert "alive" in result["error"].lower()

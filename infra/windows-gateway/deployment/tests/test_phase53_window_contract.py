"""Cross-platform windowList response contract (TEST/MOCK only).

Exercises the actual NativeExecutor dispatch, the real Gateway request path, and
compares the emitted response with the shared contract fixture consumed by the
Ubuntu handler test. No real windows, network or consent file are touched.
"""
from __future__ import annotations

import asyncio
import json
from pathlib import Path

import pytest

from charlie import app_control
from charlie.desktop import windows as w
from charlie.device_gateway import ConsentProvider, DeviceGateway
from charlie.native_executor import NativeExecutor

CONTRACT_PATH = (
    Path(__file__).resolve().parent.parent.parent
    / "contracts" / "window-list.response.json"
)

CALC = {
    "hwnd": 101, "window_id": 101, "title": "Calculator", "pid": 2001,
    "process_name": "CalculatorApp.exe", "executable": "C:\\Apps\\CalculatorApp.exe",
    "create_time": 1000.0,
}
BRAVE = {
    "hwnd": 202, "window_id": 202, "title": "News - Brave", "pid": 3001,
    "process_name": "brave.exe", "executable": "C:\\Apps\\brave.exe",
    "create_time": 1000.0,
}


@pytest.fixture
def enum(monkeypatch):
    state = {"windows": [dict(CALC), dict(BRAVE)]}

    monkeypatch.setattr(
        w, "_enum_raw",
        lambda: [(x["hwnd"], x["title"], True) for x in state["windows"]],
    )
    monkeypatch.setattr(
        w, "window_identity",
        lambda hwnd, title="": next(
            (dict(x) for x in state["windows"] if x["hwnd"] == hwnd), None
        ),
    )
    return state


def _contract():
    return json.loads(CONTRACT_PATH.read_text(encoding="utf-8"))


def test_native_dispatch_returns_full_window_list_shape(enum):
    outcome = NativeExecutor().dispatch("app_window_list", {})
    assert outcome.ok is True
    assert outcome.value == app_control.window_list()
    assert set(outcome.value) == {"ok", "name", "state", "windows", "count"}
    assert outcome.value["ok"] is True
    assert outcome.value["name"] == ""
    assert outcome.value["state"] == "listed"
    assert outcome.value["count"] == 2
    assert isinstance(outcome.value["windows"], list)


def test_native_dispatch_shape_matches_shared_contract(enum):
    value = NativeExecutor().dispatch("app_window_list", {}).value
    fixture = _contract()
    assert set(value) == set(fixture)
    for key in ("ok", "name", "state", "count", "windows"):
        assert type(value[key]) is type(fixture[key])


class FakeWS:
    def __init__(self):
        self.frames = []
        self.closed = False

    async def send(self, text):
        self.frames.append(json.loads(text))


def test_gateway_request_emits_full_window_list_value(enum):
    async def run():
        gw = DeviceGateway.__new__(DeviceGateway)
        gw.state = {"deviceId": "cmwnr2muf002i07pivtbk1oej"}
        gw.consent = ConsentProvider()
        gw._active = {}
        gw._task_ws = {}
        gw._seen = set()
        gw._stop = asyncio.Event()
        ws = FakeWS()
        await gw._execute_request(
            ws, "rid-1",
            {"method": "windowList", "botId": "bot-1", "runId": "run-1"},
        )
        return ws.frames

    frames = asyncio.run(run())
    values = [f["frame"]["value"] for f in frames if "value" in f["frame"]]
    assert len(values) == 1
    value = values[0]
    assert set(value) == set(_contract())
    assert value["ok"] is True and value["state"] == "listed"
    assert value["count"] == 2
    assert any(f["frame"].get("done") is True for f in frames)

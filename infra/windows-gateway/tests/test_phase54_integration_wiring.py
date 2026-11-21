"""Phase 5.4 integration-closure wiring tests (TEST/MOCK)."""
from __future__ import annotations

from pathlib import Path

import pytest

from charlie import request_context as rc
from charlie.turn_contracts import TurnRequest

ROOT = Path(__file__).resolve().parents[1]
KEY = b"development-delegation-key"


def ctx(device: str, platform: str, modality: str, client: str):
    return rc.from_authenticated_connection(
        authenticated_device_id=device,
        authenticated_platform=platform,
        input_modality=modality,
        client_type=client,
        correlation_id=f"corr-{device}",
    )


def test_turn_request_seals_and_restores_origin():
    origin = ctx("device-1", "windows", "voice", "windows_ptt")
    req = TurnRequest.allocate("hi", "s1", "voice", origin_context=origin, delegation_key=KEY)
    assert req.origin_context(KEY) == origin
    with pytest.raises(rc.OriginContextError):
        req.origin_context(b"wrong-key")


def test_concurrent_requests_keep_distinct_devices():
    ptt = ctx("windows-device", "windows", "voice", "windows_ptt")
    web = ctx("web:session-2", "web", "text", "web_chat")
    r1 = TurnRequest.allocate("a", "s1", "voice", origin_context=ptt, delegation_key=KEY)
    r2 = TurnRequest.allocate("b", "s2", "web", origin_context=web, delegation_key=KEY)
    assert r1.origin_context(KEY).device_id == "windows-device"
    assert r2.origin_context(KEY).device_id == "web:session-2"
    assert r1.origin_context(KEY).input_modality == "voice"
    assert r2.origin_context(KEY).input_modality == "text"


def test_this_computer_resolves_only_current_request():
    ptt = ctx("windows-device", "windows", "voice", "windows_ptt")
    web = ctx("web:session-2", "web", "text", "web_chat")
    assert rc.resolve_device_reference("close this computer", ptt) == "windows-device"
    assert rc.resolve_device_reference("close this computer", web) is None


def test_main_wires_authenticated_context_and_voice_helper():
    source = (ROOT / "main.py").read_text(encoding="utf-8")
    for needle in (
        'client_type="windows_ptt"',
        'client_type="web_chat"',
        "_origin_delegation_key",
        "origin_context=origin",
        "_voice_response.prepare_spoken_response",
        "speech_owner=voice_owner",
        "resolve_turn_device_reference",
        "turn_verified_devices",
    ):
        assert needle in source, needle


def test_voice_owner_shared_across_streamed_chunks():
    from charlie import voice_response as vr

    class Voice:
        def __init__(self):
            self.cancelled = []

        def create_speech_owner(self, label):
            return {"label": label}

        def cancel_speech_owner(self, owner):
            self.cancelled.append(owner)

    class Pipeline:
        def __init__(self):
            self._voice = Voice()
            self._speech_owner = None
            self.spoken = []

        def speak(self, text, emotion="neutral", *, speech_owner=None):
            if self._speech_owner is not None and self._speech_owner is not speech_owner:
                self._voice.cancel_speech_owner(self._speech_owner)
            self._speech_owner = speech_owner
            self.spoken.append(text)

    pipeline = Pipeline()
    owner = pipeline._voice.create_speech_owner("reply-test")
    chunks = ["First. ", "Second. ", "Third."]
    for chunk in chunks:
        prepared = vr.prepare_spoken_response(chunk)
        pipeline.speak(prepared, "neutral", speech_owner=owner)
    assert pipeline.spoken == ["First.", "Second.", "Third."]
    assert pipeline._voice.cancelled == []

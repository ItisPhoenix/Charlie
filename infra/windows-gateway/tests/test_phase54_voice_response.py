"""Phase 5.4 voice response tests (TEST/MOCK). No audio device or live runtime."""
from __future__ import annotations

from pathlib import Path

from charlie import voice_response as vr


class FakeVoice:
    def __init__(self):
        self.spoken = []
        self.cancelled = []

    def create_speech_owner(self, label):
        return {"label": label, "cancelled": False}

    def cancel_speech_owner(self, owner):
        self.cancelled.append(owner)


class FakePipeline:
    """Mimics the fixed VoicePipelineController owner semantics."""

    def __init__(self):
        self._voice = FakeVoice()
        self._speech_owner = None
        self.spoken = []

    def speak(self, text, emotion="neutral", *, speech_owner=None):
        previous = self._speech_owner
        if previous is not None and previous is not speech_owner:
            self._voice.cancel_speech_owner(previous)
        if speech_owner is None:
            speech_owner = self._voice.create_speech_owner("test")
        self._speech_owner = speech_owner
        self.spoken.append(text)


def test_single_line():
    assert vr.spoken_chunks("Done.") == ["Done."]


def test_multi_line_full_reply_preserved():
    text = "First point.\nSecond point.\nThird point."
    chunks = vr.spoken_chunks(text)
    assert " ".join(chunks) == "First point. Second point. Third point."
    assert all("point" in chunk for chunk in chunks)


def test_streaming_chunks_enqueued_once_in_order():
    pipeline = FakePipeline()
    chunks = vr.spoken_chunks("One. Two. Three. Four.")
    count = vr.enqueue_response(pipeline, chunks)
    assert count == len(chunks)
    assert pipeline.spoken == chunks
    assert pipeline._voice.cancelled == []


def test_no_last_line_truncation():
    text = "A long first line with context.\nA second line with more context.\nFinal line."
    prepared = vr.prepare_spoken_response(text)
    assert prepared.startswith("A long first line")
    assert "Final line." in prepared
    assert prepared.count("context") == 2


def test_short_preference_uses_deliberate_summary_only():
    text = " ".join([f"Sentence {i} has detail." for i in range(30)])
    summary_calls = []

    def summarizer(value):
        summary_calls.append(value)
        return "Concise spoken answer."

    result = vr.prepare_spoken_response(text, short_preference=True, summarizer=summarizer)
    assert result == "Concise spoken answer."
    assert summary_calls == [vr.strip_non_speech(text)]


def test_explicit_detailed_request_keeps_full_reply():
    text = "\n".join(f"Detail {i} is important." for i in range(12))
    result = vr.prepare_spoken_response(
        text,
        short_preference=True,
        explicit_detailed=True,
        summarizer=lambda _: "Should not be used.",
    )
    assert result.count("important") == 12


def test_internal_reasoning_and_tool_output_removed():
    text = "<think>secret reasoning</think>\nTOOL: shell whoami\nReal answer."
    prepared = vr.prepare_spoken_response(text)
    assert "secret reasoning" not in prepared
    assert "TOOL:" not in prepared
    assert prepared == "Real answer."


def test_pipeline_owner_fix_present_in_source():
    source = (Path(__file__).resolve().parents[1] / "charlie" / "voice_pipeline.py").read_text(encoding="utf-8")
    assert "previous is not speech_owner" in source
    assert "only the last line spoken" in source


def test_ptt_hotkey_behavior_untouched():
    # PTT binding lives in main.py; this development work must not redefine it.
    touched = (Path(__file__).resolve().parents[1] / "charlie" / "voice_response.py").read_text(encoding="utf-8")
    assert "ptt_hotkey" not in touched
    assert "Alt+K" not in touched

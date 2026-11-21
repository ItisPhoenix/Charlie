"""Bridge canonical Charlie events to the lightweight Windows notch.

The notch is a display and three buttons only. This module owns the state
snapshot and the sole command file; commands are a fixed whitelist and are
applied to the existing VoiceEngine, never interpreted as instructions.
"""
from __future__ import annotations

import asyncio
import json
import logging
import os
import time
from pathlib import Path
from typing import Any, Optional

logger = logging.getLogger("charlie.notch_bridge")

_COMMANDS = frozenset({"ptt_start", "ptt_stop", "ptt_cancel", "mic_toggle", "stop"})
_TRANSCRIPT_TTL_S = 8.0


def charlie_dir() -> Path:
    return Path(os.environ["LOCALAPPDATA"]) / "Charlie"


def state_path() -> Path:
    return charlie_dir() / "charlie-notch-state.json"


def command_path() -> Path:
    return charlie_dir() / "charlie-notch-command.json"


def _write_json(path: Path, payload: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temp = path.with_suffix(path.suffix + ".tmp")
    temp.write_text(json.dumps(payload, separators=(",", ":")), encoding="utf-8")
    os.replace(temp, path)


class NotchBridge:
    def __init__(self, voice: Any, *, rakazo_client: Any = None,
                 voice_backend: str = "auto", show_transcript: bool = False) -> None:
        self.voice = voice
        self.rakazo_client = rakazo_client
        self.voice_backend = voice_backend
        self.show_transcript = show_transcript
        self.state = "idle"
        self.transcript = ""
        self._transcript_until = 0.0
        self.publish()

    def _device_state(self) -> tuple[bool, str]:
        from charlie.device_gateway import read_gateway_status

        data = read_gateway_status()
        status = str(data.get("state") or "unknown")
        return status == "connected", status

    def publish(self) -> None:
        device_ok, device_state = self._device_state()
        voice_ok = bool(self.voice is not None and getattr(self.voice, "is_ready", False))
        backend_ok = voice_ok and (
            self.voice_backend != "rakazo"
            or bool(self.rakazo_client is not None and getattr(self.rakazo_client, "route", None))
        )
        transcript = self.transcript if time.monotonic() < self._transcript_until else ""
        if not self.show_transcript:
            transcript = ""
        _write_json(state_path(), {
            "state": self.state,
            "voice": voice_ok,
            "device": device_ok,
            "device_state": device_state,
            "backend": backend_ok,
            "ready": voice_ok and device_ok and backend_ok and self.state == "idle",
            "transcript": transcript[:160],
            "mic_muted": bool(getattr(self.voice, "mic_muted", False)),
            "ts": time.time(),
        })

    def on_event(self, envelope: dict) -> None:
        kind = str(envelope.get("type") or "")
        payload = envelope.get("payload") if isinstance(envelope.get("payload"), dict) else {}
        state: Optional[str] = None
        if kind == "charlie_state":
            state = payload.get("state")
        elif kind in {"vad_start", "wake_word", "ptt_start", "mic_state"}:
            state = "listening"
        elif kind == "transcript":
            state = "transcribing"
            if self.show_transcript:
                self.transcript = str(payload.get("text") or "")[:160]
                self._transcript_until = time.monotonic() + _TRANSCRIPT_TTL_S
        elif kind in {"thinking", "thinking_update"}:
            state = "thinking"
        elif kind == "speaking_start":
            state = "speaking"
        elif kind in {"tool_call", "terminal_execute_request", "browser_task_started"}:
            state = "executing"
        elif kind == "tool_approval_request":
            state = "approval"
        elif kind in {"speaking_stop", "response_done", "ptt_cancel", "tool_approval_resolved"}:
            state = "idle"
        if state:
            self.state = str(state)
        self.publish()

    def _apply(self, action: str) -> None:
        voice = self.voice
        if voice is None:
            return
        if action == "ptt_start":
            voice.start_ptt()
        elif action == "ptt_stop":
            voice.stop_ptt()
        elif action == "ptt_cancel":
            voice.cancel_ptt()
        elif action == "mic_toggle":
            voice.set_mic_state(not bool(getattr(voice, "mic_muted", False)))
        elif action == "stop":
            voice.cancel_ptt()
            voice.stop_tts()
        self.publish()

    async def poll_commands(self) -> None:
        """Apply one whitelisted command per file, then remove the file."""
        while True:
            try:
                path = command_path()
                if path.exists():
                    try:
                        payload = json.loads(path.read_text(encoding="utf-8"))
                    except (OSError, ValueError):
                        payload = None
                    if isinstance(payload, dict) and payload.get("action") in _COMMANDS:
                        action = str(payload["action"])
                        logger.info("notch control applied | action=%s", action)
                        self._apply(action)
                    path.unlink(missing_ok=True)
            except Exception:
                logger.debug("notch command poll failed", exc_info=True)
            await asyncio.sleep(0.25)

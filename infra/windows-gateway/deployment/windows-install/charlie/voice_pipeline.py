"""Phase 5.3 Windows voice session orchestration.

One authoritative owner for input mode, microphone-active state, transcript
dedupe and speech serialization. It wraps the existing VoiceEngine; it never
reasons, submits to Ubuntu, or starts a second assistant.
"""
from __future__ import annotations

import inspect
import logging
import threading
import time
from enum import Enum
from typing import Any, Callable, Optional

logger = logging.getLogger("charlie.voice_pipeline")


class VoiceMode(str, Enum):
    PTT = "ptt"
    WAKE = "wake"
    CONTINUOUS = "continuous"


class VoiceState(str, Enum):
    IDLE = "idle"
    LISTENING = "listening"
    TRANSCRIBING = "transcribing"
    THINKING = "thinking"
    SPEAKING = "speaking"
    ERROR = "error"
    OFFLINE = "offline"


class VoicePipelineController:
    """Single owner of the Windows voice turn lifecycle.

    Downstream submission stays in main.py (which owns turn allocation and the
    authenticated Rakazo route). This controller only decides whether a
    transcript is new, which state the microphone is in, and which speech
    owner may currently play.
    """

    def __init__(
        self,
        config: Any,
        *,
        emit: Optional[Callable[[str, dict], None]] = None,
        dedupe_window: float = 20.0,
        clock: Optional[Callable[[], float]] = None,
    ) -> None:
        raw_mode = str(getattr(config, "voice_input_mode", "ptt") or "ptt").lower()
        try:
            self.mode = VoiceMode(raw_mode)
        except ValueError:
            logger.warning("unknown voice input mode %r; using ptt", raw_mode)
            self.mode = VoiceMode.PTT
        self.dedupe_window = float(dedupe_window)
        self._clock = clock or time.monotonic
        self._emit = emit
        self._lock = threading.RLock()
        self._voice: Any = None
        self._submit: Optional[Callable[..., None]] = None
        self._submit_mode: Optional[str] = None
        self._state = VoiceState.LISTENING if self.mode is VoiceMode.CONTINUOUS else VoiceState.IDLE
        self._ptt_pressed = False
        self._active_turn_id: Optional[str] = None
        self._error: Optional[str] = None
        self._seen_utterances: dict[str, float] = {}
        self._seen_texts: dict[str, float] = {}
        self._speech_owner: Any = None
        self._speech_counter = 0

    # -- wiring ------------------------------------------------------------

    def attach(self, voice: Any) -> None:
        """Attach the canonical VoiceEngine (also used after a voice reload)."""
        with self._lock:
            self._voice = voice
        if self.mode is VoiceMode.CONTINUOUS:
            self._set_state(VoiceState.LISTENING)

    def set_submit(self, submit: Callable[..., None]) -> None:
        with self._lock:
            self._submit = submit
            self._submit_mode = None

    def snapshot(self) -> dict:
        with self._lock:
            listening = self._state in (VoiceState.LISTENING, VoiceState.TRANSCRIBING)
            return {
                "mode": self.mode.value,
                "state": self._state.value,
                "mic_active": listening,
                "ptt_pressed": self._ptt_pressed,
                "active_turn_id": self._active_turn_id,
                "error": self._error,
            }

    # -- event/state plumbing ----------------------------------------------

    def _emit_event(self, event_type: str, payload: dict) -> None:
        if self._emit is None:
            return
        try:
            self._emit(event_type, dict(payload))
        except Exception:
            logger.debug("voice pipeline event emit failed | type=%s", event_type, exc_info=True)

    def _set_state(self, state: VoiceState) -> None:
        with self._lock:
            self._state = state
            if state in (VoiceState.IDLE, VoiceState.ERROR, VoiceState.OFFLINE):
                self._active_turn_id = None
            snapshot = self.snapshot()
            mic_muted = None
            if self._voice is not None:
                try:
                    mic_muted = bool(self._voice.get_mic_state().get("mic_muted"))
                except Exception:
                    mic_muted = None
        payload = dict(snapshot)
        if mic_muted is not None:
            payload["mic_muted"] = mic_muted
        self._emit_event("mic_state", payload)

    def _fail(self, component: str, exc: BaseException) -> None:
        detail = f"{type(exc).__name__}: {str(exc)[:160]}"
        with self._lock:
            self._error = f"{component}: {detail}"
            self._ptt_pressed = False
        logger.warning("voice_pipeline_failed | component=%s | %s", component, detail)
        self._set_state(VoiceState.ERROR if component != "submission_network" else VoiceState.OFFLINE)

    # -- input actions ------------------------------------------------------

    def ptt_press(self) -> None:
        """Hold-to-talk start. Works in every mode, with or without wake word."""
        with self._lock:
            if self._ptt_pressed:
                return
            self._ptt_pressed = True
        # Barge-in: a new spoken turn must not be drowned out by old speech.
        self.cancel_speech()
        self._set_state(VoiceState.LISTENING)
        self._emit_event("ptt_start", {})
        if self._voice is not None:
            try:
                self._voice.start_ptt()
            except Exception as exc:
                self._fail("microphone_start", exc)

    def ptt_release(self) -> None:
        with self._lock:
            if not self._ptt_pressed:
                return
            self._ptt_pressed = False
        self._set_state(VoiceState.TRANSCRIBING)
        self._emit_event("ptt_stop", {})
        if self._voice is not None:
            try:
                self._voice.stop_ptt()
            except Exception as exc:
                self._fail("microphone_stop", exc)

    def ptt_cancel(self) -> None:
        with self._lock:
            self._ptt_pressed = False
        if self._voice is not None:
            try:
                self._voice.cancel_ptt()
            except Exception as exc:
                logger.warning("ptt cancel failed | %s", exc)
        self.cancel_speech()
        self._emit_event("ptt_cancel", {})
        self._set_state(VoiceState.LISTENING if self.mode is VoiceMode.CONTINUOUS else VoiceState.IDLE)

    def on_wake_word(self) -> None:
        """Wake-word detection opens the voice session; PTT stays independent."""
        self.cancel_speech()
        self._set_state(VoiceState.LISTENING)
        self._emit_event("wake_word", {})

    # -- transcript ingress -------------------------------------------------

    def _prune(self, now: float) -> None:
        for store in (self._seen_utterances, self._seen_texts):
            for key in [k for k, t in store.items() if now - t >= self.dedupe_window]:
                del store[key]

    def on_transcript(self, text: str, diagnostic_metadata: Optional[dict] = None) -> bool:
        """Return True only for a new transcript that may start a Charlie turn."""
        text = (text or "").strip()
        if not text:
            return False
        metadata = diagnostic_metadata if isinstance(diagnostic_metadata, dict) else {}
        utterance_id = metadata.get("utterance_id")
        utterance_key = str(utterance_id) if utterance_id else None
        normalized = " ".join(text.lower().split())
        now = self._clock()

        with self._lock:
            self._prune(now)
            if utterance_key and utterance_key in self._seen_utterances:
                logger.info("duplicate ASR utterance suppressed | id=%s", utterance_key)
                return False
            previous = self._seen_texts.get(normalized)
            if previous is not None and now - previous < self.dedupe_window:
                logger.info("duplicate transcript suppressed | age=%.1fs", now - previous)
                return False
            # Claim before dispatch: re-entrant callbacks cannot submit twice.
            if utterance_key:
                self._seen_utterances[utterance_key] = now
            self._seen_texts[normalized] = now
            self._active_turn_id = utterance_key
            submit = self._submit
            submit_mode = self._submit_mode
            if submit_mode is None and submit is not None:
                try:
                    inspect.signature(submit).bind("text", diagnostic_metadata={})
                    submit_mode = "keyword"
                except TypeError:
                    try:
                        inspect.signature(submit).bind("text", {})
                        submit_mode = "positional"
                    except TypeError:
                        submit_mode = "text"
                self._submit_mode = submit_mode
        # main.py emits the canonical "transcript" event when it allocates the
        # turn; emitting here too would duplicate it in every observer.
        self._set_state(VoiceState.THINKING)

        if submit is None:
            return True
        try:
            if submit_mode == "keyword":
                submit(text, diagnostic_metadata=metadata)
            elif submit_mode == "positional":
                submit(text, metadata)
            else:
                submit(text)
            return True
        except Exception as exc:
            with self._lock:
                if utterance_key:
                    self._seen_utterances.pop(utterance_key, None)
                self._seen_texts.pop(normalized, None)
            self._fail("submission", exc)
            return False

    # -- output serialization ------------------------------------------------

    def speak(self, text: str, emotion: str = "neutral", *, speech_owner: Any = None) -> None:
        """Queue speech under one owner; a new turn cancels the previous one."""
        voice = self._voice
        if voice is None or not (text or "").strip():
            return
        with self._lock:
            previous = self._speech_owner
            # A streamed reply calls speak() once per sentence. Those chunks are
            # one turn and must share one owner; cancelling the same owner here
            # made earlier chunks drop out and left only the last line spoken.
            if previous is not None and previous is not speech_owner:
                try:
                    voice.cancel_speech_owner(previous)
                except Exception:
                    logger.debug("previous speech owner cancel failed", exc_info=True)
            if speech_owner is None:
                self._speech_counter += 1
                speech_owner = voice.create_speech_owner(f"voice-pipeline-{self._speech_counter}")
            self._speech_owner = speech_owner
            # A previous barge-in may still have the global stop flag raised;
            # the prior owner is cancelled, so a new turn must speak.
            try:
                voice.stop_tts_event.clear()
            except Exception:
                pass
        self._set_state(VoiceState.SPEAKING)
        try:
            voice.speak(text, emotion, speech_owner=speech_owner)
        except Exception as exc:
            self._fail("tts", exc)

    def cancel_speech(self) -> None:
        voice = self._voice
        with self._lock:
            owner = self._speech_owner
            self._speech_owner = None
        if owner is not None and voice is not None:
            try:
                voice.cancel_speech_owner(owner)
            except Exception:
                logger.debug("speech owner cancel failed", exc_info=True)

    def on_response_done(self) -> None:
        self.cancel_speech()
        if self._state not in (VoiceState.ERROR, VoiceState.OFFLINE):
            self._set_state(VoiceState.LISTENING if self.mode is VoiceMode.CONTINUOUS else VoiceState.IDLE)

    # -- recovery -----------------------------------------------------------

    def on_mic_error(self, exc: BaseException) -> None:
        self._fail("microphone", exc)

    def on_network_error(self, exc: BaseException) -> None:
        self._fail("submission_network", exc)

    def recover(self) -> None:
        with self._lock:
            self._error = None
            self._seen_utterances.clear()
            self._seen_texts.clear()
        self._set_state(VoiceState.LISTENING if self.mode is VoiceMode.CONTINUOUS else VoiceState.IDLE)

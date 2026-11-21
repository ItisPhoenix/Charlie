"""Charlie voice engine -- VAD, ASR, TTS (Kokoro), audio I/O.

All text arriving at speak() passes through _humanize_text() before
phonemization. This is the single control point for prosody and pacing.
"""

import asyncio
import atexit
import inspect
import logging
import math
import multiprocessing as mp
import os
import queue
import re
import threading
import time
import urllib.request
from collections import deque
from dataclasses import dataclass
from typing import Any, Callable, Optional
from uuid import uuid4

import numpy as np
import sounddevice as sd
from kokoro_onnx import Kokoro

from charlie.asr_worker import asr_worker_process
from charlie.core import strip_internal_reasoning
from charlie.events import EventMeta, EventSource
from charlie.text_utils import normalize_rupee_amounts
from charlie.voice_diagnostics import VoiceDiagnostics, VoiceDiagnosticTrace
from charlie.wake_word import WakeWordDetector

logger = logging.getLogger("charlie.voice")

PROCESSING_SAMPLE_RATE = 16000
CAPTURE_BLOCK_SIZE = 1024


# --- Owned ASR worker lifetime -------------------------------------------------
# Every ASR worker this module spawns is tracked here so a shutdown path that
# never reaches VoiceEngine.stop() still reclaims the child observably.
#
# This parent-side net covers *graceful* interpreter exit only. A hard parent
# kill (Stop-Process -Force / taskkill /F / os._exit) skips atexit entirely, so
# it is deliberately NOT the primary mechanism -- that is the child-side
# watchdog in charlie.asr_worker, which is the only thing that can observe a
# parent the parent can no longer clean up after.
_live_asr_processes: "set[mp.process.BaseProcess]" = set()
_asr_supervisor_registered = False


def _asr_process_alive(process: Optional[mp.process.BaseProcess]) -> bool:
    if process is None:
        return False
    try:
        return bool(process.is_alive())
    except Exception:
        return False


def _terminate_asr_process(process: Optional[mp.process.BaseProcess], reason: str) -> bool:
    """Bounded terminate -> join -> kill -> join of an owned ASR worker.

    Returns True only when the child is observed gone, so callers never report
    a clean teardown they did not witness.
    """

    if not _asr_process_alive(process):
        return True
    logger.warning(
        "ASR worker reclaim | pid=%s | reason=%s",
        getattr(process, "pid", None),
        reason,
    )
    for step in ("terminate", "kill"):
        try:
            if step == "terminate":
                process.terminate()
            else:
                killer = getattr(process, "kill", None)
                if not callable(killer):
                    break
                killer()
        except Exception as exc:
            logger.warning("ASR worker %s failed: %s", step, exc)
            continue
        try:
            process.join(timeout=1.0)
        except Exception as exc:
            logger.warning("ASR worker join after %s failed: %s", step, exc)
            continue
        if not _asr_process_alive(process):
            return True
    return not _asr_process_alive(process)


def _register_asr_process(process: mp.process.BaseProcess) -> None:
    global _asr_supervisor_registered
    _live_asr_processes.add(process)
    if not _asr_supervisor_registered:
        atexit.register(_reclaim_live_asr_processes)
        _asr_supervisor_registered = True


def _forget_asr_process(process: Optional[mp.process.BaseProcess]) -> None:
    if process is not None:
        _live_asr_processes.discard(process)


def _reclaim_live_asr_processes() -> None:
    for process in list(_live_asr_processes):
        if not _terminate_asr_process(process, "atexit"):
            logger.error(
                "ASR worker still alive after bounded reclaim | pid=%s",
                getattr(process, "pid", None),
            )
        else:
            _live_asr_processes.discard(process)

# --- TTS text humanization constants ---
_MIN_TEXT_LEN = 3
_ECHO_WINDOW_SEC = 2.0
# Sentinel pushed to playback_queue after every chunk of a single TTS run has
# been enqueued. Lets the playback worker distinguish "utterance fully spoken"
# from momentary inter-chunk queue gaps.
_TTS_RUN_END = object()
_TTS_DELIVERY_TERMINAL_STATES = {
    "speech_cancelled",
    "speech_failed",
    "playback_completed",
    "playback_interrupted",
    "playback_failed",
    "playback_uncertain",
}
# Tags a chime item in playback_queue so it skips TTS state bookkeeping.
_CHIME_ITEM = object()
_LONG_SENTENCE_CHARS = 250
_SENTENCE_SPLIT_RE = re.compile(r"(?<=[.!?,;])\s+")
# Emphasis markers must never reach TTS, or the synthesiser says "asterisk".
_EMPHASIS_RE = re.compile(r"(?<!\w)([*_]{1,2})(?=\S)(.+?)(?<=\S)\1(?!\w)", re.S)
_MARKDOWN_LINE_RE = re.compile(r"(?m)^[ \t]{0,3}(?:[-*+]|\d+[.)])[ \t]+")
_MARKDOWN_HEADING_RE = re.compile(r"(?m)^[ \t]{0,3}#{1,6}[ \t]*")


def strip_emphasis(text: str) -> str:
    """Remove markdown emphasis, bullets and headings for spoken output."""
    text = _EMPHASIS_RE.sub(r"\2", text)
    text = _MARKDOWN_HEADING_RE.sub("", text)
    return _MARKDOWN_LINE_RE.sub("", text)
_ASR_WORKER_STAGE_MESSAGE = "asr_worker_stage"
_ASR_WORKER_STALL_THRESHOLD_S = 9.0
_ASR_WORKER_WATCHDOG_INTERVAL_S = 0.5
_VAD_NOISE_CALIBRATION_SECONDS = 1.5
_VAD_NOISE_PERCENTILE = 20.0
_VAD_NOISE_MULTIPLIER = 4.0
_VAD_MIN_EFFECTIVE_THRESHOLD = 0.01


class _TTSSpeechOwner:
    """Per-turn cancellation token carried with speech through playback."""

    def __init__(self, owner_id: str) -> None:
        self.owner_id = owner_id
        self._lock = threading.Lock()
        self._cancelled = False

    @property
    def is_cancelled(self) -> bool:
        with self._lock:
            return self._cancelled

    def cancel(self) -> None:
        with self._lock:
            self._cancelled = True

    def start_if_active(self, start_playback: Callable[[], None]) -> bool:
        # Linearize cancellation against the playback start. If start wins,
        # cancel returns only after sd.play has begun; that chunk is already
        # playing and cannot be preempted by a queue discard.
        with self._lock:
            if self._cancelled:
                return False
            start_playback()
            return True


@dataclass(frozen=True)
class VoiceShutdownResult:
    """Truthful bounded-shutdown outcome for all VoiceEngine-owned resources."""

    quiescent: bool
    alive_threads: tuple[str, ...] = ()
    asr_process_alive: Optional[bool] = None
    diagnostics_worker_alive: Optional[bool] = None
    # Accumulated diagnostics; recovered errors do not override current truth.
    errors: tuple[str, ...] = ()


class _CaptureRateAdapter:
    """Stateful native-capture to canonical-processing-rate adapter."""

    def __init__(self, capture_sample_rate: int, processing_sample_rate: int = PROCESSING_SAMPLE_RATE):
        self.capture_sample_rate = int(capture_sample_rate)
        self.processing_sample_rate = int(processing_sample_rate)
        if self.capture_sample_rate <= 0 or self.processing_sample_rate <= 0:
            raise ValueError("audio sample rates must be positive")
        self.resampling_active = self.capture_sample_rate != self.processing_sample_rate
        self._resampler = None
        if self.resampling_active:
            from av.audio.resampler import AudioResampler

            self._resampler = AudioResampler(
                format="flt",
                layout="mono",
                rate=self.processing_sample_rate,
            )

    @staticmethod
    def _frames_to_samples(frames) -> np.ndarray:
        if not frames:
            return np.empty(0, dtype=np.float32)
        chunks = [np.asarray(frame.to_ndarray(), dtype=np.float32).reshape(-1) for frame in frames]
        return chunks[0] if len(chunks) == 1 else np.concatenate(chunks)

    def process(self, samples: np.ndarray) -> np.ndarray:
        mono = np.asarray(samples, dtype=np.float32).reshape(-1)
        if mono.size == 0 or self._resampler is None:
            return mono
        from av.audio.frame import AudioFrame

        frame = AudioFrame.from_ndarray(mono.reshape(1, -1), format="flt", layout="mono")
        frame.sample_rate = self.capture_sample_rate
        return self._frames_to_samples(self._resampler.resample(frame))

    def flush(self) -> np.ndarray:
        if self._resampler is None:
            return np.empty(0, dtype=np.float32)
        return self._frames_to_samples(self._resampler.resample(None))


# Ellipsis patterns
_RE_ELLIPSIS = re.compile(r"\.{4,}")
_RE_DOTS = re.compile(r"(?<!\.)\.(?!\.)(\s*\.)+")  # loose dots -> single period

# Repeated punctuation (keep max 1)
_RE_REPEATED_EXCL = re.compile(r"!{2,}")
_RE_REPEATED_QUES = re.compile(r"\?{2,}")

# Dashes as clause breaks (em dash, en dash, double hyphen)
_RE_EM_DASH = re.compile(r"\s*\u2014\s*")
_RE_EN_DASH = re.compile(r"\s*\u2013\s*")
_RE_DOUBLE_HYPHEN = re.compile(r"\s*--\s*")

# LLM formatting artifacts
_RE_LIST_BULLET = re.compile(r"^[\s]*[-*+]\s+", re.MULTILINE)  # "- item" or "* item"
_RE_NUMBERED_LIST = re.compile(r"^[\s]*\d+[.)]\s+", re.MULTILINE)  # "1. item"
_RE_HASH_HEADER = re.compile(r"^#{1,6}\s+", re.MULTILINE)  # "## Header"
_RE_BOLD_ITALIC = re.compile(r"[*_]{1,3}(\S.*?\S)[*_]{1,3}")  # *bold* or _italic_
_RE_INLINE_CODE = re.compile(r"`([^`]+)`")
_RE_BACKTICK_WRAP = re.compile(r"^`|`$")
_RE_TRAILING_PUNCT_NO_SPACE = re.compile(r"([.!?])([A-Z])")

# Wrapper quotes from LLM output: "Hello world" -> Hello world
_RE_WRAPPER_QUOTES = re.compile(r'^\s*["\u201c\u201d]\s*(.+?)\s*["\u201c\u201d]\s*$')

# Preserve spoken facts inside asides, including GPU/RAM specifications.
_RE_PAREN_SHORT = re.compile(r"\(([^)]{1,40})\)")
_RE_PAREN_LONG = re.compile(r"\(([^)]{41,})\)")  # long aside -> keep content

# Contraction fixes for TTS naturalness
_CONTRACTIONS = {
    "i am": "I'm",
    "you are": "you're",
    "we are": "we're",
    "they are": "they're",
    "it is": "it's",
    "that is": "that's",
    "there is": "there's",
    "there are": "there's",
    "what is": "what's",
    "what are": "what's",
    "who is": "who's",
    "who are": "who's",
    "cannot": "can't",
    "do not": "don't",
    "does not": "doesn't",
    "did not": "didn't",
    "will not": "won't",
    "would not": "wouldn't",
    "could not": "couldn't",
    "should not": "shouldn't",
    "is not": "isn't",
    "are not": "aren't",
    "was not": "wasn't",
    "were not": "weren't",
    "have not": "haven't",
    "has not": "hasn't",
    "had not": "hadn't",
}


class VoiceEngine:
    def __init__(
        self,
        config,
        on_speech: Callable[..., None],
        on_tts_start: Optional[Callable[[], None]] = None,
        on_tts_stop: Optional[Callable[[], None]] = None,
        on_speech_onset: Optional[Callable[..., None]] = None,
        session_id_provider: Optional[Callable[[], Optional[str]]] = None,
    ):
        self.config = config
        self.on_speech = on_speech
        self._speech_callback_mode = self._resolve_speech_callback_mode(on_speech)
        self._on_tts_start = on_tts_start
        self._on_tts_stop = on_tts_stop
        self._on_speech_onset = on_speech_onset
        self._session_id_provider = session_id_provider
        self.is_speaking = threading.Event()
        self.tts_active = threading.Event()
        self.stop_event = threading.Event()
        self.stop_tts_event = threading.Event()
        self._speech_delivery_lock = threading.RLock()
        self._pending_speech_deliveries: dict[str, dict[str, Any]] = {}
        self._tts_cancel_lock = threading.Lock()
        self._tts_loop: Optional[asyncio.AbstractEventLoop] = None
        self._tts_task: Optional[asyncio.Task] = None
        self._stopped = False
        self._shutdown_result: Optional[VoiceShutdownResult] = None
        self._shutdown_errors: list[str] = []
        self.tts_queue: queue.Queue = queue.Queue()
        self.playback_queue: queue.Queue = queue.Queue()
        self.tts_lock = threading.Lock()
        # Set for real in _run(); stop() checks this before start() has run
        # (or if opening the audio device failed), so it must exist here too.
        self.audio_stream = None
        self.input_thread = None
        self.tts_worker = None
        self.playback_worker = None
        self.asr_poller_thread = None
        self._readiness_event = threading.Event()
        self._readiness_lock = threading.Lock()
        self._readiness_status = "starting"
        self._readiness_error: Optional[str] = None
        self._audio_device_info: dict = {
            "capture_sample_rate": None,
            "processing_sample_rate": PROCESSING_SAMPLE_RATE,
            "resampling_active": False,
            "input_stream_started": False,
        }
        self._capture_rate_adapter: Optional[_CaptureRateAdapter] = None
        self._processing_frame_buffer = np.empty(0, dtype=np.float32)
        self._last_speech_time = 0.0
        self._last_speech_text = ""
        self.current_speech_text = ""
        self._last_speech_end = 0.0
        # Union of words spoken across every speak() chunk of the current
        # reply, not just the most recent chunk -- a long reply spans many
        # speak() calls (one per sentence flush), and the mic can pick up
        # any part of it, not only the last one.
        self._recent_spoken_words: set = set()
        self.speech_echo_window = _ECHO_WINDOW_SEC
        self._event_emit_lock = threading.Lock()
        self._event_emit_futures: set = set()

        # Speaker output state.
        # `muted` silences TTS playback; `volume` is a 0.0-1.0 linear gain
        # applied to the audio samples before they reach the output device.
        self.muted: bool = False
        self.volume: float = 1.0

        # Microphone input state. `mic_muted` drops captured frames before
        # they reach ASR so the assistant stops listening without killing the
        # audio device. Distinct from `muted`, which only affects speakers.
        self.mic_muted: bool = False
        self._ptt_lock = threading.Lock()
        self._ptt_active = False
        self._ptt_stop_requested = False
        self._ptt_chunks: list[np.ndarray] = []
        self._ptt_trace: Optional[VoiceDiagnosticTrace] = None

        # Voice diagnostics are a sidecar. They never write to session/memory
        # stores and remain inactive unless explicitly enabled at runtime.
        self.voice_diagnostics = VoiceDiagnostics.from_env()
        self._utterance_traces: dict[str, VoiceDiagnosticTrace] = {}
        self._diagnostic_context_lock = threading.Lock()
        self._diagnostic_context: Optional[VoiceDiagnosticTrace] = None

        # ASR state
        self.asr_input_queue: mp.Queue = mp.Queue(maxsize=8)
        self.asr_output_queue: mp.Queue = mp.Queue(maxsize=8)
        self.asr_process = None
        self._partial_pending = False
        self._partial_utterance_id: Optional[str] = None
        self._partial_last_submit = 0.0
        self._asr_readiness_lock = threading.Lock()
        self._asr_readiness_status = "starting"
        self._asr_readiness_error: Optional[str] = None
        self.asr_startup_metrics: dict = {}
        self._asr_worker_state_lock = threading.Lock()
        self._asr_worker_inflight: Optional[dict] = None
        self._asr_worker_latest_dequeued_utterance_id: Optional[str] = None
        self._asr_worker_last_output_activity_monotonic: Optional[float] = None
        self._asr_worker_last_watchdog_monotonic = 0.0
        self._asr_worker_stall_warning_key = None

        # Load Kokoro TTS
        self._ensure_models()
        self.kokoro = Kokoro(
            os.path.join(config.kokoro_model_dir, "kokoro-v1.0.onnx"),
            os.path.join(config.kokoro_model_dir, "voices-v1.0.bin"),
        )
        self.barge_in_enabled: bool = bool(getattr(config, "enable_barge_in", True))

        # Wake word state
        self._wake_word_detector: Optional[WakeWordDetector] = None
        self._wake_word_active: bool = False  # True = in active session after wake word
        self._last_activity_time: float = 0.0
        self._on_wake_word: Optional[Callable[[], None]] = None

    @staticmethod
    def _resolve_speech_callback_mode(callback: Callable[..., None]) -> str:
        """Select compatibility-preserving metadata delivery for on_speech."""

        try:
            signature = inspect.signature(callback)
        except (TypeError, ValueError):
            return "text"
        try:
            signature.bind("text", {})
            return "positional"
        except TypeError:
            try:
                signature.bind("text", diagnostic_metadata={})
                return "keyword"
            except TypeError:
                return "text"

    def set_diagnostic_context(self, trace: Optional[VoiceDiagnosticTrace]) -> None:
        """Associate future TTS enqueues with the currently active voice turn."""

        with self._diagnostic_context_lock:
            self._diagnostic_context = trace

    def _current_diagnostic_context(self) -> Optional[VoiceDiagnosticTrace]:
        with self._diagnostic_context_lock:
            return self._diagnostic_context

    def _record_speech_delivery(self, delivery: Optional[dict[str, Any]], state: str, **fields) -> None:
        if delivery is None:
            return
        with self._speech_delivery_lock:
            if delivery.get("terminal"):
                return
            if state == "playback_started" and delivery.get("playback_started"):
                return
            delivery["state"] = state
            if state in _TTS_DELIVERY_TERMINAL_STATES:
                delivery["terminal"] = not (
                    state == "speech_failed" and delivery.get("audio_chunks_queued", 0) > 0
                )
                if delivery["terminal"]:
                    self._pending_speech_deliveries.pop(delivery["speech_id"], None)
            if state == "playback_started":
                delivery["playback_started"] = True
            event_fields = {"speech_id": delivery["speech_id"], **fields}
            logger.info("voice_speech_delivery | state=%s | fields=%s", state, event_fields)
            trace = delivery.get("trace")
            if trace is not None and self.voice_diagnostics.enabled:
                trace.mark(state, fields=event_fields)

    def _new_speech_delivery(self, text: str, trace: Optional[VoiceDiagnosticTrace]) -> dict[str, Any]:
        delivery: dict[str, Any] = {
            "speech_id": uuid4().hex,
            "trace": trace,
            "state": None,
            "terminal": False,
            "playback_started": False,
            "audio_chunks_queued": 0,
            "audio_chunks_completed": 0,
        }
        with self._speech_delivery_lock:
            self._pending_speech_deliveries[delivery["speech_id"]] = delivery
        self._record_speech_delivery(delivery, "text_received", text_chars=len(text))
        return delivery

    def _queue_tts_text(
        self,
        text: str,
        emotional_state: str,
        trace: Optional[VoiceDiagnosticTrace],
        speech_owner: Optional[_TTSSpeechOwner],
    ) -> None:
        delivery = self._new_speech_delivery(text, trace)
        with self._speech_delivery_lock:
            self.tts_queue.put((text, emotional_state, trace, speech_owner, delivery))
            self._record_speech_delivery(delivery, "speech_queued", text_chars=len(text))

    def _interrupt_speech_delivery(self, delivery: Optional[dict[str, Any]], reason: str) -> None:
        if delivery is None:
            return
        with self._speech_delivery_lock:
            state = "playback_interrupted" if delivery.get("playback_started") else "speech_cancelled"
            self._record_speech_delivery(delivery, state, reason=reason)

    def _drain_tts_queue(self, reason: str) -> None:
        while True:
            try:
                item = self.tts_queue.get_nowait()
            except queue.Empty:
                return
            delivery = item[4] if isinstance(item, tuple) and len(item) >= 5 else None
            self._interrupt_speech_delivery(delivery, reason)

    def _drain_playback_queue(self, reason: str) -> None:
        while True:
            try:
                item = self.playback_queue.get_nowait()
            except queue.Empty:
                return
            if isinstance(item, tuple) and item and item[0] is _TTS_RUN_END:
                delivery = item[2] if len(item) >= 3 else None
            else:
                delivery = item[6] if isinstance(item, tuple) and len(item) >= 7 else None
            self._interrupt_speech_delivery(delivery, reason)

    def set_wake_word_callback(self, cb: Callable[[], None]) -> None:
        """Register callback for wake-word detection events."""
        self._on_wake_word = cb

    def set_event_bus(self, bus: object) -> None:
        """Hand the voice engine a reference to the event bus so it can
        publish real-time audio levels from the playback/mic threads. Also
        captures the running event loop so audio threads can schedule emits."""
        self._event_bus = bus
        try:
            self._event_loop = asyncio.get_event_loop()
        except RuntimeError:
            self._event_loop = None

    @property
    def is_ready(self) -> bool:
        with self._readiness_lock:
            return self._readiness_status == "ready"

    def readiness_snapshot(self) -> dict:
        with self._readiness_lock:
            return {
                **self._audio_device_info,
                "status": self._readiness_status,
                "stream_open": self._readiness_status == "ready",
                "error": self._readiness_error,
            }

    def readiness_detail(self) -> str:
        snapshot = self.readiness_snapshot()
        if snapshot["status"] != "ready":
            error = snapshot.get("error") or "device initialization failed"
            return f"Microphone unavailable: {error}"
        if self.asr_ready:
            return "Microphone and ASR ready"
        if self.asr_readiness_status == "failed":
            return f"Microphone ready; {self.asr_readiness_detail()}"
        return "Microphone ready; ASR worker starting"

    @property
    def asr_readiness_status(self) -> str:
        with self._asr_readiness_lock:
            return self._asr_readiness_status

    @property
    def asr_ready(self) -> bool:
        return self.asr_readiness_status == "ready"

    def asr_readiness_detail(self) -> str:
        with self._asr_readiness_lock:
            status = self._asr_readiness_status
            error = self._asr_readiness_error
        if status == "ready":
            return "ASR worker ready"
        if status == "failed":
            return f"ASR unavailable: {error or 'worker initialization failed'}"
        return "ASR worker starting"

    def _set_asr_readiness(self, status: str, error: Optional[str] = None) -> None:
        with self._asr_readiness_lock:
            self._asr_readiness_status = status
            self._asr_readiness_error = error

    def _set_readiness(self, status: str, *, error: Optional[str] = None, device_info: Optional[dict] = None) -> None:
        with self._readiness_lock:
            self._readiness_status = status
            self._readiness_error = error
            if device_info:
                self._audio_device_info = {**self._audio_device_info, **device_info}
        self._readiness_event.set()

    def _emit_audio_level(self, level: float) -> None:
        """Publish a normalized 0.0-1.0 audio amplitude on the event bus.

        Throttled to ~50ms so a fast playback loop doesn't flood subscribers.
        Runs from audio threads; the bus lives on the async loop, so we
        schedule the emit there.
        """
        now = time.monotonic()
        last = getattr(self, "_last_level_emit", 0.0)
        if now - last < 0.05:
            return
        self._last_level_emit = now
        self._schedule_event_emit("audio_level", {"level": level})

    def _schedule_event_emit(self, event_type: str, payload: dict) -> None:
        with self._event_emit_lock:
            bus = getattr(self, "_event_bus", None)
            loop = getattr(self, "_event_loop", None)
            if bus is None or loop is None or self._stopped:
                return
            coroutine = bus.emit(event_type, payload, meta=EventMeta(source=EventSource.VOICE))
            try:
                future = asyncio.run_coroutine_threadsafe(coroutine, loop)
            except Exception:
                coroutine.close()
                logger.debug("%s emit failed", event_type, exc_info=True)
                return
            self._event_emit_futures.add(future)

        def _discard(completed) -> None:
            with self._event_emit_lock:
                self._event_emit_futures.discard(completed)

        future.add_done_callback(_discard)

    def _cancel_pending_event_emits(self) -> None:
        with self._event_emit_lock:
            futures = tuple(self._event_emit_futures)
            self._event_emit_futures.clear()
        for future in futures:
            future.cancel()

    def _emit_vad_start(self) -> None:
        """Publish speech-onset for runtime observers."""
        self._schedule_event_emit("vad_start", {})

    @staticmethod
    def _speech_continues(rms: float, threshold: float, noise_floor: Optional[float]) -> bool:
        """Use hysteresis after onset so quiet syllables do not end a phrase."""
        return rms > max(threshold * 0.5, (noise_floor or 0.0) * 3.0)

    def _submit_partial_asr(
        self, audio: "np.ndarray", sample_rate: int, utterance_id: str, capture_fields: Optional[dict] = None
    ) -> bool:
        # ponytail: whole-phrase previews reuse the worker; streaming ASR if long turns need lower latency.
        now = time.monotonic()
        if (not self.asr_ready or self._partial_pending or now - self._partial_last_submit < 1.0
                or len(audio) < sample_rate or self._queue_depth(self.asr_input_queue)):
            return False
        self._partial_pending = True
        self._partial_last_submit = now
        try:
            self.asr_input_queue.put_nowait((
                np.asarray(audio, dtype=np.float32).tobytes(), sample_rate,
                {
                    "is_partial": True,
                    "utterance_id": utterance_id,
                    "capture": capture_fields or {"capture_mode": "ptt"},
                },
            ))
        except queue.Full:
            self._partial_pending = False
            return False
        return True

    def _handle_partial_asr(self, result: tuple) -> None:
        self._partial_pending = False
        text, _, flags = result
        if text.strip() and flags.get("utterance_id") == self._partial_utterance_id:
            session_id = None
            if self._session_id_provider is not None:
                try:
                    session_id = self._session_id_provider()
                except Exception:
                    logger.debug("Could not resolve the current voice session for an interim transcript", exc_info=True)
            self._schedule_event_emit("transcript", {
                "text": text.strip(),
                "partial": True,
                "utterance_id": flags["utterance_id"],
                "session_id": session_id,
                "channel": "voice",
            })

    @staticmethod
    def _rms(samples: "np.ndarray") -> float:
        """Root-mean-square amplitude of a float32 audio buffer, 0.0-1.0."""
        arr = np.asarray(samples, dtype=np.float32)
        if arr.size == 0:
            return 0.0
        return float(np.sqrt(np.mean(np.square(arr))))

    @staticmethod
    def _effective_vad_threshold(configured_threshold: float, noise_rms_samples) -> float:
        """Adapt VAD to endpoint noise while retaining configured ceiling."""

        configured = float(configured_threshold)
        if configured <= 0 or not noise_rms_samples:
            return configured
        samples = np.asarray(noise_rms_samples, dtype=np.float32)
        samples = samples[np.isfinite(samples)]
        if samples.size == 0:
            return configured
        noise_floor = float(np.percentile(samples, _VAD_NOISE_PERCENTILE))
        return max(
            _VAD_MIN_EFFECTIVE_THRESHOLD,
            min(configured, noise_floor * _VAD_NOISE_MULTIPLIER),
        )

    @staticmethod
    def _speech_onset_confirmed(consecutive_loud_frames: int, required_frames: int = 2) -> bool:
        return consecutive_loud_frames >= required_frames

    @staticmethod
    def _speech_buffer_from_pre_roll(pre_roll_buffer: deque) -> list[np.ndarray]:
        """Start phrase with each buffered physical frame exactly once."""
        return list(pre_roll_buffer)

    @staticmethod
    def _should_end_speech(
        silence_duration: float,
        speech_duration: float,
        silence_timeout: float,
        phrase_min_duration: float,
        phrase_max_duration: float,
    ) -> bool:
        return speech_duration >= phrase_max_duration or (
            silence_duration >= silence_timeout and speech_duration >= phrase_min_duration
        )

    def _ensure_models(self):
        os.makedirs(self.config.kokoro_model_dir, exist_ok=True)
        base_url = "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0"
        files = {
            "kokoro-v1.0.onnx": f"{base_url}/kokoro-v1.0.onnx",
            "voices-v1.0.bin": f"{base_url}/voices-v1.0.bin",
        }
        for name, url in files.items():
            path = os.path.join(self.config.kokoro_model_dir, name)
            if not os.path.exists(path):
                logger.info(f"Downloading {name} for local use...")
                urllib.request.urlretrieve(url, path)

    def start(self):
        logger.info("Starting voice engine loops")
        self.voice_diagnostics.prime_gpu_async()
        self.input_thread = threading.Thread(
            target=self._run, daemon=True, name="VoiceInputLoop"
        )
        self.input_thread.start()
        # Voice start is not readiness. Wait for the input worker to acknowledge
        # physical stream open/failure before reporting subsystem health.
        if not self._readiness_event.wait(timeout=10.0):
            self._set_readiness("failed", error="microphone initialization timed out")
        self.tts_worker = threading.Thread(
            target=self._tts_worker_loop, daemon=True, name="TTSWorker"
        )
        self.tts_worker.start()
        self.playback_worker = threading.Thread(
            target=self._playback_worker, daemon=True, name="TTSPlayback"
        )
        self.playback_worker.start()
        self.asr_poller_thread = threading.Thread(
            target=self._asr_poller_loop, daemon=True
        )
        self.asr_poller_thread.start()

        # Initialize wake word detector if enabled
        if self.config.wake_word_enabled:
            try:
                self._wake_word_detector = WakeWordDetector(
                    classifier_path=self.config.wake_word_model_path,
                    threshold=self.config.wake_word_threshold,
                )
                if self._wake_word_detector.is_available:
                    self._wake_word_active = False  # start in waiting state
                    self._last_activity_time = time.time()
                    logger.info("Wake word detection enabled.")
                else:
                    self._wake_word_detector = None
                    logger.warning("Wake word detector unavailable; disabling.")
            except Exception as e:
                self._wake_word_detector = None
                logger.warning(f"Wake word init failed: {e}; disabling.")
        else:
            logger.info("Wake word detection disabled.")

        if self.is_ready and self.asr_ready:
            logger.info("Continuous listening mode active.")
        elif self.is_ready:
            logger.info("Microphone ready; VAD capture gated until ASR worker is ready.")
        else:
            logger.warning("Continuous listening unavailable: %s", self.readiness_detail())

    def stop(self) -> VoiceShutdownResult:
        """Shut down voice engine and report bounded quiescence truthfully."""
        if self._shutdown_result is not None:
            logger.info(
                "voice_shutdown_recheck | prior_quiescent=%s",
                self._shutdown_result.quiescent,
            )
        else:
            logger.info("voice_shutdown_begin")
        self._stopped = True
        errors: list[str] = []
        alive_threads: list[str] = []
        self.stop_event.set()
        self.stop_tts()
        self._event_bus = None
        self._event_loop = None
        self._cancel_pending_event_emits()
        if self.audio_stream is not None:
            try:
                self.audio_stream.close()
            except Exception as exc:
                errors.append(f"audio_stream.close: {type(exc).__name__}: {exc}")
                logger.debug("audio_stream close error", exc_info=True)
            else:
                self.audio_stream = None

        for name, thread in (
            ("voice_capture_thread", self.input_thread),
            ("tts_thread", self.tts_worker),
            ("playback_thread", self.playback_worker),
            ("asr_poller_thread", self.asr_poller_thread),
        ):
            try:
                if thread and thread.is_alive():
                    thread.join(timeout=1.0)
                thread_alive = bool(thread and thread.is_alive())
            except Exception as exc:
                thread_alive = True
                errors.append(f"{name}: {type(exc).__name__}: {exc}")
            if thread_alive:
                alive_threads.append(name)
            logger.info(
                "voice_shutdown_thread | name=%s | stopped=%s",
                name,
                not thread_alive,
            )

        with self._speech_delivery_lock:
            pending_deliveries = list(self._pending_speech_deliveries.values())
        for delivery in pending_deliveries:
            if delivery.get("playback_started"):
                self._record_speech_delivery(
                    delivery,
                    "playback_uncertain",
                    reason="runtime_shutdown_before_terminal_state",
                )
            else:
                self._record_speech_delivery(
                    delivery,
                    "speech_cancelled",
                    reason="runtime_shutdown_before_playback",
                )

        self._capture_rate_adapter = None
        self._processing_frame_buffer = np.empty(0, dtype=np.float32)

        with self._ptt_lock:
            self._ptt_active = False
            self._ptt_stop_requested = False
            self._ptt_chunks.clear()
            self._ptt_trace = None
        pending_trace_count = len(self._utterance_traces)
        self._utterance_traces.clear()
        if pending_trace_count:
            logger.info("voice_shutdown_asr_traces_cleared | count=%s", pending_trace_count)

        asr_process_alive: Optional[bool] = None
        process = self.asr_process
        if process and process.is_alive():
            drained = 0
            while True:
                try:
                    payload = self.asr_input_queue.get_nowait()
                except (queue.Empty, OSError, ValueError):
                    break
                drained += 1
                if isinstance(payload, tuple) and len(payload) >= 3 and isinstance(payload[2], dict):
                    self._utterance_traces.pop(payload[2].get("utterance_id"), None)
            if drained:
                logger.info("voice_shutdown_asr_queue_drained | count=%s", drained)
            try:
                self.asr_input_queue.put(None, timeout=1.0)
            except Exception as exc:
                errors.append(f"asr_sentinel: {type(exc).__name__}: {exc}")
                logger.warning("ASR worker shutdown signal could not be queued", exc_info=True)
            logger.info("ASR worker shutdown requested | pid=%s", getattr(process, "pid", None))
            shutdown_started = time.monotonic()
            forced = False
            discarded_output = 0
            try:
                # Keep draining after the poller stops so worker puts and feeder flushes can finish.
                deadline = shutdown_started + 5.0
                while process.is_alive() and time.monotonic() < deadline:
                    try:
                        self.asr_output_queue.get(timeout=min(0.05, max(0.0, deadline - time.monotonic())))
                        discarded_output += 1
                    except (queue.Empty, OSError, ValueError):
                        pass
                    process.join(timeout=0)
                asr_process_alive = bool(process.is_alive())
            except Exception as exc:
                asr_process_alive = True
                errors.append(f"asr_join: {type(exc).__name__}: {exc}")
            if asr_process_alive:
                forced = True
                logger.warning("ASR worker did not exit gracefully; terminating owned worker")
                try:
                    process.terminate()
                except Exception as exc:
                    errors.append(f"asr_terminate: {type(exc).__name__}: {exc}")
                try:
                    process.join(timeout=1.0)
                    asr_process_alive = bool(process.is_alive())
                except Exception as exc:
                    asr_process_alive = True
                    errors.append(f"asr_terminate_join: {type(exc).__name__}: {exc}")
            if asr_process_alive:
                killer = getattr(process, "kill", None)
                if callable(killer):
                    logger.warning("ASR worker did not exit after terminate; escalating to kill")
                    try:
                        killer()
                    except Exception as exc:
                        errors.append(f"asr_kill: {type(exc).__name__}: {exc}")
                    try:
                        process.join(timeout=1.0)
                        asr_process_alive = bool(process.is_alive())
                    except Exception as exc:
                        asr_process_alive = True
                        errors.append(f"asr_kill_join: {type(exc).__name__}: {exc}")
            if asr_process_alive:
                errors.append("ASR worker remained alive after bounded shutdown")
            else:
                # Observed gone, so the atexit net has nothing left to do. When it
                # is still alive we deliberately keep it registered so shutdown
                # makes one last attempt at reclaim.
                _forget_asr_process(process)
            logger.info(
                "ASR worker exited | pid=%s | stopped=%s | forced=%s | exit_code=%s | "
                "elapsed_ms=%.1f | discarded_output=%s",
                getattr(process, "pid", None),
                not asr_process_alive,
                forced,
                process.exitcode,
                (time.monotonic() - shutdown_started) * 1000,
                discarded_output,
            )

        if process is not None and not process.is_alive():
            asr_process_alive = False
            _forget_asr_process(process)
            self.asr_input_queue.cancel_join_thread()
            self.asr_input_queue.close()
            self.asr_output_queue.close()

        try:
            self.voice_diagnostics.stop()
        except Exception as exc:
            errors.append(f"voice_diagnostics.stop: {type(exc).__name__}: {exc}")
        sampler = getattr(self.voice_diagnostics, "_resource_thread", None)
        diagnostics_worker_alive: Optional[bool] = None
        if sampler is not None:
            try:
                diagnostics_worker_alive = bool(sampler.is_alive())
            except Exception as exc:
                diagnostics_worker_alive = True
                errors.append(f"voice_diagnostics_thread: {type(exc).__name__}: {exc}")
            if diagnostics_worker_alive:
                alive_threads.append("voice_diagnostics_thread")
                errors.append("Voice diagnostics sampler remained alive after bounded shutdown")
        logger.info(
            "voice_diagnostics_sampler_stopped | stopped=%s",
            not diagnostics_worker_alive if diagnostics_worker_alive is not None else True,
        )

        self._shutdown_errors.extend(errors)
        currently_unresolved = bool(alive_threads) or asr_process_alive is True or (
            diagnostics_worker_alive is True
        ) or self.audio_stream is not None
        result = VoiceShutdownResult(
            quiescent=not currently_unresolved,
            alive_threads=tuple(alive_threads),
            asr_process_alive=asr_process_alive,
            diagnostics_worker_alive=diagnostics_worker_alive,
            errors=tuple(self._shutdown_errors),
        )
        self._shutdown_result = result
        if result.quiescent:
            logger.info("voice_shutdown_complete")
        else:
            logger.error(
                "voice_shutdown_non_quiescent | alive_threads=%s | asr_process_alive=%s "
                "| diagnostics_worker_alive=%s | errors=%s",
                result.alive_threads,
                result.asr_process_alive,
                result.diagnostics_worker_alive,
                result.errors,
            )
        return result

    def stop_tts(self):
        self.stop_tts_event.set()
        self._drain_tts_queue("stop_tts")
        self._drain_playback_queue("stop_tts")
        with self._tts_cancel_lock:
            loop, task = self._tts_loop, self._tts_task
            if loop is not None and task is not None and loop.is_running():
                try:
                    loop.call_soon_threadsafe(task.cancel)
                except RuntimeError:
                    pass
        # Do NOT call sd.stop() here -- this runs on the caller's thread
        # (e.g. the barge-in path), while _playback_worker's own thread
        # concurrently drives sd.play()/sd.stop()/sd.wait() on the same
        # sounddevice global stream. Two threads touching PortAudio's
        # stream lifecycle unsynchronized is a native-crash hazard, worse
        # under rapid repeated barge-in. _playback_worker already polls
        # stop_tts_event every 10ms during playback and calls sd.stop()
        # itself from its own thread -- that's the only safe caller.

    def _notify_speech_onset(self, trace: VoiceDiagnosticTrace, rms: float, sample_rate: int) -> None:
        """Interrupt active playback after VAD confirms two loud frames."""

        tts_was_active = self.is_speaking.is_set()
        if tts_was_active:
            return
        if self._on_speech_onset is None:
            return
        try:
            self._on_speech_onset(
                {
                    "trace": trace,
                    "speech_onset_rms": rms,
                    "sample_rate": sample_rate,
                    "tts_was_active": tts_was_active,
                }
            )
        except TypeError:
            self._on_speech_onset()
        except Exception:
            logger.debug("speech onset callback failed", exc_info=True)

    def set_audio_state(self, muted: Optional[bool] = None, volume: Optional[float] = None) -> dict:
        """Apply speaker controls. Returns the resulting state.

        `muted` toggles silence; `volume` is a 0.0-1.0 linear gain. Either may
        be omitted to leave the existing value unchanged.
        """
        if muted is not None:
            self.muted = bool(muted)
        if volume is not None:
            self.volume = self._clamp_volume(volume)
        return {"muted": self.muted, "volume": self.volume}

    @staticmethod
    def _clamp_volume(v: float) -> float:
        return max(0.0, min(1.0, float(v)))

    def _apply_gain(self) -> float:
        """Effective output gain: silence when muted, else clamped volume."""
        return 0.0 if self.muted else self._clamp_volume(self.volume)

    def get_audio_state(self) -> dict:
        return {"muted": self.muted, "volume": self.volume}

    def set_mic_state(self, mic_muted: bool) -> dict:
        """Toggle the microphone input gate. When muted, captured audio is
        dropped before ASR so the assistant stops hearing the user without
        tearing down the audio device. Returns the resulting mic state.
        """
        self.mic_muted = bool(mic_muted)
        return {"mic_muted": self.mic_muted}

    def get_mic_state(self) -> dict:
        return {"mic_muted": self.mic_muted}

    def start_ptt(self) -> None:
        """Start a real hold-to-talk capture using the existing mic/ASR path."""
        self._reset_capture_buffers()
        with self._ptt_lock:
            self._ptt_chunks.clear()
            self._ptt_stop_requested = False
            self._ptt_active = True
            self._ptt_trace = self.voice_diagnostics.new_trace()
            self._ptt_trace.mark_once(
                "voice_capture_onset",
                fields={"capture_mode": "ptt", "onset_rms": None},
                include_resource=self.voice_diagnostics.enabled,
            )

    def stop_ptt(self) -> None:
        """Stop PTT; the capture loop submits the collected audio to existing ASR."""
        with self._ptt_lock:
            if self._ptt_active:
                self._ptt_active = False
                self._ptt_stop_requested = True

    def cancel_ptt(self) -> None:
        with self._ptt_lock:
            self._ptt_active = False
            self._ptt_stop_requested = False
            self._ptt_chunks.clear()
            self._ptt_trace = None
        self._reset_capture_buffers()

    # -----------------------------------------------------------------------
    # Text humanization -- the single control point for TTS prosody
    # -----------------------------------------------------------------------

    @staticmethod
    def _humanize_text(text: str) -> str:
        """Transform LLM output into natural spoken text for Kokoro TTS.

        Kokoro's phonemizer (espeak-ng) uses punctuation to control prosody:
        - Period -> falling intonation + pause (sentence end)
        - Comma -> short pause (clause break)
        - Question mark -> rising intonation
        - Exclamation -> emphasis + falling intonation

        This function normalizes LLM quirks into clean text with correct
        punctuation so Kokoro produces natural speech, not robotic reading.
        """
        if not text:
            return ""

        text = re.sub(r"```[\s\S]*?```", " The code is available on screen. ", text)
        text = re.sub(r"\[([^\]]+)\]\(https?://[^)]+\)", r"\1", text)
        text = re.sub(r"\[\s*S\d+(?:\s*[,;]\s*S?\d+)*\s*\]", "", text, flags=re.I)
        text = re.sub(r"(?m)^\s*\|?\s*:?-{3,}:?\s*(?:\|\s*:?-{3,}:?\s*)+\|?\s*$", "", text)
        text = re.sub(r"https?://\S+", "", text)
        text = re.sub(r"(?<!\w)[#$%^&*_=+<>\\|~`]{2,}(?!\w)", " ", text)
        text = re.sub(r"\bC#(?=\W|$)", "C sharp", text)
        text = normalize_rupee_amounts(text)
        text = re.sub(r"[#^|~`]", " ", text)

        # 1. Ellipsis handling: "..." -> ".", "wait..." -> "wait."
        text = _RE_ELLIPSIS.sub(".", text)
        text = _RE_DOTS.sub(".", text)

        # 2. Repeated punctuation: "!!" -> "!", "??" -> "?"
        text = _RE_REPEATED_EXCL.sub("!", text)
        text = _RE_REPEATED_QUES.sub("?", text)

        # 3. Dashes -> commas (clause breaks sound natural; dashes sound robotic)
        text = _RE_EM_DASH.sub(", ", text)
        text = _RE_EN_DASH.sub(", ", text)
        text = _RE_DOUBLE_HYPHEN.sub(", ", text)

        # 4. Strip LLM formatting artifacts
        text = _RE_LIST_BULLET.sub("", text)
        text = _RE_NUMBERED_LIST.sub("", text)
        text = _RE_HASH_HEADER.sub("", text)
        text = _RE_BOLD_ITALIC.sub(r"\1", text)  # *bold* -> bold
        text = _RE_INLINE_CODE.sub(r"\1", text)  # `code` -> code
        # Strip remaining bold asterisks to prevent TTS reading them.
        # Paired emphasis (_italic_ / *bold*) is handled by _RE_BOLD_ITALIC above.
        # Lone underscores (snake_case, IDs, handles) are intentionally preserved.
        text = text.replace("**", "").replace("*", "")
        text = re.sub(r"(?<=\w)_(?=\w)", " ", text)
        # Paragraphs and list items need audible boundaries after markup is removed.
        text = re.sub(r"([^.!?\n])\s*\n+\s*", r"\1. ", text)

        # 5. Wrapper quotes: "Hello world" -> Hello world
        m = _RE_WRAPPER_QUOTES.match(text)
        if m:
            text = m.group(1)

        # 6. Parenthetical aside handling
        text = re.sub(
            r"\((?:https?://|(?:sources?|citations?|see|ref)\s*:)[^)]*\)",
            "",
            text,
            flags=re.I,
        )
        text = re.sub(r"\([S\d]+(?:,\s*[S\d]+)*\)", "", text)
        text = _RE_PAREN_SHORT.sub(r", \1, ", text)
        text = _RE_PAREN_LONG.sub(r"\1", text)  # keep content of long asides

        # 7. Expand contractions for natural speech
        for full, contracted in _CONTRACTIONS.items():
            # Case-insensitive word-boundary replacement
            text = re.sub(
                r"\b" + re.escape(full) + r"\b",
                contracted,
                text,
                flags=re.IGNORECASE,
            )

        # 8. Ensure sentence ends with punctuation (Kokoro needs this for prosody)
        text = text.rstrip()
        if text and text[-1] not in ".!?":
            # Check if it looks like a question
            lower = text.lower()
            if any(
                lower.endswith(q)
                for q in (
                    "what",
                    "why",
                    "how",
                    "when",
                    "where",
                    "who",
                    "which",
                    "is it",
                    "do you",
                    "can you",
                    "could you",
                    "would you",
                    "shall we",
                )
            ):
                text += "?"
            else:
                text += "."

        # 9. Fix missing space after sentence-ending punctuation
        text = _RE_TRAILING_PUNCT_NO_SPACE.sub(r"\1 \2", text)

        # 10. Clean up comma before sentence end or double commas
        text = re.sub(r",\s*([.!?])", r"\1", text)
        text = re.sub(r",\s*,+", ", ", text)

        # 11. Collapse multiple spaces/newlines
        text = re.sub(r"\s+", " ", text).strip()

        return text

    def is_echo(self, text: str) -> bool:
        """True if `text` is a subset of words Charlie is currently speaking
        (or just finished speaking).

        Used both here (to skip re-speaking a near-duplicate) and by main.py
        barge-in (to suppress the assistant hearing its own TTS output).
        Covers the whole reply, not just a fixed window after the most
        recently flushed sentence chunk -- a long reply spans multiple
        speak() calls, and an open mic can pick up any part of it, well
        past a short fixed window from the first chunk.
        """
        now = time.time()
        still_speaking = self.is_speaking.is_set()
        recently_finished = now - getattr(self, "_last_speech_end", 0.0) < self.speech_echo_window
        if not (still_speaking or recently_finished):
            return False
        new_words = set(text.lower().split())
        old_words = getattr(self, "_recent_spoken_words", set())
        return bool(new_words and new_words.issubset(old_words))

    def create_speech_owner(self, owner_id: str) -> _TTSSpeechOwner:
        """Create a per-turn token for queued speech that may be cancelled independently."""
        return _TTSSpeechOwner(str(owner_id))

    @staticmethod
    def cancel_speech_owner(speech_owner: Optional[_TTSSpeechOwner]) -> None:
        if isinstance(speech_owner, _TTSSpeechOwner):
            speech_owner.cancel()

    def speak(
        self,
        text: str,
        emotional_state: str = "neutral",
        *,
        speech_owner: Optional[_TTSSpeechOwner] = None,
    ):
        """Sanitize text for TTS and enqueue. Non-blocking."""
        if speech_owner is not None and speech_owner.is_cancelled:
            return ""
        # Strip reasoning tags using shared helper
        text = strip_internal_reasoning(text)
        text = strip_emphasis(text)

        # Echo detection
        if self.is_echo(text):
            return ""
        # A new reply (not a continuation chunk of one already being spoken)
        # starts a fresh word set instead of carrying over the last reply's.
        if not self.is_speaking.is_set():
            self._recent_spoken_words = set()
        self._last_speech_time = time.time()

        # Strip URLs
        text = re.sub(r"\(https?://.*?\)", "", text)
        text = re.sub(r"https?://\S+", "", text)

        # Humanize for natural TTS prosody
        text = self._humanize_text(text)

        # Store the humanized string actually spoken (used by echo detection
        # in both speak() and main.py barge-in). Do this before ASCII cleanup
        # so comparisons match what Kokoro phonemizes.
        self._last_speech_text = text
        self._recent_spoken_words |= set(text.lower().split())

        # Number and symbol conversion
        text = self._numbers_to_words(text)
        text = self._symbols_to_words(text)
        # Final ASCII cleanup
        text = text.encode("ascii", "ignore").decode("ascii")
        text = re.sub(r"\s+", " ", text).strip()

        if not text or len(text) < _MIN_TEXT_LEN:
            return ""

        if len(text) > _LONG_SENTENCE_CHARS:
            if speech_owner is None:
                self.stop_tts_event.clear()
            elif speech_owner.is_cancelled or self.stop_tts_event.is_set():
                return ""
            chunks = _SENTENCE_SPLIT_RE.split(text)
            trace = self._current_diagnostic_context()
            if trace is not None:
                trace.mark_once(
                    "tts_enqueue",
                    fields={"text_length": len(text), "emotional_state": emotional_state},
                )
            for chunk in chunks:
                chunk = chunk.strip()
                if chunk and len(chunk) >= _MIN_TEXT_LEN:
                    if speech_owner is not None and (
                        speech_owner.is_cancelled or self.stop_tts_event.is_set()
                    ):
                        break
                    self._queue_tts_text(chunk, emotional_state, trace, speech_owner)
            return

        if speech_owner is None:
            self.stop_tts_event.clear()
        elif speech_owner.is_cancelled or self.stop_tts_event.is_set():
            return ""
        trace = self._current_diagnostic_context()
        if trace is not None:
            trace.mark_once(
                "tts_enqueue",
                fields={"text_length": len(text), "emotional_state": emotional_state},
            )
        self._queue_tts_text(text, emotional_state, trace, speech_owner)

    # -----------------------------------------------------------------------
    # TTS synthesis
    # -----------------------------------------------------------------------

    def _synth(self, text: str, speed: float):
        """Synthesize text to audio samples. Returns (samples, sample_rate, mouth_values) or None."""
        if not text:
            return None
        phon_logger = logging.getLogger("phonemizer")
        old_level = phon_logger.level
        phon_logger.setLevel(logging.ERROR)
        try:
            with self.tts_lock:
                try:
                    tts_start = time.time()
                    samples, sample_rate = self.kokoro.create(
                        text,
                        voice=self.config.kokoro_voice,
                        speed=speed,
                        lang=self.config.kokoro_lang,
                    )
                    tts_ms = (time.time() - tts_start) * 1000
                    logger.debug(
                        f"pipeline_stage | stage=tts | latency_ms={tts_ms:.1f}"
                    )
                    mouth_values = []
                    return (samples, sample_rate, mouth_values)
                except Exception as e:
                    logger.error(f"synth_error | {e}")
                    return None
        finally:
            phon_logger.setLevel(old_level)

    async def _synth_stream(self, text: str, speed: float):
        """Yield (samples, sample_rate) chunks from kokoro.create_stream()."""
        if not text:
            return
        phon_logger = logging.getLogger("phonemizer")
        old_level = phon_logger.level
        phon_logger.setLevel(logging.ERROR)
        try:
            if not hasattr(self.kokoro, "create_stream"):
                logger.debug("kokoro has no create_stream; falling back to batch")
                result = self._synth(text, speed)
                if result is not None:
                    samples, sr, _mouth = result
                    yield (samples, sr)
                return
            stream = self.kokoro.create_stream(
                text,
                voice=self.config.kokoro_voice,
                speed=speed,
                lang=self.config.kokoro_lang,
            )
            async for samples, sr in stream:
                yield (samples, sr)
        finally:
            phon_logger.setLevel(old_level)

    def _tts_worker_loop(self):
        """TTS synthesis worker."""
        while not self.stop_event.is_set():
            delivery = None
            speech_owner = None
            try:
                if self.stop_tts_event.is_set():
                    self._drain_tts_queue("stop_tts")
                    self.stop_tts_event.clear()

                item = self.tts_queue.get(timeout=0.01)
                trace = item[2] if isinstance(item, tuple) and len(item) >= 3 else None
                speech_owner = item[3] if isinstance(item, tuple) and len(item) >= 4 else None
                delivery = item[4] if isinstance(item, tuple) and len(item) >= 5 else None
                text, emotional_state = item[:2]
                if isinstance(speech_owner, _TTSSpeechOwner) and speech_owner.is_cancelled:
                    self._interrupt_speech_delivery(delivery, "speech_owner_cancelled_before_synthesis")
                    continue

                speed = 1.0
                if emotional_state == "energetic":
                    speed = 1.05
                elif emotional_state in ("sad", "calm"):
                    speed = 0.95

                asyncio.run(
                    self._run_tts_item(
                        text,
                        speed,
                        trace=trace,
                        speech_owner=speech_owner,
                        delivery=delivery,
                    )
                )
            except queue.Empty:
                continue
            except asyncio.CancelledError:
                if self.stop_tts_event.is_set() or (
                    isinstance(speech_owner, _TTSSpeechOwner) and speech_owner.is_cancelled
                ):
                    self._interrupt_speech_delivery(delivery, "synthesis_cancelled")
                elif delivery is not None:
                    self._record_speech_delivery(
                        delivery,
                        "speech_failed" if delivery.get("audio_chunks_queued", 0) else "playback_uncertain",
                        phase="synthesis",
                        reason="synthesis_cancelled_without_stop_signal",
                    )
                if self.stop_event.is_set():
                    break
            except Exception as e:
                self._record_speech_delivery(
                    delivery,
                    "speech_failed",
                    phase="synthesis",
                    error=type(e).__name__,
                )
                logger.error(f"tts_worker_error | {e}")

    async def _run_tts_item(
        self,
        text: str,
        speed: float,
        *,
        trace: Optional[VoiceDiagnosticTrace] = None,
        speech_owner: Optional[_TTSSpeechOwner] = None,
        delivery: Optional[dict[str, Any]] = None,
    ) -> None:
        loop = asyncio.get_running_loop()
        task = asyncio.current_task()
        with self._tts_cancel_lock:
            if (
                self.stop_tts_event.is_set()
                or self.stop_event.is_set()
                or (speech_owner is not None and speech_owner.is_cancelled)
            ):
                self._interrupt_speech_delivery(delivery, "cancelled_before_synthesis")
                return
            self._tts_loop = loop
            self._tts_task = task
        try:
            await self._tts_stream_and_queue(
                text,
                speed,
                trace=trace,
                speech_owner=speech_owner,
                delivery=delivery,
            )
        finally:
            with self._tts_cancel_lock:
                if self._tts_task is task:
                    self._tts_loop = None
                    self._tts_task = None

    async def _tts_stream_and_queue(
        self,
        text: str,
        speed: float,
        *,
        trace: Optional[VoiceDiagnosticTrace] = None,
        speech_owner: Optional[_TTSSpeechOwner] = None,
        delivery: Optional[dict[str, Any]] = None,
    ):
        """Consume _synth_stream and push each chunk to playback_queue.

        A _TTS_RUN_END sentinel is pushed after all chunks of a single TTS
        run so the playback worker knows when the entire utterance (which may
        span multiple chunks) is fully drained, rather than clearing
        is_speaking on the momentary gaps between chunks.
        """
        if trace is not None:
            trace.mark_once(
                "tts_synthesis_start",
                fields={"text_length": len(text), "speed": speed},
            )
        synthesis_completed = False
        audio_chunks_queued = 0
        sentinel_queued = False
        try:
            async for samples, sr in self._synth_stream(text, speed):
                if self.stop_tts_event.is_set() or (
                    speech_owner is not None and speech_owner.is_cancelled
                ):
                    break
                with self._speech_delivery_lock:
                    self.playback_queue.put((samples, sr, [], trace, text, speech_owner, delivery))
                    if delivery is not None:
                        delivery["audio_chunks_queued"] += 1
                audio_chunks_queued += 1
            synthesis_completed = not self.stop_tts_event.is_set() and not (
                speech_owner is not None and speech_owner.is_cancelled
            )
            if delivery is not None:
                with self._speech_delivery_lock:
                    delivery["synthesis_completed"] = synthesis_completed
            if not self.stop_tts_event.is_set():
                # The owner-specific sentinel closes a partially played run
                # after cancellation without affecting another TTS run.
                self.playback_queue.put((_TTS_RUN_END, speech_owner, delivery))
                sentinel_queued = True
        finally:
            if delivery is not None:
                with self._speech_delivery_lock:
                    delivery["synthesis_completed"] = synthesis_completed
            if (
                audio_chunks_queued
                and not sentinel_queued
                and not self.stop_tts_event.is_set()
                and not (speech_owner is not None and speech_owner.is_cancelled)
            ):
                self.playback_queue.put((_TTS_RUN_END, speech_owner, delivery))
            if trace is not None and synthesis_completed:
                trace.mark_once(
                    "tts_synthesis_complete",
                    fields={"text_length": len(text), "speed": speed},
                )
            if delivery is not None and not delivery.get("terminal"):
                if self.stop_tts_event.is_set() or (
                    speech_owner is not None and speech_owner.is_cancelled
                ):
                    self._interrupt_speech_delivery(delivery, "synthesis_interrupted")
                elif audio_chunks_queued == 0:
                    self._record_speech_delivery(
                        delivery,
                        "speech_failed",
                        phase="synthesis",
                        reason="no_audio_frames_produced",
                    )

    def _playback_worker(self):
        """Dedicated playback thread."""
        tts_started_fired = False
        active_trace: Optional[VoiceDiagnosticTrace] = None
        active_speech_owner: Optional[_TTSSpeechOwner] = None
        active_delivery: Optional[dict[str, Any]] = None
        current_delivery: Optional[dict[str, Any]] = None
        while not self.stop_event.is_set():
            current_delivery = None
            speech_owner = None
            try:
                if self.stop_tts_event.is_set():
                    self._interrupt_speech_delivery(active_delivery, "stop_tts")
                    self._drain_playback_queue("stop_tts")
                    if active_trace is not None:
                        active_trace.mark_once(
                            "playback_complete",
                            fields={"status": "stopped"},
                        )
                    self.stop_tts_event.clear()
                    # Fire stop callback if we were speaking
                    if tts_started_fired and self._on_tts_stop:
                        try:
                            self._on_tts_stop()
                        except Exception:
                            pass
                    self.is_speaking.clear()
                    self.tts_active.clear()
                    tts_started_fired = False
                    active_trace = None
                    active_speech_owner = None
                    active_delivery = None
                    continue

                try:
                    item = self.playback_queue.get(timeout=0.1)
                except queue.Empty:
                    continue

                # Sentinel marking the true end of a TTS run. Owned sentinels
                # cannot close an unrelated answer or another turn's speech.
                if item is _TTS_RUN_END or (
                    isinstance(item, tuple) and item and item[0] is _TTS_RUN_END
                ):
                    run_owner = item[1] if isinstance(item, tuple) and len(item) > 1 else None
                    run_delivery = item[2] if isinstance(item, tuple) and len(item) > 2 else None
                    if (
                        tts_started_fired
                        and active_speech_owner is run_owner
                        and active_delivery is run_delivery
                        and self.stop_tts_event.is_set() is False
                    ):
                        if run_delivery is not None and not run_delivery.get("terminal"):
                            with self._speech_delivery_lock:
                                playback_confirmed = (
                                    run_delivery.get("playback_started")
                                    and run_delivery.get("audio_chunks_queued", 0) > 0
                                    and run_delivery.get("audio_chunks_completed", 0)
                                    == run_delivery.get("audio_chunks_queued", 0)
                                )
                            if not run_delivery.get("synthesis_completed"):
                                self._record_speech_delivery(
                                    run_delivery,
                                    "playback_uncertain",
                                    reason="synthesis_incomplete_after_partial_output",
                                )
                            elif playback_confirmed:
                                self._record_speech_delivery(
                                    run_delivery,
                                    "playback_completed",
                                    backend="sounddevice",
                                    evidence="stream_wait_completed_without_output_faults",
                                )
                            else:
                                self._record_speech_delivery(
                                    run_delivery,
                                    "playback_uncertain",
                                    reason="run_end_without_confirmed_output_completion",
                                )
                        if active_trace is not None:
                            active_trace.mark_once(
                                "playback_complete",
                                fields={
                                    "status": run_delivery.get("state", "completed")
                                    if run_delivery is not None
                                    else "completed"
                                },
                            )
                        if self._on_tts_stop:
                            try:
                                self._on_tts_stop()
                            except Exception:
                                pass
                        self.is_speaking.clear()
                        self.tts_active.clear()
                        tts_started_fired = False
                        active_trace = None
                        active_speech_owner = None
                        active_delivery = None
                    continue

                trace = item[3] if isinstance(item, tuple) and len(item) >= 4 else None
                speech_text = item[4] if isinstance(item, tuple) and len(item) >= 5 else ""
                speech_owner = (
                    item[5]
                    if isinstance(item, tuple)
                    and len(item) >= 6
                    and isinstance(item[5], _TTSSpeechOwner)
                    else None
                )
                delivery = item[6] if isinstance(item, tuple) and len(item) >= 7 else None
                current_delivery = delivery
                if speech_owner is not None and speech_owner.is_cancelled:
                    self._interrupt_speech_delivery(delivery, "speech_owner_cancelled_before_playback")
                    continue
                samples, sample_rate, mouth_values = item[:3]

                # Chime: gain already applied by caller, skip TTS state.
                if mouth_values is _CHIME_ITEM:
                    sd.play(samples, samplerate=sample_rate)
                    sd.wait()
                    continue

                # Apply configured volume gain; a muted device still drives the
                # speaking callbacks (so the UI reflects state) but emits silence.
                gain = self._apply_gain()
                if gain != 1.0:
                    samples = np.asarray(samples, dtype=np.float32) * gain

                # Publish real TTS amplitude (drops to ~0.0 when muted).
                self._emit_audio_level(self._rms(samples))

                def start_playback() -> None:
                    nonlocal tts_started_fired, active_trace, active_speech_owner, active_delivery
                    if not tts_started_fired:
                        self.current_speech_text = speech_text
                        tts_started_fired = True
                        active_trace = trace
                        active_speech_owner = speech_owner
                        active_delivery = delivery
                        self.is_speaking.set()
                        self.tts_active.set()
                        if self._on_tts_start:
                            try:
                                self._on_tts_start()
                            except Exception:
                                pass
                    sd.play(samples, samplerate=sample_rate)

                if speech_owner is not None:
                    if not speech_owner.start_if_active(start_playback):
                        continue
                else:
                    start_playback()
                # get_stream() raises RuntimeError when no play() is active;
                # treat that as "nothing to poll" instead of a playback error.
                try:
                    stream = sd.get_stream()
                except RuntimeError:
                    stream = None
                if delivery is not None:
                    if stream is not None and stream.active:
                        self._record_speech_delivery(
                            delivery,
                            "playback_started",
                            backend="sounddevice",
                            evidence="output_stream_active",
                            sample_rate=sample_rate,
                            sample_count=len(samples),
                        )
                        if trace is not None:
                            trace.mark_once(
                                "playback_first_sample",
                                fields={
                                    "sample_rate": sample_rate,
                                    "sample_count": len(samples),
                                    "evidence": "output_stream_active",
                                },
                            )
                elif trace is not None and stream is not None and stream.active:
                    trace.mark_once(
                        "playback_first_sample",
                        fields={
                            "sample_rate": sample_rate,
                            "sample_count": len(samples),
                            "evidence": "output_stream_active",
                        },
                    )
                interrupted = False
                while stream is not None and stream.active:
                    if self.stop_tts_event.is_set() or (
                        speech_owner is not None and speech_owner.is_cancelled
                    ):
                        # sd.stop() is global: it stops every sounddevice stream,
                        # not just this owner's.
                        sd.stop()
                        interrupted = True
                        break
                    time.sleep(0.01)
                output_status = None if interrupted else sd.wait(ignore_errors=False)
                if delivery is not None:
                    if interrupted or self.stop_tts_event.is_set() or (
                        speech_owner is not None and speech_owner.is_cancelled
                    ):
                        self._interrupt_speech_delivery(delivery, "playback_stop_requested")
                    elif stream is None or not delivery.get("playback_started"):
                        self._record_speech_delivery(
                            delivery,
                            "playback_uncertain",
                            reason="output_stream_start_not_confirmed",
                        )
                    else:
                        output_faults = [
                            flag for flag in ("output_underflow", "output_overflow")
                            if output_status is not None and getattr(output_status, flag, False)
                        ]
                        if output_faults:
                            self._record_speech_delivery(
                                delivery,
                                "playback_uncertain",
                                reason="output_callback_flags",
                                flags=output_faults,
                            )
                        else:
                            run_playback_completed = False
                            with self._speech_delivery_lock:
                                delivery["audio_chunks_completed"] += 1
                                run_playback_completed = bool(
                                    delivery.get("synthesis_completed")
                                    and delivery["audio_chunks_completed"]
                                    == delivery["audio_chunks_queued"]
                                )
                            if run_playback_completed:
                                self._record_speech_delivery(
                                    delivery,
                                    "playback_completed",
                                    backend="sounddevice",
                                    evidence="all_synthesized_chunks_completed_without_output_faults",
                                )
                self._last_speech_end = time.time()

                # Do NOT clear is_speaking here. A long utterance spans
                # multiple chunks with momentary queue-empty gaps; clearing
                # on a gap defeats barge-in. The _TTS_RUN_END sentinel (pushed
                # after all chunks) signals the real end of the utterance.

            except Exception as e:
                if self.stop_tts_event.is_set() or (
                    speech_owner is not None and speech_owner.is_cancelled
                ):
                    self._interrupt_speech_delivery(current_delivery, "playback_stop_requested")
                else:
                    self._record_speech_delivery(
                        current_delivery,
                        "playback_failed",
                        phase="output",
                        error=type(e).__name__,
                        playback_started=bool(
                            current_delivery and current_delivery.get("playback_started")
                        ),
                    )
                logger.error(f"playback_error | {e}")
                if tts_started_fired and self._on_tts_stop:
                    try:
                        self._on_tts_stop()
                    except Exception:
                        pass
                self.is_speaking.clear()
                self.tts_active.clear()
                tts_started_fired = False
                if active_trace is not None:
                    active_trace.mark_once(
                        "playback_complete",
                        fields={"status": "error"},
                    )
                active_trace = None
                active_speech_owner = None
                active_delivery = None

        if active_trace is not None:
            active_trace.mark_once(
                "playback_complete",
                fields={"status": "stopped"},
            )
        if active_delivery is not None:
            self._record_speech_delivery(
                active_delivery,
                "playback_uncertain",
                reason="playback_worker_stopped_before_terminal_state",
            )

    # -----------------------------------------------------------------------
    # Number and symbol -> word conversion
    # -----------------------------------------------------------------------

    @staticmethod
    def _number_to_words(n: int) -> str:
        """Convert integer to English words (0 to 999 billion)."""
        if n == 0:
            return "zero"
        prefix = ""
        if n < 0:
            prefix = "minus "
            n = -n
        ones = [
            "",
            "one",
            "two",
            "three",
            "four",
            "five",
            "six",
            "seven",
            "eight",
            "nine",
            "ten",
            "eleven",
            "twelve",
            "thirteen",
            "fourteen",
            "fifteen",
            "sixteen",
            "seventeen",
            "eighteen",
            "nineteen",
        ]
        tens = [
            "",
            "",
            "twenty",
            "thirty",
            "forty",
            "fifty",
            "sixty",
            "seventy",
            "eighty",
            "ninety",
        ]

        def _h(n: int) -> str:
            if n == 0:
                return ""
            if n < 20:
                return ones[n]
            if n < 100:
                t = tens[n // 10]
                r = n % 10
                return t + (" " + ones[r] if r else "")
            h = ones[n // 100] + " hundred"
            r = n % 100
            return h + (" " + _h(r) if r else "")

        parts = []
        if prefix:
            parts.append(prefix.rstrip())
        if n >= 1_000_000_000:
            b = n // 1_000_000_000
            parts.append(_h(b) + " billion")
            n %= 1_000_000_000
        if n >= 1_000_000:
            m = n // 1_000_000
            parts.append(_h(m) + " million")
            n %= 1_000_000
        if n >= 1000:
            parts.append(_h(n // 1000) + " thousand")
            n %= 1000
        if n > 0:
            parts.append(_h(n))
        return " ".join(parts) if parts else "zero"

    def _numbers_to_words(self, text: str) -> str:
        """Convert numeric patterns to English words."""

        def _get_suffix_word(s):
            s = s.lower()
            if s == "k":
                return " thousand"
            if s == "m":
                return " million"
            if s == "b":
                return " billion"
            if s == "t":
                return " trillion"
            return ""
        # Pre-pass: normalize full-word suffixes to single-letter ($2 billion -> $2B)
        text = re.sub(
            r"\$(\d[\d,]*\.?\d*)\s+(thousand|million|billion|trillion)",
            lambda m: f"${m.group(1)}{m.group(2)[0].upper()}",
            text, flags=re.IGNORECASE,
        )
        text = re.sub(
            r"(?<!\w)(\d[\d,]*\.?\d*)\s+(thousand|million|billion|trillion)",
            lambda m: f"{m.group(1)}{m.group(2)[0].upper()}",
            text, flags=re.IGNORECASE,
        )

        def _replace_currency(m):
            raw = m.group(1).replace(",", "")
            suffix = m.group(2) if len(m.groups()) >= 2 and m.group(2) else ""
            suffix_word = _get_suffix_word(suffix)
            try:
                if "." in raw:
                    integer, fraction = raw.split(".", 1)
                    int_words = (
                        self._number_to_words(int(integer))
                        if integer and integer != "0"
                        else "zero"
                    )
                    frac_digits = " ".join(
                        self._number_to_words(int(d)) for d in fraction
                    )
                    words = f"{int_words} point {frac_digits}"
                else:
                    n = int(float(raw))
                    words = self._number_to_words(n)
                return (
                    f"{words}{suffix_word} dollars"
                    if words != "one" or suffix_word
                    else f"{words} dollar"
                )
            except (ValueError, IndexError):
                return m.group(0)

        def _replace_number(m):
            raw = m.group(1).replace(",", "")
            suffix = m.group(2) if len(m.groups()) >= 2 and m.group(2) else ""
            suffix_word = _get_suffix_word(suffix)
            try:
                if "." in raw:
                    integer, fraction = raw.split(".", 1)
                    int_words = (
                        self._number_to_words(int(integer))
                        if integer and integer != "0"
                        else "zero"
                    )
                    frac_digits = " ".join(
                        self._number_to_words(int(d)) for d in fraction
                    )
                    words = f"{int_words} point {frac_digits}"
                else:
                    n = int(float(raw))
                    words = self._number_to_words(n)
                return f"{words}{suffix_word}"
            except (ValueError, IndexError):
                return m.group(0)

        text = re.sub(
            r"\$(\d[\d,]*\.?\d*)\s*([BbMmTtKk])?(?!\w)", _replace_currency, text
        )
        text = re.sub(
            r"(?<!\w)(\d[\d,]*\.?\d*)\s*([BbMmTtKk])(?!\w)", _replace_number, text
        )
        text = re.sub(r"(?<!\w)(\d{1,3}(?:,\d{3})+)(?!\w)", _replace_number, text)

        def _replace_decimal_simple(m):
            integer, fraction = m.group(1).replace(",", ""), m.group(2)
            try:
                int_words = (
                    self._number_to_words(int(integer))
                    if integer and integer != "0"
                    else "zero"
                )
                frac_digits = " ".join(self._number_to_words(int(d)) for d in fraction)
                return f"{int_words} point {frac_digits}"
            except ValueError:
                return m.group(0)

        text = re.sub(
            r"(?<!\d\.)(?<!\w)(\d{1,3}(?:,\d{3})*)\.(\d+)(?!\.\d)",
            _replace_decimal_simple,
            text,
        )
        text = re.sub(r"(?<!\w)(\d{5,})(?!\.\d)(?!\w)", _replace_number, text)
        return text

    # Symbol-to-word mappings for {str}.translate() -- maps ordinal -> word
    _SYMBOL_MAP = str.maketrans(
        {
            "%": " percent",
            "&": " and",
            "@": " at",
            "+": " plus",
            "=": " equals",
            "/": " slash ",
            "\\": " backslash ",
            ">": " greater than ",
            "<": " less than ",
        }
    )

    def _symbols_to_words(self, text: str) -> str:
        text = text.translate(self._SYMBOL_MAP)
        text = re.sub(r"(\d)\s+degrees\s+", r"\1 degrees ", text)
        return text

    # -----------------------------------------------------------------------
    # Audio input / ASR
    # -----------------------------------------------------------------------

    def _play_wake_chime(self) -> None:
        """Play a short chime on wake-word detection. Non-blocking."""
        # Respect the configured speaker controls.
        gain = self._apply_gain()
        if gain == 0.0:
            return
        chime_path = self.config.wake_word_audio_chime_path
        try:
            if os.path.exists(chime_path):
                import soundfile as sf

                samples, sr = sf.read(chime_path, dtype="float32")
                samples = np.asarray(samples, dtype=np.float32) * gain
            else:
                # Synthesize a short sine-wave chime (440Hz, 200ms)
                sr = 16000
                duration = 0.2
                t = np.linspace(0, duration, int(sr * duration), dtype=np.float32)
                samples = 0.3 * np.sin(2 * np.pi * 440 * t) * gain
                # Quick fade-in/out to avoid clicks
                fade = min(int(sr * 0.02), len(samples))
                samples[:fade] *= np.linspace(0, 1, fade)
                samples[-fade:] *= np.linspace(1, 0, fade)
            # Route through playback_queue so sd.play only ever runs on
            # _playback_worker's thread -- a raw thread here raced it.
            self.playback_queue.put((samples, sr, _CHIME_ITEM))
        except Exception as e:
            logger.debug(f"Wake chime error: {e}")

    @staticmethod
    def _safe_audio_error(error: Exception) -> str:
        text = re.sub(
            r"(?i)(api[-_ ]?key|token|password|secret)\s*[:=]\s*[^\s,;]+",
            r"\1=redacted",
            str(error),
        ).strip()
        return text[:240] or "audio device initialization failed"

    @staticmethod
    def _input_device_candidates(configured_index: int) -> list[int | None]:
        """Return only the configured PortAudio endpoint identity."""
        selected = None if configured_index == -1 else configured_index
        selected_index = int(sd.default.device[0]) if selected is None else int(selected)
        return [selected_index]

    @staticmethod
    def _check_input_settings(device_index: int | None, samplerate: int) -> None:
        checker = getattr(sd, "check_input_settings", None)
        if callable(checker):
            checker(device=device_index, channels=1, dtype="float32", samplerate=samplerate)

    def _open_input_stream(
        self,
        processing_rate: int,
        block_size: int,
        callback,
        configured_index: int,
        native_sample_rate: float,
    ):
        """Open the exact endpoint at processing rate or its reported native rate."""
        errors: list[str] = []
        for candidate_index in self._input_device_candidates(configured_index):
            rates = [processing_rate]
            native_rate = int(round(native_sample_rate)) if native_sample_rate > 0 else 0
            if native_rate and native_rate != processing_rate:
                rates.append(native_rate)
            for rate in rates:
                try:
                    self._check_input_settings(candidate_index, rate)
                except Exception as error:
                    errors.append(
                        f"{candidate_index if candidate_index is not None else 'default'} "
                        f"{rate}Hz capability check failed: {self._safe_audio_error(error)}"
                    )
                    continue
                for attempt in range(2):
                    stream = None
                    try:
                        stream = sd.InputStream(
                            samplerate=rate,
                            channels=1,
                            dtype="float32",
                            blocksize=block_size,
                            device=candidate_index,
                            callback=callback,
                        )
                        stream.start()
                        return stream, candidate_index, rate
                    except Exception as error:
                        if stream is not None:
                            try:
                                stream.close()
                            except Exception:
                                pass
                        errors.append(
                            f"{candidate_index if candidate_index is not None else 'default'} "
                            f"{rate}Hz stream open failed: {self._safe_audio_error(error)}"
                        )
                        if attempt == 0:
                            time.sleep(0.25)
        detail = "; ".join(errors[-6:]) or "no supported input format"
        raise RuntimeError(f"input format negotiation failed ({detail})")

    def _should_drop_capture_frame(self) -> bool:
        """PTT mode ignores every frame outside a physical key hold."""
        mode = str(getattr(self.config, "voice_input_mode", "ptt") or "ptt").lower()
        if mode != "ptt":
            return False
        with self._ptt_lock:
            return not (self._ptt_active or self._ptt_stop_requested)

    def _reset_capture_buffers(self) -> None:
        """Drop stale audio so a new PTT interval never inherits ambient frames."""
        audio_queue = getattr(self, "_audio_queue", None)
        if audio_queue is not None:
            while True:
                try:
                    audio_queue.get_nowait()
                except queue.Empty:
                    break
        self._processing_frame_buffer = np.empty(0, dtype=np.float32)
        adapter = getattr(self, "_capture_rate_adapter", None)
        if adapter is not None:
            self._capture_rate_adapter = _CaptureRateAdapter(
                adapter.capture_sample_rate, adapter.processing_sample_rate
            )

    def _capture_callback(self, indata, frames, time_info, status):
        """PortAudio callback: queue audio only inside an active PTT interval."""
        if self.mic_muted or self._should_drop_capture_frame():
            return
        try:
            self._audio_queue.put_nowait(indata.copy())
        except queue.Full:
            try:
                self._audio_queue.get_nowait()
            except queue.Empty:
                pass
            try:
                self._audio_queue.put_nowait(indata.copy())
            except queue.Full:
                pass
        self._emit_audio_level(self._rms(indata))

    def _take_ptt_completion(self):
        """Consume a physical release once: return (audio, stopped, trace)."""
        with self._ptt_lock:
            if not self._ptt_stop_requested:
                return None, False, None
            audio = np.concatenate(self._ptt_chunks) if self._ptt_chunks else None
            trace = self._ptt_trace
            self._ptt_chunks.clear()
            self._ptt_stop_requested = False
            self._ptt_trace = None
            return audio, True, trace

    def _next_processing_frame(self, block_size: int) -> np.ndarray:
        """Convert raw capture frames and return one canonical processing frame."""
        while self._processing_frame_buffer.size < block_size:
            raw = self._audio_queue.get(timeout=0.1)
            converted = (
                self._capture_rate_adapter.process(raw)
                if self._capture_rate_adapter is not None
                else np.asarray(raw, dtype=np.float32).reshape(-1)
            )
            if converted.size:
                if self._processing_frame_buffer.size:
                    self._processing_frame_buffer = np.concatenate((self._processing_frame_buffer, converted))
                else:
                    self._processing_frame_buffer = converted
        frame = self._processing_frame_buffer[:block_size]
        self._processing_frame_buffer = self._processing_frame_buffer[block_size:]
        return frame

    @staticmethod
    def _queue_depth(audio_queue) -> Optional[int]:
        try:
            return int(audio_queue.qsize())
        except (AttributeError, NotImplementedError, OSError):
            return None

    def _submit_asr(
        self,
        audio: np.ndarray,
        sample_rate: int,
        trace: VoiceDiagnosticTrace,
        capture_fields: dict,
    ) -> None:
        """Submit one phrase while recording queue/backpressure evidence."""

        audio_bytes = np.asarray(audio, dtype=np.float32).reshape(-1).tobytes()
        enqueue_started = time.monotonic()
        depth_before = self._queue_depth(self.asr_input_queue)
        dropped_utterance_id = None
        outcome = "enqueued"
        try:
            self._utterance_traces[trace.utterance_id] = trace
            self.asr_input_queue.put_nowait(
                (
                    audio_bytes,
                    sample_rate,
                    {
                        "utterance_id": trace.utterance_id,
                        "diagnostic_enabled": self.voice_diagnostics.enabled,
                        "voice_capture_onset_monotonic": trace.onset_timestamp(),
                        "asr_enqueue_monotonic": enqueue_started,
                        "capture": dict(capture_fields),
                    },
                )
            )
        except queue.Full:
            outcome = "drop_oldest"
            try:
                dropped_payload = self.asr_input_queue.get_nowait()
                if isinstance(dropped_payload, tuple) and len(dropped_payload) >= 3:
                    dropped_flags = dropped_payload[2]
                    if isinstance(dropped_flags, dict):
                        dropped_utterance_id = dropped_flags.get("utterance_id")
            except queue.Empty:
                pass
            if dropped_utterance_id:
                dropped_trace = self._utterance_traces.pop(dropped_utterance_id, None)
                if dropped_trace is not None:
                    dropped_trace.mark(
                        "asr_input_dropped",
                        fields={"reason": "drop_oldest", "replaced_by": trace.utterance_id},
                    )
            try:
                self.asr_input_queue.put_nowait(
                    (
                        audio_bytes,
                        sample_rate,
                        {
                            "utterance_id": trace.utterance_id,
                            "diagnostic_enabled": self.voice_diagnostics.enabled,
                            "voice_capture_onset_monotonic": trace.onset_timestamp(),
                            "asr_enqueue_monotonic": enqueue_started,
                            "capture": dict(capture_fields),
                        },
                    )
                )
            except queue.Full:
                outcome = "drop_new"
                self._utterance_traces.pop(trace.utterance_id, None)

        enqueue_finished = time.monotonic()
        depth_after = self._queue_depth(self.asr_input_queue)
        trace.mark_once(
            "asr_enqueue",
            fields={
                **capture_fields,
                "queue_depth_before": depth_before,
                "queue_depth_after": depth_after,
                "enqueue_wait_ms": (enqueue_finished - enqueue_started) * 1000,
                "enqueue_outcome": outcome,
                "dropped_utterance_id": dropped_utterance_id,
            },
            timestamp=enqueue_finished,
            include_resource=self.voice_diagnostics.enabled,
            asr_worker_pid=self.asr_process.pid if self.asr_process is not None else None,
        )
        if outcome != "drop_new":
            self.voice_diagnostics.capture_audio(trace, audio, sample_rate)

    def _record_asr_worker_stage(self, status: dict, receive_timestamp: float) -> None:
        """Record child-process progress and expose it in the parent log."""

        if status.get("type") != _ASR_WORKER_STAGE_MESSAGE:
            return
        stage = status.get("stage")
        utterance_id = status.get("utterance_id")
        if not isinstance(stage, str):
            return
        try:
            worker_timestamp = float(status.get("monotonic_timestamp", receive_timestamp))
        except (TypeError, ValueError):
            worker_timestamp = receive_timestamp
        fields = status.get("fields") if isinstance(status.get("fields"), dict) else {}
        if fields.get("is_partial"):
            return
        worker_pid = status.get("worker_pid") or fields.get("worker_pid")

        with self._asr_worker_state_lock:
            self._asr_worker_last_output_activity_monotonic = receive_timestamp
            if stage == "asr_worker_dequeued" and utterance_id is not None:
                self._asr_worker_latest_dequeued_utterance_id = str(utterance_id)
                self._asr_worker_inflight = {
                    "utterance_id": str(utterance_id),
                    "worker_pid": worker_pid,
                    "dequeued_monotonic": worker_timestamp,
                    "processing_started_monotonic": None,
                    "last_stage": stage,
                    "last_stage_monotonic": worker_timestamp,
                    "last_stage_fields": dict(fields),
                }
                self._asr_worker_stall_warning_key = None
            elif (
                self._asr_worker_inflight is not None
                and str(utterance_id) == self._asr_worker_inflight.get("utterance_id")
            ):
                self._asr_worker_inflight.update(
                    {
                        "worker_pid": worker_pid or self._asr_worker_inflight.get("worker_pid"),
                        "last_stage": stage,
                        "last_stage_monotonic": worker_timestamp,
                        "last_stage_fields": dict(fields),
                    }
                )
                if stage == "asr_worker_transcribe_enter":
                    self._asr_worker_inflight["processing_started_monotonic"] = worker_timestamp
                self._asr_worker_stall_warning_key = None

        resource_snapshot = None
        if stage in {
            "asr_worker_dequeued",
            "asr_worker_transcribe_enter",
            "asr_worker_segments_iteration_begin",
            "asr_worker_exception",
        }:
            resource_snapshot = self.voice_diagnostics.resource_snapshot(asr_worker_pid=worker_pid)
        logger.info(
            "asr_worker_stage | stage=%s | utterance_id=%s | worker_pid=%s | "
            "audio_sample_count=%s | audio_duration_ms=%s | queue_age_ms=%s | "
            "model=%s | device=%s | compute_type=%s | beam_size=%s | best_of=%s | "
            "vad_filter=%s | fields=%s | resource_snapshot=%s",
            stage,
            utterance_id,
            worker_pid,
            fields.get("audio_sample_count"),
            fields.get("audio_duration_ms"),
            fields.get("queue_age_ms"),
            fields.get("model"),
            fields.get("device"),
            fields.get("compute_type"),
            fields.get("beam_size"),
            fields.get("best_of"),
            fields.get("vad_filter"),
            fields,
            resource_snapshot,
        )

    def _record_asr_worker_output(self, result: object, receive_timestamp: float) -> None:
        """Mark result-queue activity and retire its matching in-flight item."""

        flags = result[2] if isinstance(result, tuple) and len(result) >= 3 else {}
        if not isinstance(flags, dict):
            flags = {}
        utterance_id = flags.get("utterance_id")
        text = result[0].strip() if isinstance(result, tuple) and result and isinstance(result[0], str) else ""
        asr_error = flags.get("asr_error")
        with self._asr_worker_state_lock:
            self._asr_worker_last_output_activity_monotonic = receive_timestamp
            if (
                utterance_id is not None
                and self._asr_worker_inflight is not None
                and str(utterance_id) == self._asr_worker_inflight.get("utterance_id")
            ):
                self._asr_worker_inflight = None
                self._asr_worker_stall_warning_key = None
        logger.info(
            "asr_worker_output_received | utterance_id=%s | text_length=%s | "
            "asr_error=%s | input_queue_depth=%s | output_queue_depth=%s",
            utterance_id,
            len(text),
            asr_error,
            self._queue_depth(self.asr_input_queue),
            self._queue_depth(self.asr_output_queue),
        )

    def _asr_worker_alive(self) -> Optional[bool]:
        process = self.asr_process
        if process is None:
            return None
        try:
            return bool(process.is_alive())
        except (OSError, ValueError):
            return None

    def _check_asr_worker_stall(self) -> None:
        """Warn about an aged child job plus backlog; never restart it."""

        now = time.monotonic()
        with self._asr_worker_state_lock:
            if now - self._asr_worker_last_watchdog_monotonic < _ASR_WORKER_WATCHDOG_INTERVAL_S:
                return
            self._asr_worker_last_watchdog_monotonic = now
            state = dict(self._asr_worker_inflight) if self._asr_worker_inflight is not None else None
            last_output = self._asr_worker_last_output_activity_monotonic
        if state is None:
            return

        started = state.get("processing_started_monotonic") or state.get("dequeued_monotonic")
        if started is None:
            return
        age_ms = max(0.0, (now - float(started)) * 1000)
        if age_ms < _ASR_WORKER_STALL_THRESHOLD_S * 1000:
            return

        input_queue_depth = self._queue_depth(self.asr_input_queue)
        worker_alive = self._asr_worker_alive()
        # ponytail: require backlog or dead worker; avoids false alarms for one legitimate long decode.
        if worker_alive is True and input_queue_depth == 0:
            return
        warning_key = (state.get("utterance_id"), state.get("last_stage"))
        with self._asr_worker_state_lock:
            if warning_key == self._asr_worker_stall_warning_key:
                return
            self._asr_worker_stall_warning_key = warning_key

        worker_pid = state.get("worker_pid") or getattr(self.asr_process, "pid", None)
        try:
            poller_alive = bool(self.asr_poller_thread and self.asr_poller_thread.is_alive())
        except (OSError, ValueError):
            poller_alive = None
        output_queue_depth = self._queue_depth(self.asr_output_queue)
        output_age_ms = (
            max(0.0, (now - last_output) * 1000) if last_output is not None else None
        )
        resource_snapshot = self.voice_diagnostics.resource_snapshot(asr_worker_pid=worker_pid)
        logger.warning(
            "asr_worker_stall_suspected | utterance_id=%s | last_stage=%s | "
            "age_ms=%.1f | worker_alive=%s | asr_poller_alive=%s | "
            "input_queue_depth=%s | output_queue_depth=%s | "
            "output_queue_last_activity_age_ms=%s | latest_dequeued_utterance_id=%s | "
            "resource_snapshot=%s",
            state.get("utterance_id"),
            state.get("last_stage"),
            age_ms,
            worker_alive,
            poller_alive,
            input_queue_depth,
            output_queue_depth,
            output_age_ms,
            self._asr_worker_latest_dequeued_utterance_id,
            resource_snapshot,
        )

    def _run(self):
        """Own the capture loop's lifetime so it can never strand the ASR worker.

        stop() is the graceful path and already quiesces the worker itself, so
        it sets stop_event first and this finally stands aside. Anything else
        that ends the loop -- an exception in device setup, stream handling or
        the VAD state machine -- falls through here and reclaims the child
        instead of leaving a live process nobody owns.
        """
        try:
            self._run_capture_loop()
        finally:
            if not self.stop_event.is_set() and _terminate_asr_process(
                self.asr_process, "capture_loop_exited"
            ):
                _forget_asr_process(self.asr_process)

    def _run_capture_loop(self):
        samplerate = PROCESSING_SAMPLE_RATE
        block_size = CAPTURE_BLOCK_SIZE
        self._capture_rate_adapter = None
        self._processing_frame_buffer = np.empty(0, dtype=np.float32)

        self._audio_queue: queue.Queue = queue.Queue(maxsize=32)

        # Resolve input device: -1 -> system default
        input_device = None if self.config.mic_index == -1 else self.config.mic_index

        selected_device_index = input_device
        device_info: dict = {
            "configured_device_index": self.config.mic_index,
            "configured_sample_rate": samplerate,
            "processing_sample_rate": samplerate,
            "capture_sample_rate": None,
            "resampling_active": False,
            "input_stream_started": False,
            "channels": 1,
            "block_size": block_size,
        }
        try:
            if selected_device_index is None:
                selected_device_index = int(sd.default.device[0])
            dev_info = sd.query_devices(selected_device_index)
            hostapi_index = int(dev_info.get("hostapi", -1))
            hostapi_info = sd.query_hostapis(hostapi_index) if hostapi_index >= 0 else {}
            device_info.update(
                {
                    "selected_device_index": selected_device_index,
                    "device_name": str(dev_info.get("name", selected_device_index)),
                    "host_api": str(hostapi_info.get("name", "unknown")),
                    "host_api_index": hostapi_index,
                    "max_input_channels": int(dev_info.get("max_input_channels", 0)),
                    "native_sample_rate": float(dev_info.get("default_samplerate", 0.0)),
                }
            )
        except Exception as error:
            device_info["selected_device_index"] = selected_device_index
            self._set_readiness("failed", error=self._safe_audio_error(error), device_info=device_info)
            self._set_asr_readiness("failed", "microphone unavailable; ASR worker was not started")
            logger.error("Failed to inspect audio input device: %s", error)
            return

        try:
            self.audio_stream, selected_device_index, capture_sample_rate = self._open_input_stream(
                samplerate,
                block_size,
                self._capture_callback,
                self.config.mic_index,
                float(device_info.get("native_sample_rate") or 0.0),
            )
            opened_info = sd.query_devices(selected_device_index)
            opened_hostapi_index = int(opened_info.get("hostapi", -1))
            opened_hostapi = sd.query_hostapis(opened_hostapi_index) if opened_hostapi_index >= 0 else {}
            device_info.update(
                {
                    "selected_device_index": selected_device_index,
                    "device_name": str(opened_info.get("name", selected_device_index)),
                    "host_api": str(opened_hostapi.get("name", "unknown")),
                    "host_api_index": opened_hostapi_index,
                    "max_input_channels": int(opened_info.get("max_input_channels", 0)),
                    "native_sample_rate": float(opened_info.get("default_samplerate", 0.0)),
                    "capture_sample_rate": capture_sample_rate,
                    "processing_sample_rate": samplerate,
                    "resampling_active": capture_sample_rate != samplerate,
                }
            )
            self._capture_rate_adapter = _CaptureRateAdapter(capture_sample_rate, samplerate)
            device_info["input_stream_started"] = True
        except Exception as e:
            if self.audio_stream is not None:
                try:
                    self.audio_stream.close()
                except Exception:
                    pass
                self.audio_stream = None
            self._capture_rate_adapter = None
            self._set_readiness("failed", error=self._safe_audio_error(e), device_info=device_info)
            self._set_asr_readiness("failed", "microphone unavailable; ASR worker was not started")
            logger.error(
                "Audio input readiness failed: device=%s index=%s host_api=%s "
                "max_input_channels=%s configured_rate=%s native_rate=%s "
                "channels=%s block=%s stream_open=False error=%s",
                device_info.get("device_name"),
                device_info.get("selected_device_index"),
                device_info.get("host_api"),
                device_info.get("max_input_channels"),
                device_info.get("configured_sample_rate"),
                device_info.get("native_sample_rate"),
                device_info.get("channels"),
                device_info.get("block_size"),
                self._safe_audio_error(e),
            )
            return

        self._set_readiness("ready", device_info={**device_info, "stream_open": True})
        logger.info(
            "Audio stream opened: device=%s index=%s host_api=%s host_api_index=%s capture_rate=%s "
            "processing_rate=%s native_rate=%s resampling=%s channels=%s block=%s",
            device_info.get("device_name"),
            device_info.get("selected_device_index"),
            device_info.get("host_api"),
            device_info.get("host_api_index"),
            device_info.get("capture_sample_rate"),
            device_info.get("processing_sample_rate"),
            device_info.get("native_sample_rate"),
            device_info.get("resampling_active"),
            1,
            block_size,
        )

        def _rate_fields() -> dict:
            return {
                "capture_sample_rate": device_info.get("capture_sample_rate"),
                "processing_sample_rate": samplerate,
                "resampling_active": device_info.get("resampling_active", False),
            }

        # Start ASR worker process
        _asr_config = {
            "beam_size": self.config.asr_beam_size,
            "best_of": self.config.asr_best_of,
            "repetition_penalty": self.config.asr_repetition_penalty,
            "vad_threshold": getattr(self.config, "asr_vad_threshold", 0.45),
            "min_speech_duration_ms": self.config.vad_min_speech_duration_ms,
            "max_speech_duration_s": self.config.vad_max_speech_duration_s,
            "min_silence_duration_ms": self.config.vad_min_silence_duration_ms,
            "speech_pad_ms": self.config.vad_speech_pad_ms,
        }
        self.asr_process = mp.Process(
            target=asr_worker_process,
            args=(
                self.asr_input_queue,
                self.asr_output_queue,
                self.config.whisper_model,
                self.config.gpu_device,
                self.config.default_language,
                _asr_config,
            ),
            daemon=True,
        )
        self.asr_process.start()
        # Registered before anything else can fail so no later exception in this
        # loop leaves a child that only the atexit net knows about.
        _register_asr_process(self.asr_process)
        self.voice_diagnostics.start_resource_sampler(asr_worker_pid=self.asr_process.pid)
        self._set_asr_readiness("starting")
        logger.info("ASR worker process started.")

        # VAD state
        _vad_threshold = self.config.vad_threshold
        _vad_noise_floor_rms: Optional[float] = None
        _vad_noise_samples: list[float] = []
        _vad_noise_calibration_frames = max(
            1,
            int(_VAD_NOISE_CALIBRATION_SECONDS * samplerate / block_size),
        )
        _vad_noise_calibrated = False
        _silence_timeout = self.config.vad_silence_timeout
        _phrase_min_duration = self.config.phrase_min_duration
        _phrase_max_duration = self.config.phrase_max_duration
        if not math.isfinite(_phrase_max_duration) or _phrase_max_duration <= 0:
            _phrase_max_duration = block_size / samplerate
            _phrase_max_samples = block_size
            logger.warning("Invalid phrase_max_duration; limiting voice capture to one audio block")
        else:
            _phrase_max_samples = int(_phrase_max_duration * samplerate)
            if _phrase_max_samples <= 0:
                logger.warning(
                    "phrase_max_duration is shorter than one sample; disabling VAD capture"
                )
        _pre_roll_samples = int(samplerate * 0.8)  # 800ms pre-roll buffer
        _pre_roll_buffer: deque = deque(maxlen=_pre_roll_samples // block_size)

        is_speech = False
        speech_start_time = 0.0
        last_speech_time = 0.0
        speech_buffer = []
        speech_buffer_sample_count = 0
        _frame_count = 0
        _rms_log_interval = int(3.0 * samplerate / block_size)  # log every ~3s
        # Require 2 consecutive loud frames (~128ms) before confirming onset, so a single
        # ~64ms keyboard click transient can't trigger it -- real speech sustains across frames.
        _onset_debounce_frames = 2
        _consecutive_loud_frames = 0
        speech_trace: Optional[VoiceDiagnosticTrace] = None
        speech_onset_rms: Optional[float] = None
        speech_start_monotonic: Optional[float] = None
        last_speech_monotonic: Optional[float] = None
        speech_pre_roll_samples = 0

        # Wake word sliding buffer (~2s at 16kHz for inference)
        _ww_buffer_samples = samplerate * 2  # 32000 samples = 2s
        _ww_buffer: deque = deque(maxlen=_ww_buffer_samples // block_size + 1)
        _ww_check_interval = max(1, block_size // 512)  # scale with block_size
        _ww_check_counter = 0

        while not self.stop_event.is_set():
            self._check_asr_worker_stall()
            try:
                data = self._next_processing_frame(block_size)
            except queue.Empty:
                continue

            # PTT-only mode: even a frame queued by a race is discarded before
            # RMS, calibration, pre-roll, VAD, wake or ASR can observe it.
            if self._should_drop_capture_frame():
                continue

            # Do not queue startup audio behind the ASR model load and warm-up.
            if not self.asr_ready:
                continue

            # PTT bypasses VAD timing but still uses the same capture device,
            # ASR worker, and on_speech callback as ordinary voice input.
            with self._ptt_lock:
                ptt_active = self._ptt_active
                ptt_trace = self._ptt_trace
                if ptt_active:
                    self._ptt_chunks.append(data.copy())
                    if ptt_trace is not None:
                        self._partial_utterance_id = ptt_trace.utterance_id
                        if not self._partial_pending and time.monotonic() - self._partial_last_submit >= 1.0:
                            self._submit_partial_asr(
                                np.concatenate(self._ptt_chunks), samplerate, ptt_trace.utterance_id,
                            )
            ptt_audio, ptt_stop, ptt_stop_trace = self._take_ptt_completion()
            if ptt_stop:
                ptt_trace = ptt_stop_trace
            if ptt_active or ptt_stop:
                # Do not carry a VAD phrase across a PTT turn boundary.
                is_speech = False
                speech_buffer = []
                _consecutive_loud_frames = 0
                if ptt_stop:
                    self._partial_utterance_id = None
                if ptt_audio is not None and len(ptt_audio) >= block_size:
                    if ptt_trace is None:
                        ptt_trace = self.voice_diagnostics.new_trace()
                        ptt_trace.mark_once(
                            "voice_capture_onset",
                            fields={"capture_mode": "ptt", "onset_rms": None},
                        )
                    ptt_trace.mark_once(
                        "voice_capture_endpoint",
                        fields={
                            **_rate_fields(),
                            "capture_mode": "ptt",
                            "configured_sample_rate": samplerate,
                            "submitted_sample_count": int(len(ptt_audio)),
                            "submitted_duration_ms": len(ptt_audio) / samplerate * 1000,
                            "vad_measured_speech_duration_ms": None,
                            "effective_pre_roll_ms": 0.0,
                            "speech_onset_rms": None,
                            "vad_threshold": _vad_threshold,
                            "vad_min_speech_duration_ms": self.config.vad_min_speech_duration_ms,
                            "vad_min_silence_duration_ms": self.config.vad_min_silence_duration_ms,
                            "vad_speech_pad_ms": self.config.vad_speech_pad_ms,
                            "endpoint_silence_duration_ms": None,
                            "phrase_min_duration_ms": _phrase_min_duration * 1000,
                            "phrase_max_duration_s": _phrase_max_duration,
                        },
                        include_resource=self.voice_diagnostics.enabled,
                        asr_worker_pid=self.asr_process.pid if self.asr_process is not None else None,
                    )
                    self._submit_asr(
                        ptt_audio,
                        samplerate,
                        ptt_trace,
                        {
                            **_rate_fields(),
                            "capture_mode": "ptt",
                            "configured_sample_rate": samplerate,
                            "submitted_sample_count": int(len(ptt_audio)),
                            "submitted_duration_ms": len(ptt_audio) / samplerate * 1000,
                            "vad_measured_speech_duration_ms": None,
                            "effective_pre_roll_ms": 0.0,
                            "speech_onset_rms": None,
                            "vad_threshold": _vad_threshold,
                            "vad_min_speech_duration_ms": self.config.vad_min_speech_duration_ms,
                            "vad_min_silence_duration_ms": self.config.vad_min_silence_duration_ms,
                            "vad_speech_pad_ms": self.config.vad_speech_pad_ms,
                            "endpoint_silence_duration_ms": None,
                            "phrase_min_duration_ms": _phrase_min_duration * 1000,
                            "phrase_max_duration_s": _phrase_max_duration,
                        },
                    )
                continue

            # -- Wake word gating --
            # When wake word is enabled and we're NOT in an active session,
            # feed audio to the wake word detector instead of running VAD.
            if self._wake_word_detector is not None and not self._wake_word_active:
                _ww_buffer.append(data.copy())
                _ww_check_counter += 1
                if _ww_check_counter >= _ww_check_interval:
                    _ww_check_counter = 0
                    if len(_ww_buffer) >= _ww_buffer_samples // block_size:
                        ww_audio = np.concatenate(list(_ww_buffer)).flatten()
                        if self._wake_word_detector.is_triggered(ww_audio):
                            logger.info("wake_word_detected")
                            self._wake_word_active = True
                            self._last_activity_time = time.time()
                            # Play chime (non-blocking)
                            self._play_wake_chime()
                            # Notify the canonical runtime callback.
                            if self._on_wake_word:
                                try:
                                    self._on_wake_word()
                                except Exception as e:
                                    logger.debug(f"wake_word_callback error: {e}")
                continue  # skip VAD when not in active session

            # -- Activity timeout check --
            if (
                self._wake_word_detector is not None
                and self._wake_word_active
                and not is_speech  # only check when not mid-speech
            ):
                elapsed = time.time() - self._last_activity_time
                if elapsed > self.config.wake_word_activity_timeout_seconds:
                    logger.info("wake_word_inactive | timeout reached")
                    self._wake_word_active = False
                    _ww_buffer.clear()
                    _ww_check_counter = 0


            rms = float(np.sqrt(np.mean(data**2) + 1e-10))
            _frame_count += 1

            if not _vad_noise_calibrated and not is_speech:
                _vad_noise_samples.append(rms)
                if len(_vad_noise_samples) >= _vad_noise_calibration_frames:
                    _vad_noise_floor_rms = float(
                        np.percentile(_vad_noise_samples, _VAD_NOISE_PERCENTILE)
                    )
                    _vad_threshold = self._effective_vad_threshold(
                        self.config.vad_threshold,
                        _vad_noise_samples,
                    )
                    _vad_noise_calibrated = True
                    logger.info(
                        "vad_noise_calibrated | samples=%s noise_floor_rms=%.6f "
                        "configured_threshold=%.4f effective_threshold=%.4f",
                        len(_vad_noise_samples),
                        _vad_noise_floor_rms,
                        self.config.vad_threshold,
                        _vad_threshold,
                    )

            # Periodic RMS logging for mic level diagnostics
            if _frame_count % _rms_log_interval == 0:
                logger.debug(
                    f"vad_rms | rms={rms:.4f} threshold={_vad_threshold} speech={is_speech}"
                )

            # Retain pre-roll only when the configured sample budget permits capture.
            if _phrase_max_samples > 0:
                _pre_roll_buffer.append(data.copy())

            # Do not let startup noise become an utterance while the endpoint
            # baseline is still being measured.
            if not _vad_noise_calibrated:
                continue

            if not is_speech:
                if _phrase_max_samples <= 0:
                    _consecutive_loud_frames = 0
                    continue
                if rms > _vad_threshold:
                    _consecutive_loud_frames += 1
                else:
                    _consecutive_loud_frames = 0
                if self._speech_onset_confirmed(_consecutive_loud_frames, _onset_debounce_frames):
                    is_speech = True
                    _consecutive_loud_frames = 0
                    speech_start_time = time.time()
                    last_speech_time = time.time()
                    speech_start_monotonic = time.monotonic()
                    last_speech_monotonic = speech_start_monotonic
                    speech_onset_rms = rms
                    speech_trace = self.voice_diagnostics.new_trace()
                    self._partial_utterance_id = speech_trace.utterance_id
                    logger.info(
                        f"vad_speech_onset | rms={rms:.4f} threshold={_vad_threshold}"
                    )
                    speech_trace.mark_once(
                        "voice_capture_onset",
                        fields={
                            **_rate_fields(),
                            "capture_mode": "vad",
                            "configured_sample_rate": samplerate,
                            "speech_onset_rms": rms,
                            "vad_threshold": _vad_threshold,
                            "vad_configured_threshold": self.config.vad_threshold,
                            "vad_noise_floor_rms": _vad_noise_floor_rms,
                            "onset_debounce_frames": _onset_debounce_frames,
                            "pre_roll_configured_ms": 800.0,
                            "pre_roll_buffer_samples": len(_pre_roll_buffer) * block_size,
                            "effective_pre_roll_ms": len(_pre_roll_buffer) * block_size / samplerate * 1000,
                            "vad_min_speech_duration_ms": self.config.vad_min_speech_duration_ms,
                            "vad_min_silence_duration_ms": self.config.vad_min_silence_duration_ms,
                            "vad_speech_pad_ms": self.config.vad_speech_pad_ms,
                        },
                        include_resource=self.voice_diagnostics.enabled,
                        asr_worker_pid=self.asr_process.pid if self.asr_process is not None else None,
                    )
                    self._notify_speech_onset(speech_trace, rms, samplerate)
                    self._emit_vad_start()
                    # Prepend pre-roll buffer to prevent clipping first words
                    pre_roll_frames = self._speech_buffer_from_pre_roll(_pre_roll_buffer)
                    pre_roll_audio = (
                        np.concatenate(pre_roll_frames)[-_phrase_max_samples:]
                        if pre_roll_frames
                        else np.empty(0, dtype=np.float32)
                    )
                    speech_buffer = [pre_roll_audio] if pre_roll_audio.size else []
                    speech_buffer_sample_count = len(pre_roll_audio)
                    speech_pre_roll_samples = speech_buffer_sample_count
                continue

            # During speech
            now = time.time()
            duration = now - speech_start_time
            capture_limit_reached = (
                speech_buffer_sample_count >= _phrase_max_samples
                or duration >= _phrase_max_duration
            )
            remaining_samples = _phrase_max_samples - speech_buffer_sample_count
            if not capture_limit_reached and remaining_samples > 0:
                captured_frame = data[:remaining_samples].copy()
                speech_buffer.append(captured_frame)
                speech_buffer_sample_count += len(captured_frame)
            buffer_limit_reached = (
                capture_limit_reached
                or speech_buffer_sample_count >= _phrase_max_samples
                or duration >= _phrase_max_duration
            )

            if (
                not capture_limit_reached
                and self._speech_continues(rms, _vad_threshold, _vad_noise_floor_rms)
            ):
                last_speech_time = now
                last_speech_monotonic = time.monotonic()

            silence_duration = now - last_speech_time

            should_end = buffer_limit_reached or self._should_end_speech(
                silence_duration,
                duration,
                _silence_timeout,
                _phrase_min_duration,
                _phrase_max_duration,
            )

            if should_end:
                self._partial_utterance_id = None
                is_speech = False
                if speech_buffer_sample_count <= 0:
                    speech_buffer = []
                    speech_buffer_sample_count = 0
                    _consecutive_loud_frames = 0
                    speech_trace = None
                    speech_onset_rms = None
                    speech_start_monotonic = None
                    last_speech_monotonic = None
                    speech_pre_roll_samples = 0
                    _pre_roll_buffer.clear()
                    continue
                audio = np.concatenate(speech_buffer)
                speech_buffer = []
                speech_buffer_sample_count = 0
                _consecutive_loud_frames = 0
                duration_ms = duration * 1000
                endpoint_monotonic = time.monotonic()
                logger.info(
                    "vad_speech_offset | duration_ms=%.0f samples=%s endpoint_silence_ms=%.0f timeout_ms=%.0f",
                    duration_ms,
                    len(audio),
                    silence_duration * 1000,
                    _silence_timeout * 1000,
                )
                if speech_trace is not None:
                    capture_fields = {
                        **_rate_fields(),
                        "capture_mode": "vad",
                        "configured_sample_rate": samplerate,
                        "submitted_sample_count": int(len(audio)),
                        "submitted_duration_ms": len(audio) / samplerate * 1000,
                        "vad_measured_speech_duration_ms": (
                            (endpoint_monotonic - speech_start_monotonic) * 1000
                            if speech_start_monotonic is not None
                            else duration_ms
                        ),
                        "effective_pre_roll_ms": speech_pre_roll_samples / samplerate * 1000,
                        "pre_roll_configured_ms": 800.0,
                        "pre_roll_buffer_samples": speech_pre_roll_samples,
                        "speech_onset_rms": speech_onset_rms,
                        "vad_threshold": _vad_threshold,
                        "vad_active_duration_ms": (
                            max(0.0, (last_speech_monotonic - speech_start_monotonic) * 1000)
                            if last_speech_monotonic is not None and speech_start_monotonic is not None
                            else 0.0
                        ),
                        "vad_configured_threshold": self.config.vad_threshold,
                        "vad_noise_floor_rms": _vad_noise_floor_rms,
                        "vad_min_speech_duration_ms": self.config.vad_min_speech_duration_ms,
                        "vad_min_silence_duration_ms": self.config.vad_min_silence_duration_ms,
                        "vad_speech_pad_ms": self.config.vad_speech_pad_ms,
                        "endpoint_silence_duration_ms": (
                            (endpoint_monotonic - last_speech_monotonic) * 1000
                            if last_speech_monotonic is not None
                            else silence_duration * 1000
                        ),
                        "phrase_min_duration_ms": _phrase_min_duration * 1000,
                        "phrase_max_duration_s": _phrase_max_duration,
                        "onset_frame_duplicated_in_buffer": False,
                        "onset_frame_counted_once": True,
                    }
                    speech_trace.mark_once(
                        "voice_capture_endpoint",
                        fields=capture_fields,
                        timestamp=endpoint_monotonic,
                        include_resource=self.voice_diagnostics.enabled,
                        asr_worker_pid=self.asr_process.pid if self.asr_process is not None else None,
                    )
                    self._submit_asr(audio, samplerate, speech_trace, capture_fields)
                speech_trace = None
                speech_onset_rms = None
                speech_start_monotonic = None
                last_speech_monotonic = None
                speech_pre_roll_samples = 0
            elif (speech_trace is not None and not self._partial_pending
                  and time.monotonic() - self._partial_last_submit >= 1.0):
                self._submit_partial_asr(
                    np.concatenate(speech_buffer),
                    samplerate,
                    speech_trace.utterance_id,
                    {
                        "capture_mode": "vad",
                        "speech_onset_rms": speech_onset_rms,
                        "vad_threshold": _vad_threshold,
                        "vad_active_duration_ms": (
                            max(0.0, (last_speech_monotonic - speech_start_monotonic) * 1000)
                            if last_speech_monotonic is not None and speech_start_monotonic is not None
                            else 0.0
                        ),
                    },
                )

    def _asr_poller_loop(self):
        """Poll ASR results and forward to on_speech callback."""
        while not self.stop_event.is_set():
            try:
                result = self.asr_output_queue.get(timeout=0.1)
                receive_timestamp = time.monotonic()
                if isinstance(result, dict):
                    if result.get("type") == _ASR_WORKER_STAGE_MESSAGE:
                        self._record_asr_worker_stage(result, receive_timestamp)
                        continue
                    with self._asr_worker_state_lock:
                        self._asr_worker_last_output_activity_monotonic = receive_timestamp
                    if result.get("type") == "ready":
                        metrics = result.get("metrics")
                        self.asr_startup_metrics = dict(metrics) if isinstance(metrics, dict) else {}
                        self._set_asr_readiness("ready")
                        logger.info(
                            "ASR readiness acknowledged by worker | model_load_ms=%s | "
                            "warmup_inference_ms=%s | asr_ready_ms=%s",
                            self.asr_startup_metrics.get("model_load_ms"),
                            self.asr_startup_metrics.get("warmup_inference_ms"),
                            self.asr_startup_metrics.get("asr_ready_ms"),
                        )
                    elif result.get("type") == "failed":
                        metrics = result.get("metrics")
                        self.asr_startup_metrics = dict(metrics) if isinstance(metrics, dict) else {}
                        self._set_asr_readiness("failed", str(result.get("error") or "worker initialization failed"))
                    continue
                flags = result[2] if isinstance(result, tuple) and len(result) >= 3 else {}
                if not isinstance(flags, dict):
                    flags = {}
                if flags.get("is_partial"):
                    self._handle_partial_asr(result)
                    continue
                self._record_asr_worker_output(result, receive_timestamp)
                if flags.get("is_warmup"):
                    continue
                utterance_id = flags.get("utterance_id")
                trace = self._utterance_traces.pop(utterance_id, None) if utterance_id else None
                if trace is not None:
                    trace.import_stage_events(flags.get("diagnostic_stages"))
                    complete_timestamp = flags.get("asr_complete_monotonic")
                    try:
                        result_age_ms = (receive_timestamp - float(complete_timestamp)) * 1000
                    except (TypeError, ValueError):
                        result_age_ms = None
                    trace.mark(
                        "asr_poller_receive",
                        fields={
                            "result_age_ms": result_age_ms,
                            "output_queue_depth": self._queue_depth(self.asr_output_queue),
                            "worker_pid": self.asr_process.pid if self.asr_process is not None else None,
                            "confidence_semantics": flags.get("confidence_semantics"),
                        },
                        timestamp=receive_timestamp,
                        include_resource=self.voice_diagnostics.enabled,
                        asr_worker_pid=self.asr_process.pid if self.asr_process is not None else None,
                    )
                if result and self.on_speech:
                    # Worker sends (text, legacy_language_probability, flags_dict) tuples.
                    text = result[0].strip() if isinstance(result, tuple) else str(result).strip()
                    if text:
                        # Reset wake word activity timer on user speech
                        if self._wake_word_detector is not None:
                            self._last_activity_time = time.time()
                        if trace is not None:
                            trace.mark_once(
                                "speech_callback",
                                fields={
                                    "transcript_length": len(text),
                                    "language_probability": flags.get("language_probability"),
                                    "confidence_semantics": flags.get("confidence_semantics"),
                                },
                                timestamp=time.monotonic(),
                            )
                        metadata = {
                            "utterance_id": utterance_id,
                            "trace": trace,
                            "asr_quality": flags.get("asr_quality", {}),
                            "audio": flags.get("capture", {}),
                            "confidence": result[1] if isinstance(result, tuple) and len(result) >= 2 else None,
                            "language_probability": flags.get("language_probability"),
                            "confidence_semantics": flags.get("confidence_semantics"),
                        }
                        if self._speech_callback_mode == "positional":
                            self.on_speech(text, metadata)
                        elif self._speech_callback_mode == "keyword":
                            self.on_speech(text, diagnostic_metadata=metadata)
                        else:
                            self.on_speech(text)
            except queue.Empty:
                self._check_asr_worker_stall()
                if self.asr_process is not None and not self.asr_process.is_alive() and not self.asr_ready:
                    self._set_asr_readiness("failed", "ASR worker exited before readiness")
                continue
            except Exception as e:
                logger.error(f"asr_poller_error | {e}")

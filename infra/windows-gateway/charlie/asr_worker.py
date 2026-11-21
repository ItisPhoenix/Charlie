import logging
import multiprocessing as mp
import os
import queue
import threading
import time
from typing import Any, Optional

import numpy as np

from charlie.voice_diagnostics import VoiceDiagnostics


def __getattr__(name: str) -> Any:
    """Lazily expose ``WhisperModel`` without paying its ~6s import at spawn.

    ``faster_whisper`` pulls ctranslate2 and onnxruntime, which costs several seconds
    on a spawned child. Importing it at module scope would spend that whole window
    before :func:`install_parent_death_watchdog` could arm, so a parent killed during
    startup left a live orphan. Resolving it on first attribute access keeps the
    module-level name available (including for patching in tests) while moving the
    cost to after the watchdog is watching.
    """
    if name == "WhisperModel":
        from faster_whisper import WhisperModel as _WhisperModel

        return _WhisperModel
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")

# Set up logging for the worker process
logging.basicConfig(level=logging.INFO)
logger = logging.getLogger("charlie.asr_worker")


# Exit status used when the worker terminates itself because the process that
# spawned it died. Distinct so a surviving log line is diagnosable.
PARENT_DEATH_EXIT_CODE = 75
_PARENT_DEATH_POLL_SECONDS = 1.0


class ParentDeathWatchdog:
    """Terminate this worker when the process that spawned it dies.

    On Windows a ``spawn`` child is an independent process created by
    ``CreateProcess`` with no job object attached, so the OS ties nothing
    about its lifetime to the parent. ``daemon=True`` only buys cleanup via
    ``multiprocessing.util._exit_function``, which runs from ``atexit`` in the
    *parent* -- and ``TerminateProcess`` (``Stop-Process -Force``,
    ``taskkill /F``) skips ``atexit``, ``finally`` blocks, and every other
    user-mode cleanup path. A parent-side ``finally`` therefore cannot cover a
    hard parent kill; only the child noticing can. That is the whole reason
    this runs here instead of in the parent.

    The parent is watched through ``multiprocessing.parent_process()``, whose
    ``sentinel`` is the parent's OS handle on Windows (opened ``SYNCHRONIZE`` by
    ``spawn_main``) and its pipe sentinel on POSIX. It is therefore
    handle-based rather than pid-based, so a recycled pid can never keep an
    orphaned worker alive.

    The watchdog is a daemon thread, so it can never itself hold the process
    open, and it stays inert while the parent is alive -- the worker remains
    fully stoppable through its normal input-queue sentinel.
    """

    def __init__(
        self,
        *,
        poll_seconds: float = _PARENT_DEATH_POLL_SECONDS,
        exit_code: int = PARENT_DEATH_EXIT_CODE,
    ) -> None:
        self._poll_seconds = max(0.01, float(poll_seconds))
        self._exit_code = int(exit_code)
        self._stop = threading.Event()
        self._thread: Optional[threading.Thread] = None
        self._parent_pid: Optional[int] = None

    @staticmethod
    def _watched_parent():
        """Return the spawning parent, or None when there is nothing to watch."""

        try:
            parent = mp.parent_process()
        except Exception:
            return None
        if parent is None:
            return None
        # ``sentinel`` is None when this process was not started by
        # multiprocessing (e.g. tests that call the worker in-process).
        if getattr(parent, "sentinel", None) is None:
            return None
        return parent

    def start(self) -> Optional["ParentDeathWatchdog"]:
        parent = self._watched_parent()
        if parent is None:
            return None
        if self._thread is not None:
            return self
        self._parent_pid = getattr(parent, "pid", None)
        thread = threading.Thread(
            target=self._watch,
            args=(parent,),
            daemon=True,
            name="ASRParentDeathWatchdog",
        )
        self._thread = thread
        thread.start()
        logger.info(
            "ASR parent-death watchdog armed | parent_pid=%s | poll_s=%.2f",
            self._parent_pid,
            self._poll_seconds,
        )
        return self

    def _watch(self, parent: Any) -> None:
        while not self._stop.is_set():
            try:
                # Blocks in the kernel on the parent's handle/fd and returns as
                # soon as the parent is signalled, so a hard kill is observed
                # within one poll interval instead of never.
                parent.join(timeout=self._poll_seconds)
            except Exception as exc:  # pragma: no cover - defensive
                logger.warning("ASR parent-death watchdog poll failed: %s", exc)
                self._stop.wait(self._poll_seconds)
                continue
            if self._stop.is_set():
                return
            try:
                parent_alive = bool(parent.is_alive())
            except Exception:  # pragma: no cover - defensive
                return
            if not parent_alive:
                self._exit_orphaned()
                return

    def _exit_orphaned(self) -> None:
        logger.error(
            "ASR worker exiting: spawning parent %s is gone | exit_code=%d",
            self._parent_pid,
            self._exit_code,
        )
        # Hard exit on purpose: the process that owned this worker's queues,
        # model and lifecycle is already dead, so there is nobody left to drain
        # toward or report to.
        os._exit(self._exit_code)

    def stop(self) -> None:
        """Disarm the watchdog so a deliberate shutdown is never interrupted."""

        self._stop.set()
        thread = self._thread
        if thread is not None and thread.is_alive():
            thread.join(timeout=max(0.2, self._poll_seconds * 2))

    @property
    def armed(self) -> bool:
        return self._thread is not None

    @property
    def parent_pid(self) -> Optional[int]:
        return self._parent_pid


def install_parent_death_watchdog() -> ParentDeathWatchdog:
    """Arm the worker-side parent-death watchdog; inert when not a child."""

    return ParentDeathWatchdog().start() or ParentDeathWatchdog()


# Match openai/whisper CLI's own hallucination-suppression defaults
# (no_speech_threshold=0.6, compression_ratio_threshold=2.4, logprob_threshold=-1.0)
# -- faster-whisper computes all three per segment but never acts on them,
# unlike the CLI. avg_logprob catches confident-sounding-but-wrong text (e.g.
# echoing the hotwords list) that no_speech_prob/compression_ratio miss,
# since that failure mode is neither silence nor a repetition loop.
_NO_SPEECH_PROB_THRESHOLD = 0.6
_COMPRESSION_RATIO_THRESHOLD = 2.4
_AVG_LOGPROB_THRESHOLD = -1.0
# Keep the phrase guard evidence-based so clear speech still reaches the user.
_HALLUCINATION_PHRASE_NO_SPEECH_THRESHOLD = 0.15

# Whisper's well-documented failure mode: on near-silence/room noise it doesn't
# just say nothing, it confidently hallucinates one of a handful of stock
# phrases from its training data (YouTube-style captions). These pass the
# confidence filters above because the model IS confident -- just wrong. Only
# drop them when no_speech_prob also clears the softer threshold above, so a
# genuinely spoken "thank you" still comes through.
_HALLUCINATION_PHRASES = frozenset({
    "thank you",
    "thanks for watching",
    "thank you for watching",
    "please subscribe",
    "bye",
    "bye bye",
    "goodbye",
    "i'm sorry",
})


def _filter_hallucinated_segments(segments, capture: dict | None = None) -> list:
    """Drop segments Whisper itself flags as likely non-speech, a repetition
    loop, or low-confidence -- silence/noise can otherwise decode into a
    plausible-looking sentence (e.g. "thank you for watching", "stop stop
    stop...", or echoing the hotwords list) instead of being dropped."""
    capture = capture or {}
    try:
        onset_rms = float(capture.get("speech_onset_rms"))
        vad_threshold = float(capture.get("vad_threshold"))
        vad_active_duration_ms = float(capture.get("vad_active_duration_ms"))
    except (TypeError, ValueError):
        onset_rms = vad_threshold = vad_active_duration_ms = 0.0
    accepted = []
    for segment in segments:
        stock_phrase = segment.text.strip().lower().rstrip(".!?,;:") in _HALLUCINATION_PHRASES
        # Only stock phrases need sustained voice evidence; command length stays unrestricted.
        weak_vad_audio = bool(
            capture.get("capture_mode") == "vad"
            and onset_rms > 0
            and vad_threshold > 0
            and (
                onset_rms <= vad_threshold * 2.0
                or vad_active_duration_ms < 500.0
            )
        )
        suppress_stock_phrase = stock_phrase and (
            segment.no_speech_prob >= _HALLUCINATION_PHRASE_NO_SPEECH_THRESHOLD or weak_vad_audio
        )
        if stock_phrase:
            logger.info(
                "asr_stock_phrase_evaluated | no_speech_prob=%.3f | avg_logprob=%.3f | "
                "speech_onset_rms=%.4f | vad_threshold=%.4f | vad_active_ms=%.1f | suppressed=%s",
                segment.no_speech_prob,
                segment.avg_logprob,
                onset_rms,
                vad_threshold,
                vad_active_duration_ms,
                suppress_stock_phrase,
            )
        if suppress_stock_phrase:
            continue
        if (
            segment.no_speech_prob < _NO_SPEECH_PROB_THRESHOLD
            and segment.compression_ratio < _COMPRESSION_RATIO_THRESHOLD
            and segment.avg_logprob > _AVG_LOGPROB_THRESHOLD
        ):
            accepted.append(segment)
    return accepted


def _numeric_mean(segments: list[Any], attribute: str) -> Optional[float]:
    values = []
    for segment in segments:
        try:
            value = getattr(segment, attribute)
            if value is not None:
                values.append(float(value))
        except (AttributeError, TypeError, ValueError):
            continue
    return sum(values) / len(values) if values else None


def _quality_metadata(
    segments: list[Any],
    info: Any,
    text: str,
    *,
    asr_latency_ms: float,
    audio_duration_ms: float,
) -> dict[str, Any]:
    """Expose truthful aggregate metadata from accepted Faster-Whisper segments."""

    return {
        "avg_logprob": _numeric_mean(segments, "avg_logprob"),
        "no_speech_prob": _numeric_mean(segments, "no_speech_prob"),
        "compression_ratio": _numeric_mean(segments, "compression_ratio"),
        "segment_count": len(segments),
        "decoded_text_length": len(text),
        "language": getattr(info, "language", None),
        "language_probability": getattr(info, "language_probability", None),
        "asr_latency_ms": round(asr_latency_ms, 3),
        "audio_duration_ms": round(audio_duration_ms, 3),
    }


def _worker_stage(
    events: list[dict[str, Any]],
    stage: str,
    timestamp: float,
    *,
    previous_timestamp: Optional[float],
    onset_timestamp: Optional[float],
    utterance_id: Optional[str],
    fields: Optional[dict[str, Any]] = None,
) -> float:
    """Capture worker-side stage time without depending on parent process state."""

    event = {
        "utterance_id": utterance_id,
        "turn_id": None,
        "session_id": None,
        "stage": stage,
        "monotonic_timestamp": timestamp,
        "delta_from_previous_stage_ms": (
            (timestamp - previous_timestamp) * 1000 if previous_timestamp is not None else None
        ),
        "delta_from_onset_ms": (
            (timestamp - onset_timestamp) * 1000 if onset_timestamp is not None else None
        ),
        "fields": fields or {},
    }
    events.append(event)
    return timestamp


_ASR_WORKER_STAGE_MESSAGE = "asr_worker_stage"


def _safe_queue_depth(queue_obj: Any) -> Optional[int]:
    try:
        return int(queue_obj.qsize())
    except (AttributeError, NotImplementedError, OSError, ValueError):
        return None


def _worker_resource_fields(worker_diagnostics: Optional[VoiceDiagnostics]) -> dict[str, Any]:
    """Return cached worker resource fields without sampling inference inline."""

    if worker_diagnostics is None:
        return {}
    try:
        snapshot = worker_diagnostics.resource_snapshot(asr_worker_pid=os.getpid())
    except Exception:
        return {}
    return {
        "asr_worker_rss_bytes": snapshot.get("asr_worker_rss_bytes"),
    }


def _emit_worker_stage(
    output_queue: mp.Queue,
    *,
    stage: str,
    utterance_id: Optional[str],
    timestamp: float,
    model_size: str,
    device: str,
    compute_type: str,
    fields: dict[str, Any],
    diagnostic_stages: list[dict[str, Any]],
    diagnostics_enabled: bool,
    worker_diagnostics: Optional[VoiceDiagnostics],
    previous_timestamp: Optional[float],
    onset_timestamp: Optional[float],
    include_resource: bool = False,
) -> Optional[float]:
    """Send one worker boundary event while preserving legacy result tuples."""

    if utterance_id is None:
        return previous_timestamp

    stage_fields = {
        "worker_pid": os.getpid(),
        "model": model_size,
        "device": device,
        "compute_type": compute_type,
        "diagnostic_enabled": diagnostics_enabled,
        **fields,
    }
    if include_resource:
        stage_fields.update(_worker_resource_fields(worker_diagnostics))

    if diagnostics_enabled:
        previous_timestamp = _worker_stage(
            diagnostic_stages,
            stage,
            timestamp,
            previous_timestamp=previous_timestamp,
            onset_timestamp=onset_timestamp,
            utterance_id=utterance_id,
            fields=stage_fields,
        )

    try:
        output_queue.put(
            {
                "type": _ASR_WORKER_STAGE_MESSAGE,
                "stage": stage,
                "utterance_id": utterance_id,
                "worker_pid": os.getpid(),
                "monotonic_timestamp": timestamp,
                "fields": stage_fields,
            }
        )
    except Exception:
        # Diagnostics must never turn a successful transcription into a failed one.
        logger.warning("ASR worker stage delivery failed | stage=%s | utterance_id=%s", stage, utterance_id)
    return previous_timestamp


def _build_transcribe_kwargs(
    is_warmup: bool, flags: dict, default_language: str, asr_config: dict | None
) -> dict:
    """Build faster-whisper transcribe() kwargs.

    initial_prompt is only set for the one-time warm-up call. Passing it on
    every real transcription anchors Whisper onto that fixed text, and on
    weak/ambiguous audio it echoes the prompt back verbatim instead of
    transcribing what was actually said.
    """
    kwargs = dict(
        language=default_language,
        word_timestamps=False,
    )
    if is_warmup:
        kwargs.update(
            initial_prompt=flags.get(
                "warmup_context",
                "This is Charlie, a voice assistant. Short conversational English with real words.",
            ),
            condition_on_previous_text=False,
            beam_size=1,
            best_of=1,
            vad_filter=False,
        )
    else:
        _ac = dict(asr_config or {})
        capture_fields = flags.get("capture") or {}
        kwargs.update(
            condition_on_previous_text=True,
            beam_size=_ac.get("beam_size", 6),
            best_of=_ac.get("best_of", 6),
            # Live capture already segments speech; a second VAD can trim quiet final words.
            vad_filter=capture_fields.get("capture_mode") not in {"ptt", "vad"},
            vad_parameters=dict(
                threshold=_ac.get("vad_threshold", 0.45),
                min_speech_duration_ms=_ac.get("min_speech_duration_ms", 120),
                max_speech_duration_s=_ac.get("max_speech_duration_s", 60),
                min_silence_duration_ms=_ac.get("min_silence_duration_ms", 480),
                speech_pad_ms=_ac.get("speech_pad_ms", 320),
            ),
            repetition_penalty=_ac.get("repetition_penalty", 1.15),
            no_repeat_ngram_size=3,
            hotwords=(
                "Charlie open close start stop search weather time date "
                "notepad chrome calculator Python PyTorch CUDA NVIDIA nvidia-smi VRAM SearXNG code youtube"
            ),
        )
    return kwargs


def asr_worker_process(
    input_queue: mp.Queue,
    output_queue: mp.Queue,
    model_size: str,
    device: str,
    default_language: str,
    asr_config: dict | None = None,
):
    """Own worker resources until model teardown and output flushing finish."""
    watchdog = install_parent_death_watchdog()
    try:
        _run_asr_worker(input_queue, output_queue, model_size, device, default_language, asr_config)
    finally:
        cleanup_started = time.monotonic()
        logger.info("ASR worker model released; closing queues")
        input_queue.close()
        output_queue.close()
        output_queue.join_thread()
        logger.info("ASR worker queues flushed | elapsed_ms=%.1f", (time.monotonic() - cleanup_started) * 1000)
        watchdog.stop()
        logger.info("ASR worker cleanup complete | elapsed_ms=%.1f", (time.monotonic() - cleanup_started) * 1000)


def _run_asr_worker(
    input_queue: mp.Queue,
    output_queue: mp.Queue,
    model_size: str,
    device: str,
    default_language: str,
    asr_config: dict | None = None,
):
    """
    Worker process that handles Whisper transcription.
    """
    compute_type = "float16" if device == "cuda" else "int8"
    logger.info(f"ASR Worker started. Loading model: {model_size} on {device}")
    # ``faster_whisper`` is imported HERE rather than at module scope on purpose.
    # Importing it costs ~6s (ctranslate2 + onnxruntime), and a module-level
    # import would spend that entire window before the watchdog above could arm --
    # so a parent killed during startup left a live orphan behind. The watchdog now
    # arms within milliseconds of the child starting, and the heavy import happens
    # only after parent death is already being watched.
    # Resolve through the module namespace so a test that patches
    # ``charlie.asr_worker.WhisperModel`` is honoured; fall back to the lazy import
    # only when nothing has supplied it.
    whisper_model_cls = globals().get("WhisperModel")
    if whisper_model_cls is None:
        from faster_whisper import WhisperModel as whisper_model_cls

    startup_started = time.perf_counter()
    model_load_ms = None
    warmup_inference_ms = None
    startup_stage = "model_load"

    try:
        try:
            # Load WhisperModel once
            whisper = whisper_model_cls(
                model_size,
                device=device,
                compute_type=compute_type,
                local_files_only=True,
            )
        except Exception as e:
            logger.warning(
                f"ASR Worker: Local load failed for {model_size}, attempting download: {e}"
            )
            try:
                whisper = whisper_model_cls(
                    model_size,
                    device=device,
                    compute_type=compute_type,
                )
            except Exception as e2:
                logger.warning(
                    f"ASR Worker: Failed to load {model_size}: {e2}. Falling back to large-v3."
                )
                whisper = whisper_model_cls(
                    "large-v3",
                    device=device,
                    compute_type=compute_type,
                )

        model_load_ms = (time.perf_counter() - startup_started) * 1000
        logger.info("ASR Worker: Whisper model loaded.")

        startup_stage = "warmup"
        warmup_started = time.perf_counter()
        warmup_flags = {
            "is_warmup": True,
            "warmup_context": (
                "This is Charlie, a voice assistant. Short conversational English with real words."
            ),
        }
        warmup_audio = np.zeros(1600, dtype=np.float32)
        warmup_segments, _ = whisper.transcribe(
            warmup_audio,
            **_build_transcribe_kwargs(True, warmup_flags, default_language, asr_config),
        )
        # faster-whisper performs inference lazily; consume iterator to force CUDA warm-up.
        list(warmup_segments)
        warmup_inference_ms = (time.perf_counter() - warmup_started) * 1000
    except Exception as e:
        metrics = {
            "model_load_ms": round(model_load_ms, 3) if model_load_ms is not None else None,
            "warmup_inference_ms": (
                round(warmup_inference_ms, 3) if warmup_inference_ms is not None else None
            ),
            "asr_ready_ms": None,
        }
        logger.error(
            "ASR startup failed | stage=%s | model_load_ms=%s | warmup_inference_ms=%s | error=%s",
            startup_stage,
            metrics["model_load_ms"],
            metrics["warmup_inference_ms"],
            type(e).__name__,
        )
        output_queue.put(
            {
                "type": "failed",
                "stage": startup_stage,
                "error": f"{type(e).__name__}: {e}",
                "metrics": metrics,
            }
        )
        return

    asr_ready_ms = (time.perf_counter() - startup_started) * 1000
    startup_metrics = {
        "model_load_ms": round(model_load_ms, 3),
        "warmup_inference_ms": round(warmup_inference_ms, 3),
        "asr_ready_ms": round(asr_ready_ms, 3),
    }
    logger.info(
        "ASR Worker ready after warm-up | model_load_ms=%.1f | warmup_inference_ms=%.1f | asr_ready_ms=%.1f",
        startup_metrics["model_load_ms"],
        startup_metrics["warmup_inference_ms"],
        startup_metrics["asr_ready_ms"],
    )
    output_queue.put({"type": "ready", "model": model_size, "metrics": startup_metrics})
    worker_diagnostics = None

    while True:
        last_worker_stage = None
        diagnostic_stages: list[dict[str, Any]] = []
        onset_timestamp = None
        previous_timestamp = None
        diagnostics_enabled = False
        utterance_id = None
        transcribe_kwargs: dict[str, Any] = {}
        worker_fields: dict[str, Any] = {}
        try:
            # Poll with timeout so KeyboardInterrupt can fire cleanly
            try:
                payload = input_queue.get(timeout=1.0)
            except queue.Empty:
                continue
            except Exception as e:
                logger.warning(f"ASR input queue error: {e}")
                continue
            if payload is None:  # Shutdown signal
                logger.info("ASR worker shutdown signal received")
                break

            # Robust unpacking: 3-tuple, 2-tuple, or raw numpy array
            sample_rate = 16000
            if isinstance(payload, tuple) and len(payload) == 3:
                audio_data_bytes, sample_rate, flags = payload
            elif isinstance(payload, tuple) and len(payload) == 2:
                audio_data_bytes, sample_rate = payload
                flags = {}
            elif isinstance(payload, np.ndarray):
                audio_data_bytes = payload.tobytes()
                flags = {}
            else:
                logger.error(f"ASR Worker: Invalid payload type: {type(payload)}")
                continue
            if not isinstance(flags, dict):
                flags = {}
            try:
                sample_rate = int(sample_rate)
            except (TypeError, ValueError):
                sample_rate = 16000
            is_warmup = flags.get("is_warmup", False)
            utterance_id = flags.get("utterance_id")
            diagnostics_enabled = bool(flags.get("diagnostic_enabled", False))
            if diagnostics_enabled and worker_diagnostics is None:
                worker_diagnostics = VoiceDiagnostics(enabled=True, wav_enabled=False)
                worker_diagnostics.start_resource_sampler(asr_worker_pid=os.getpid())
            if diagnostics_enabled:
                try:
                    onset_timestamp = float(flags.get("voice_capture_onset_monotonic"))
                except (TypeError, ValueError):
                    onset_timestamp = None
                try:
                    previous_timestamp = float(flags.get("asr_enqueue_monotonic"))
                except (TypeError, ValueError):
                    previous_timestamp = onset_timestamp

            dequeue_timestamp = time.monotonic()
            audio_data = np.frombuffer(audio_data_bytes, dtype=np.float32)

            transcribe_kwargs = _build_transcribe_kwargs(
                is_warmup, flags, default_language, asr_config
            )
            worker_fields = {
                "is_partial": bool(flags.get("is_partial")),
                "audio_sample_count": int(audio_data.size),
                "audio_duration_ms": audio_data.size / sample_rate * 1000 if sample_rate else None,
                "queue_age_ms": (
                    (dequeue_timestamp - float(flags["asr_enqueue_monotonic"])) * 1000
                    if flags.get("asr_enqueue_monotonic") is not None
                    else None
                ),
                "queue_depth_after_dequeue": _safe_queue_depth(input_queue),
                "beam_size": transcribe_kwargs.get("beam_size"),
                "best_of": transcribe_kwargs.get("best_of"),
                "vad_filter": transcribe_kwargs.get("vad_filter"),
            }
            previous_timestamp = _emit_worker_stage(
                output_queue,
                stage="asr_worker_dequeued",
                utterance_id=utterance_id,
                timestamp=dequeue_timestamp,
                model_size=model_size,
                device=device,
                compute_type=compute_type,
                fields=worker_fields,
                diagnostic_stages=diagnostic_stages,
                diagnostics_enabled=diagnostics_enabled,
                worker_diagnostics=worker_diagnostics,
                previous_timestamp=previous_timestamp,
                onset_timestamp=onset_timestamp,
                include_resource=True,
            )
            last_worker_stage = "asr_worker_dequeued"

            start_time = time.monotonic()

            worker_fields.update(
                {
                    "sample_rate": sample_rate,
                    "condition_on_previous_text": transcribe_kwargs.get("condition_on_previous_text"),
                    "vad_parameters": transcribe_kwargs.get("vad_parameters"),
                }
            )

            transcribe_enter_timestamp = time.monotonic()
            previous_timestamp = _emit_worker_stage(
                output_queue,
                stage="asr_worker_transcribe_enter",
                utterance_id=utterance_id,
                timestamp=transcribe_enter_timestamp,
                model_size=model_size,
                device=device,
                compute_type=compute_type,
                fields=worker_fields,
                diagnostic_stages=diagnostic_stages,
                diagnostics_enabled=diagnostics_enabled,
                worker_diagnostics=worker_diagnostics,
                previous_timestamp=previous_timestamp,
                onset_timestamp=onset_timestamp,
                include_resource=True,
            )
            last_worker_stage = "asr_worker_transcribe_enter"

            if diagnostics_enabled and not flags.get("is_partial"):
                logger.info("ASR transcription starting | utterance_id=%s | audio_duration_ms=%.1f",
                            utterance_id, worker_fields["audio_duration_ms"])
            # Faster-Whisper returns a lazy segments iterator. This boundary
            # proves transcribe() returned before iteration begins.
            segments, info = whisper.transcribe(audio_data, **transcribe_kwargs)
            segments_iteration_begin_timestamp = time.monotonic()
            previous_timestamp = _emit_worker_stage(
                output_queue,
                stage="asr_worker_segments_iteration_begin",
                utterance_id=utterance_id,
                timestamp=segments_iteration_begin_timestamp,
                model_size=model_size,
                device=device,
                compute_type=compute_type,
                fields=worker_fields,
                diagnostic_stages=diagnostic_stages,
                diagnostics_enabled=diagnostics_enabled,
                worker_diagnostics=worker_diagnostics,
                previous_timestamp=previous_timestamp,
                onset_timestamp=onset_timestamp,
                include_resource=True,
            )
            last_worker_stage = "asr_worker_segments_iteration_begin"

            segments = list(segments)
            previous_timestamp = _emit_worker_stage(
                output_queue,
                stage="asr_worker_segments_iteration_complete",
                utterance_id=utterance_id,
                timestamp=time.monotonic(),
                model_size=model_size,
                device=device,
                compute_type=compute_type,
                fields={**worker_fields, "raw_segment_count": len(segments)},
                diagnostic_stages=diagnostic_stages,
                diagnostics_enabled=diagnostics_enabled,
                worker_diagnostics=worker_diagnostics,
                previous_timestamp=previous_timestamp,
                onset_timestamp=onset_timestamp,
            )
            last_worker_stage = "asr_worker_segments_iteration_complete"
            segments = _filter_hallucinated_segments(segments, flags.get("capture"))

            text = "".join([s.text for s in segments]).strip()
            latency_ms = (time.monotonic() - start_time) * 1000
            audio_duration_ms = audio_data.size / sample_rate * 1000 if sample_rate else 0.0
            quality = _quality_metadata(
                segments,
                info,
                text,
                asr_latency_ms=latency_ms,
                audio_duration_ms=audio_duration_ms,
            )
            # Compatibility value retained for existing callers. This is the
            # model's language probability, not transcript confidence.
            legacy_confidence = info.language_probability
            logger.info(
                f"pipeline_stage | stage=asr | latency_ms={latency_ms:.1f} | warmup={is_warmup}"
            )
            output_flags = {
                "is_warmup": is_warmup,
                "is_partial": bool(flags.get("is_partial")),
                "utterance_id": utterance_id,
                "language_probability": quality["language_probability"],
                "confidence": legacy_confidence,
                "confidence_semantics": "language_probability",
                "asr_quality": quality,
                "capture": flags.get("capture", {}),
            }
            previous_timestamp = _emit_worker_stage(
                output_queue,
                stage="asr_worker_result_built",
                utterance_id=utterance_id,
                timestamp=time.monotonic(),
                model_size=model_size,
                device=device,
                compute_type=compute_type,
                fields={
                    **worker_fields,
                    "accepted_segment_count": len(segments),
                    "text_length": len(text),
                    "asr_latency_ms": round(latency_ms, 3),
                },
                diagnostic_stages=diagnostic_stages,
                diagnostics_enabled=diagnostics_enabled,
                worker_diagnostics=worker_diagnostics,
                previous_timestamp=previous_timestamp,
                onset_timestamp=onset_timestamp,
            )
            last_worker_stage = "asr_worker_result_built"
            if diagnostics_enabled:
                output_flags["diagnostic_stages"] = list(diagnostic_stages)
                output_flags["asr_complete_monotonic"] = previous_timestamp
            output_queue.put((text, legacy_confidence, output_flags))
            _emit_worker_stage(
                output_queue,
                stage="asr_worker_result_enqueued",
                utterance_id=utterance_id,
                timestamp=time.monotonic(),
                model_size=model_size,
                device=device,
                compute_type=compute_type,
                fields={
                    **worker_fields,
                    "accepted_segment_count": len(segments),
                    "text_length": len(text),
                    "output_queue_depth_after_put": _safe_queue_depth(output_queue),
                },
                diagnostic_stages=diagnostic_stages,
                diagnostics_enabled=diagnostics_enabled,
                worker_diagnostics=worker_diagnostics,
                previous_timestamp=previous_timestamp,
                onset_timestamp=onset_timestamp,
            )

        except KeyboardInterrupt:
            break
        except Exception as e:
            if utterance_id is not None:
                error_fields = {
                    **worker_fields,
                    "last_worker_stage": last_worker_stage,
                    "exception_type": type(e).__name__,
                    "exception_message": str(e)[:1000],
                }
                _emit_worker_stage(
                    output_queue,
                    stage="asr_worker_exception",
                    utterance_id=utterance_id,
                    timestamp=time.monotonic(),
                    model_size=model_size,
                    device=device,
                    compute_type=compute_type,
                    fields=error_fields,
                    diagnostic_stages=diagnostic_stages,
                    diagnostics_enabled=diagnostics_enabled,
                    worker_diagnostics=worker_diagnostics,
                    previous_timestamp=previous_timestamp,
                    onset_timestamp=onset_timestamp,
                    include_resource=True,
                )
            logger.error(f"ASR Worker: Error during transcription: {e}")
            error_flags = {"is_warmup": False, "utterance_id": locals().get("utterance_id"),
                           "is_partial": bool(flags.get("is_partial"))}
            error_flags["asr_worker_last_stage"] = last_worker_stage
            if locals().get("diagnostics_enabled"):
                error_timestamp = time.monotonic()
                _worker_stage(
                    locals().get("diagnostic_stages", []),
                    "asr_error",
                    error_timestamp,
                    previous_timestamp=locals().get("previous_timestamp"),
                    onset_timestamp=locals().get("onset_timestamp"),
                    utterance_id=locals().get("utterance_id"),
                    fields={"error": type(e).__name__, "worker_pid": os.getpid()},
                )
                error_flags["diagnostic_stages"] = locals().get("diagnostic_stages", [])
            error_flags["asr_error"] = type(e).__name__
            output_queue.put(("", 0.0, error_flags))

    if worker_diagnostics is not None:
        worker_diagnostics.stop()
    logger.info("ASR Worker: Shutting down.")


if __name__ == "__main__":
    # This file isn't meant to be run directly, but if it is, we could add test logic here
    pass

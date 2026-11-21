import logging
import os
import sys
import tempfile
from dataclasses import dataclass, field, fields
from pathlib import Path
from typing import Any, Dict, List, Optional, Set

from dotenv import load_dotenv

logger = logging.getLogger("charlie.config")

# Environment variables an httpx client honours only when trust_env=True. On the
# client that carries LLM_API_KEY these are an interception surface, not a
# convenience: HTTPS_PROXY redirects the request, and SSL_CERT_FILE /
# REQUESTS_CA_BUNDLE replace the trust store that is supposed to authenticate
# the endpoint receiving the key.
TRUST_ENV_HONOURED_VARS = ("HTTPS_PROXY", "HTTP_PROXY", "SSL_CERT_FILE", "REQUESTS_CA_BUNDLE")

# Tests must never inherit or overwrite production configuration from the
# repository .env. The pytest conftest sets this process-local guard before
# importing Charlie modules; normal `uv run python run.py` keeps existing behavior.
_REPOSITORY_ROOT = Path(__file__).resolve().parent.parent

if os.getenv("CHARLIE_TEST_MODE", "").lower() != "true":
    load_dotenv(dotenv_path=_REPOSITORY_ROOT / ".env", override=True)

# DPAPI-backed secrets take precedence over plaintext .env values so secrets
# can live outside the repository. A stored value is never overwritten or
# printed. Migration is opt-in and only copies values already in the environment.
if sys.platform == "win32" and os.getenv("CHARLIE_TEST_MODE", "").lower() != "true":
    if os.getenv("CHARLIE_MIGRATE_SECRETS", "") == "1":
        try:
            from charlie.secret_store import migrate_from_env

            migrate_from_env()
        except Exception as _migrate_exc:
            raise RuntimeError("DPAPI secret migration failed") from _migrate_exc
    try:
        from charlie.secret_store import MANAGED_KEYS, secret_path, load_secrets

        if secret_path().exists():
            for _key, _value in load_secrets().items():
                if _key in MANAGED_KEYS and _value:
                    os.environ[_key] = _value
    except Exception as _secret_exc:
        # Fail closed: a present store we cannot decrypt must not silently fall
        # back to a plaintext value.
        raise RuntimeError(
            "DPAPI secret store is present but could not be read; refusing to start"
        ) from _secret_exc

# Restart tiers for editable-field metadata (see FieldMeta below):
#   None      -- read fresh on every use; applying an update is instant, no reload.
#   "voice"   -- baked into VoiceEngine/ASR-worker construction; needs a voice-engine respawn.
#   "process" -- read once at process boot (e.g. into a DB connection or OS hotkey hook);
#                only takes effect on a full app restart.


def _default_browser_profile_path() -> str:
    """Headless Playwright profile location, kept outside the repository.

    The repo must never hold browser state: it can be committed by accident, and
    Charlie's own privacy validator rejects any profile path inside the project root.
    Falls back to a temp directory when the platform exposes no per-user data dir.
    """
    import tempfile

    base = os.getenv("LOCALAPPDATA") or os.getenv("XDG_STATE_HOME")
    root = Path(base) if base else Path(tempfile.gettempdir())
    return str(root / "Charlie" / "browser_profile")


def _meta(
    env: str,
    group: str,
    secret: bool = False,
    restart: Optional[str] = None,
) -> Dict[str, Any]:
    """Build the dataclasses.field metadata for one user-editable .env-backed setting.

    This is the single place that declares which Config fields are exposed to the
    runtime settings and how each one applies --
    editable_field_specs()/apply_env_updates() below read it back out. Fields with
    no _meta() (system_root, charlie_launch_id, soul, ...) are OS-derived or
    file-loaded, not user-editable .env values, and are simply skipped.
    """
    return {"env": env, "group": group, "secret": secret, "restart": restart}


# Config is constructed more than once during startup, and the LLM_TRUST_ENV risk
# warning is a process-level fact rather than a per-instance one. Emitting it once
# keeps a real security signal from reading as repeated noise.
_TRUST_ENV_RISK_WARNED = False


@dataclass
class Config:
    llm_url: str = field(default=os.getenv("LLM_URL", ""), metadata=_meta("LLM_URL", "LLM", restart="process"))
    llm_key: str = field(
        default=os.getenv("LLM_API_KEY", "no-key"),
        metadata=_meta("LLM_API_KEY", "LLM", secret=True, restart="process"),
    )
    llm_model: str = field(default=os.getenv("LLM_MODEL", ""), metadata=_meta("LLM_MODEL", "LLM"))
    voice_backend: str = field(
        default=os.getenv("CHARLIE_VOICE_BACKEND", "auto"),
        metadata=_meta("CHARLIE_VOICE_BACKEND", "Voice & Speech", restart="process"),
    )
    llm_reasoning_enabled: bool = field(
        default=os.getenv("LLM_REASONING_ENABLED", "false").lower() == "true",
        metadata=_meta("LLM_REASONING_ENABLED", "LLM", restart="process"),
    )
    llm_trust_env: bool = field(
        default=os.getenv("LLM_TRUST_ENV", "false").lower() == "true",
        metadata=_meta("LLM_TRUST_ENV", "LLM", restart="process"),
    )

    # -1 = system default input device; >=0 = specific device index
    mic_index: int = field(
        default=int(os.getenv("MIC_INDEX", "-1")),
        metadata=_meta("MIC_INDEX", "Voice & Speech", restart="voice"),
    )
    voice_enabled: bool = field(
        default=os.getenv("VOICE_ENABLED", "true").lower() == "true",
        metadata=_meta("VOICE_ENABLED", "Voice & Speech", restart="process"),
    )

    # Speech / ASR / TTS
    whisper_model: str = field(
        default=os.getenv("WHISPER_MODEL", "large-v3"),
        metadata=_meta("WHISPER_MODEL", "Voice & Speech", restart="voice"),
    )
    phrase_min_duration: float = field(
        default=float(os.getenv("PHRASE_MIN_DURATION", "0.35")),
        metadata=_meta("PHRASE_MIN_DURATION", "VAD & ASR Tuning", restart="voice"),
    )
    phrase_max_duration: float = field(
        default=float(os.getenv("PHRASE_MAX_DURATION", "45.0")),
        metadata=_meta("PHRASE_MAX_DURATION", "VAD & ASR Tuning", restart="voice"),
    )
    kokoro_voice: str = field(
        default=os.getenv("KOKORO_VOICE", "af_heart"),
        metadata=_meta("KOKORO_VOICE", "Voice & Speech"),
    )
    kokoro_model_dir: str = field(
        default=os.getenv("KOKORO_MODEL_DIR", "models"),
        metadata=_meta("KOKORO_MODEL_DIR", "Voice & Speech", restart="voice"),
    )
    gpu_device: str = field(
        default=os.getenv("GPU_DEVICE", "cuda"),
        metadata=_meta("GPU_DEVICE", "Voice & Speech", restart="voice"),
    )
    kokoro_lang: str = field(default=os.getenv("KOKORO_LANG", "en-us"), metadata=_meta("KOKORO_LANG", "Voice & Speech"))
    default_language: str = field(
        default=os.getenv("DEFAULT_LANGUAGE", "en"),
        metadata=_meta("DEFAULT_LANGUAGE", "Voice & Speech", restart="voice"),
    )

    # Runtime-tunable env override read by onnxruntime at import time.
    # onnxruntime reads ORT_LOG_LEVEL from the process environment, so we
    # propagate the configured value here (the single sanctioned env-write
    # site) before any module imports onnxruntime.
    ort_log_level: str = field(
        default=os.getenv("ORT_LOG_LEVEL", "3"),
        metadata=_meta("ORT_LOG_LEVEL", "Server", restart="process"),
    )

    # VAD / ASR tuning -- all baked into the ASR worker subprocess at spawn time.
    vad_threshold: float = field(
        default=float(os.getenv("VAD_THRESHOLD", "0.25")),
        metadata=_meta("VAD_THRESHOLD", "VAD & ASR Tuning", restart="voice"),
    )
    vad_silence_timeout: float = field(
        default=float(os.getenv("VAD_SILENCE_TIMEOUT", "1.8")),
        metadata=_meta("VAD_SILENCE_TIMEOUT", "VAD & ASR Tuning", restart="voice"),
    )
    asr_vad_threshold: float = field(
        default=float(os.getenv("ASR_VAD_THRESHOLD", "0.45")),
        metadata=_meta("ASR_VAD_THRESHOLD", "VAD & ASR Tuning", restart="voice"),
    )
    vad_min_speech_duration_ms: int = field(
        default=int(os.getenv("VAD_MIN_SPEECH_DURATION_MS", "120")),
        metadata=_meta("VAD_MIN_SPEECH_DURATION_MS", "VAD & ASR Tuning", restart="voice"),
    )
    vad_max_speech_duration_s: int = field(
        default=int(os.getenv("VAD_MAX_SPEECH_DURATION_S", "60")),
        metadata=_meta("VAD_MAX_SPEECH_DURATION_S", "VAD & ASR Tuning", restart="voice"),
    )
    vad_min_silence_duration_ms: int = field(
        default=int(os.getenv("VAD_MIN_SILENCE_DURATION_MS", "1000")),
        metadata=_meta("VAD_MIN_SILENCE_DURATION_MS", "VAD & ASR Tuning", restart="voice"),
    )
    vad_speech_pad_ms: int = field(
        default=int(os.getenv("VAD_SPEECH_PAD_MS", "320")),
        metadata=_meta("VAD_SPEECH_PAD_MS", "VAD & ASR Tuning", restart="voice"),
    )
    asr_beam_size: int = field(
        default=int(os.getenv("ASR_BEAM_SIZE", "6")),
        metadata=_meta("ASR_BEAM_SIZE", "VAD & ASR Tuning", restart="voice"),
    )
    asr_best_of: int = field(
        default=int(os.getenv("ASR_BEST_OF", "6")),
        metadata=_meta("ASR_BEST_OF", "VAD & ASR Tuning", restart="voice"),
    )
    asr_repetition_penalty: float = field(
        default=float(os.getenv("ASR_REPETITION_PENALTY", "1.15")),
        metadata=_meta("ASR_REPETITION_PENALTY", "VAD & ASR Tuning", restart="voice"),
    )

    # Barge-in Configuration
    enable_barge_in: bool = field(
        default=os.getenv("ENABLE_BARGE_IN", "true").lower() == "true",
        metadata=_meta("ENABLE_BARGE_IN", "Chat Behavior"),
    )

    # Enable native JSON tool calling for compatible remote APIs (OpenAI, Anthropic).
    # When False, falls back to text-based TOOL: parsing for local models.
    native_tool_calling: bool = field(
        default=os.getenv("NATIVE_TOOL_CALLING", "true").lower() == "true",
        metadata=_meta("NATIVE_TOOL_CALLING", "Chat Behavior"),
    )

    # One cheap LLM classifier call for short phrasings that miss every router.py regex.
    router_classifier_enabled: bool = field(
        default=os.getenv("ROUTER_CLASSIFIER_ENABLED", "false").lower() == "true",
        metadata=_meta("ROUTER_CLASSIFIER_ENABLED", "Chat Behavior"),
    )

    # Iteration Budget & Context Compression
    iteration_budget_max: int = field(
        default=int(os.getenv("ITERATION_BUDGET_MAX", "20")),
        metadata=_meta("ITERATION_BUDGET_MAX", "Chat Behavior"),
    )
    turn_deadline_s: float = field(
        default=float(os.getenv("TURN_DEADLINE_S", "180")),
        metadata=_meta("TURN_DEADLINE_S", "Chat Behavior"),
    )
    context_window: int = field(
        default=int(os.getenv("CONTEXT_WINDOW", "32000")),
        metadata=_meta("CONTEXT_WINDOW", "Chat Behavior"),
    )
    compression_threshold: float = field(
        default=float(os.getenv("COMPRESSION_THRESHOLD", "0.8")),
        metadata=_meta("COMPRESSION_THRESHOLD", "Chat Behavior"),
    )
    history_keep_recent: int = field(
        default=int(os.getenv("HISTORY_KEEP_RECENT", "6")),
        metadata=_meta("HISTORY_KEEP_RECENT", "Chat Behavior"),
    )
    history_summary_max_chars: int = field(
        default=int(os.getenv("HISTORY_SUMMARY_MAX_CHARS", "400")),
        metadata=_meta("HISTORY_SUMMARY_MAX_CHARS", "Chat Behavior"),
    )
    memory_file: str = field(
        default=os.getenv("MEMORY_FILE", "MEMORY.md"),
        metadata=_meta("MEMORY_FILE", "Memory Files"),
    )
    user_file: str = field(default=os.getenv("USER_FILE", "USER.md"), metadata=_meta("USER_FILE", "Memory Files"))
    opinions_file: str = field(
        default=os.getenv("OPINIONS_FILE", "OPINIONS.md"),
        metadata=_meta("OPINIONS_FILE", "Memory Files"),
    )
    prompt_memory_max: int = field(
        default=int(os.getenv("PROMPT_MEMORY_MAX", "2200")),
        metadata=_meta("PROMPT_MEMORY_MAX", "Memory Files"),
    )
    session_db_path: str = field(
        default=os.getenv("SESSION_DB_PATH", "sessions.db"),
        metadata=_meta("SESSION_DB_PATH", "Server", restart="process"),
    )
    world_model_db_path: str = field(
        default=os.getenv("WORLD_MODEL_DB_PATH", "world_model.db"),
        metadata=_meta("WORLD_MODEL_DB_PATH", "Server", restart="process"),
    )
    web_enabled: bool = field(
        default=os.getenv("CHARLIE_WEB_ENABLED", "true").lower() == "true",
        metadata=_meta("CHARLIE_WEB_ENABLED", "Server", restart="process"),
    )
    # Search provider (SearXNG self-hosted)
    searxng_url: str = field(default=os.getenv("SEARXNG_URL", ""), metadata=_meta("SEARXNG_URL", "Search Providers"))
    web_port: int = field(default=int(os.getenv("CHARLIE_WEB_PORT", "8000")), metadata=_meta("CHARLIE_WEB_PORT", "Server", restart="process"))
    searxng_engines: str = field(default=os.getenv("SEARXNG_ENGINES", ""), metadata=_meta("SEARXNG_ENGINES", "Search Providers"))
    searxng_fallback_engines: str = field(
        default=os.getenv("SEARXNG_FALLBACK_ENGINES", ""),
        metadata=_meta("SEARXNG_FALLBACK_ENGINES", "Search Providers"),
    )
    research_yacy_enabled: bool = field(
        default=os.getenv("RESEARCH_YACY_ENABLED", "false").lower() == "true",
        metadata=_meta("RESEARCH_YACY_ENABLED", "Search Providers"),
    )
    research_yacy_url: str = field(
        default=os.getenv("RESEARCH_YACY_URL", ""),
        metadata=_meta("RESEARCH_YACY_URL", "Search Providers"),
    )
    research_yacy_resource: str = field(
        default=os.getenv("RESEARCH_YACY_RESOURCE", "local"),
        metadata=_meta("RESEARCH_YACY_RESOURCE", "Search Providers"),
    )
    research_yacy_verify: str = field(
        default=os.getenv("RESEARCH_YACY_VERIFY", "cacheonly"),
        metadata=_meta("RESEARCH_YACY_VERIFY", "Search Providers"),
    )
    research_ddg_endpoint: str = field(
        default=os.getenv("RESEARCH_DDG_ENDPOINT", ""),
        metadata=_meta("RESEARCH_DDG_ENDPOINT", "Search Providers"),
    )
    research_bing_enabled: bool = field(
        default=os.getenv("RESEARCH_BING_ENABLED", "false").lower() == "true",
        metadata=_meta("RESEARCH_BING_ENABLED", "Search Providers"),
    )
    research_bing_endpoint: str = field(
        default=os.getenv("RESEARCH_BING_ENDPOINT", ""),
        metadata=_meta("RESEARCH_BING_ENDPOINT", "Search Providers"),
    )
    research_provider_order: str = field(
        default=os.getenv("RESEARCH_PROVIDER_ORDER", ""),
        metadata=_meta("RESEARCH_PROVIDER_ORDER", "Search Providers"),
    )
    exa_api_key: str = field(
        default=os.getenv("EXA_API_KEY", ""),
        metadata=_meta("EXA_API_KEY", "Search Providers", secret=True),
    )
    tavily_api_key: str = field(
        default=os.getenv("TAVILY_API_KEY", ""),
        metadata=_meta("TAVILY_API_KEY", "Search Providers", secret=True),
    )

    # Web Research -- public-web acquisition stays separate from interactive browser control.
    research_enabled: bool = field(
        default=os.getenv("RESEARCH_ENABLED", "true").lower() == "true",
        metadata=_meta("RESEARCH_ENABLED", "Web Research"),
    )
    research_default_mode: str = field(
        default=os.getenv("RESEARCH_DEFAULT_MODE", "auto"),
        metadata=_meta("RESEARCH_DEFAULT_MODE", "Web Research"),
    )
    research_market: str = field(
        default=os.getenv("RESEARCH_MARKET", "IN"),
        metadata=_meta("RESEARCH_MARKET", "Web Research"),
    )
    research_currency: str = field(
        default=os.getenv("RESEARCH_CURRENCY", "INR"),
        metadata=_meta("RESEARCH_CURRENCY", "Web Research"),
    )
    research_locale: str = field(
        default=os.getenv("RESEARCH_LOCALE", "en-IN"),
        metadata=_meta("RESEARCH_LOCALE", "Web Research"),
    )
    research_max_concurrency: int = field(
        default=int(os.getenv("RESEARCH_MAX_CONCURRENCY", "6")),
        metadata=_meta("RESEARCH_MAX_CONCURRENCY", "Research Advanced"),
    )
    research_max_search_queries: int = field(
        default=int(os.getenv("RESEARCH_MAX_SEARCH_QUERIES", "24")),
        metadata=_meta("RESEARCH_MAX_SEARCH_QUERIES", "Research Advanced"),
    )
    research_max_sources: int = field(
        default=int(os.getenv("RESEARCH_MAX_SOURCES", "40")),
        metadata=_meta("RESEARCH_MAX_SOURCES", "Research Advanced"),
    )
    research_max_iterations: int = field(
        default=int(os.getenv("RESEARCH_MAX_ITERATIONS", "6")),
        metadata=_meta("RESEARCH_MAX_ITERATIONS", "Research Advanced"),
    )
    research_max_llm_calls: int = field(
        default=int(os.getenv("RESEARCH_MAX_LLM_CALLS", "10")),
        metadata=_meta("RESEARCH_MAX_LLM_CALLS", "Research Advanced"),
    )
    research_max_pages_per_domain: int = field(
        default=int(os.getenv("RESEARCH_MAX_PAGES_PER_DOMAIN", "4")),
        metadata=_meta("RESEARCH_MAX_PAGES_PER_DOMAIN", "Research Advanced"),
    )
    research_crawl_enabled: bool = field(
        default=os.getenv("RESEARCH_CRAWL_ENABLED", "true").lower() == "true",
        metadata=_meta("RESEARCH_CRAWL_ENABLED", "Web Research"),
    )
    research_ddg_enabled: bool = field(
        default=os.getenv("RESEARCH_DDG_ENABLED", "true").lower() == "true",
        metadata=_meta("RESEARCH_DDG_ENABLED", "Research Advanced"),
    )
    research_crawl_max_depth: int = field(
        default=int(os.getenv("RESEARCH_CRAWL_MAX_DEPTH", "2")),
        metadata=_meta("RESEARCH_CRAWL_MAX_DEPTH", "Research Advanced"),
    )
    research_crawl_max_pages: int = field(
        default=int(os.getenv("RESEARCH_CRAWL_MAX_PAGES", "20")),
        metadata=_meta("RESEARCH_CRAWL_MAX_PAGES", "Research Advanced"),
    )
    research_fetch_timeout_s: float = field(
        default=float(os.getenv("RESEARCH_FETCH_TIMEOUT_S", "20")),
        metadata=_meta("RESEARCH_FETCH_TIMEOUT_S", "Research Advanced"),
    )
    research_total_timeout_quick_s: float = field(
        default=float(os.getenv("RESEARCH_TOTAL_TIMEOUT_QUICK_S", "40")),
        metadata=_meta("RESEARCH_TOTAL_TIMEOUT_QUICK_S", "Research Advanced"),
    )
    research_total_timeout_standard_s: float = field(
        default=float(os.getenv("RESEARCH_TOTAL_TIMEOUT_STANDARD_S", "75")),
        metadata=_meta("RESEARCH_TOTAL_TIMEOUT_STANDARD_S", "Research Advanced"),
    )
    research_total_timeout_deep_s: float = field(
        default=float(os.getenv("RESEARCH_TOTAL_TIMEOUT_DEEP_S", "150")),
        metadata=_meta("RESEARCH_TOTAL_TIMEOUT_DEEP_S", "Research Advanced"),
    )
    research_jina_enabled: bool = field(
        default=os.getenv("RESEARCH_JINA_ENABLED", "false").lower() == "true",
        metadata=_meta("RESEARCH_JINA_ENABLED", "Research Advanced"),
    )
    research_total_timeout_sustained_s: float = field(
        default=float(os.getenv("RESEARCH_TOTAL_TIMEOUT_SUSTAINED_S", "300")),
        metadata=_meta("RESEARCH_TOTAL_TIMEOUT_SUSTAINED_S", "Research Advanced"),
    )
    research_synthesis_reserve_quick_s: float = field(
        default=float(os.getenv("RESEARCH_SYNTHESIS_RESERVE_QUICK_S", "4")),
        metadata=_meta("RESEARCH_SYNTHESIS_RESERVE_QUICK_S", "Research Advanced"),
    )
    research_synthesis_reserve_standard_s: float = field(
        default=float(os.getenv("RESEARCH_SYNTHESIS_RESERVE_STANDARD_S", "4")),
        metadata=_meta("RESEARCH_SYNTHESIS_RESERVE_STANDARD_S", "Research Advanced"),
    )
    research_synthesis_reserve_deep_s: float = field(
        default=float(os.getenv("RESEARCH_SYNTHESIS_RESERVE_DEEP_S", "20")),
        metadata=_meta("RESEARCH_SYNTHESIS_RESERVE_DEEP_S", "Research Advanced"),
    )
    research_synthesis_reserve_sustained_s: float = field(
        default=float(os.getenv("RESEARCH_SYNTHESIS_RESERVE_SUSTAINED_S", "30")),
        metadata=_meta("RESEARCH_SYNTHESIS_RESERVE_SUSTAINED_S", "Research Advanced"),
    )
    research_max_verify_rounds: int = field(
        default=int(os.getenv("RESEARCH_MAX_VERIFY_ROUNDS", "2")),
        metadata=_meta("RESEARCH_MAX_VERIFY_ROUNDS", "Research Advanced"),
    )
    research_synthesis_model: str = field(
        default=os.getenv("RESEARCH_SYNTHESIS_MODEL", ""),
        metadata=_meta("RESEARCH_SYNTHESIS_MODEL", "Research Advanced", restart="process"),
    )
    research_verify_fetch_chars: int = field(
        default=int(os.getenv("RESEARCH_VERIFY_FETCH_CHARS", "60000")),
        metadata=_meta("RESEARCH_VERIFY_FETCH_CHARS", "Research Advanced"),
    )

    # Wake Word Configuration -- classifier is loaded once when VoiceEngine starts.
    wake_word_enabled: bool = field(
        default=os.getenv("WAKE_WORD_ENABLED", "false").lower() == "true",
        metadata=_meta("WAKE_WORD_ENABLED", "Wake Word", restart="voice"),
    )
    wake_word_model_path: str = field(
        default=os.getenv("WAKE_WORD_MODEL_PATH", "charlie/charlie_v3.onnx"),
        metadata=_meta("WAKE_WORD_MODEL_PATH", "Wake Word", restart="voice"),
    )
    wake_word_threshold: float = field(
        default=float(os.getenv("WAKE_WORD_THRESHOLD", "0.6")),
        metadata=_meta("WAKE_WORD_THRESHOLD", "Wake Word", restart="voice"),
    )
    wake_word_activity_timeout_seconds: int = field(
        default=int(os.getenv("WAKE_WORD_ACTIVITY_TIMEOUT", "600")),
        metadata=_meta("WAKE_WORD_ACTIVITY_TIMEOUT", "Wake Word", restart="voice"),
    )
    wake_word_audio_chime_path: str = field(
        default=os.getenv("WAKE_WORD_CHIME_PATH", "assets/wake_word_chime.wav"),
        metadata=_meta("WAKE_WORD_CHIME_PATH", "Wake Word", restart="voice"),
    )
    # Phase 5.3 voice input mode. PTT stays independent of wake-word detection.
    voice_input_mode: str = field(
        default=os.getenv("CHARLIE_VOICE_INPUT_MODE", "ptt"),
        metadata=_meta("CHARLIE_VOICE_INPUT_MODE", "Push to Talk", restart="process"),
    )
    # Dedicated Charlie push-to-talk. Fluid Voice keeps middle mouse / Right Alt.
    ptt_enabled: bool = field(
        default=os.getenv("CHARLIE_PTT_ENABLED", "true").lower() == "true",
        metadata=_meta("CHARLIE_PTT_ENABLED", "Push to Talk", restart="process"),
    )
    ptt_hotkey: str = field(
        default=os.getenv("CHARLIE_PTT_HOTKEY", "ctrl+shift+space"),
        metadata=_meta("CHARLIE_PTT_HOTKEY", "Push to Talk", restart="process"),
    )
    ptt_cancel_hotkey: str = field(
        default=os.getenv("CHARLIE_PTT_CANCEL_HOTKEY", "ctrl+shift+x"),
        metadata=_meta("CHARLIE_PTT_CANCEL_HOTKEY", "Push to Talk", restart="process"),
    )
    # --- Vector Memory Configuration ---
    memory_db_path: str = field(
        default=os.getenv("MEMORY_DB_PATH", "charlie_memory_db"),
        metadata=_meta("MEMORY_DB_PATH", "Vector Memory", restart="process"),
    )
    memory_relevance_threshold: float = field(
        default=float(os.getenv("MEMORY_RELEVANCE_THRESHOLD", "0.3")),
        metadata=_meta("MEMORY_RELEVANCE_THRESHOLD", "Vector Memory"),
    )
    memory_embedding_model: str = field(
        default=os.getenv("MEMORY_EMBEDDING_MODEL", "text-embedding-nomic-embed-text-v1.5"),
        metadata=_meta("MEMORY_EMBEDDING_MODEL", "Vector Memory"),
    )
    memory_embedding_url: str = field(
        default=os.getenv("MEMORY_EMBEDDING_URL", ""),
        metadata=_meta("MEMORY_EMBEDDING_URL", "Vector Memory"),
    )
    memory_auto_extract: bool = field(
        default=os.getenv("MEMORY_AUTO_EXTRACT", "true").lower() == "true",
        metadata=_meta("MEMORY_AUTO_EXTRACT", "Vector Memory"),
    )
    # Memory capacity management
    memory_nudge_interval: int = field(
        default=int(os.getenv("MEMORY_NUDGE_INTERVAL", "5")),
        metadata=_meta("MEMORY_NUDGE_INTERVAL", "Vector Memory"),
    )
    memory_capacity_threshold: float = field(
        default=float(os.getenv("MEMORY_CAPACITY_THRESHOLD", "0.8")),
        metadata=_meta("MEMORY_CAPACITY_THRESHOLD", "Vector Memory"),
    )
    # Knowledge graph (SQLite)
    memory_graph_db: str = field(
        default=os.getenv("MEMORY_GRAPH_DB", "charlie_memory_graph.db"),
        metadata=_meta("MEMORY_GRAPH_DB", "Vector Memory", restart="process"),
    )
    # --- Desktop control (UI Automation) ---
    desktop_control_enabled: bool = field(
        default=os.getenv("DESKTOP_CONTROL_ENABLED", "false").lower() == "true",
        metadata=_meta("DESKTOP_CONTROL_ENABLED", "Desktop Control"),
    )
    # Read once into a pynput GlobalHotKeys listener at Brain construction -- needs a full restart to re-arm.
    desktop_panic_hotkey: str = field(
        default=os.getenv("DESKTOP_PANIC_HOTKEY", "ctrl+alt+q"),
        metadata=_meta("DESKTOP_PANIC_HOTKEY", "Desktop Control", restart="process"),
    )
    desktop_max_actions: int = field(
        default=int(os.getenv("DESKTOP_MAX_ACTIONS", "40")),
        metadata=_meta("DESKTOP_MAX_ACTIONS", "Desktop Control"),
    )
    # Seconds of no real input before Charlie may start/continue an unattended background task.
    desktop_idle_threshold_s: float = field(
        default=float(os.getenv("DESKTOP_IDLE_THRESHOLD_S", "120.0")),
        metadata=_meta("DESKTOP_IDLE_THRESHOLD_S", "Desktop Control"),
    )
    desktop_ocr_enabled: bool = field(
        default=os.getenv("DESKTOP_OCR_ENABLED", "true").lower() == "true",
        metadata=_meta("DESKTOP_OCR_ENABLED", "Desktop Control"),
    )
    # Per-turn caps for background tasks -- see charlie.background_task's dataclasses.replace(config, ...).
    background_iteration_budget_max: int = field(
        default=int(os.getenv("BACKGROUND_ITERATION_BUDGET_MAX", "40")),
        metadata=_meta("BACKGROUND_ITERATION_BUDGET_MAX", "Desktop Control"),
    )
    background_max_actions: int = field(
        default=int(os.getenv("BACKGROUND_MAX_ACTIONS", "100")),
        metadata=_meta("BACKGROUND_MAX_ACTIONS", "Desktop Control"),
    )
    # How many background tasks charlie.tasks.TaskManager may run at once -- rest queue.
    background_max_parallel_tasks: int = field(
        default=int(os.getenv("BACKGROUND_MAX_PARALLEL_TASKS", "2")),
        metadata=_meta("BACKGROUND_MAX_PARALLEL_TASKS", "Desktop Control"),
    )
    # Headless browser (Playwright + Chrome), optional -- off by default, needs the browser extra.
    browser_enabled: bool = field(
        default=os.getenv("BROWSER_ENABLED", "false").lower() == "true",
        metadata=_meta("BROWSER_ENABLED", "Browser", restart="reload"),
    )
    # Kept outside the repository on purpose: privacy_service.validate_browser_profile_path
    # rejects any path inside the project root, and a repo-local profile would also risk
    # being committed. Never point this at the user's real browser profile.
    browser_profile_path: str = field(
        default=os.getenv("BROWSER_PROFILE_PATH") or _default_browser_profile_path(),
        metadata=_meta("BROWSER_PROFILE_PATH", "Browser", restart="process"),
    )
    browser_user_profile_path: str = field(
        default=os.getenv("BROWSER_USER_PROFILE_PATH")
        or str(Path(os.getenv("LOCALAPPDATA") or tempfile.gettempdir()) / "Charlie" / "browser_user_profile"),
        metadata=_meta("BROWSER_USER_PROFILE_PATH", "Browser", restart="process"),
    )
    browser_idle_timeout_s: int = field(
        default=int(os.getenv("BROWSER_IDLE_TIMEOUT_S", "120")),
        metadata=_meta("BROWSER_IDLE_TIMEOUT_S", "Browser", restart="reload"),
    )
    # Step cap and wall-clock deadline both apply; whichever trips first ends the task.
    browser_max_steps: int = field(
        default=int(os.getenv("BROWSER_MAX_STEPS", "12")),
        metadata=_meta("BROWSER_MAX_STEPS", "Browser", restart="reload"),
    )
    browser_deadline_s: int = field(
        default=int(os.getenv("BROWSER_DEADLINE_S", "25")),
        metadata=_meta("BROWSER_DEADLINE_S", "Browser", restart="reload"),
    )
    # Long-polling DM bridge, optional -- off by default, needs the telegram extra + a bot token.
    telegram_enabled: bool = field(
        default=os.getenv("TELEGRAM_ENABLED", "false").lower() == "true",
        metadata=_meta("TELEGRAM_ENABLED", "Telegram", restart="process"),
    )
    telegram_bot_token: str = field(
        default=os.getenv("TELEGRAM_BOT_TOKEN", ""),
        metadata=_meta("TELEGRAM_BOT_TOKEN", "Telegram", restart="process", secret=True),
    )
    # Single-owner DM gate -- messages from any other user id are ignored.
    telegram_user_id: int = field(
        default=int(os.getenv("TELEGRAM_USER_ID", "0")),
        metadata=_meta("TELEGRAM_USER_ID", "Telegram", restart="process"),
    )
    browser_headless: bool = field(
        default=os.getenv("BROWSER_HEADLESS", "true").lower() == "true",
        metadata=_meta("BROWSER_HEADLESS", "Browser", restart="process"),
    )
    browser_warm_on_wake: bool = field(
        default=os.getenv("BROWSER_WARM_ON_WAKE", "true").lower() == "true",
        metadata=_meta("BROWSER_WARM_ON_WAKE", "Browser", restart="reload"),
    )
    tesseract_cmd: str = field(
        default=os.getenv("TESSERACT_CMD", ""),
        metadata=_meta("TESSERACT_CMD", "Desktop Control"),
    )
    # Separate, independently-configured vision endpoint -- small/big LLMs stay text-only.
    vision_enabled: bool = field(
        default=os.getenv("VISION_ENABLED", "false").lower() == "true",
        metadata=_meta("VISION_ENABLED", "Vision"),
    )
    vision_llm_url: str = field(default=os.getenv("VISION_LLM_URL", ""), metadata=_meta("VISION_LLM_URL", "Vision"))
    vision_llm_key: str = field(
        default=os.getenv("VISION_LLM_KEY", "no-key"),
        metadata=_meta("VISION_LLM_KEY", "Vision", secret=True),
    )
    vision_llm_model: str = field(
        default=os.getenv("VISION_LLM_MODEL", ""),
        metadata=_meta("VISION_LLM_MODEL", "Vision"),
    )
    # --- Proactive resource monitoring ---
    # CPU/RAM percent thresholds for proactive alerts (sustained 3 samples before alerting)
    alert_cpu_pct: float = field(
        default=float(os.getenv("ALERT_CPU_PCT", "95")),
        metadata=_meta("ALERT_CPU_PCT", "Monitoring"),
    )
    alert_ram_pct: float = field(
        default=float(os.getenv("ALERT_RAM_PCT", "92")),
        metadata=_meta("ALERT_RAM_PCT", "Monitoring"),
    )
    # Comma-separated file/dir paths for the proactive file-change watcher; empty disables it.
    watch_paths: List[str] = field(
        default_factory=lambda: [p.strip() for p in os.getenv("WATCH_PATHS", "").split(",") if p.strip()],
        metadata=_meta("WATCH_PATHS", "Monitoring"),
    )

    # Developer & Privacy controls
    developer_mode_enabled: bool = field(
        default=os.getenv("DEVELOPER_MODE_ENABLED", "false").lower() == "true",
        metadata=_meta("DEVELOPER_MODE_ENABLED", "Developer"),
    )
    retention_transcripts_days: int = field(
        default=int(os.getenv("RETENTION_TRANSCRIPTS_DAYS", "30")),
        metadata=_meta("RETENTION_TRANSCRIPTS_DAYS", "Privacy"),
    )
    retention_terminal_days: int = field(
        default=int(os.getenv("RETENTION_TERMINAL_DAYS", "14")),
        metadata=_meta("RETENTION_TERMINAL_DAYS", "Privacy"),
    )
    retention_audit_days: int = field(
        default=int(os.getenv("RETENTION_AUDIT_DAYS", "60")),
        metadata=_meta("RETENTION_AUDIT_DAYS", "Privacy"),
    )
    retention_artifacts_days: int = field(
        default=int(os.getenv("RETENTION_ARTIFACTS_DAYS", "7")),
        metadata=_meta("RETENTION_ARTIFACTS_DAYS", "Privacy"),
    )
    # Not user-editable .env values -- process identity / OS-derived / file-loaded, so no _meta().
    charlie_launch_id: str = os.getenv("CHARLIE_LAUNCH_ID", "")
    system_root: str = os.getenv("SystemRoot", r"C:\Windows").lower()
    program_files: str = os.getenv("ProgramFiles", r"C:\Program Files")
    program_files_x86: str = os.getenv("ProgramFiles(x86)", r"C:\Program Files (x86)")

    soul: str = ""

    def __post_init__(self) -> None:
        if self.kokoro_lang == "en":
            self.kokoro_lang = "en-us"
        self.voice_input_mode = str(self.voice_input_mode or "ptt").strip().lower()
        if self.voice_input_mode not in ("ptt", "wake", "continuous"):
            self.voice_input_mode = "ptt"
        if self.voice_input_mode == "continuous":
            self.wake_word_enabled = False
        self._warn_if_trust_env_risky()

    def llm_trust_env_report(self) -> Dict[str, Any]:
        """Describe the resolved LLM_TRUST_ENV state and what it exposes.

        Exposed so the unsafe state is inspectable at runtime rather than only
        inferable from reading ``.env``. ``unsafe`` is False when no key is
        configured, because with no credential there is nothing to intercept.
        """
        key_configured = bool(self.llm_key) and self.llm_key != "no-key"
        return {
            "llm_trust_env": bool(self.llm_trust_env),
            "llm_key_configured": key_configured,
            "unsafe": bool(self.llm_trust_env) and key_configured,
            "env_vars_honoured": list(TRUST_ENV_HONOURED_VARS) if self.llm_trust_env else [],
        }

    def _warn_if_trust_env_risky(self) -> None:
        global _TRUST_ENV_RISK_WARNED
        if _TRUST_ENV_RISK_WARNED:
            return
        report = self.llm_trust_env_report()
        if not report["unsafe"]:
            return
        _TRUST_ENV_RISK_WARNED = True
        logger.warning(
            "LLM_TRUST_ENV=true is active: the client carrying LLM_API_KEY will honour %s "
            "from the environment, so HTTPS_PROXY can redirect the request and "
            "SSL_CERT_FILE/REQUESTS_CA_BUNDLE can replace the trust store that authenticates "
            "the endpoint receiving the key. Set LLM_TRUST_ENV=false unless a proxy or a "
            "custom CA is required, and never set it globally on a machine that handles a "
            "live LLM_API_KEY.",
            ", ".join(TRUST_ENV_HONOURED_VARS),
        )

    @classmethod
    def editable_field_specs(cls) -> List[Dict[str, Any]]:
        """Describe every .env-backed runtime field.

        Derived entirely from the metadata declared above -- adding a new Config
        field with a _meta(...) call is enough for runtime settings inspection
        and application with no other file needing to know its name.
        """
        specs = []
        for f in fields(cls):
            env = f.metadata.get("env")
            if not env:
                continue
            if f.type is bool:
                kind = "bool"
            elif f.type is int:
                kind = "int"
            elif f.type is float:
                kind = "float"
            elif f.type == List[str]:
                kind = "list"
            else:
                kind = "str"
            specs.append(
                {
                    "key": env,
                    "field": f.name,
                    "group": f.metadata.get("group", "Other"),
                    "secret": bool(f.metadata.get("secret", False)),
                    "restart": f.metadata.get("restart"),
                    "type": kind,
                    "label": _humanize_label(f.name),
                }
            )
        return specs

    def apply_env_updates(self, updates: Dict[str, Any]) -> Set[str]:
        """Apply {ENV_VAR_NAME: value} to this instance's live attributes.

        `value` may already be natively typed (bool/int/float/list, e.g. straight
        from a JSON request body) or a raw string (e.g. reloaded from os.environ).
        Returns the set of restart tiers touched (see module docstring above) so
        the caller knows which subsystem, if any, needs reloading.
        """
        by_env = {f.metadata.get("env"): f for f in fields(self) if f.metadata.get("env")}
        touched: Set[str] = set()
        for env_key, raw_value in updates.items():
            f = by_env.get(env_key)
            if f is None:
                continue
            setattr(self, f.name, _coerce(raw_value, f.type))
            restart = f.metadata.get("restart")
            if restart:
                touched.add(restart)
        # A runtime settings write can enable the unsafe state without touching
        # .env, so it must be surfaced here too rather than only at boot.
        if "LLM_TRUST_ENV" in updates:
            self._warn_if_trust_env_risky()
        return touched

    def validate_env_updates(self, updates: Dict[str, Any]) -> None:
        """Validate all recognized values before mutating this config instance."""
        by_env = {f.metadata.get("env"): f for f in fields(self) if f.metadata.get("env")}
        for env_key, raw_value in updates.items():
            f = by_env.get(env_key)
            if f is not None:
                _coerce(raw_value, f.type)


_LABEL_ACRONYMS = {
    "llm", "url", "asr", "tts", "vad", "gpu", "ocr", "id",
}


def _humanize_label(field_name: str) -> str:
    words = [w.upper() if w in _LABEL_ACRONYMS else w.capitalize() for w in field_name.split("_")]
    return " ".join(words)


def _coerce(raw: Any, ftype: Any) -> Any:
    if ftype is bool:
        return raw if isinstance(raw, bool) else str(raw).strip().lower() == "true"
    if ftype is int:
        return int(raw)
    if ftype is float:
        return float(raw)
    if ftype == List[str]:
        if isinstance(raw, list):
            return [str(v).strip() for v in raw if str(v).strip()]
        return [s.strip() for s in str(raw).split(",") if s.strip()]
    return str(raw)


config = Config()

# onnxruntime reads ORT_LOG_LEVEL from the process environment at import time.
# Propagate the configured value once, here, as the single sanctioned env-write
# site. This replaces the prior os.environ write in voice.py.
os.environ.setdefault("ORT_LOG_LEVEL", config.ort_log_level)

# Load SOUL.md into config.soul at startup
_SOUL_PATH = Path("SOUL.md")
_DEFAULT_SOUL = (
    "You are Charlie. You are warm but efficient. You get to the point fast, then offer warmth."
    " No fluff. No sycophancy. You speak like a trusted colleague who actually cares."
    " Never guess at facts you don't have -- say what you don't know and check before answering."
)
if not _SOUL_PATH.exists():
    _SOUL_PATH.write_text(_DEFAULT_SOUL, encoding="utf-8")
config.soul = _SOUL_PATH.read_text(encoding="utf-8")

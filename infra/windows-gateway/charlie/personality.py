"""Lightweight personality and emotion detection for Charlie.

Provides zero-latency keyword-based emotion classification and explicit
voice command parsing. No LLM calls -- pure regex/keyword matching.
"""

import re
from dataclasses import dataclass
from typing import Optional

# -- Emotion keyword maps --------------------------------------------------

_ENERGETIC_RE = re.compile(
    # "help" deliberately excluded: it's the single most common word in
    # completely neutral requests ("can you help me write an email"), so it
    # produced false-positive "energetic" tone on ordinary asks.
    r"\b(?:urgent|emergency|crash|asap|now|broken|happy|amazing|awesome|yay|love|great news|excited)\b",
    re.IGNORECASE,
)

_SAD_CALM_RE = re.compile(
    # "hate" deliberately excluded: it's frequently used jokingly/casually
    # ("I hate when that happens lol") without genuine distress, so it
    # produced false-positive "calm/sad" tone on lighthearted remarks.
    r"\b(?:sad|sorry|terrible|depressed|lonely|miss|unfortunately"
    r"|bad day|frustrat\w*|annoyed|stupid|why won't|useless)\b",
    re.IGNORECASE,
)
# -- Voice command patterns ------------------------------------------------

_VOICE_COMMANDS: list[tuple[re.Pattern, str]] = [
    (
        re.compile(r"\b(?:be energetic|speak faster|cheer up)\b", re.IGNORECASE),
        "energetic",
    ),
    (re.compile(r"\b(?:calm down|speak slower|easy)\b", re.IGNORECASE), "calm"),
]

_VOICE_CONTROL_COMMANDS = {
    "stop": "stop",
    "stop talking": "stop",
    "quiet": "stop",
    "cancel that": "cancel",
    "never mind": "abandon",
}


@dataclass(frozen=True)
class VoiceControl:
    """Deterministic control with an optional sustained-task selector."""

    action: str
    target: Optional[str] = None


def get_emotion_for_context(user_text: str) -> str:
    """Classify user intent into an emotion tag via keyword heuristic.

    Returns one of: "neutral", "energetic", or "calm".
    Zero latency -- no LLM call.
    """
    if not user_text or not user_text.strip():
        return "neutral"

    # Frustrated/annoyed -> calm (skip validation, just fix it)
    # Urgent/emergency -> energetic
    # Happy/excited -> energetic
    # Sad/depressed -> calm
    if _SAD_CALM_RE.search(user_text):
        return "calm"
    if _ENERGETIC_RE.search(user_text):
        return "energetic"
    return "neutral"


def parse_voice_command(user_text: str) -> Optional[str]:
    """Detect explicit TTS override commands.

    Returns the emotion string ("energetic" / "calm") if a command was detected,
    or None if no command was found (normal processing continues).
    """
    if not user_text or not user_text.strip():
        return None

    for pattern, emotion in _VOICE_COMMANDS:
        if pattern.search(user_text):
            return emotion
    return None


def parse_voice_control(user_text: str) -> Optional[str]:
    """Recognize exact short realtime interruption commands without an LLM."""
    if not user_text or not user_text.strip():
        return None
    normalized = re.sub(r"[.!?,;:]+", "", user_text.casefold())
    return _VOICE_CONTROL_COMMANDS.get(" ".join(normalized.split()))


def parse_voice_control_intent(user_text: str) -> Optional[VoiceControl]:
    """Parse exact realtime controls while preserving the legacy parser API."""
    if not user_text or not user_text.strip():
        return None
    normalized = re.sub(r"[.!?,;:]+", "", user_text.casefold())
    normalized = " ".join(normalized.split())
    if normalized in {"it's stop", "it is stop", "i stop"}:
        normalized = "stop"
    if normalized == "stop talking":
        return VoiceControl("stop_tts")
    if normalized in {"cancel that answer", "cancel answer"}:
        return VoiceControl("cancel_foreground")
    if normalized in {"cancel all tasks", "stop all tasks"}:
        return VoiceControl("cancel_all_tasks")
    match = re.fullmatch(r"(?:stop|cancel)(?: the)? (.+)", normalized)
    if match:
        target = match.group(1).strip()
        if (
            target in {"research", "task", "background task"}
            or target.endswith(" research")
            or target.startswith("research ")
            or target.endswith(" task")
            or target.endswith(" background task")
        ):
            return VoiceControl("cancel_task", target)
    legacy = _VOICE_CONTROL_COMMANDS.get(normalized)
    if legacy is None:
        return None
    return VoiceControl("cancel_foreground")


_YES_RE = re.compile(
    r"\b(?:yes|yeah|yep|yup|sure|confirm|confirmed|do it|go ahead|approved?|correct)\b",
    re.IGNORECASE,
)
_NO_RE = re.compile(
    r"\b(?:no|nope|nah|cancel|stop|don't|do not|decline\w*|reject\w*|negative)\b",
    re.IGNORECASE,
)


def parse_yes_no(user_text: str) -> Optional[bool]:
    """Parse a spoken approve/decline answer for a pending tool approval.

    Returns True/False for a clear yes/no, or None if the utterance doesn't
    match either -- callers should re-prompt rather than guess. Checks "no"
    first since negations like "no, don't do it" would otherwise also match
    the yes pattern's "do it".
    """
    if not user_text or not user_text.strip():
        return None
    if _NO_RE.search(user_text):
        return False
    if _YES_RE.search(user_text):
        return True
    return None

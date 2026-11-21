"""Phase 5.4 voice-response preparation (development).

Never truncates a reply to its last line. Short responses come from generation
(or an explicit summarizer), not from slicing streamed text.
"""
from __future__ import annotations

import re
from typing import Callable, Iterable, Optional

_CODE_BLOCK = re.compile(r"```.*?```", re.S)
_LINK = re.compile(r"\[([^\]]+)\]\([^)]+\)")
_CITATION = re.compile(r"\[\s*S\d+(?:\s*[,;]\s*S?\d+)*\s*\]", re.I)
_URL = re.compile(r"https?://\S+")
_HEADING = re.compile(r"(?m)^\s{0,3}#{1,6}\s*")
_BULLET = re.compile(r"(?m)^\s{0,3}(?:[-*+]|\d+[.)])\s+")
_TOOL_LINE = re.compile(r"(?m)^(?:TOOL:.*|\s*\{.*\}\s*)$")
_THINK = re.compile(r"<think>.*?</think>", re.S | re.I)
_BLANKS = re.compile(r"\n{3,}")


def strip_non_speech(text: str) -> str:
    """Remove internal/tool/markup artifacts without dropping spoken content."""
    text = _THINK.sub("", text or "")
    text = _CODE_BLOCK.sub(" The code is available on screen. ", text)
    text = _LINK.sub(r"\1", text)
    text = _CITATION.sub("", text)
    text = _URL.sub("", text)
    text = _HEADING.sub("", text)
    text = _BULLET.sub("", text)
    text = _TOOL_LINE.sub("", text)
    return _BLANKS.sub("\n\n", text).strip()


def spoken_chunks(text: str, *, max_chars: int = 280) -> list[str]:
    """Split the entire prepared reply into ordered, non-empty TTS chunks."""
    prepared = strip_non_speech(text)
    if not prepared:
        return []
    chunks: list[str] = []
    current = ""
    for sentence in re.split(r"(?<=[.!?])\s+|\n+", prepared):
        sentence = " ".join(sentence.split()).strip()
        if not sentence:
            continue
        while len(sentence) > max_chars:
            cut = sentence.rfind(", ", 0, max_chars)
            if cut <= max_chars // 2:
                cut = sentence.rfind(" ", 0, max_chars)
            if cut <= 0:
                cut = max_chars
            chunks.append(sentence[:cut].strip())
            sentence = sentence[cut:].strip()
        if not current:
            current = sentence
        elif len(current) + 1 + len(sentence) <= max_chars:
            current = f"{current} {sentence}"
        else:
            chunks.append(current)
            current = sentence
    if current:
        chunks.append(current)
    return chunks


def prepare_spoken_response(
    text: str,
    *,
    short_preference: bool = False,
    explicit_detailed: bool = False,
    summarizer: Optional[Callable[[str], Optional[str]]] = None,
) -> str:
    """Return the complete text to speak, in order.

    `summarizer` is a deliberate concise-generation step for long replies. It is
    never a last-line extractor. If it fails, the full reply is spoken.
    """
    prepared = strip_non_speech(text)
    if not prepared:
        return ""
    if explicit_detailed:
        return prepared
    if summarizer and short_preference and len(prepared) > 320:
        summary = summarizer(prepared)
        if summary:
            cleaned = strip_non_speech(summary)
            if cleaned:
                return cleaned
    return prepared


def enqueue_response(pipeline, chunks: Iterable[str], *, emotion: str = "neutral") -> int:
    """Queue every chunk under one speech owner so nothing is cancelled mid-reply."""
    items = [chunk for chunk in chunks if chunk and chunk.strip()]
    if not items:
        return 0
    voice = getattr(pipeline, "_voice", None)
    owner = None
    if voice is not None and hasattr(voice, "create_speech_owner"):
        owner = voice.create_speech_owner("phase54-voice-response")
    for chunk in items:
        pipeline.speak(chunk, emotion, speech_owner=owner)
    return len(items)

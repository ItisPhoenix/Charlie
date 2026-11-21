"""Declarative fast-path router.

Matchers here are pure: given an utterance they return a RouteMatch (intent
name plus extracted args) or None. Host effects belong to the canonical
DesktopCapability operations in ``charlie.desktop.apps`` and are invoked by
Brain only after policy and lease checks. Memory-writing detectors stay in
core.py because they need direct access to Brain history and memory files.
"""

import logging
import re
from dataclasses import dataclass
from datetime import datetime
from difflib import SequenceMatcher
from math import isfinite
from pathlib import Path
from typing import Any, Dict, List, Mapping, Optional, Tuple

from charlie.desktop.apps import resolve_local_app
from charlie.known_apps import APP_REGISTRY as _APP_REGISTRY
from charlie.known_apps import resolve_website_url
from charlie.task_journal import TaskStatus, normalize_task_status
from charlie.utils import make_id

logger = logging.getLogger("charlie.router")


@dataclass
class RouteMatch:
    name: str
    args: Dict[str, Any]


_TIME_DATE_RE = re.compile(
    r"(?:what(?:'s|\s+is|\s+s)?\s+(?:the\s+)?(?:current\s+)?(?:time|date|day|today))"
    r"|(?:tell\s+(?:me\s+)?(?:the\s+)?(?:time|date|day))"
    r"|(?:what\s+(?:time|date|day)\s+is\s+it)"
    r"|(?:what\s+(?:day\s+of\s+the\s+week|month|year)\s+is\s+it)"
    r"|(?:what(?:'s|\s+is|\s+s)?\s+today(?:'s\s+date)?)"
    r"|(?:(?:current|right\s+now)\s+(?:time|date))",
    re.IGNORECASE,
)


def answer_time_date(query: str) -> Optional[str]:
    """Answer time/date queries directly from system clock. Returns None if not a time/date query."""
    if not _TIME_DATE_RE.search(query):
        return None
    now = datetime.now()
    q = query.lower().strip()
    if "time" in q:
        return f"It's {now.strftime('%I:%M %p')}."
    if "date" in q or "today" in q:
        return f"Today is {now.strftime('%A, %B %d, %Y')}."
    if "month" in q:
        return f"It's {now.strftime('%B')}."
    if "year" in q:
        return f"It's {now.strftime('%Y')}."
    if "week" in q:
        return f"Today is {now.strftime('%A')}."
    if "day" in q:
        return f"Today is {now.strftime('%A, %B %d, %Y')}."
    return None


def _match_time_date(query: str) -> Optional[RouteMatch]:
    answer = answer_time_date(query)
    return None if answer is None else RouteMatch("time_date", {"answer": answer})


_CLOSE_APP_MAP = {name: entry.close_process for name, entry in _APP_REGISTRY.items() if entry.close_process}
_CLOSE_PROCESS_CANDIDATES = {
    name: entry.close_processes for name, entry in _APP_REGISTRY.items() if entry.close_process
}
_CLOSE_WINDOW_TITLES = {
    name: entry.close_window_titles for name, entry in _APP_REGISTRY.items() if entry.close_window_titles
}
_STT_APP_ALIASES = {
    "noteped": "notepad",
    "notepad": "notepad",
    "notpad": "notepad",
    "nodpad": "notepad",
    "notbad": "notepad",
}


def _normalize_app_target(value: str) -> str:
    """Normalize one explicit app target for bounded command matching."""
    return re.sub(r"[^a-z0-9]+", "", value.casefold())


def _recover_known_app_name(target_text: str, candidates: List[str]) -> Optional[str]:
    """Recover a short ASR variant only inside an explicit app command."""
    cleaned = re.sub(r"^[\s]*(?:the|my)\s+", "", target_text.strip(), flags=re.IGNORECASE)
    cleaned = re.sub(r"\.exe\s*$", "", cleaned, flags=re.IGNORECASE)
    if not cleaned or len(cleaned.split()) > 3 or re.search(r"\b(?:and|or|then)\b", cleaned, re.IGNORECASE):
        return None

    normalized = _normalize_app_target(cleaned)
    if not normalized:
        return None
    alias = _STT_APP_ALIASES.get(normalized)
    if alias in candidates:
        return alias

    scores = sorted(
        [
            (SequenceMatcher(None, normalized, _normalize_app_target(candidate)).ratio(), candidate)
            for candidate in candidates
        ],
        reverse=True,
    )
    if not scores or scores[0][0] < 0.78:
        return None
    if len(scores) > 1 and scores[0][0] - scores[1][0] < 0.08:
        return None
    return scores[0][1]


def match_close_app(
    query: str,
    recent_app_context: Optional[List[str]] = None,
) -> Optional[Tuple[List[str], List[str]]]:
    """Pure: which known apps does `query` ask to close?

    Returns (matched_apps, launched_processes), or None if no close-app
    intent (or a compound instruction with extra, non-trivial words) is
    detected.
    """
    q = query.lower().strip()
    q_clean = re.sub(r"^(?:hey\s+charlie,?|ok\s+charlie,?|charlie,?)?\s*", "", q).strip()

    # ASR sometimes adds a past-tense suffix to an addressed imperative.
    if re.match(r"^(?:(?:hey|ok)\s+)?charlie\b", q) and q_clean.startswith("closed "):
        q_clean = "close " + q_clean[len("closed "):]

    verbs = ("close", "kill", "stop", "exit", "quit")
    verb_matched = None
    for verb in verbs:
        if q_clean.startswith(verb + " ") or q_clean == verb:
            verb_matched = verb
            break
    if not verb_matched:
        return None

    target_text = q_clean[len(verb_matched) :].strip()
    if not target_text:
        return None

    sorted_keys = sorted(_CLOSE_APP_MAP.keys(), key=len, reverse=True)
    matched_apps: List[str] = []
    launched_processes: List[str] = []
    remaining_text = " " + target_text + " "
    for key in sorted_keys:
        pattern = r"\b" + re.escape(key) + r"\b"
        if re.search(pattern, remaining_text):
            matched_apps.append(key)
            launched_processes.append(_CLOSE_APP_MAP[key])
            remaining_text = re.sub(pattern, " ", remaining_text)

    if not matched_apps:
        for key in sorted_keys:
            exe_key = f"{key}.exe"
            pattern = r"\b" + re.escape(exe_key) + r"\b"
            if re.search(pattern, remaining_text):
                matched_apps.append(exe_key)
                launched_processes.append(_CLOSE_APP_MAP[key])
                remaining_text = re.sub(pattern, " ", remaining_text)

    if not matched_apps:
        recovered = _recover_known_app_name(target_text, sorted_keys)
        if recovered is None and recent_app_context:
            contextual_candidates = [app for app in recent_app_context if app in _CLOSE_APP_MAP]
            recovered = _recover_known_app_name(target_text, contextual_candidates)
        if recovered is not None:
            matched_apps.append(recovered)
            launched_processes.append(_CLOSE_APP_MAP[recovered])
            remaining_text = " "

    if not matched_apps:
        return None

    cleaned_remaining = re.sub(
        r"\b(and|or|then|please|also|to|write|save|type|the|my)\b|\.exe\b|[.,;&!?]",
        " ",
        remaining_text,
        flags=re.IGNORECASE,
    ).strip()
    if cleaned_remaining:
        logger.info("Extra instructions detected in close app query: '%s', bypassing fast-path", cleaned_remaining)
        return None

    return matched_apps, launched_processes


def _match_route_close_app(query: str) -> Optional[RouteMatch]:
    matched = match_close_app(query)
    if matched is None:
        return None
    apps, processes = matched
    return RouteMatch("close_app", {"matched_apps": apps, "launched_processes": processes})


def close_process_for(app: str) -> Optional[str]:
    return _CLOSE_APP_MAP.get(app)


_EXPLICIT_APP_ACTION_RE = re.compile(
    r"^\s*(?:hey\s+charlie,?|ok\s+charlie,?|charlie,?)?\s*"
    r"(?:open|start|launch|run|close|kill|stop|exit|quit)\s+\S",
    re.IGNORECASE,
)


def is_explicit_app_action(query: str) -> bool:
    """Return true only for command-shaped app lifecycle requests."""
    return bool(_EXPLICIT_APP_ACTION_RE.match(query))


_BROWSER_TASK_VERB_RE = re.compile(r"^\s*(?:play|watch|search|find|look up|browse|check)\b", re.IGNORECASE)
_BROWSER_TASK_ON_SITE_RE = re.compile(r"\bon\s+(https?://[^\s]+|[a-z0-9][\w.-]*)", re.IGNORECASE)
_BROWSER_TASK_SITE_FIRST_RE = re.compile(
    r"^\s*(?:search|find|look\s+up|browse|check)\s+(?P<site>.+?)\s+(?:for|about)\s+\S",
    re.IGNORECASE,
)
_BROWSER_CONTINUATION_ACTION_RE = re.compile(
    r"\b(?:find|search|look\s+up|read|open|browse|check|inspect|summari[sz]e|filter|sort|go\s+back|what\s+page)\b",
    re.IGNORECASE,
)
_BROWSER_CONTINUATION_CUE_RE = re.compile(
    r"\b(?:this\s+(?:repository|repo|page|site)|current\s+(?:page|repository)|here|"
    r"these\s+results|filter\s+these|sort\s+these|first\s+three\s+matching|"
    r"cheapest\s+matching|go\s+back\s+to\s+the\s+filtered|on\s+(?:this\s+)?(?:site|page)|"
    r"search\s+this\s+repository|find\s+.+?\s+in\s+this\s+repository|"
    r"open\s+the\s+(?:most\s+)?relevant\s+result|what\s+page\s+(?:am\s+i|are\s+we)\s+on)\b",
    re.IGNORECASE,
)
_BROWSER_MEDIA_CONTINUATION_RE = re.compile(
    r"^\s*(?:pause|play|resume|continue|mute|unmute|skip|seek|forward|rewind)\b.*\b"
    r"(?:it|this|video|audio|media|playback|seconds?)\b",
    re.IGNORECASE,
)
_REPOSITORY_CODE_LOOKUP_RE = re.compile(
    r"\b(?:implemented|implementation|defined|definition|source|file|class|function|"
    r"repository|repo|code|result)\b",
    re.IGNORECASE,
)


def match_browser_task(query: str) -> Optional[str]:
    """Pure: detect generic site-scoped browser requests before model routing."""
    q = query.lower().strip()
    if not _BROWSER_TASK_VERB_RE.match(q):
        return None
    on_match = _BROWSER_TASK_ON_SITE_RE.search(q)
    site_first_match = _BROWSER_TASK_SITE_FIRST_RE.match(q)
    if on_match:
        site = on_match.group(1).strip(".,!?")
    elif site_first_match:
        site = site_first_match.group("site").strip(".,!?")
    else:
        return None
    entry = _APP_REGISTRY.get(site)
    if (not entry or not entry.is_website) and resolve_website_url(site) is None:
        return None
    return query.strip()


def match_browser_continuation(query: str, current_url: Optional[str]) -> Optional[str]:
    """Match actions that explicitly refer to the active browser page/repository."""
    if not current_url or not _BROWSER_CONTINUATION_ACTION_RE.search(query):
        return None
    explicit_context = _BROWSER_CONTINUATION_CUE_RE.search(query)
    from charlie.browser.session import get_session

    observed = get_session()
    observed_current = observed.current_url or observed.last_url
    observed_for_url = observed_current == current_url
    semantic_page_type = observed.page_type if observed_for_url else None
    semantic_capabilities = observed.page_capabilities if observed_for_url else set()
    parsed_path = re.sub(r"/+", "/", current_url.split("?", 1)[0].lower())
    repository_context = semantic_page_type == "repository" or "repository" in semantic_capabilities
    if not repository_context:
        repository_context = any(segment in parsed_path for segment in ("/tree/", "/blob/", "/src/", "/commit/"))
    if not explicit_context and not (repository_context and _REPOSITORY_CODE_LOOKUP_RE.search(query)):
        return None
    return query.strip()


def match_browser_media_continuation(query: str, current_url: Optional[str]) -> Optional[str]:
    """Prefer verified active browser media only for contextual media wording."""
    if not current_url or not _BROWSER_MEDIA_CONTINUATION_RE.search(query):
        return None
    from charlie.browser.session import get_session

    observed = get_session()
    observed_current = observed.current_url or observed.last_url
    if observed_current != current_url:
        return None
    if observed.page_type != "media_surface" and "media_controls" not in observed.page_capabilities:
        return None
    return query.strip()


_URL_RE = re.compile(r"\b((?:https?://)?(?:www\.)?[a-z0-9-]+(?:\.[a-z0-9-]+)+)\b", re.IGNORECASE)
_EXPLICIT_HTTP_URL_RE = re.compile(r"https?://[^\s<>\"']+", re.IGNORECASE)
_FILE_EXTENSIONS = frozenset(
    {
        "txt",
        "doc",
        "docx",
        "pdf",
        "csv",
        "xlsx",
        "xls",
        "ppt",
        "pptx",
        "png",
        "jpg",
        "jpeg",
        "gif",
        "bmp",
        "svg",
        "ico",
        "mp3",
        "mp4",
        "wav",
        "avi",
        "mov",
        "mkv",
        "py",
        "js",
        "ts",
        "jsx",
        "tsx",
        "json",
        "xml",
        "yaml",
        "yml",
        "toml",
        "zip",
        "rar",
        "7z",
        "tar",
        "gz",
        "exe",
        "msi",
        "dll",
        "bat",
        "ps1",
        "log",
        "md",
        "ini",
        "cfg",
        "env",
    }
)
_OPEN_APP_MAP = {name: entry.open_cmd for name, entry in _APP_REGISTRY.items()}

_VOICE_ACTION_TOKEN_RE = re.compile(r"\d+%?|[a-z0-9]+(?:\+\+|#)?(?:'[a-z]+)?", re.IGNORECASE)
_VOICE_FOLDER_ALIASES = {
    ("desktop",): "desktop",
    ("my", "desktop"): "desktop",
    ("downloads",): "downloads",
    ("my", "downloads"): "downloads",
    ("documents",): "documents",
    ("my", "documents"): "documents",
    ("pictures",): "pictures",
    ("my", "pictures"): "pictures",
    ("music",): "music",
    ("my", "music"): "music",
    ("videos",): "videos",
    ("my", "videos"): "videos",
    ("home",): "home",
    ("home", "folder"): "home",
}
_VOICE_UNSAFE_APP_PROCESSES = {
    "cmd.exe",
    "powershell.exe",
    "powershell_ise.exe",
    "pwsh.exe",
    "pwsh-preview.exe",
    "windowsterminal.exe",
    "wt.exe",
    "wsl.exe",
    "bash.exe",
    "ubuntu.exe",
    "python.exe",
    "pythonw.exe",
    "wscript.exe",
    "cscript.exe",
}
_VOICE_UNSAFE_APP_NAMES = {
    "cmd", "command prompt", "powershell", "powershell ise", "pwsh", "terminal",
    "windows terminal", "wsl", "bash", "git bash", "ubuntu",
}
_VOICE_NUMBER_WORDS = {
    "zero": 0,
    "one": 1,
    "two": 2,
    "three": 3,
    "four": 4,
    "five": 5,
    "six": 6,
    "seven": 7,
    "eight": 8,
    "nine": 9,
    "ten": 10,
    "eleven": 11,
    "twelve": 12,
    "thirteen": 13,
    "fourteen": 14,
    "fifteen": 15,
    "sixteen": 16,
    "seventeen": 17,
    "eighteen": 18,
    "nineteen": 19,
    "twenty": 20,
    "thirty": 30,
    "forty": 40,
    "fifty": 50,
    "sixty": 60,
    "seventy": 70,
    "eighty": 80,
    "ninety": 90,
}


def _voice_action_tokens(text: str) -> list[str]:
    return [match.group(0).casefold() for match in _VOICE_ACTION_TOKEN_RE.finditer(text or "")]


def _voice_action_key(text: str) -> tuple[str, ...]:
    return tuple(_voice_action_tokens(text))


def _local_voice_route(intent: str, **arguments: Any) -> RouteMatch:
    return RouteMatch("local_action", {"intent": intent, **arguments})


def _clarify_voice_route(intent: str, response: str, **arguments: Any) -> RouteMatch:
    return RouteMatch("local_clarification", {"intent": intent, "response": response, **arguments})


def _number_from_voice_tokens(tokens: list[str]) -> Optional[int]:
    if not tokens:
        return None
    if tokens[0].endswith("%"):
        number = tokens[0][:-1]
        consumed = 1
    elif tokens[0].isdigit():
        number = tokens[0]
        consumed = 1
    elif len(tokens) >= 2 and tokens[:2] == ["one", "hundred"]:
        number = "100"
        consumed = 2
    elif len(tokens) >= 2 and tokens[0] in _VOICE_NUMBER_WORDS and tokens[1] in _VOICE_NUMBER_WORDS:
        tens = _VOICE_NUMBER_WORDS[tokens[0]]
        ones = _VOICE_NUMBER_WORDS[tokens[1]]
        if tens >= 20 and tens % 10 == 0 and 1 <= ones <= 9:
            number = str(tens + ones) if 0 <= tens + ones <= 100 else ""
            consumed = 2
        elif (tokens[0], tokens[1]) == ("one", "hundred"):
            number = "100"
            consumed = 2
        else:
            return None
    elif tokens[0] in _VOICE_NUMBER_WORDS:
        number = str(_VOICE_NUMBER_WORDS[tokens[0]])
        consumed = 1
    else:
        return None
    if consumed < len(tokens) and tokens[consumed] == "percent":
        consumed += 1
    if consumed != len(tokens):
        return None
    try:
        value = int(number)
    except ValueError:
        return None
    return value if 0 <= value <= 100 else None


def _match_voice_volume(tokens: list[str]) -> Optional[RouteMatch]:
    if not tokens:
        return None
    if tokens[0] in {"mute", "unmute", "silence", "restore"}:
        action = "mute" if tokens[0] in {"mute", "silence"} else "unmute"
        rest = tokens[1:]
        if rest[:1] in (["the"], ["my"]):
            rest = rest[1:]
        if rest in (
            [], ["audio"], ["sound"], ["volume"], ["system", "audio"], ["system", "volume"],
            ["audio", "output"], ["system", "audio", "output"],
        ):
            return _local_voice_route("volume", target="system volume", action=action)
        return None
    if tokens[0] in {"volume", "set", "turn"}:
        rest = tokens[:]
        if rest[0] == "set":
            rest = rest[1:]
            if rest[:1] in (["the"], ["my"]):
                rest = rest[1:]
            if rest[:1] != ["volume"]:
                return None
            rest = rest[1:]
            if rest[:1] in (["to"], ["at"]):
                rest = rest[1:]
            percent = _number_from_voice_tokens(rest)
            if percent is not None:
                return _local_voice_route("volume", target="system volume", action="set_volume", percent=percent)
            return None
        if rest[0] == "turn":
            rest = rest[1:]
            if rest[:1] in (["the"], ["my"]):
                rest = rest[1:]
            if rest[:1] in (["up"], ["down"]):
                direction = rest[0]
                rest = rest[1:]
                if rest[:1] in (["the"], ["my"]):
                    rest = rest[1:]
                if rest == ["volume"]:
                    action = "volume_up" if direction == "up" else "volume_down"
                    return _local_voice_route("volume", target="system volume", action=action)
            if rest[:1] != ["volume"]:
                return None
            rest = rest[1:]
            if rest in (["up"], ["down"]):
                action = "volume_up" if rest[0] == "up" else "volume_down"
                return _local_voice_route("volume", target="system volume", action=action)
            if rest[:1] in (["to"], ["at"]):
                rest = rest[1:]
                percent = _number_from_voice_tokens(rest)
                if percent is not None:
                    return _local_voice_route("volume", target="system volume", action="set_volume", percent=percent)
            return None
        rest = rest[1:]
        if rest[:1] in (["up"], ["down"]):
            action = "volume_up" if rest[0] == "up" else "volume_down"
            if len(rest) == 1:
                return _local_voice_route("volume", target="system volume", action=action)
            return None
        if rest[:1] in (["to"], ["at"]):
            rest = rest[1:]
        percent = _number_from_voice_tokens(rest)
        if percent is not None:
            return _local_voice_route("volume", target="system volume", action="set_volume", percent=percent)
    if tokens[0] in {"increase", "raise", "decrease", "lower", "reduce"}:
        action = "volume_up" if tokens[0] in {"increase", "raise"} else "volume_down"
        rest = tokens[1:]
        if rest[:1] in (["the"], ["my"]):
            rest = rest[1:]
        if rest == ["volume"]:
            return _local_voice_route("volume", target="system volume", action=action)
    return None


def _positive_voice_action(tokens: list[str]) -> Optional[RouteMatch]:
    if not tokens:
        return None
    volume = _match_voice_volume(tokens)
    if volume is not None:
        return volume

    if tokens[:2] == ["open", "up"]:
        return _positive_voice_action(["open", *tokens[2:]])
    if tokens[:2] == ["go", "to"]:
        return _positive_voice_action(["browse", *tokens[2:]])

    if tokens[:2] == ["show", "me"]:
        target = tokens[2:]
        if target[:1] in (["the"], ["my"]):
            target = target[1:]
        if target[-1:] in (["folder"], ["directory"]):
            target = target[:-1]
        folder = _VOICE_FOLDER_ALIASES.get(tuple(target))
        if folder:
            return _local_voice_route("open_folder", target=folder, folder=folder)
        if target[-1:] in (["window"], ["app"], ["application"]):
            target = target[:-1]
        if not target:
            return _clarify_voice_route("focus_window", "Which open window should I show?")
        if "or" in target:
            return _clarify_voice_route("focus_window", "Which one window should I show?")
        if any(token in {"and", "then", "after"} for token in target):
            return None
        return _local_voice_route("focus_window", target=" ".join(target), action="focus")

    if tokens[0] in {"open", "launch", "start", "browse", "show"}:
        verb = tokens[0]
        target = tokens[1:]
        if verb in {"show", "browse"} and target[:2] == ["files", "in"]:
            target = target[2:]
            verb = "browse"
        if target[:1] in (["the"], ["my"]):
            target = target[1:]
        if len(target) > 1 and target[-1:] == ["browser"]:
            target = target[:-1]
        if target[-1:] in (["folder"], ["directory"], ["app"], ["application"], ["program"]):
            target = target[:-1]
        if not target:
            return _clarify_voice_route(
                "open_target",
                "Which app or known folder should I open? Please say its name.",
            )
        if "or" in target:
            return _clarify_voice_route(
                "open_target",
                "Please choose one app or folder and say the full open command.",
            )
        if any(token in {"and", "then", "after"} for token in target):
            return None
        key = tuple(target)
        folder = _VOICE_FOLDER_ALIASES.get(key)
        if folder:
            return _local_voice_route("open_folder", target=folder, folder=folder)
        if any(
            token in {
                "to", "with", "in", "on", "from", "into", "search", "website", "webpage",
                "url", "site", "navigate",
            }
            for token in target
        ):
            return None
        if verb == "browse" and not target:
            return _clarify_voice_route("open_folder", "Which known local folder should I open?")
        if verb in {"show", "browse"}:
            return None
        return _local_voice_route("open_app", target=" ".join(target))

    if tokens[0] == "minimize":
        target = tokens[1:]
        if target[:1] == ["the"]:
            target = target[1:]
        if target[-1:] in (["window"], ["app"]):
            target = target[:-1]
        if not target:
            return _clarify_voice_route("minimize_window", "Which open window should I minimize?")
        if "or" in target:
            return _clarify_voice_route("minimize_window", "Which one window should I minimize?")
        if any(token in {"and", "then", "after"} for token in target):
            return None
        return _local_voice_route("minimize_window", target=" ".join(target), action="minimize")

    target: list[str] = []
    intent: Optional[str] = None
    action: Optional[str] = None
    if tokens[0] == "focus":
        rest = tokens[1:]
        if rest[:1] == ["on"]:
            rest = rest[1:]
        intent, action, target = "focus_window", "focus", rest
    elif tokens[:2] == ["switch", "to"]:
        intent, action, target = "focus_window", "focus", tokens[2:]
    elif tokens[:2] == ["bring", "up"]:
        intent, action, target = "focus_window", "focus", tokens[2:]
    elif tokens[0] == "bring" and len(tokens) > 2 and tokens[-2:] == ["to", "front"]:
        intent, action, target = "focus_window", "focus", tokens[1:-2]
    if intent:
        if target[:1] == ["the"]:
            target = target[1:]
        if target[-1:] in (["window"], ["app"]):
            target = target[:-1]
        if not target:
            return _clarify_voice_route(intent, "Which open window should I focus?")
        if "or" in target:
            return _clarify_voice_route(intent, "Which one window should I focus?")
        if any(token in {"and", "then", "after"} for token in target):
            return None
        return _local_voice_route(intent, target=" ".join(target), action=action)
    return None


def match_local_action(
    query: str,
    *,
    channel: str,
    input_quality: Optional[Mapping[str, Any]] = None,
) -> Optional[RouteMatch]:
    """Select one explicit Windows action for voice, dashboard, or console input."""
    if not isinstance(query, str) or not query.strip():
        return None
    if channel not in {"voice", "web", "console"}:
        return None
    if channel == "voice" and not reliable_voice_action_input(input_quality):
        return None
    tokens = _voice_action_tokens(query)
    if tokens[:2] in (["hey", "charlie"], ["ok", "charlie"], ["okay", "charlie"]):
        tokens = tokens[2:]
    elif tokens[:1] == ["charlie"]:
        tokens = tokens[1:]
    elif channel == "voice":
        return None
    while tokens[:1] == ["please"]:
        tokens = tokens[1:]
    while tokens[-1:] == ["please"]:
        tokens = tokens[:-1]
    if tokens[-2:] == ["for", "me"]:
        tokens = tokens[:-2]
    if not tokens:
        return None

    if any(token in {"don't", "never", "not", "cannot", "can't"} for token in tokens) or tokens[:2] == ["do", "not"]:
        if any(token in {"open", "launch", "start", "browse", "show", "focus", "switch", "bring", "minimize",
                         "set", "turn", "volume", "mute", "unmute", "silence", "restore"}
               for token in tokens):
            return RouteMatch(
                "no_op",
                {"intent": "negated", "response": "Okay. I won't make that change."},
            )
        return None

    question = "?" in query or tokens[:1] in (["if"], ["suppose"], ["imagine"], ["hypothetically"])
    if tokens[:2] in (["can", "you"], ["could", "you"], ["would", "you"], ["will", "you"]):
        tokens = tokens[2:]
        question = True
    elif tokens[:2] in (["should", "i"], ["may", "i"]):
        tokens = tokens[2:]
        question = True
    while tokens[:1] == ["please"]:
        tokens = tokens[1:]
    if not tokens:
        return None

    route = _positive_voice_action(tokens)
    if route is None:
        if question and any(
            token in {"open", "launch", "start", "focus", "switch", "bring", "minimize", "set", "turn", "mute", "unmute"}
            for token in tokens
        ):
            return _clarify_voice_route(
                "question",
                "I haven't taken any action. Say a direct command if you want me to make a change.",
            )
        return None
    if question and route.name != "local_clarification":
        target = str(route.args.get("target") or route.args.get("folder") or "that")
        return _clarify_voice_route(
            str(route.args.get("intent") or route.name),
            f"I haven't changed anything. Say a direct command if you'd like me to act on {target}.",
            target=target,
        )
    return route


def reliable_voice_action_input(input_quality: Optional[Mapping[str, Any]]) -> bool:
    if not isinstance(input_quality, Mapping):
        return False
    quality = input_quality.get("asr_quality")
    capture = input_quality.get("capture")
    if not isinstance(quality, Mapping) or not isinstance(capture, Mapping):
        return False
    try:
        no_speech = float(quality["no_speech_prob"])
        compression = float(quality["compression_ratio"])
        logprob = float(quality["avg_logprob"])
        segments = int(quality["segment_count"])
    except (KeyError, TypeError, ValueError, OverflowError):
        return False
    if (
        segments < 1
        or not all(isfinite(value) for value in (no_speech, compression, logprob))
        or no_speech >= 0.6
        or compression >= 2.4
        or logprob <= -1.0
    ):
        return False
    mode = capture.get("capture_mode")
    if mode == "ptt":
        return True
    if mode != "vad":
        return False
    try:
        onset_rms = float(capture["speech_onset_rms"])
        threshold = float(capture["vad_threshold"])
        active_ms = float(capture["vad_active_duration_ms"])
    except (KeyError, TypeError, ValueError, OverflowError):
        return False
    return (
        all(isfinite(value) for value in (onset_rms, threshold, active_ms))
        and threshold > 0
        and onset_rms > threshold
        and active_ms > 0
    )


def resolve_voice_app_target(target: str) -> Optional[str]:
    """Resolve an exact registry or discovered app identity; reject fuzzy matches."""
    key = " ".join(_voice_action_tokens(target))
    if not key or "/" in target or "\\" in target or ":" in target:
        return None
    unsafe = _VOICE_UNSAFE_APP_PROCESSES
    entry = _APP_REGISTRY.get(key)
    if entry is not None:
        if entry.is_website or any(str(name).casefold() in unsafe for name in entry.close_processes):
            return None
        return key
    resolution = resolve_local_app(target)
    if resolution is None:
        return None
    candidates = []
    if resolution.process_name:
        candidates.append(Path(resolution.process_name).stem)
        if Path(resolution.process_name).name.casefold() in unsafe:
            return None
    if resolution.launch_target:
        candidates.append(Path(resolution.launch_target).stem)
    if resolution.window_title:
        candidates.append(resolution.window_title)
    if key in _VOICE_UNSAFE_APP_NAMES:
        return None
    if resolution.launch_target and Path(resolution.launch_target).name.casefold() in unsafe:
        return None
    return target.strip() if any(_voice_action_key(candidate) == _voice_action_key(target) for candidate in candidates) else None


def match_voice_window_titles(target: str, titles: list[str]) -> list[str]:
    """Return visible titles containing the target as whole ordered words."""
    wanted = _voice_action_tokens(target)
    if not wanted:
        return []
    matches: list[str] = []
    for title in titles:
        observed = _voice_action_tokens(title)
        if any(observed[index : index + len(wanted)] == wanted for index in range(len(observed) - len(wanted) + 1)):
            matches.append(title)
    return matches


def _is_probable_domain(text: str) -> bool:
    """Validate if a token looks like a real domain name (not a float, version number, or file path)."""
    candidate = text.strip().strip(".,!? ")
    if "." not in candidate or candidate.replace(".", "").isdigit():
        return False
    if candidate.rsplit(".", 1)[-1].lower() in _FILE_EXTENSIONS:
        return False
    return resolve_website_url(candidate) is not None


def extract_explicit_http_url(query: str) -> Optional[str]:
    """Return the URL explicitly present in user text, without inventing one."""
    match = _EXPLICIT_HTTP_URL_RE.search(query or "")
    if match is None:
        return None
    return match.group(0).rstrip(".,!?;:")


def match_open_app(query: str) -> Optional[Tuple[List[str], List[str], Optional[str]]]:
    """Pure: which known apps/URLs does `query` ask to open?

    Returns (matched_apps, launched_commands, leftover_instruction), or None
    if no open-app intent is detected. leftover_instruction is the
    compound-instruction remainder past the matched app name(s), or None for
    an open-only query.
    """
    q = query.lower().strip()
    q_clean = re.sub(r"^(?:hey\s+charlie,?|ok\s+charlie,?|charlie,?)?\s*", "", q).strip()

    verbs = ("open", "start", "launch", "run")
    verb_matched = None
    for verb in verbs:
        if q_clean.startswith(verb + " ") or q_clean == verb:
            verb_matched = verb
            break
    if not verb_matched:
        return None

    target_text = q_clean[len(verb_matched) :].strip()
    if not target_text:
        return None

    matched_apps: List[str] = []
    launched_commands: List[str] = []
    is_website_flags: List[bool] = []
    remaining_text = " " + target_text + " "

    explicit_urls = _EXPLICIT_HTTP_URL_RE.findall(remaining_text)
    for match in dict.fromkeys(explicit_urls + _URL_RE.findall(remaining_text)):
        if "://" not in match and not _is_probable_domain(match):
            continue
        cmd_url = resolve_website_url(match)
        if not cmd_url:
            continue
        matched_apps.append(match)
        launched_commands.append(cmd_url)
        is_website_flags.append(True)
        remaining_text = re.sub(r"\b" + re.escape(match) + r"\b", " ", remaining_text)

    sorted_keys = sorted(_OPEN_APP_MAP.keys(), key=len, reverse=True)
    for key in sorted_keys:
        pattern = r"\b" + re.escape(key) + r"\b"
        if re.search(pattern, remaining_text):
            matched_apps.append(key)
            launched_commands.append(_OPEN_APP_MAP[key])
            entry = _APP_REGISTRY.get(key)
            is_website_flags.append(bool(entry and entry.is_website))
            remaining_text = re.sub(pattern, " ", remaining_text)

    # Website navigation belongs to Charlie's verified browser runtime, not
    # desktop app launching. Preserve the original utterance for browser_task.
    if any(is_website_flags) and all(
        website or command in {"chrome", "firefox", "msedge"}
        for command, website in zip(launched_commands, is_website_flags)
    ):
        return [], [], query.strip()

    # Registry miss: perform bounded read-only runtime discovery for one app-like
    # target. Discovery is a resolver hint, never a new cached app registry.
    if not matched_apps:
        dynamic_name = re.sub(
            r"\b(and|or|then|please|also|to|write|save|type)\b|[.,;&!?]",
            " ",
            target_text,
            flags=re.IGNORECASE,
        ).strip()
        recovered = _recover_known_app_name(dynamic_name, sorted_keys)
        if recovered is not None:
            matched_apps.append(recovered)
            launched_commands.append(_OPEN_APP_MAP[recovered])
            is_website_flags.append(False)
            remaining_text = " "
        elif dynamic_name and len(dynamic_name.split()) <= 6:
            resolution = resolve_local_app(dynamic_name)
            if resolution:
                matched_apps.append(dynamic_name)
                launched_commands.append(resolution.launch_target or resolution.window_title or dynamic_name)
                is_website_flags.append(False)
                remaining_text = " "

    if not matched_apps:
        return None

    cleaned_remaining = re.sub(
        r"\b(and|or|then|please|also|to|write|save|type)\b|\.exe\b|[.,;&!?]",
        " ",
        remaining_text,
        flags=re.IGNORECASE,
    ).strip()
    leftover_instruction = remaining_text.strip() if cleaned_remaining else None

    if leftover_instruction:
        # Website + leftover text is a "do X on this site" request -- defer to browser_task, don't launch a bare tab.
        kept = [(a, c) for a, c, w in zip(matched_apps, launched_commands, is_website_flags) if not w]
        if not kept:
            logger.info("Deferring website+leftover query to browser_task: '%s'", query)
            return [], [], query.strip()
        matched_apps = [a for a, _ in kept]
        launched_commands = [c for _, c in kept]
        logger.info(
            "Compound open-app query: '%s' -- opening app(s) now, continuing with: '%s'",
            query,
            leftover_instruction,
        )

    return matched_apps, launched_commands, leftover_instruction


def _match_route_open_app(query: str) -> Optional[RouteMatch]:
    matched = match_open_app(query)
    if matched is None:
        return None
    apps, commands, leftover = matched
    args = {"matched_apps": apps, "launched_commands": commands, "leftover_instruction": leftover}
    return RouteMatch("open_app", args)


def open_command_for(app: str) -> Optional[str]:
    return _OPEN_APP_MAP.get(app)


def known_app_names() -> List[str]:
    """Union of known open/close app names -- the only values the router classifier fallback may act on."""
    return sorted(set(_OPEN_APP_MAP) | set(_CLOSE_APP_MAP))


_EXPLICIT_BACKGROUND_TASK_START_RE = re.compile(
    r"^\s*(?:(?:hey\s+)?charlie[, :]+)?(?:please\s+)?"
    r"(?:(?:can|could|would)\s+you\s+)?"
    r"(?:start|create|launch|queue|run)\s+(?:a\s+)?background\s+(?:task|job)\b",
    re.IGNORECASE,
)
_BACKGROUND_WORK_PERMISSION_RE = re.compile(
    r"\b(?:you\s+(?:can|could|may)\s+work\s+on\s+(?:it|this|that)|"
    r"please\s+work\s+on\s+(?:it|this|that))\s+in\s+the\s+background\b|"
    r"\b(?:check|tell|find|look\s+up|run|do|handle|prepare|save|download|remember|remind|"
    r"research|review)\b(?:\s+\w+){0,20}\s+in\s+the\s+background\b",
    re.IGNORECASE,
)
_BACKGROUND_NEGATION_RE = re.compile(
    r"\b(?:don['’]t|do\s+not|never|can['’]t|cannot)\b[^.?!]{0,80}\bin\s+the\s+background\b",
    re.IGNORECASE,
)


def is_explicit_background_task_start(query: str) -> bool:
    """Recognize direct task-start language and clear permission to work in background."""

    if _BACKGROUND_NEGATION_RE.search(query):
        return False
    return bool(
        _EXPLICIT_BACKGROUND_TASK_START_RE.search(query)
        or _BACKGROUND_WORK_PERMISSION_RE.search(query)
    )


_BACKGROUND_TASK_STATUS_RE = re.compile(
    r"\bwhat are you doing\b"
    r"|\bhow'?s (it|the task|your task|the background task) (going|doing)\b"
    r"|\bwhat('?s| is) the status of\b.*\btask\b"
    r"|\bwhat step (are you on|is the task on)\b"
    r"|\b(is|has) the (background )?task (done|finished|complete)\b",
    re.IGNORECASE,
)


def current_task_status_text() -> Optional[str]:
    """Progress reply for whatever background task is running right now, independent of query phrasing."""
    from charlie import background_task  # lazy: background_task imports Brain from charlie.core

    task = background_task.get_current_task()
    if task is None:
        return None
    try:
        status = normalize_task_status(task.status)
    except ValueError:
        return None
    if status in (TaskStatus.COMPLETED, TaskStatus.FAILED, TaskStatus.CANCELLED):
        return None

    total = len(task.steps)
    if status is TaskStatus.PAUSED:
        return f'Background task "{task.text}" is paused, waiting for you to step away from the keyboard.'
    step_desc = task.steps[task.current_step] if task.current_step < total else "wrapping up"
    return f'Background task "{task.text}" is on step {task.current_step + 1} of {total}: {step_desc}.'


def answer_background_task_status(query: str) -> Optional[str]:
    """Fast-path progress reply for a running background task; None if none is active."""
    if not _BACKGROUND_TASK_STATUS_RE.search(query):
        return None
    return current_task_status_text()


def _match_background_task_status(query: str) -> Optional[RouteMatch]:
    answer = answer_background_task_status(query)
    return None if answer is None else RouteMatch("background_task_status", {"answer": answer})


SCREEN_QUERY_RE = re.compile(
    r"\bwhat(?:'s| is) (on|happening on) (my |the )?screen\b"
    r"|\bwhat (do|can) you see\b"
    r"|\b(read|look at|check) (my |the )?screen\b",
    re.IGNORECASE,
)

_SCREEN_RESEARCH_CUE_RE = re.compile(
    r"\b(research|investigate|look\s+up|find\s+(?:out|reviews?|information)|"
    r"how\s+to\s+fix|what\s+happened)\b",
    re.IGNORECASE,
)
_DIRECT_SCREEN_PERCEPTION_RE = re.compile(
    r"\bdescribe\s+(?:what(?:'s|\s+is)\s+)?(?:visible|on\s+(?:my|the)\s+screen)\b"
    r"|\bwhat\s+(?:application|window)\s+do\s+you\s+see\b",
    re.IGNORECASE,
)
_SCREEN_PERCEPTION_FRAGMENT_RE = re.compile(
    r"\b(?:words?|text|writing|content)\s+on\s+(?:my|the)\s+screen\b"
    r"|\b(?:what(?:'s|\s+is)?\s+)?visible\s+(?:on\s+(?:my|the)\s+screen|right\s+now)\b",
    re.IGNORECASE,
)
_SCREEN_CONTEXT_FRAGMENT_RE = re.compile(
    r"\b(?:it|that|this|those|words?|text|content|what)\b.*\b(?:my|the)\s+screen\b"
    r"|\b(?:my|the)\s+screen\b",
    re.IGNORECASE,
)


def is_direct_screen_perception_query(query: str, recent_screen_context: bool = False) -> bool:
    """Return true for pure visual questions, excluding explicit research requests."""
    if not (
        SCREEN_QUERY_RE.search(query)
        or _DIRECT_SCREEN_PERCEPTION_RE.search(query)
        or _SCREEN_PERCEPTION_FRAGMENT_RE.search(query)
        or (recent_screen_context and _SCREEN_CONTEXT_FRAGMENT_RE.search(query))
    ):
        return False
    return not _SCREEN_RESEARCH_CUE_RE.search(query)


def maybe_inject_visual_screenshot_call(
    tool_calls: List[Dict[str, Any]], queue_visual_screenshot: bool
) -> List[Dict[str, Any]]:
    """Append a synthetic desktop_screenshot call when queue_visual_screenshot is
    True and the model's own tool_calls don't already include one -- see the
    chat_stream call site for why this runs post-dispatch instead of pre-payload.
    """
    if not queue_visual_screenshot:
        return tool_calls
    if any(c.get("name") == "desktop_screenshot" for c in tool_calls):
        return tool_calls
    return tool_calls + [{"id": make_id(), "name": "desktop_screenshot", "arguments": {}}]


_ROUTER_CLASSIFIER_MAX_WORDS = 12


def is_router_classifier_candidate(text: str) -> bool:
    """Cheap pre-filter: only short, non-question phrasings are worth a classifier round-trip."""
    stripped = text.strip()
    if not stripped or stripped.endswith("?"):
        return False
    return len(stripped.split()) <= _ROUTER_CLASSIFIER_MAX_WORDS

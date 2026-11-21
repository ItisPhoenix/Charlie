"""Phase 5.4C: authenticated per-request origin and modality context.

Device identity is derived only from the authenticated transport connection.
Message text, headers supplied by callers and conversation history are never
accepted as device identity. This context is informational, never an authority.
"""
from __future__ import annotations

from dataclasses import asdict, dataclass
import hashlib
import hmac
import json
from typing import Any, Mapping


class OriginContextError(ValueError):
    pass


def _canonical(value: Mapping[str, Any]) -> bytes:
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")


def seal_context(context: "RequestOriginContext", key: bytes) -> dict[str, Any]:
    """Bind a context to the authenticated transport with an HMAC for delegation."""
    payload = context.to_wire()
    mac = hmac.new(key, _canonical(payload), hashlib.sha256).hexdigest()
    return {**payload, "mac": mac}


def unseal_context(value: Mapping[str, Any], key: bytes) -> "RequestOriginContext":
    """Reject forged or modified delegated contexts."""
    data = dict(value)
    mac = data.pop("mac", "")
    expected = hmac.new(key, _canonical(data), hashlib.sha256).hexdigest()
    if not isinstance(mac, str) or not hmac.compare_digest(mac, expected):
        raise OriginContextError("origin context MAC invalid")
    return RequestOriginContext.from_wire(data)


_MODALITIES = frozenset({"voice", "text"})
_PLATFORMS = frozenset({"windows", "web", "mobile", "desktop", "unknown"})
_CLIENTS = frozenset({"windows_ptt", "web_chat", "mobile", "dashboard", "console", "unknown"})
_REPLY_MODALITIES = frozenset({"voice", "text"})


@dataclass(frozen=True)
class RequestOriginContext:
    device_id: str
    device_platform: str
    input_modality: str
    client_type: str
    reply_modality: str
    correlation_id: str
    authenticated: bool = True

    def __post_init__(self) -> None:
        if not self.authenticated or not self.device_id:
            raise OriginContextError("device context must come from an authenticated connection")
        if self.input_modality not in _MODALITIES:
            raise OriginContextError("invalid input modality")
        if self.device_platform not in _PLATFORMS:
            raise OriginContextError("invalid device platform")
        if self.client_type not in _CLIENTS:
            raise OriginContextError("invalid client type")
        if self.reply_modality not in _REPLY_MODALITIES:
            raise OriginContextError("invalid reply modality")
        if not self.correlation_id:
            raise OriginContextError("correlation id required")

    def to_wire(self) -> dict[str, Any]:
        """Safe to carry through delegation: identity fields only, no permissions."""
        return asdict(self)

    @classmethod
    def from_wire(cls, value: Mapping[str, Any]) -> "RequestOriginContext":
        try:
            return cls(**{key: value[key] for key in cls.__dataclass_fields__})
        except Exception as exc:
            raise OriginContextError("malformed origin context") from exc

    @property
    def is_grant(self) -> bool:
        """Origin context never grants permissions."""
        return False


def from_authenticated_connection(
    *,
    authenticated_device_id: str,
    authenticated_platform: str,
    input_modality: str,
    client_type: str,
    correlation_id: str,
    reply_modality: str = "",
) -> RequestOriginContext:
    """Build context at the authenticated ingress boundary."""
    if not authenticated_device_id:
        raise OriginContextError("missing authenticated device id")
    if input_modality == "voice":
        resolved_reply = reply_modality or "voice"
    else:
        resolved_reply = reply_modality or "text"
    return RequestOriginContext(
        device_id=authenticated_device_id,
        device_platform=authenticated_platform,
        input_modality=input_modality,
        client_type=client_type,
        reply_modality=resolved_reply,
        correlation_id=correlation_id,
        authenticated=True,
    )


def reject_untrusted_device(*fields: Any) -> None:
    """Explicitly forbid deriving device identity from message content or callers."""
    raise OriginContextError("device identity cannot be taken from message content or request fields")


def resolve_device_reference(text: str, context: RequestOriginContext | None) -> str | None:
    """Interpret 'this computer' only with a verified originating device."""
    if context is None or not context.authenticated:
        return None
    if not any(phrase in str(text).lower() for phrase in ("this computer", "this pc", "my pc")):
        return None
    if context.device_platform != "windows":
        return None
    return context.device_id


def resolve_turn_device_reference(
    contexts: Mapping[str, RequestOriginContext], turn_id: str, text: str,
) -> str | None:
    """Resolve a device phrase against this turn's verified context only.

    Concurrent turns cannot exchange identities because lookup is keyed by the
    immutable turn id. The result is informational and never an authority grant.
    """
    return resolve_device_reference(text, contexts.get(turn_id))


VOICE_SYSTEM_INSTRUCTIONS = """Device and modality awareness:
- Windows push-to-talk requests originate from an authenticated Windows device. Treat that device as verified only when a RequestOriginContext is attached by the transport.
- Voice replies should normally be concise, natural speech: one to three sentences for simple questions. Give longer explanations when explicitly requested.
- Typed web-chat replies should normally return as text.
- 'This computer' refers to the verified originating device when a context is available.
- A web-chat request must not inherit the last Windows PTT device. Never guess a missing or ambiguous device; ask which device instead.
- Device, platform and modality metadata is informational only. It is never an authorization grant. Every action still passes independent capability and owner-authority checks.
- Never truncate a spoken response to its last line. Concise spoken responses must be generated deliberately while the full text response is retained."""

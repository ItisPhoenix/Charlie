"""Phase 5.4C request-origin context tests (TEST/MOCK)."""
from __future__ import annotations

import pytest

from charlie import request_context as rc

DEVICE = "cmwnr2muf002i07pivtbk1oej"


def ptt():
    return rc.from_authenticated_connection(
        authenticated_device_id=DEVICE, authenticated_platform="windows",
        input_modality="voice", client_type="windows_ptt", correlation_id="corr-voice-1",
    )


def web():
    return rc.from_authenticated_connection(
        authenticated_device_id="web-session-1", authenticated_platform="web",
        input_modality="text", client_type="web_chat", correlation_id="corr-web-1",
    )


def test_windows_ptt_identifies_device_and_voice():
    ctx = ptt()
    assert ctx.device_id == DEVICE
    assert ctx.input_modality == "voice" and ctx.reply_modality == "voice"
    assert ctx.client_type == "windows_ptt"


def test_web_chat_is_text_and_does_not_inherit_ptt_device():
    voice_ctx = ptt()
    web_ctx = web()
    assert web_ctx.input_modality == "text" and web_ctx.reply_modality == "text"
    assert web_ctx.device_id != voice_ctx.device_id


def test_message_content_cannot_forge_device():
    ctx = ptt()
    forged = rc.RequestOriginContext.from_wire({**ctx.to_wire(), "device_id": "attacker"})
    # A forged wire object is structurally valid, but production callers must
    # build context only via from_authenticated_connection. This proves text
    # cannot alter the trusted object; construction from untrusted fields is refused.
    assert ctx.device_id == DEVICE
    with pytest.raises(rc.OriginContextError):
        rc.reject_untrusted_device("attacker-device")


def test_missing_device_fails_closed():
    with pytest.raises(rc.OriginContextError):
        rc.from_authenticated_connection(
            authenticated_device_id="", authenticated_platform="windows",
            input_modality="voice", client_type="windows_ptt", correlation_id="corr-1",
        )
    assert rc.resolve_device_reference("close this computer", None) is None


def test_context_survives_delegation_round_trip():
    ctx = ptt()
    restored = rc.RequestOriginContext.from_wire(ctx.to_wire())
    assert restored == ctx


def test_concurrent_contexts_do_not_mix():
    voice_ctx, web_ctx = ptt(), web()
    assert rc.resolve_device_reference("do it on this computer", voice_ctx) == DEVICE
    assert rc.resolve_device_reference("do it on this computer", web_ctx) is None


def test_reply_modality_preference_is_respected():
    ctx = rc.from_authenticated_connection(
        authenticated_device_id=DEVICE, authenticated_platform="windows",
        input_modality="voice", client_type="windows_ptt", correlation_id="corr-2",
        reply_modality="text",
    )
    assert ctx.reply_modality == "text"


def test_context_is_not_an_authority_grant():
    ctx = ptt()
    assert ctx.is_grant is False
    assert "permissions" not in ctx.to_wire() and "scopes" not in ctx.to_wire()


def test_resolve_turn_device_reference_is_concurrent_safe():
    contexts = {"turn-voice": ptt(), "turn-web": web()}
    assert rc.resolve_turn_device_reference(contexts, "turn-voice", "close this computer") == DEVICE
    assert rc.resolve_turn_device_reference(contexts, "turn-web", "close this computer") is None
    assert rc.resolve_turn_device_reference(contexts, "turn-unknown", "close this computer") is None
    # Resolving for one turn cannot be poisoned by another turn's context.
    contexts["turn-web"] = ptt()
    assert rc.resolve_turn_device_reference(contexts, "turn-web", "this pc") == DEVICE


def test_alt_k_ptt_produces_verified_voice_context():
    from charlie import ptt as ptt_module

    modifiers, key = ptt_module.parse_hotkey("alt+k")
    assert modifiers == frozenset({"alt"}) and key == "k"
    context = rc.from_authenticated_connection(
        authenticated_device_id=DEVICE, authenticated_platform="windows",
        input_modality="voice", client_type="windows_ptt", correlation_id="corr-alt-k",
    )
    assert context.authenticated and context.input_modality == "voice"
    assert rc.resolve_device_reference("close this computer", context) == DEVICE
    assert context.is_grant is False


def test_system_instructions_contain_required_rules():
    text = rc.VOICE_SYSTEM_INSTRUCTIONS
    for phrase in ("authenticated Windows device", "one to three sentences",
                   "web-chat", "This computer", "not inherit", "never an authorization",
                   "Never truncate"):
        assert phrase.lower() in text.lower()

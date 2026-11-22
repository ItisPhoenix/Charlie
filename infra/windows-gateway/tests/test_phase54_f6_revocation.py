"""F6 authenticated revocation tests (TEST/MOCK).

Inbound Ubuntu->Windows directives use the WSS-only contract: no directive-level
Ed25519 signature is sent or verified. Device-originated reports and owner/device
attestations keep their Ed25519 verification. Isolated LOCALAPPDATA, in-memory
DPAPI emulation and a fake websocket. Real subprocesses verify durability. No
live consent, key, device or gateway is touched.
"""
from __future__ import annotations

import asyncio
import hashlib
import json
import os
import subprocess
import sys
import time
from pathlib import Path

import pytest

from charlie import consent_policy as cp
from charlie import device_gateway as dg
from charlie import owner_authority as oa
from charlie import revocation_tombstone as rt

DEVICE = "cmwnr2muf002i07pivtbk1oej"
OTHER_DEVICE = "cmwnjiash002907piry0k15dc"
OWNER = "user-owner-1"
SPACE = "space-1"
TOKEN = "pairing-token-A"
TXN = "activation-abcdef123"
PAIRING = hashlib.sha256(TOKEN.encode("utf-8")).hexdigest()
_GATEWAY_ROOT = str(Path(__file__).resolve().parent.parent)

class FakeWS:
    def __init__(self) -> None:
        self.sent: list[dict] = []

    async def send(self, text: str) -> None:
        self.sent.append(json.loads(text))


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    monkeypatch.setenv("NODE_ENV", "development")
    monkeypatch.delenv("CHARLIE_ENV", raising=False)
    charlie_dir = tmp_path / "Charlie"
    charlie_dir.mkdir(parents=True, exist_ok=True)
    (charlie_dir / "device.json").write_text(json.dumps({
        "deviceId": DEVICE, "token": TOKEN, "url": "https://example.invalid",
    }), encoding="utf-8")
    monkeypatch.setattr(cp, "consent_path", lambda: charlie_dir / "consent.json")
    monkeypatch.setattr(cp, "_dpapi", lambda data, *, protect: data)
    monkeypatch.setattr(oa, "_protect", lambda raw: raw)
    monkeypatch.setattr(oa, "_unprotect", lambda raw: raw)
    monkeypatch.setattr(oa, "_OWNER_REPLAY_GUARD", oa.ReplayGuard())
    monkeypatch.setattr(oa, "owner_keys_path", lambda: charlie_dir / "owner-authority-keys.json")
    monkeypatch.setattr(dg, "load_device_state", lambda: {
        "deviceId": DEVICE, "token": TOKEN, "url": "https://example.invalid",
    })
    return charlie_dir


def grant(**kwargs):
    return cp.grant_computer_control(
        owner=kwargs.pop("owner", OWNER), space_id=kwargs.pop("space", SPACE),
        activation_txn=kwargs.pop("txn", TXN), **kwargs,
    )


def directive(*, now=None, nonce=None, **overrides):
    """Build a flat WSS-only revocation directive: no signature or envelope."""
    current = int(now if now is not None else time.time())
    base = {
        "id": "rv-directive-abcdef123456", "authorityId": f"cc-{current}-abcdef12",
        "activationTxn": TXN, "userId": OWNER, "spaceId": SPACE,
        "deviceId": DEVICE, "pairingId": PAIRING,
        "scopes": sorted(cp._CC_OPERATIONS), "origin": "ubuntu",
        "nonce": nonce or oa.b64u(os.urandom(18)),
        "issuedAt": current, "expiresAt": current + 300,
    }
    base.update(overrides)
    return base


def dispatch(gateway, **overrides):
    return asyncio.run(gateway._dispatch("authorityRevocation", directive(**overrides)))


# --- durability across real processes ---------------------------------------

_WORKER = """
import json, os, sys
from charlie import revocation_tombstone as rt
mode, event_id = sys.argv[1], sys.argv[2]
event = {
    "eventId": event_id, "id": event_id, "authorityId": "cc-process-abcdef12",
    "activationTxn": "txn-process-abcdef", "userId": "user-owner-1",
    "spaceId": "space-1", "deviceId": "cmwnr2muf002i07pivtbk1oej",
    "pairingId": "pairing-fingerprint", "scopes": ["appClose"], "origin": "windows",
    "nonce": "nonce-process-abcdef1234", "issuedAt": 1000, "expiresAt": 1300,
    "privatePem": "MUST-NOT-PERSIST", "token": "MUST-NOT-PERSIST",
}
if mode == "write":
    print(json.dumps({"written": rt.write_local_revocation(event)}))
else:
    print(json.dumps({"pending": len(rt.list_pending()),
                      "revoked": rt.is_locally_revoked("cc-process-abcdef12", "txn-process-abcdef")}))
"""


def _run_worker(gateway_root, localappdata, mode, event_id):
    env = os.environ.copy()
    env["PYTHONPATH"] = gateway_root + os.pathsep + env.get("PYTHONPATH", "")
    env["LOCALAPPDATA"] = str(localappdata)
    proc = subprocess.run(
        [sys.executable, "-c", _WORKER, mode, event_id],
        cwd=gateway_root, env=env, capture_output=True, text=True, timeout=60,
    )
    assert proc.returncode == 0, proc.stderr
    return json.loads(proc.stdout.strip().splitlines()[-1])


def test_local_revocation_persists_across_processes(tmp_path):
    localappdata = tmp_path / "appdata"
    localappdata.mkdir()
    event_id = "rv-process-abcdef123456"
    assert _run_worker(_GATEWAY_ROOT, localappdata, "write", event_id)["written"] is True
    assert _run_worker(_GATEWAY_ROOT, localappdata, "write", event_id)["written"] is False
    observed = _run_worker(_GATEWAY_ROOT, localappdata, "read", event_id)
    assert observed == {"pending": 1, "revoked": True}
    stored = (localappdata / "Charlie" / "authority-revocations.jsonl").read_text(encoding="utf-8")
    assert "MUST-NOT-PERSIST" not in stored


# --- directive verification and idempotency ---------------------------------

def test_valid_directive_writes_tombstone_and_returns_ack(env):
    authority = grant()
    gateway = dg.DeviceGateway()
    ack = dispatch(gateway, authorityId=authority["authority_id"])
    assert ack == {"eventId": "rv-directive-abcdef123456",
                   "authorityId": authority["authority_id"], "deviceId": DEVICE}
    assert rt.is_locally_revoked(authority["authority_id"], TXN) is True
    assert rt.list_pending() == []  # inbound directive is acked on this channel


def test_ts_wire_directive_with_event_id_accepted(env):
    """The Ubuntu sender wires the event id as eventId, not id."""
    authority = grant()
    gateway = dg.DeviceGateway()
    request = directive(authorityId=authority["authority_id"])
    request["eventId"] = request.pop("id")
    assert "id" not in request
    ack = asyncio.run(gateway._dispatch("authorityRevocation", request))
    assert ack == {"eventId": request["eventId"], "authorityId": authority["authority_id"],
                   "deviceId": DEVICE}
    assert rt.is_locally_revoked(authority["authority_id"], TXN) is True


def test_duplicate_directive_idempotent(env):
    authority = grant()
    gateway = dg.DeviceGateway()
    opts = {"authorityId": authority["authority_id"],
            "nonce": "nonce-duplicate-abcdef1234"}
    first = dispatch(gateway, **opts)
    second = dispatch(gateway, **opts)
    assert first == second
    stored = rt.revocation_path().read_text(encoding="utf-8")
    assert len(stored.strip().splitlines()) == 1


@pytest.mark.parametrize("field,value", [
    ("deviceId", OTHER_DEVICE),
    ("userId", "user-attacker"),
    ("spaceId", "space-other"),
    ("authorityId", "cc-wrong-authority"),
    ("activationTxn", "txn-wrong"),
    ("pairingId", "0" * 64),
])
def test_mismatched_binding_rejected(env, field, value):
    authority = grant()
    gateway = dg.DeviceGateway()
    overrides = {"authorityId": authority["authority_id"], field: value}
    with pytest.raises(ValueError):
        dispatch(gateway, **overrides)
    assert cp.computer_control_attestation()["active"] is True
    assert rt.get_event("rv-directive-abcdef123456") is None


def test_no_ed25519_directive_signature_contract(env, monkeypatch):
    """The directive path must never claim or perform Ed25519 verification."""
    authority = grant()
    gateway = dg.DeviceGateway()
    calls = []

    def refuse(*args, **kwargs):
        calls.append((args, kwargs))
        raise AssertionError("directive path must not call verify_directive")

    monkeypatch.setattr(rt, "verify_directive", refuse)
    request = directive(authorityId=authority["authority_id"])
    assert "signature" not in request and "envelope" not in request
    ack = asyncio.run(gateway._dispatch("authorityRevocation", request))
    assert ack == {"eventId": request["id"], "authorityId": authority["authority_id"],
                   "deviceId": DEVICE}
    assert calls == []
    assert rt.is_locally_revoked(authority["authority_id"], TXN) is True


def test_directive_origin_must_be_ubuntu(env):
    authority = grant()
    gateway = dg.DeviceGateway()
    with pytest.raises(ValueError):
        dispatch(gateway, authorityId=authority["authority_id"], origin="windows")
    assert rt.is_locally_revoked(authority["authority_id"], TXN) is False


def test_expired_and_replayed_nonce_rejected(env):
    authority = grant()
    gateway = dg.DeviceGateway()
    expired = directive(authorityId=authority["authority_id"],
                        now=int(time.time()) - 600, expiresAt=int(time.time()) - 300)
    with pytest.raises(ValueError):
        asyncio.run(gateway._dispatch("authorityRevocation", expired))
    fresh = directive(authorityId=authority["authority_id"],
                      nonce="nonce-single-use-abcdef1234")
    assert asyncio.run(gateway._dispatch("authorityRevocation", fresh))["eventId"]
    # A different event id with an already-spent nonce must still be rejected.
    with pytest.raises(ValueError):
        dispatch(gateway, authorityId=authority["authority_id"],
                 id="rv-directive-replayed-1234", nonce="nonce-single-use-abcdef1234")


# --- acknowledgement and draining ------------------------------------------

def test_ack_marking_is_exact(env):
    grant()
    assert cp.revoke_computer_control() == 1
    pending = rt.list_pending()
    assert len(pending) == 1
    event = pending[0]
    gateway = dg.DeviceGateway()
    bad = {"type": "authority_revocation_report_ack", "eventId": event["eventId"],
           "authorityId": event["authorityId"], "deviceId": OTHER_DEVICE}
    asyncio.run(gateway._handle_message(None, json.dumps(bad)))
    assert len(rt.list_pending()) == 1
    good = {**bad, "deviceId": DEVICE}
    asyncio.run(gateway._handle_message(None, json.dumps(good)))
    assert rt.list_pending() == []
    assert rt.get_event(event["eventId"])["acknowledged"] is True


def test_unacknowledged_local_revocation_remains_pending(env):
    grant()
    assert cp.revoke_computer_control() == 1
    before = rt.list_pending()
    assert len(before) == 1
    # A disconnect before acknowledgement leaves the event pending and denied.
    ws = FakeWS()
    assert asyncio.run(dg.DeviceGateway()._drain_pending(ws)) == 1
    assert len(rt.list_pending()) == 1
    assert rt.is_locally_revoked(before[0]["authorityId"], before[0]["activationTxn"]) is True
    assert cp._computer_control_allows("appFocus", DEVICE) is False


def test_pending_drain_after_reconnect(env):
    grant()
    assert cp.revoke_computer_control() == 1
    signing = oa.load_device_signing_key(create=True)

    first = dg.DeviceGateway()
    ws1 = FakeWS()
    assert asyncio.run(first._drain_pending(ws1)) == 1
    report = ws1.sent[0]
    assert report["type"] == "authority_revocation_report"
    payload = json.loads(oa.unb64u(report["envelope"]).decode("utf-8"))
    assert payload["kid"] == signing["kid"]
    assert rt.verify_report_signature(payload, payload["signature"], signing["publicKey"]) is True

    # A fresh gateway (simulated restart) still has the unacknowledged event.
    restarted = dg.DeviceGateway()
    ws2 = FakeWS()
    assert asyncio.run(restarted._drain_pending(ws2)) == 1
    event = rt.list_pending()[0]
    asyncio.run(restarted._handle_message(None, json.dumps({
        "type": "authority_revocation_report_ack", "eventId": event["eventId"],
        "authorityId": event["authorityId"], "deviceId": DEVICE,
    })))
    ws3 = FakeWS()
    assert asyncio.run(dg.DeviceGateway()._drain_pending(ws3)) == 0
    assert ws3.sent == []


def test_drain_reports_are_signed_by_local_device_key(env):
    grant()
    cp.revoke_computer_control()
    gateway = dg.DeviceGateway()
    ws = FakeWS()
    asyncio.run(gateway._drain_pending(ws))
    report = ws.sent[0]
    payload = json.loads(oa.unb64u(report["envelope"]).decode("utf-8"))
    tampered = dict(payload, deviceId=OTHER_DEVICE)
    signing = oa.load_device_signing_key(create=True)
    assert rt.verify_report_signature(tampered, payload["signature"], signing["publicKey"]) is False


# --- fail-closed behaviour --------------------------------------------------

def test_captured_attestation_denied_after_local_tombstone(env):
    authority = grant()
    captured = cp.computer_control_attestation(challenge="nonce-captured-abcdef123")
    assert captured and captured["signature"]
    assert captured["authorityId"] == authority["authority_id"]
    assert cp.revoke_computer_control() == 1
    assert cp.computer_control_attestation() is None
    assert cp.computer_control_attestation(challenge="nonce-captured-abcdef123") is None
    assert cp._computer_control_allows("appFocus", DEVICE) is False


def test_protected_action_after_revocation_denied(env):
    grant()
    request = {"method": "appLaunch", "app": "Calculator", "_device_id": DEVICE}
    assert cp.decide(request)[0] is True
    gateway = dg.DeviceGateway()
    assert asyncio.run(gateway.consent.decide(request)).allowed is True
    assert cp.revoke_computer_control() == 1
    assert cp.decide(request)[0] is False
    assert asyncio.run(gateway.consent.decide(request)).allowed is False


def test_inbound_revocation_also_denies_protected_actions(env):
    authority = grant()
    dispatch(dg.DeviceGateway(), authorityId=authority["authority_id"])
    request = {"method": "appLaunch", "app": "Calculator", "_device_id": DEVICE}
    assert cp.decide(request)[0] is False
    assert cp.computer_control_attestation() is None

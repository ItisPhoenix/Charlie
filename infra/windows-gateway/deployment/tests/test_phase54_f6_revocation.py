"""F6 authenticated revocation tests (TEST/MOCK).

Inbound Ubuntu->Windows directives carry a mandatory Ed25519 envelope over the
complete identity-bound event. WSS authenticates the transport; the signature
is verified with a pinned Ubuntu public key in protected local trust state.
Device-originated reports and owner/device attestations keep their own Ed25519
verification. Isolated LOCALAPPDATA, in-memory DPAPI emulation and a fake
websocket. Real subprocesses verify durability. No live consent, key, device or
gateway is touched.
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
# Generated test key only. Never a production key or pinned outside this test.
SIGNING = oa.generate_signing_key()


def signed_envelope(event: dict) -> str:
    """Mirror the Ubuntu signDirective canonical payload and envelope shape."""
    payload = {field: event[field] for field in rt._DIRECTIVE_FIELDS if event.get(field) is not None}
    payload.update({"alg": rt._ALG, "kind": rt._KIND, "issuer": rt._ISSUER})
    signed = dict(payload)
    signed["signature"] = oa.sign_payload(payload, SIGNING["privatePem"])
    return oa.b64u(oa.canonical_json(signed).encode("utf-8"))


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
    rt.enroll_ubuntu_public_key(
        SIGNING["publicKey"], confirm_owner=True,
        confirm_fingerprint=hashlib.sha256(oa.unb64u(SIGNING["publicKey"])).hexdigest(),
    )
    return charlie_dir


def grant(**kwargs):
    return cp.grant_computer_control(
        owner=kwargs.pop("owner", OWNER), space_id=kwargs.pop("space", SPACE),
        activation_txn=kwargs.pop("txn", TXN), **kwargs,
    )


def directive(*, now=None, nonce=None, envelope=None, **overrides):
    """Build a signed revocation directive request with a full identity binding."""
    current = int(now if now is not None else time.time())
    event = {
        "id": "rv-directive-abcdef123456", "eventId": "rv-directive-abcdef123456",
        "authorityId": f"cc-{current}-abcdef12",
        "activationTxn": TXN, "userId": OWNER, "spaceId": SPACE,
        "deviceId": DEVICE, "pairingId": PAIRING,
        "scopes": sorted(cp._CC_OPERATIONS), "origin": "ubuntu",
        "nonce": nonce or oa.b64u(os.urandom(18)),
        "issuedAt": current, "expiresAt": current + 300,
    }
    event.update(overrides)
    if "id" in overrides and "eventId" not in overrides:
        event["eventId"] = event["id"]
    event.setdefault("eventId", event["id"])
    request = {field: event.get(field) for field in rt._DIRECTIVE_FIELDS
               if event.get(field) is not None}
    request["envelope"] = envelope if envelope is not None else signed_envelope(event)
    return request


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


def test_signed_directive_is_verified(env, monkeypatch):
    """The directive path must verify the envelope with the pinned public key."""
    authority = grant()
    gateway = dg.DeviceGateway()
    calls = []
    original = rt.verify_directive

    def record(*args, **kwargs):
        calls.append((args, kwargs))
        return original(*args, **kwargs)

    monkeypatch.setattr(rt, "verify_directive", record)
    request = directive(authorityId=authority["authority_id"])
    assert isinstance(request["envelope"], str) and len(request["envelope"]) >= 16
    ack = asyncio.run(gateway._dispatch("authorityRevocation", request))
    assert ack == {"eventId": request["id"], "authorityId": authority["authority_id"],
                   "deviceId": DEVICE}
    assert len(calls) == 1
    assert calls[0][0][1] == SIGNING["publicKey"]
    assert rt.is_locally_revoked(authority["authority_id"], TXN) is True


def test_missing_envelope_rejected(env):
    authority = grant()
    gateway = dg.DeviceGateway()
    request = directive(authorityId=authority["authority_id"])
    del request["envelope"]
    with pytest.raises(ValueError, match="envelope"):
        asyncio.run(gateway._dispatch("authorityRevocation", request))
    assert rt.get_event("rv-directive-abcdef123456") is None


def test_tampered_envelope_rejected(env):
    authority = grant()
    gateway = dg.DeviceGateway()
    request = directive(
        authorityId=authority["authority_id"],
        envelope=signed_envelope({"id": "rv-directive-abcdef123456",
                                  "eventId": "rv-directive-abcdef123456",
                                  "authorityId": f"cc-{int(time.time())}-abcdef12",
                                  "activationTxn": TXN, "userId": OWNER, "spaceId": SPACE,
                                  "deviceId": OTHER_DEVICE, "pairingId": PAIRING,
                                  "scopes": sorted(cp._CC_OPERATIONS), "origin": "ubuntu",
                                  "nonce": "nonce-tampered-abcdef1234",
                                  "issuedAt": int(time.time()), "expiresAt": int(time.time()) + 300}),
    )
    with pytest.raises(ValueError):
        asyncio.run(gateway._dispatch("authorityRevocation", request))
    assert rt.get_event("rv-directive-abcdef123456") is None


def test_wrong_public_key_rejected(env, monkeypatch):
    authority = grant()
    gateway = dg.DeviceGateway()
    monkeypatch.setattr(rt, "load_pinned_ubuntu_public_key",
                        lambda: oa.generate_signing_key()["publicKey"])
    with pytest.raises(ValueError):
        asyncio.run(gateway._dispatch("authorityRevocation",
                                      directive(authorityId=authority["authority_id"])))
    assert rt.get_event("rv-directive-abcdef123456") is None


def test_missing_public_key_pin_fails_closed(env, monkeypatch):
    authority = grant()
    gateway = dg.DeviceGateway()
    monkeypatch.setattr(rt, "load_pinned_ubuntu_public_key", lambda: "")
    with pytest.raises(ValueError, match="pinned"):
        asyncio.run(gateway._dispatch("authorityRevocation",
                                      directive(authorityId=authority["authority_id"])))
    assert rt.get_event("rv-directive-abcdef123456") is None


def test_modified_outer_event_id_rejected(env):
    authority = grant()
    gateway = dg.DeviceGateway()
    request = directive(authorityId=authority["authority_id"])
    request["eventId"] = "rv-directive-forged-999999"
    with pytest.raises(ValueError, match="identity"):
        asyncio.run(gateway._dispatch("authorityRevocation", request))
    assert rt.get_event("rv-directive-forged-999999") is None


def _unsigned_event(request, **overrides):
    return {key: value for key, value in request.items() if key != "envelope"} | overrides


def test_failed_atomic_write_never_spends_the_nonce(env, monkeypatch):
    """A crash before the tombstone write must leave the nonce replayable."""
    authority = grant()
    gateway = dg.DeviceGateway()
    request = directive(authorityId=authority["authority_id"],
                        nonce="nonce-crash-abcdef1234")
    event = _unsigned_event(request)
    real_rewrite = rt._rewrite

    def crash(*args, **kwargs):
        raise OSError("simulated crash before durable write")

    monkeypatch.setattr(rt, "_rewrite", crash)
    with pytest.raises(OSError):
        rt.apply_directive_event(event)
    assert rt.get_event(request["eventId"]) is None

    # Restart equivalent: restore durable write and redeliver the same nonce.
    monkeypatch.setattr(rt, "_rewrite", real_rewrite)
    assert rt.apply_directive_event(event) == "applied"
    assert rt.get_event(request["eventId"])["nonce"] == request["nonce"]
    assert rt.is_locally_revoked(authority["authority_id"], TXN) is True


def test_failed_write_does_not_ack_and_redelivery_succeeds(env, monkeypatch):
    authority = grant()
    gateway = dg.DeviceGateway()
    request = directive(authorityId=authority["authority_id"],
                        nonce="nonce-failwrite-abcdef12")
    real_rewrite = rt._rewrite

    def crash(*args, **kwargs):
        raise OSError("simulated failed atomic write")

    monkeypatch.setattr(rt, "_rewrite", crash)
    with pytest.raises(OSError):
        asyncio.run(gateway._dispatch("authorityRevocation", request))
    assert rt.get_event(request["eventId"]) is None

    monkeypatch.setattr(rt, "_rewrite", real_rewrite)
    ack = asyncio.run(gateway._dispatch("authorityRevocation", request))
    assert ack == {"eventId": request["eventId"],
                   "authorityId": authority["authority_id"], "deviceId": DEVICE}


def test_process_restart_and_redelivery(env):
    authority = grant()
    gateway = dg.DeviceGateway()
    request = directive(authorityId=authority["authority_id"],
                        nonce="nonce-restart-abcdef123")
    first = asyncio.run(gateway._dispatch("authorityRevocation", request))
    script = (
        "import json,os,sys; sys.path.insert(0, os.environ['GW']); "
        "from charlie import revocation_tombstone as rt; "
        "print(json.dumps(rt.get_event(sys.argv[1])))"
    )
    process_env = os.environ.copy()
    process_env["GW"] = _GATEWAY_ROOT
    proc = subprocess.run([sys.executable, "-c", script, request["eventId"]],
                          cwd=_GATEWAY_ROOT, env=process_env, capture_output=True,
                          text=True, timeout=60)
    assert proc.returncode == 0, proc.stderr
    restored = json.loads(proc.stdout.strip().splitlines()[-1])
    assert restored["nonce"] == request["nonce"]
    assert restored["acknowledged"] is True
    # A fresh gateway instance redelivers after the restart and gets the same ack.
    assert asyncio.run(dg.DeviceGateway()._dispatch("authorityRevocation", request)) == first
    assert len(rt.revocation_path().read_text(encoding="utf-8").strip().splitlines()) == 1


def test_duplicate_event_after_success_is_idempotent(env):
    authority = grant()
    gateway = dg.DeviceGateway()
    request = directive(authorityId=authority["authority_id"],
                        nonce="nonce-duplicate2-abcdef1")
    first = asyncio.run(gateway._dispatch("authorityRevocation", request))
    second = asyncio.run(gateway._dispatch("authorityRevocation", request))
    assert first == second
    stored = rt.revocation_path().read_text(encoding="utf-8")
    assert len(stored.strip().splitlines()) == 1
    assert rt.apply_directive_event(_unsigned_event(request)) == "duplicate"


def test_same_nonce_with_different_event_id_rejected(env):
    authority = grant()
    gateway = dg.DeviceGateway()
    original = directive(authorityId=authority["authority_id"],
                         nonce="nonce-shared-abcdef1234")
    assert asyncio.run(gateway._dispatch("authorityRevocation", original))
    replay = directive(authorityId=authority["authority_id"],
                       id="rv-directive-other-1234", nonce="nonce-shared-abcdef1234")
    with pytest.raises(ValueError, match="nonce replay"):
        asyncio.run(gateway._dispatch("authorityRevocation", replay))
    assert rt.get_event("rv-directive-other-1234") is None


# --- owner-authorized public-key provisioning -------------------------------

def enroll(key, **kwargs):
    """Owner-confirmed enrollment using the displayed SHA-256 fingerprint."""
    fingerprint = hashlib.sha256(oa.unb64u(key)).hexdigest()
    options = {"confirm_owner": True, "confirm_fingerprint": fingerprint}
    options.update(kwargs)
    return rt.enroll_ubuntu_public_key(key, **options)


def test_pinning_requires_confirmation_after_displayed_fingerprint(env, capsys):
    key = oa.generate_signing_key()
    with pytest.raises(ValueError, match="confirmation"):
        rt.enroll_ubuntu_public_key(key["publicKey"])
    with pytest.raises(ValueError, match="confirmation"):
        rt.enroll_ubuntu_public_key(key["publicKey"], confirm_owner=True)
    with pytest.raises(ValueError, match="does not match"):
        rt.enroll_ubuntu_public_key(key["publicKey"], confirm_owner=True,
                                    confirm_fingerprint="0" * 64)
    proposed = hashlib.sha256(oa.unb64u(key["publicKey"])).hexdigest()
    capsys.readouterr()
    assert rt.describe_ubuntu_public_key(key["publicKey"]) == proposed
    assert proposed in capsys.readouterr().out
    assert rt.load_pinned_ubuntu_public_key() == SIGNING["publicKey"]


def test_pinning_rejects_silent_replacement(env):
    key = oa.generate_signing_key()
    with pytest.raises(ValueError, match="replacement"):
        enroll(key["publicKey"])
    assert rt.load_pinned_ubuntu_public_key() == SIGNING["publicKey"]


def test_pinning_rotation_requires_previous_fingerprint(env):
    previous = hashlib.sha256(oa.unb64u(SIGNING["publicKey"])).hexdigest()
    key = oa.generate_signing_key()
    with pytest.raises(ValueError, match="previous fingerprint"):
        enroll(key["publicKey"], replace=True, replace_confirm=True,
               expected_previous_fingerprint="0" * 64)
    with pytest.raises(ValueError, match="replacement confirmation"):
        enroll(key["publicKey"], replace=True, replace_confirm=False,
               expected_previous_fingerprint=previous)
    fingerprint = enroll(key["publicKey"], replace=True, replace_confirm=True,
                         expected_previous_fingerprint=previous)
    assert fingerprint == hashlib.sha256(oa.unb64u(key["publicKey"])).hexdigest()
    assert fingerprint[:32] == hashlib.sha256(oa.unb64u(key["publicKey"])).hexdigest()[:32]
    assert rt.load_pinned_ubuntu_public_key() == key["publicKey"]


def test_pinning_rejects_non_ed25519_or_malformed_key(env):
    for key in ("A" * 64, "not-base64url"):
        with pytest.raises(ValueError):
            rt.enroll_ubuntu_public_key(key, confirm_owner=True,
                                        confirm_fingerprint="0" * 64)
    assert rt.load_pinned_ubuntu_public_key() == SIGNING["publicKey"]


def test_corrupt_existing_pin_is_never_overwritten(env):
    path = rt.ubuntu_public_key_path()
    original = path.read_bytes()
    path.write_text("not-json", encoding="utf-8")
    corrupted = path.read_bytes()
    key = oa.generate_signing_key()
    with pytest.raises(ValueError, match="recovery"):
        enroll(key["publicKey"], replace=True, replace_confirm=True,
               expected_previous_fingerprint="0" * 64)
    assert path.read_bytes() == corrupted
    assert rt.load_pinned_ubuntu_public_key() == ""
    path.write_bytes(original)


def test_unreadable_existing_pin_is_never_overwritten(env, monkeypatch):
    path = rt.ubuntu_public_key_path()
    original = path.read_bytes()

    def refuse(_raw):
        raise OSError("simulated DPAPI unprotect failure")

    monkeypatch.setattr(oa, "_unprotect", refuse)
    key = oa.generate_signing_key()
    with pytest.raises(ValueError, match="recovery"):
        enroll(key["publicKey"], replace=True, replace_confirm=True,
               expected_previous_fingerprint="0" * 64)
    assert path.read_bytes() == original
    assert rt.load_pinned_ubuntu_public_key() == ""


def test_invalid_existing_pin_is_never_overwritten(env):
    path = rt.ubuntu_public_key_path()
    record = {"publicKey": "A" * 64, "kid": "0" * 32, "fingerprint": "0" * 64}
    path.write_text(oa.canonical_json(record), encoding="utf-8")
    corrupted = path.read_bytes()
    key = oa.generate_signing_key()
    with pytest.raises(ValueError, match="recovery"):
        enroll(key["publicKey"], replace=True, replace_confirm=True,
               expected_previous_fingerprint="0" * 64)
    assert path.read_bytes() == corrupted
    assert rt.load_pinned_ubuntu_public_key() == ""


def test_mismatched_existing_pin_metadata_is_never_overwritten(env):
    path = rt.ubuntu_public_key_path()
    record = json.loads(path.read_text(encoding="utf-8"))
    record["fingerprint"] = "0" * 64
    path.write_text(oa.canonical_json(record), encoding="utf-8")
    corrupted = path.read_bytes()
    key = oa.generate_signing_key()
    with pytest.raises(ValueError, match="recovery"):
        enroll(key["publicKey"], replace=True, replace_confirm=True,
               expected_previous_fingerprint="0" * 64)
    assert path.read_bytes() == corrupted
    assert rt.load_pinned_ubuntu_public_key() == ""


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


# --- fail-closed journal reads and complete idempotency binding -------------

def test_missing_journal_permits_first_write(env):
    path = rt.revocation_path()
    assert not path.exists()
    assert rt._read_records(path) == ([], [])
    request = directive(authorityId="cc-missing-journal", nonce="nonce-missing-journal12")
    assert rt.apply_directive_event(_unsigned_event(request)) == "applied"
    assert path.exists()


def test_read_error_never_treats_existing_journal_as_empty(env, monkeypatch):
    path = rt.revocation_path()
    real_read_text = Path.read_text

    def refuse(self, *args, **kwargs):
        if self == path:
            raise OSError("simulated read error")
        return real_read_text(self, *args, **kwargs)

    monkeypatch.setattr(Path, "read_text", refuse)
    with pytest.raises(OSError):
        rt._read_records(path)
    request = directive(authorityId="cc-read-error", nonce="nonce-read-error-abcdef1")
    with pytest.raises(OSError):
        rt.apply_directive_event(_unsigned_event(request))
    assert not path.exists()


def test_invalid_utf8_journal_prevents_writing(env):
    path = rt.revocation_path()
    path.write_bytes(b"\xff\xfe\x00invalid")
    original = path.read_bytes()
    request = directive(authorityId="cc-bad-utf8", nonce="nonce-bad-utf8-abcdef1")
    with pytest.raises((UnicodeDecodeError, OSError)):
        rt.apply_directive_event(_unsigned_event(request))
    assert path.read_bytes() == original


def test_malformed_jsonl_prevents_directive_acceptance(env):
    path = rt.revocation_path()
    path.write_text('{"eventId": "rv-existing-abcdef12", "nonce": "nonce-existing-abcdef12"}\nNOT-JSON\n',
                    encoding="utf-8")
    original = path.read_bytes()
    request = directive(authorityId="cc-malformed-journal", nonce="nonce-malformed-journal1")
    with pytest.raises(ValueError, match="malformed"):
        rt.apply_directive_event(_unsigned_event(request))
    assert path.read_bytes() == original
    assert len(path.read_text(encoding="utf-8").strip().splitlines()) == 2


def test_valid_journal_supports_duplicate_detection_and_redelivery(env):
    authority = grant()
    request = directive(authorityId=authority["authority_id"],
                        nonce="nonce-valid-journal1234")
    event = _unsigned_event(request)
    assert rt.apply_directive_event(event) == "applied"
    assert rt.apply_directive_event({**event, "issuedAt": event["issuedAt"] + 300,
                                     "expiresAt": event["expiresAt"] + 300}) == "duplicate"
    gateway = dg.DeviceGateway()
    first = asyncio.run(gateway._dispatch("authorityRevocation", request))
    assert asyncio.run(gateway._dispatch("authorityRevocation", request)) == first
    assert len(rt.revocation_path().read_text(encoding="utf-8").strip().splitlines()) == 1


@pytest.mark.parametrize("field,value", [
    ("scopes", ["computer:control", "appClose"]),
    ("userId", "user-attacker"),
    ("pairingId", "0" * 64),
    ("activationTxn", "txn-wrong"),
])
def test_same_event_id_with_different_immutable_field_rejected(env, field, value):
    request = directive(authorityId="cc-immutable-binding", nonce="nonce-immutable-binding1")
    assert rt.apply_directive_event(_unsigned_event(request)) == "applied"
    with pytest.raises(ValueError, match="conflict"):
        rt.apply_directive_event(_unsigned_event(request, **{field: value}))
    assert len(rt.revocation_path().read_text(encoding="utf-8").strip().splitlines()) == 1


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


def test_corrupt_journal_cannot_restore_computer_control(env):
    authority = grant()
    assert cp.computer_control_attestation() is not None
    dispatch(dg.DeviceGateway(), authorityId=authority["authority_id"])
    assert cp.computer_control_attestation() is None
    path = rt.revocation_path()
    original = path.read_bytes()
    corrupted = original + b"\nBROKEN{\n"
    path.write_bytes(corrupted)

    # A malformed record must be treated as "revoked / integrity unknown".
    assert rt.is_locally_revoked(authority["authority_id"], TXN) is True
    assert cp.computer_control_attestation() is None
    assert cp.computer_control_attestation(challenge="nonce-corrupt-abcdef12") is None
    request = {"method": "appLaunch", "app": "Calculator", "_device_id": DEVICE}
    assert cp.decide(request)[0] is False
    assert cp._computer_control_allows("appFocus", DEVICE) is False
    # Existing bytes are preserved: no rewrite over an unreadable journal.
    with pytest.raises((ValueError, OSError)):
        rt.write_local_revocation({
            "eventId": "rv-corrupt-journal-1234", "authorityId": authority["authority_id"],
            "activationTxn": TXN, "userId": OWNER, "spaceId": SPACE, "deviceId": DEVICE,
            "pairingId": PAIRING, "scopes": ["computer:control"], "origin": "windows",
            "nonce": "nonce-corrupt-write-1234", "issuedAt": 1000, "expiresAt": 1300,
        })
    assert path.read_bytes() == corrupted


@pytest.mark.parametrize("corrupt", [b"\xff\xfe\x00bad", b"NOT-JSON\n"])
def test_unreadable_journal_lookup_denies(env, corrupt):
    authority = grant()
    assert cp.computer_control_attestation() is not None
    path = rt.revocation_path()
    path.write_bytes(corrupt)
    assert rt.is_locally_revoked(authority["authority_id"], TXN) is True
    assert cp.computer_control_attestation() is None
    assert path.read_bytes() == corrupt


def test_io_error_on_journal_lookup_denies(env, tmp_path, monkeypatch):
    authority = grant()
    assert cp.computer_control_attestation() is not None
    unreadable = tmp_path / "journal-is-a-directory"
    unreadable.mkdir()
    monkeypatch.setattr(rt, "revocation_path", lambda: unreadable)
    assert rt.is_locally_revoked(authority["authority_id"], TXN) is True
    assert cp.computer_control_attestation() is None

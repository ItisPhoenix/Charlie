"""Owner-mode computerControl consent tests (TEST/MOCK).

Isolated policy/pairing state with in-memory DPAPI emulation. No real consent
file, Gateway, device, pairing, application or process is touched.
"""
from __future__ import annotations

import json

import pytest

from charlie import consent_policy as cp
from charlie import owner_authority as oa

DEVICE = "cmwnr2muf002i07pivtbk1oej"
OTHER_DEVICE = "cmwnjiash002907piry0k15dc"
OWNER = "user-owner-1"
SPACE = "space-1"
TOKEN = "pairing-token-A"


@pytest.fixture
def owner_env(tmp_path, monkeypatch):
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    charlie_dir = tmp_path / "Charlie"
    charlie_dir.mkdir(parents=True, exist_ok=True)
    (charlie_dir / "device.json").write_text(
        json.dumps({"deviceId": DEVICE, "token": TOKEN, "url": "https://example.invalid"}),
        encoding="utf-8",
    )
    monkeypatch.setattr(cp, "consent_path", lambda: charlie_dir / "consent.json")
    monkeypatch.setattr(cp, "_dpapi", lambda data, *, protect: data)
    monkeypatch.setattr(oa, "owner_keys_path", lambda: charlie_dir / "owner-authority-keys.json")
    monkeypatch.setattr(oa, "_OWNER_REPLAY_GUARD", oa.ReplayGuard())
    monkeypatch.setenv("NODE_ENV", "development")
    session_key = oa.generate_signing_key()
    monkeypatch.setenv(
        "CHARLIE_OWNER_SESSION_PROOF",
        oa.create_owner_run_session_proof(
            owner=OWNER, space_id=SPACE, nonce="session-nonce-abcdef123456",
            private_pem=session_key["privatePem"], key_id=session_key["kid"],
        ),
    )
    monkeypatch.setenv("CHARLIE_OWNER_SESSION_PUBLIC_KEYS", json.dumps({
        session_key["kid"]: {"publicKey": session_key["publicKey"], "issuer": "ubuntu-owner-session"},
    }))
    audits: list[dict] = []
    monkeypatch.setattr(
        cp,
        "audit_decision",
        lambda req, allowed, reason: audits.append(
            {"method": req.get("method"), "allowed": allowed, "reason": reason}
        ),
    )
    return audits


def close_request(app="Calculator", device=DEVICE, **extra):
    req = {"method": "appClose", "app": app, "botId": "bot-1", "runId": "run-1"}
    if device is not None:
        req["_device_id"] = device
    req.update(extra)
    return req


def grant(owner=OWNER):
    return cp.grant_computer_control(owner=owner, granted_by="owner-test")


def test_attestation_is_owner_and_device_bound(owner_env):
    authority = grant()
    att = cp.computer_control_attestation()
    assert att and att["active"] is True
    assert att["owner"] == OWNER
    assert att["deviceId"] == DEVICE
    assert att["authorityId"] == authority["authority_id"]
    assert att["version"] == 1
    assert "appClose" in att["operations"]
    assert "token" not in json.dumps(att)


def test_authorized_close_has_no_repeat_prompt(owner_env):
    grant()
    for _ in range(3):
        allowed, reason = cp.decide(close_request())
        assert allowed
        assert reason == "owner computerControl standing authority"
    assert all(a["allowed"] for a in owner_env)


@pytest.mark.parametrize("app", ["Calculator", "Brave", "Notepad", "Some_App"])
def test_ordinary_applications_generally_allowed(owner_env, app):
    grant()
    assert cp.decide(close_request(app=app))[0]


def test_denied_when_no_authority(owner_env):
    allowed, reason = cp.decide(close_request())
    assert not allowed
    assert "no matching scoped" in reason


def test_wrong_device_denied(owner_env):
    grant()
    assert not cp.decide(close_request(device=OTHER_DEVICE))[0]
    assert not cp.decide(close_request(device=None))[0]


def test_revocation_independently_stops_execution(owner_env):
    grant()
    assert cp.decide(close_request())[0]
    assert cp.revoke_computer_control() == 1
    assert cp.computer_control_attestation() is None
    allowed, _ = cp.decide(close_request())
    assert not allowed
    assert any(not a["allowed"] for a in owner_env)


def test_targeted_revocation_only(owner_env, tmp_path):
    first = grant()
    assert cp.revoke_computer_control(authority_id="cc-not-this-one") == 0
    assert cp.computer_control_attestation()["authorityId"] == first["authority_id"]
    assert cp.revoke_computer_control(authority_id=first["authority_id"]) == 1


def test_grant_stores_activation_txn_atomically(owner_env):
    txn = "owner-activation-0001"
    authority = cp.grant_computer_control(owner=OWNER, activation_txn=txn)
    assert authority["activation_txn"] == txn
    # The stored authority contains the txn inside the same DPAPI-protected record.
    stored = cp.load_policy()["computer_control"]
    assert stored["activation_txn"] == txn
    assert stored["authority_id"] == authority["authority_id"]


def test_crash_after_grant_persisted_before_result_recoverable_by_txn(owner_env):
    # Reproduces a crash immediately after grant persistence but before the
    # authority_id result was read. Only the durable txn is known to recovery.
    txn = "owner-crash-before-result"
    cp.grant_computer_control(owner=OWNER, activation_txn=txn)
    assert cp.decide(close_request())[0]
    assert cp.revoke_computer_control(activation_txn=txn) == 1
    assert cp.computer_control_attestation() is None
    assert not cp.decide(close_request())[0]


def test_txn_revocation_is_exact_and_preserves_unrelated_consent(owner_env):
    txn = "owner-keep-0002"
    cp.grant_computer_control(owner=OWNER, activation_txn=txn)
    scoped = cp.grant_app_close(device_id=DEVICE, app="Calculator", minutes=30,
                                granted_by="owner-test", activation_txn="other-appclose-txn")
    cp.set_standing(["apps", "files", "screen", "shell"])
    # A wrong txn must not revoke the authority.
    assert cp.revoke_computer_control(activation_txn="wrong-txn") == 0
    assert cp.computer_control_attestation()["active"] is True
    # The exact txn revokes only computerControl.
    assert cp.revoke_computer_control(activation_txn=txn) == 1
    assert cp.computer_control_attestation() is None
    # Unrelated app-close grant and standing scopes survive untouched.
    allowed, reason = cp.decide(close_request())
    assert allowed and reason == "scoped appClose grant"
    assert cp.load_policy()["scopes"] == ["apps", "files", "screen", "shell"]
    assert any(g["grant_id"] == scoped["grant_id"] and g["active"]
               for g in cp.load_policy()["restrictions"]["appClose"])


def test_invalid_activation_txn_rejected(owner_env):
    with pytest.raises(ValueError):
        cp.grant_computer_control(owner=OWNER, activation_txn="bad*txn")
    with pytest.raises(ValueError):
        cp.revoke_computer_control(activation_txn="x" * 200)


def test_cli_txn_round_trip(owner_env):
    import contextlib
    import io

    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        cp.main(["grant-computer-control", "--owner", OWNER, "--space", SPACE,
                 "--granted-by", "owner-test", "--activation-txn", "cli-txn-0001",
                 "--confirm-explicit-owner-grant", "--allow-unverified-owner"])
    grant = json.loads(out.getvalue().strip().splitlines()[-1])
    assert grant["activation_txn"] == "cli-txn-0001"
    assert cp.decide(close_request())[0]
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        cp.main(["revoke-computer-control", "--activation-txn", "cli-txn-0001"])
    assert json.loads(out.getvalue().strip())["revoked"] == 1
    assert cp.computer_control_attestation() is None


def test_repairing_invalidates_authority(owner_env, tmp_path, monkeypatch):
    grant()
    assert cp.decide(close_request())[0]
    device_file = tmp_path / "Charlie" / "device.json"
    data = json.loads(device_file.read_text(encoding="utf-8"))
    data["token"] = "new-pairing-token-B"
    device_file.write_text(json.dumps(data), encoding="utf-8")
    assert cp.computer_control_attestation() is None
    assert not cp.decide(close_request())[0]


def test_force_fields_refused_even_with_authority(owner_env):
    grant()
    for field in ("force", "force_kill", "dismissUnsaved", "terminate"):
        allowed, reason = cp.decide(close_request(**{field: True}))
        assert not allowed
        assert "forced" in reason.lower()


def test_temporary_scoped_grant_still_works(owner_env):
    temporary = cp.grant_app_close(device_id=DEVICE, app="Calculator", minutes=30)
    allowed, reason = cp.decide(close_request())
    assert allowed
    assert reason == "scoped appClose grant"
    assert temporary["grant_id"]


def test_other_scopes_are_not_granted_by_computer_control(owner_env):
    grant()
    cp.set_standing(["apps"])
    assert not cp.decide({"method": "execute", "command": {"argv": ["whoami"]},
                          "_device_id": DEVICE})[0]
    assert not cp.decide({"method": "writeFile", "file": {"path": "x", "content": "y"},
                          "_device_id": DEVICE})[0]
    assert not cp.decide({"method": "browserAct", "_device_id": DEVICE})[0]


def test_other_app_methods_allowed_without_apps_scope(owner_env):
    grant()
    for method in ("appLaunch", "appFocus", "windowList", "windowManage",
                   "appDiscover", "appVerify"):
        assert cp.decide({"method": method, "app": "Calculator", "_device_id": DEVICE})[0]


def test_destructive_methods_always_denied(owner_env):
    grant()
    for method in ("stop", "destroy", "exportWorkspace"):
        assert not cp.decide({"method": method, "_device_id": DEVICE})[0]


def test_malformed_policy_fails_closed(owner_env):
    grant()
    (cp.consent_path()).write_text("{not json", encoding="utf-8")
    assert cp.computer_control_attestation() is None
    assert not cp.decide(close_request())[0]


def test_cli_requires_explicit_owner_confirmation(owner_env):
    with pytest.raises(SystemExit):
        cp.main(["grant-computer-control", "--owner", OWNER])


def test_gateway_attestation_ignores_request_identity(owner_env, monkeypatch):
    import asyncio

    from charlie import device_gateway as dg

    grant()
    monkeypatch.setattr(
        dg, "load_device_state",
        lambda: {"deviceId": DEVICE, "token": TOKEN, "url": "https://example.invalid"},
    )
    gateway = dg.DeviceGateway()
    result = asyncio.run(gateway._dispatch("computerControlAuthority", {
        "owner": "attacker", "deviceId": OTHER_DEVICE, "app": "Anything",
    }))
    assert result["active"] is True
    assert result["owner"] == OWNER
    assert result["deviceId"] == DEVICE
    assert "attacker" not in json.dumps(result)


def test_gateway_classifies_attestation_as_readonly():
    from charlie.device_gateway import READONLY_METHODS, SENSITIVE_METHODS

    assert "computerControlAuthority" in READONLY_METHODS
    assert "computerControlAuthority" not in SENSITIVE_METHODS

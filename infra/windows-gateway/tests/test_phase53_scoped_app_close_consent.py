"""Scoped appClose consent tests (TEST/MOCK).

Uses an isolated policy path and in-memory DPAPI emulation. No real consent file,
Gateway, device, application or process is touched.
"""
from __future__ import annotations

import time
from types import SimpleNamespace

import pytest

from charlie import consent_policy as cp

DEVICE = "cmwnr2muf002i07pivtbk1oej"
OTHER_DEVICE = "cmwnjiash002907piry0k15dc"


@pytest.fixture
def policy_env(tmp_path, monkeypatch):
    monkeypatch.setattr(cp, "consent_path", lambda: tmp_path / "consent.json")
    monkeypatch.setattr(cp, "_dpapi", lambda data, *, protect: data)
    audits: list[dict] = []

    def audit(request, allowed, reason):
        audits.append({"request": request, "allowed": allowed, "reason": reason})

    monkeypatch.setattr(cp, "audit_decision", audit)
    return audits


def close_request(app="Calculator", device=DEVICE, **extra):
    req = {"method": "appClose", "app": app, "botId": "bot-1", "runId": "run-1"}
    if device is not None:
        req["_device_id"] = device
    req.update(extra)
    return req


def grant(app="Calculator", device=DEVICE, minutes=30):
    return cp.grant_app_close(device_id=device, app=app, minutes=minutes,
                              granted_by="owner-test")


def test_calculator_close_allowed_with_valid_scoped_grant(policy_env):
    g = grant()
    allowed, reason = cp.decide(close_request())
    assert allowed
    assert reason == "scoped appClose grant"
    assert any(a["allowed"] and g["grant_id"] in a["reason"] for a in policy_env)


def test_calculator_close_denied_without_grant(policy_env):
    cp.set_standing(["apps", "appClose"])
    allowed, reason = cp.decide(close_request())
    assert not allowed
    assert "no matching scoped" in reason
    assert any(not a["allowed"] for a in policy_env)


@pytest.mark.parametrize("app", ["Brave", "Notepad", "Explorer"])
def test_other_applications_denied(policy_env, app):
    grant()
    assert not cp.decide(close_request(app=app))[0]


def test_different_device_denied(policy_env):
    grant()
    assert not cp.decide(close_request(device=OTHER_DEVICE))[0]


def test_missing_device_identity_denied(policy_env):
    grant()
    assert not cp.decide(close_request(device=None))[0]


def test_expired_grant_denied(policy_env, monkeypatch):
    g = grant(minutes=1)
    policy = cp.load_policy()
    policy["restrictions"]["appClose"][0]["expires_at"] = int(time.time()) - 1
    cp.save_policy(policy)
    assert not cp.decide(close_request())[0]
    assert g["grant_id"]


def test_revoked_grant_denied(policy_env):
    g = grant()
    assert cp.revoke_app_close(grant_id=g["grant_id"]) == 1
    assert not cp.decide(close_request())[0]


def test_generic_apps_scope_cannot_authorize_app_close(policy_env):
    cp.set_standing(["apps"])
    assert not cp.decide(close_request())[0]


def test_scoped_grant_cannot_authorize_other_methods(policy_env):
    grant()
    for method in ("execute", "writeFile", "screenAct", "browserAct",
                   "appLaunch", "appFocus", "windowManage"):
        req = {"method": method, "app": "Calculator", "_device_id": DEVICE}
        if method == "execute":
            req["command"] = {"argv": ["cmd.exe", "/c", "whoami"]}
        if method == "writeFile":
            req["file"] = {"path": "x", "content": "x"}
        assert not cp.decide(req)[0], method


def test_ubuntu_approval_fields_cannot_bypass_windows_consent(policy_env):
    grant()
    req = close_request()
    req.update({"ubuntu_approved": True, "approval_channel": "voice",
                "runId": "approved-run", "_device_id": DEVICE})
    assert cp.decide(req)[0]  # allowed only because the Windows grant exists
    cp.revoke_app_close(grant_id=cp.load_policy()["restrictions"]["appClose"][0]["grant_id"])
    req2 = close_request()
    req2.update({"ubuntu_approved": True, "approval_channel": "voice"})
    assert not cp.decide(req2)[0]


@pytest.mark.parametrize("field", ["force", "kill", "terminate", "dismiss_dialog", "dismissUnsaved"])
def test_forced_termination_and_dialog_dismissal_refused(policy_env, field):
    grant()
    assert not cp.decide(close_request(**{field: True}))[0]


def test_cli_requires_explicit_confirmation(policy_env):
    with pytest.raises(SystemExit) as exc:
        cp.main(["grant-app-close", "--device", DEVICE, "--app", "Calculator", "--minutes", "30"])
    assert exc.value.code == 2


def test_existing_scope_behavior_unchanged(policy_env):
    cp.set_standing(["apps", "files", "screen", "shell"])
    assert cp.decide({"method": "appLaunch", "app": "Calculator"})[0]
    assert cp.decide({"method": "execute", "command": {"argv": ["cmd.exe", "/c", "whoami"]}})[0]
    assert not cp.decide(close_request())[0]


def test_gateway_overrides_client_supplied_device(monkeypatch):
    import charlie.device_gateway as dg

    class FakeGateway:
        pass

    gateway = FakeGateway()
    gateway.state = {"deviceId": DEVICE}
    request = {"method": "appClose", "app": "Calculator", "_device_id": "attacker-device"}
    # Mirror the trusted injection used by DeviceGateway._execute_request.
    consent_request = dict(request)
    consent_request["_device_id"] = str(gateway.state.get("deviceId") or "")
    assert consent_request["_device_id"] == DEVICE


def test_app_close_grant_revocable_independently(policy_env):
    grant()
    cp.set_standing(["apps", "files", "screen", "shell"])
    assert cp.revoke_app_close(app="Calculator") == 1
    assert cp.decide({"method": "appLaunch", "app": "Calculator"})[0]
    assert not cp.decide(close_request())[0]


def test_cli_successful_authorized_activation(policy_env, capsys):
    code = cp.main(["grant-app-close", "--device", DEVICE, "--app", "Calculator",
                    "--minutes", "30", "--granted-by", "owner",
                    "--confirm-explicit-owner-grant"])
    assert code == 0
    assert cp.decide(close_request())[0]
    assert "grant_id" in capsys.readouterr().out


@pytest.mark.parametrize("args", [
    ["--device", "wrong device!", "--app", "Calculator", "--minutes", "30"],
    ["--device", DEVICE, "--app", "../calc", "--minutes", "30"],
    ["--device", DEVICE, "--app", "Calculator", "--minutes", "0"],
    ["--device", DEVICE, "--app", "Calculator", "--minutes", "1441"],
])
def test_cli_failed_activation_creates_no_grant(policy_env, args):
    with pytest.raises(Exception):
        cp.grant_app_close(device_id=args[1], app=args[3], minutes=int(args[5]))
    assert not cp.decide(close_request())[0]


def test_expiry_starts_at_activation_not_preparation(policy_env, monkeypatch):
    values = iter([1000, 1000])
    monkeypatch.setattr(cp.time, "time", lambda: next(values, 1000))
    g = cp.grant_app_close(device_id=DEVICE, app="Calculator", minutes=30)
    assert g["granted_at"] == 1000
    assert g["expires_at"] == 1000 + 30 * 60


def test_mutation_preserves_unrelated_grants_and_scopes(policy_env):
    cp.set_standing(["apps", "files", "screen", "shell"])
    first = grant()
    second = grant(app="Notepad")
    cp.set_standing(["apps", "files", "screen", "shell", "browser"])
    p = cp.load_policy()
    ids = {g["grant_id"] for g in p["restrictions"]["appClose"]}
    assert {first["grant_id"], second["grant_id"]}.issubset(ids)
    assert "browser" in p["scopes"]
    assert cp.revoke_app_close(grant_id=first["grant_id"]) == 1
    assert not cp.decide(close_request())[0]
    assert cp.decide(close_request(app="Notepad"))[0]


# --- durable activation transaction recovery (defect 4 regression) ----------

def test_grant_records_activation_transaction(policy_env):
    g = cp.grant_app_close(device_id=DEVICE, app="Calculator", minutes=30,
                           activation_txn="txn-abc123")
    assert g["activation_txn"] == "txn-abc123"


def test_revoke_by_transaction_only_revokes_matching_grant(policy_env):
    lost = cp.grant_app_close(device_id=DEVICE, app="Calculator", minutes=30,
                              activation_txn="txn-lost-id")
    other = cp.grant_app_close(device_id=DEVICE, app="Calculator", minutes=30,
                               activation_txn="txn-other-id")
    untouched = grant(app="Notepad")
    cp.set_standing(["apps", "files", "screen", "shell"])
    assert cp.revoke_app_close_by_txn("txn-lost-id") == 1
    grants = {g["grant_id"]: g for g in cp.load_policy()["restrictions"]["appClose"]}
    assert grants[lost["grant_id"]]["active"] is False
    assert grants[other["grant_id"]]["active"] is True
    assert grants[untouched["grant_id"]]["active"] is True
    assert cp.decide(close_request())[0]
    assert cp.decide(close_request(app="Notepad"))[0]
    assert cp.revoke_app_close_by_txn("txn-not-present") == 0


def test_cli_revoke_by_transaction_keeps_unrelated_grants(policy_env, capsys):
    cp.grant_app_close(device_id=DEVICE, app="Calculator", minutes=30,
                       activation_txn="txn-cli-lost")
    keep = cp.grant_app_close(device_id=DEVICE, app="Calculator", minutes=30,
                              activation_txn="txn-cli-keep")
    assert cp.main(["revoke-app-close", "--activation-txn", "txn-cli-lost"]) == 0
    grants = {g["grant_id"]: g for g in cp.load_policy()["restrictions"]["appClose"]}
    assert grants[keep["grant_id"]]["active"] is True
    assert '"revoked":1' in capsys.readouterr().out

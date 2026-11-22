"""Owner Mode computerControl expiry tests (TEST/MOCK).

Isolated policy/pairing state; no live consent file, Gateway or signing key.
"""
from __future__ import annotations

import hashlib
import json

import pytest

from charlie import consent_policy as cp

DEVICE = "cmwnr2muf002i07pivtbk1oej"
OWNER = "user-owner-1"
TOKEN = "pairing-token-A"
NOW = 1500


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    charlie_dir = tmp_path / "Charlie"
    charlie_dir.mkdir(parents=True, exist_ok=True)
    (charlie_dir / "device.json").write_text(
        json.dumps({"deviceId": DEVICE, "token": TOKEN}), encoding="utf-8")
    monkeypatch.setattr(cp, "consent_path", lambda: charlie_dir / "consent.json")
    monkeypatch.setattr(cp, "_dpapi", lambda data, *, protect: data)
    monkeypatch.setattr(cp.time, "time", lambda: NOW)
    return charlie_dir


def authority(expiry=2000, **overrides):
    record = {
        "active": True,
        "version": 1,
        "owner": OWNER,
        "device_id": DEVICE,
        "pairing_fingerprint": hashlib.sha256(TOKEN.encode("utf-8")).hexdigest(),
        "granted_by": "owner",
        "granted_at": 1000,
        "operations": sorted(cp._CC_OPERATIONS),
        "expires_at": expiry,
        "revoked": False,
        "activation_txn": "txn-abcdef123",
        "space_id": "space-1",
    }
    record.update(overrides)
    return record


def store(record, *, mode=cp.MODE_DENY, scopes=None):
    cp.save_policy({
        "mode": mode, "granted_by": "owner", "granted_at": 1000,
        "scopes": scopes or [], "version": 1,
        "restrictions": {"appClose": []}, "computer_control": record,
    })


def request(method="appClose", **extra):
    value = {"method": method, "app": "Calculator", "botId": "bot-1",
             "runId": "run-1", "_device_id": DEVICE}
    value.update(extra)
    return value


def test_expired_authority_fails_closed_everywhere(env):
    store(authority(expiry=NOW - 1))
    device_id, _ = cp._device_auth()
    assert cp._pairing_valid(cp.load_policy()["computer_control"], device_id) is False
    assert cp._computer_control_allows("appClose", device_id) is False
    assert cp.decide(request())[0] is False
    assert cp.computer_control_attestation() is None


@pytest.mark.parametrize("expiry", [None, 0, -1, "not-a-timestamp", float("nan"), [], {}])
def test_missing_zero_and_invalid_expiry_fail_closed(env, expiry):
    record = authority()
    if expiry is None:
        record.pop("expires_at")
    else:
        record["expires_at"] = expiry
    store(record)
    device_id, _ = cp._device_auth()
    assert cp._pairing_valid(record, device_id) is False
    assert cp._computer_control_allows("appClose", device_id) is False
    assert cp.decide(request())[0] is False
    assert cp.computer_control_attestation() is None


@pytest.mark.parametrize("expiry,allowed", [(NOW - 1, False), (NOW, False), (NOW + 1, True)])
def test_expiry_boundary_is_strictly_future(env, expiry, allowed):
    store(authority(expiry=expiry))
    device_id, _ = cp._device_auth()
    record = cp.load_policy()["computer_control"]
    assert cp._pairing_valid(record, device_id) is allowed
    assert cp._computer_control_allows("appLaunch", device_id) is allowed
    assert cp.decide(request("appLaunch"))[0] is allowed
    assert (cp.computer_control_attestation() is not None) is allowed
    assert record["expires_at"] == expiry


def test_future_expiry_allows_owner_mode(env):
    store(authority(expiry=NOW + 3600))
    device_id, _ = cp._device_auth()
    assert cp._pairing_valid(cp.load_policy()["computer_control"], device_id) is True
    allowed, reason = cp.decide(request())
    assert allowed and reason == "owner computerControl standing authority"


def test_legacy_standing_consent_survives_owner_mode_expiry(env):
    store(authority(expiry=NOW - 1), mode=cp.MODE_STANDING, scopes=["apps", "files"])
    for method in ("appLaunch", "readFile"):
        allowed, reason = cp.decide(request(method))
        assert allowed and "standing consent" in reason


def test_new_grants_get_bounded_future_expiry(env):
    granted = cp.grant_computer_control(owner=OWNER, require_owner_authorization=False)
    assert granted["expires_at"] == NOW + cp._CC_DEFAULT_TTL_SECONDS
    assert granted["expires_at"] > NOW
    assert cp._computer_control_allows("appClose", DEVICE) is True


def test_zero_expiry_request_uses_bounded_default(env):
    granted = cp.grant_computer_control(
        owner=OWNER, expires_at=0, require_owner_authorization=False)
    assert granted["expires_at"] == NOW + cp._CC_DEFAULT_TTL_SECONDS
    assert cp.decide(request())[0] is True

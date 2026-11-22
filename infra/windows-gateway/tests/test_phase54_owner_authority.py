"""Phase 5.4 cryptographic owner-authority tests (TEST/MOCK).

Isolated LOCALAPPDATA, in-memory DPAPI emulation and generated Ed25519 keys.
No production consent, signing key, device or Gateway is touched.
"""
from __future__ import annotations

import json
import time

import pytest

from charlie import consent_policy as cp
from charlie import device_gateway as dg
from charlie import owner_authority as oa

DEVICE = "cmwnr2muf002i07pivtbk1oej"
OTHER_DEVICE = "cmwnjiash002907piry0k15dc"
OWNER = "user-owner-1"
SPACE = "space-1"


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    charlie_dir = tmp_path / "Charlie"
    charlie_dir.mkdir(parents=True, exist_ok=True)
    (charlie_dir / "device.json").write_text(json.dumps({
        "deviceId": DEVICE, "token": "pairing-token-A", "url": "https://example.invalid",
    }), encoding="utf-8")
    monkeypatch.setattr(cp, "consent_path", lambda: charlie_dir / "consent.json")
    monkeypatch.setattr(cp, "_dpapi", lambda data, *, protect: data)
    monkeypatch.setattr(oa, "_protect", lambda raw: raw)
    monkeypatch.setattr(oa, "_unprotect", lambda raw: raw)
    monkeypatch.setattr(oa, "_OWNER_REPLAY_GUARD", oa.ReplayGuard())
    return charlie_dir


def owner_key():
    return oa.generate_signing_key()


def proof_for(key, *, owner=OWNER, space=SPACE, device=DEVICE,
              scopes=("computer_control",), challenge="challenge-abcdef123456",
              correlation="corr-abcdef123456", ttl=300):
    return oa.create_owner_activation_authorization(
        owner=owner, space_id=space, device_id=device, scopes=scopes,
        challenge=challenge, correlation_id=correlation, ttl_seconds=ttl,
        private_pem=key["privatePem"], key_id=key["kid"],
    )


def trusted(key):
    return {key["kid"]: key["publicKey"]}


def grant_with_proof(key, **kwargs):
    challenge = kwargs.pop("challenge", "challenge-abcdef123456")
    return cp.grant_computer_control(
        owner=kwargs.pop("owner", OWNER), space_id=SPACE, challenge=challenge,
        owner_authorization=proof_for(key, challenge=challenge, **kwargs),
        owner_public_keys=trusted(key), require_owner_authorization=True,
        activation_txn=kwargs.pop("txn", "txn-abcdef123"),
    )


def test_signed_attestation_valid_and_tamper_detected(env):
    key = oa.load_device_signing_key(create=True)
    grant_with_proof(key)
    signed = cp.computer_control_attestation(challenge="nonce-abcdef123456")
    assert signed["alg"] == "Ed25519" and signed["signature"]
    assert signed["nonce"] == "nonce-abcdef123456"
    assert signed["operations"] and set(signed["operations"]).issubset(set(cp._CC_OPERATIONS))
    signed_fields = ("alg", "kind", "active", "version", "owner", "deviceId", "spaceId",
                     "pairingFingerprint", "authorityId", "activationTxn", "operations",
                     "grantedAt", "issuedAt", "expiresAt", "nonce")
    payload = {k: signed[k] for k in signed_fields}
    assert oa.verify_signature(payload, signed["signature"], key["publicKey"])
    tampered = dict(payload, owner="attacker")
    assert not oa.verify_signature(tampered, signed["signature"], key["publicKey"])


def test_legacy_attestation_has_no_signature(env):
    key = oa.load_device_signing_key(create=True)
    grant_with_proof(key)
    legacy = cp.computer_control_attestation()
    assert legacy["active"] is True and "signature" not in legacy


def test_attestation_binds_device_and_pairing(env):
    key = oa.load_device_signing_key(create=True)
    grant_with_proof(key)
    signed = cp.computer_control_attestation(challenge="nonce-abcdef123456")
    assert signed["deviceId"] == DEVICE
    assert len(signed["pairingFingerprint"]) == 64
    assert signed["activationTxn"] == "txn-abcdef123"


def test_owner_proof_valid(env):
    key = owner_key()
    ok, reason = oa.verify_owner_activation_authorization(
        proof_for(key), public_keys=trusted(key), authenticated_owner=OWNER,
        authenticated_space_id=SPACE, authenticated_device_id=DEVICE,
        expected_scopes={"computer_control"}, challenge="challenge-abcdef123456",
    )
    assert ok and reason == "verified"


@pytest.mark.parametrize("mutate", [
    lambda p: p.update(owner="attacker"),
    lambda p: p.update(spaceId="space-other"),
    lambda p: p.update(deviceId=OTHER_DEVICE),
    lambda p: p.update(scopes=["computer_control", "agent_delegation"]),
    lambda p: p.update(challenge="another-challenge-1234"),
])
def test_owner_proof_wrong_binding_rejected(env, mutate):
    key = owner_key()
    payload = proof_for(key)
    mutate(payload)
    ok, reason = oa.verify_owner_activation_authorization(
        payload, public_keys=trusted(key), authenticated_owner=OWNER,
        authenticated_space_id=SPACE, authenticated_device_id=DEVICE,
        expected_scopes={"computer_control"}, challenge="challenge-abcdef123456",
    )
    assert not ok


def test_owner_proof_bad_signature_rejected(env):
    key = owner_key()
    payload = proof_for(key)
    payload["signature"] = "AQ"
    ok, _ = oa.verify_owner_activation_authorization(
        payload, public_keys=trusted(key), authenticated_owner=OWNER,
        authenticated_space_id=SPACE, authenticated_device_id=DEVICE,
        expected_scopes={"computer_control"}, challenge="challenge-abcdef123456",
    )
    assert not ok


def test_owner_proof_expired_and_replay_rejected(env):
    key = owner_key()
    now = int(time.time())
    payload = proof_for(key, ttl=-1)
    guard = oa.ReplayGuard()
    ok, reason = oa.verify_owner_activation_authorization(
        payload, public_keys=trusted(key), authenticated_owner=OWNER,
        authenticated_space_id=SPACE, authenticated_device_id=DEVICE,
        expected_scopes={"computer_control"}, challenge="challenge-abcdef123456",
        now=now, guard=guard,
    )
    assert not ok and "expired" in reason
    payload = proof_for(key, ttl=300)
    args = dict(public_keys=trusted(key), authenticated_owner=OWNER,
                authenticated_space_id=SPACE, authenticated_device_id=DEVICE,
                expected_scopes={"computer_control"}, challenge="challenge-abcdef123456",
                now=now, guard=guard)
    assert oa.verify_owner_activation_authorization(payload, **args)[0] is True
    assert not oa.verify_owner_activation_authorization(payload, **args)[0]


def test_cli_flag_without_proof_rejected_when_gated(env, monkeypatch):
    monkeypatch.setenv("CHARLIE_REQUIRE_OWNER_PROOF", "1")
    with pytest.raises(ValueError, match="owner authorization rejected"):
        cp.grant_computer_control(owner=OWNER, require_owner_authorization=True)


def test_grant_requires_matching_proof(env):
    key = owner_key()
    with pytest.raises(ValueError, match="owner authorization rejected"):
        cp.grant_computer_control(
            owner=OWNER, space_id=SPACE, challenge="challenge-abcdef123456",
            owner_authorization=proof_for(key, owner="attacker"),
            owner_public_keys=trusted(key), require_owner_authorization=True,
        )


def test_audit_redaction_and_idempotency(env):
    event = {
        "event": "activation_success", "eventId": "evt-abcdef123456",
        "owner": OWNER, "deviceId": DEVICE, "authorityId": "cc-1",
        "signature": "MUST-NOT-APPEAR", "ownerProof": "MUST-NOT-APPEAR",
        "privateKey": "MUST-NOT-APPEAR", "bearerToken": "MUST-NOT-APPEAR",
    }
    assert oa.audit_authority_event(event) is True
    assert oa.audit_authority_event(event) is False
    text = (env / "consent-audit.jsonl").read_text(encoding="utf-8")
    assert "MUST-NOT-APPEAR" not in text
    assert "activation_success" in text


def test_gateway_passes_challenge_to_attestation(env, monkeypatch):
    key = oa.load_device_signing_key(create=True)
    grant_with_proof(key)
    monkeypatch.setattr(dg, "load_device_state",
                        lambda: {"deviceId": DEVICE, "token": "pairing-token-A",
                                 "url": "https://example.invalid"})
    gateway = dg.DeviceGateway()
    import asyncio

    result = asyncio.run(gateway._dispatch("computerControlAuthority", {"challenge": "nonce-abcdef123456"}))
    assert result["signature"] and result["nonce"] == "nonce-abcdef123456"
    assert result["owner"] == OWNER and result["deviceId"] == DEVICE


def test_file_replay_guard_survives_restart_and_concurrency(tmp_path):
    import concurrent.futures

    directory = tmp_path / "replay"
    nonce = "nonce-durable-abcdef123456"
    first = oa.FileReplayGuard(directory, ttl_seconds=600)
    assert first.consume(nonce, now=1000) is True

    # A new process instance over the same directory still rejects replay.
    restarted = oa.FileReplayGuard(directory, ttl_seconds=600)
    assert restarted.consume(nonce, now=1100) is False

    other = "nonce-durable-zyxwvu654321"
    guards = [oa.FileReplayGuard(directory, ttl_seconds=600) for _ in range(8)]
    with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
        results = list(pool.map(lambda g: g.consume(other, now=1200), guards))
    assert results.count(True) == 1
    assert results.count(False) == 7

    # Expired nonces can be spent again after the TTL.
    assert restarted.consume(nonce, now=1800) is True


def test_default_replay_guard_fails_closed_without_durable_storage():
    with pytest.raises(RuntimeError, match="durable replay storage"):
        oa._default_replay_guard(env={})
    assert isinstance(oa._default_replay_guard(env={"NODE_ENV": "development"}), oa.ReplayGuard)
    assert isinstance(
        oa._default_replay_guard(env={"NODE_ENV": "development"}), oa.ReplayGuard
    )


def test_lazy_owner_replay_guard_fails_closed_at_use_time(monkeypatch):
    for name in ("LOCALAPPDATA", "NODE_ENV", "CHARLIE_DEV_UNVERIFIED_ALLOWED"):
        monkeypatch.delenv(name, raising=False)
    guard = oa._LazyOwnerReplayGuard()
    with pytest.raises(RuntimeError, match="durable replay storage"):
        guard.consume("nonce-abcdef123456", now=1000)

    resolved = []

    def fake_default(env=None):
        resolved.append(1)
        return oa.ReplayGuard()

    monkeypatch.setattr(oa, "_default_replay_guard", fake_default)
    dev_guard = oa._LazyOwnerReplayGuard()
    assert dev_guard.consume("nonce-abcdef123456", now=1000) is True
    assert dev_guard.consume("nonce-abcdef123456", now=1000) is False
    assert len(resolved) == 1

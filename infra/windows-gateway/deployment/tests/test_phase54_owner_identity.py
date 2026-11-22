"""Phase 5.4 owner-identity and bypass-gate tests (TEST/MOCK)."""
from __future__ import annotations

import json

import pytest

from charlie import owner_authority as oa

OWNER = "user-owner-1"
SPACE = "space-1"
NONCE = "session-nonce-abcdef123456"


def session(monkeypatch, tmp_path, *, owner=OWNER, space=SPACE, nonce=NONCE, ttl=300, now=None):
    key = oa.generate_signing_key()
    proof = oa.create_owner_run_session_proof(
        owner=owner, space_id=space, nonce=nonce, private_pem=key["privatePem"],
        key_id=key["kid"], ttl_seconds=ttl, now=now,
    )
    env = {
        "NODE_ENV": "development",
        "CHARLIE_OWNER_SESSION_PROOF": proof,
        "CHARLIE_OWNER_SESSION_PUBLIC_KEYS": json.dumps({
            key["kid"]: {"publicKey": key["publicKey"], "issuer": "ubuntu-owner-session"},
        }),
    }
    monkeypatch.setattr(oa, "owner_keys_path", lambda: tmp_path / "owner-authority-keys.json")
    return env, key


def test_production_bypass_fails_closed():
    for env in ({}, {"NODE_ENV": "production"}):
        with pytest.raises(ValueError, match="outside explicit development"):
            oa.assert_production_bypass_disabled(
                ["cli", "grant-computer-control", "--allow-unverified-owner"], env)
    with pytest.raises(ValueError, match="outside explicit development"):
        oa.assert_production_bypass_disabled(
            ["cli"], {"CHARLIE_ALLOW_UNVERIFIED_OWNER": "1"})
    oa.assert_production_bypass_disabled(
        ["cli", "--allow-unverified-owner"], {"NODE_ENV": "development"})
    with pytest.raises(ValueError, match="non-owner-originated"):
        oa.assert_production_bypass_disabled(
            ["cli", "--allow-unverified-owner"], {"NODE_ENV": "development"}, "agent")


def test_owner_origin_requires_signed_session(monkeypatch, tmp_path):
    env = {"CHARLIE_AUTHENTICATED_OWNER_PRINCIPAL": OWNER, "CHARLIE_AUTHENTICATED_SPACE_ID": SPACE}
    assert oa.authorize_owner_run_origin(OWNER, SPACE, lambda n, now=None: True, env)[0] == "agent"

    signed, _ = session(monkeypatch, tmp_path)
    origin, reason = oa.authorize_owner_run_origin(OWNER, SPACE, lambda n, now=None: True, signed)
    assert (origin, reason) == ("owner", "verified signed owner session")
    assert oa.authorize_owner_run_origin("attacker", SPACE, lambda n, now=None: True, signed)[0] == "agent"
    assert oa.authorize_owner_run_origin(OWNER, "other", lambda n, now=None: True, signed)[0] == "agent"

    tampered = dict(signed)
    tampered["CHARLIE_OWNER_SESSION_PROOF"] = signed["CHARLIE_OWNER_SESSION_PROOF"][:-4] + "AAAA"
    assert oa.authorize_owner_run_origin(OWNER, SPACE, lambda n, now=None: True, tampered)[0] == "agent"


def test_owner_session_is_single_use(monkeypatch, tmp_path):
    signed, _ = session(monkeypatch, tmp_path)
    guard = oa.ReplayGuard()
    consume = lambda nonce, now=None: guard.consume(nonce, now=now)
    assert oa.authorize_owner_run_origin(OWNER, SPACE, consume, signed)[0] == "owner"
    assert oa.authorize_owner_run_origin(OWNER, SPACE, consume, signed)[1] == "owner session replay"


def test_enrolled_owner_keys_are_trusted_store(monkeypatch, tmp_path):
    monkeypatch.setattr(oa, "owner_keys_path", lambda: tmp_path / "owner-authority-keys.json")
    assert oa.load_enrolled_owner_keys() == {}
    oa.enroll_owner_key("kid-abcdef123456", "public-key-value")
    # The verifier expects a flat {kid: publicKey} map.
    assert oa.load_enrolled_owner_keys() == {"kid-abcdef123456": "public-key-value"}


def test_enrolled_key_proof_verifies_end_to_end(monkeypatch, tmp_path):
    """A proof signed by an enrolled key succeeds; an unenrolled key fails closed."""
    monkeypatch.setattr(oa, "owner_keys_path", lambda: tmp_path / "owner-authority-keys.json")
    key = oa.generate_signing_key()
    oa.enroll_owner_key(key["kid"], key["publicKey"])
    proof = oa.create_owner_activation_authorization(
        owner=OWNER, space_id=SPACE, device_id="cmwnr2muf002i07pivtbk1oej",
        scopes=("computer_control",), challenge="challenge-abcdef123456",
        correlation_id="corr-abcdef123456", private_pem=key["privatePem"], key_id=key["kid"],
    )
    ok, reason = oa.verify_owner_activation_authorization(
        proof, public_keys=oa.load_enrolled_owner_keys(), authenticated_owner=OWNER,
        authenticated_space_id=SPACE, authenticated_device_id="cmwnr2muf002i07pivtbk1oej",
        expected_scopes=("computer_control",), challenge="challenge-abcdef123456",
        guard=oa.ReplayGuard(),
    )
    assert (ok, reason) == (True, "verified")
    bad, bad_reason = oa.verify_owner_activation_authorization(
        proof, public_keys={}, authenticated_owner=OWNER, authenticated_space_id=SPACE,
        authenticated_device_id="cmwnr2muf002i07pivtbk1oej",
        expected_scopes=("computer_control",), challenge="challenge-abcdef123456",
    )
    assert bad is False and "untrusted" in bad_reason


def test_session_key_enrollment_and_fail_closed(monkeypatch, tmp_path):
    monkeypatch.setattr(oa, "owner_session_keys_path", lambda: tmp_path / "owner-session-keys.json")
    key = oa.generate_signing_key()
    proof = oa.create_owner_run_session_proof(
        owner=OWNER, space_id=SPACE, nonce=NONCE,
        private_pem=key["privatePem"], key_id=key["kid"],
    )
    env = {"CHARLIE_OWNER_SESSION_PROOF": proof}
    # No enrolled store and no transported keys: fails closed.
    assert oa.verified_owner_run_context(env) is None
    oa.enroll_owner_session_key(key["kid"], key["publicKey"])
    context = oa.verified_owner_run_context(env)
    assert context is not None and context["owner"] == OWNER and context["nonce"] == NONCE


def test_status_reports_stored_expiry_and_revocation():
    base = {"active": True, "version": 1, "expires_at": 200, "revoked": False}
    assert oa.safe_computer_control_status(base, now=100)["active"] is True
    assert oa.safe_computer_control_status(base, now=250)["active"] is False
    assert oa.safe_computer_control_status(base, now=250)["expiresAt"] == 200
    revoked = oa.safe_computer_control_status({**base, "revoked": True}, now=100)
    assert revoked["active"] is False and revoked["revoked"] is True
    assert oa.safe_computer_control_status(base, now=100)["authorizationBasis"] == "persisted-state"


def test_status_never_claims_cryptographic_verification():
    missing = oa.safe_computer_control_status(None, last_verification="failed")
    assert missing["active"] is False and missing["authorizationBasis"] == "persisted-state"

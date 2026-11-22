"""Cryptographic owner-authority primitives for Phase 5.4 (development).

No key, token or secret is ever written to logs or audit records. Signing keys are
DPAPI-protected local state. Production enrollment of the corresponding public
key is a separate, not-yet-authorized deployment prerequisite.
"""
from __future__ import annotations

import base64
import contextlib
import hashlib
import json
import logging
import os
import re
import sys
import time
import threading
from pathlib import Path
from typing import Any, Callable, Iterable, Iterator, Optional

logger = logging.getLogger("charlie.owner_authority")

ALG = "Ed25519"
_ATTESTATION_TTL_SECONDS = 60
_AUTHORIZATION_TTL_SECONDS = 300
# Replay retention must outlive every accepted proof, including session proofs.
_REPLAY_TTL_SECONDS = max(600, _AUTHORIZATION_TTL_SECONDS)
_EXACT = re.compile(r"^[A-Za-z0-9_.:@-]{1,256}$")
OPAQUE = re.compile(r"^[A-Za-z0-9_-]{1,128}$")
_AUDIT_NAME = "consent-audit.jsonl"
_AUDIT_LOCK = threading.Lock()
_AUDIT_EVENTS = frozenset({
    "activation_attempt", "activation_success", "grant_created",
    "attestation_verification", "attestation_rejection", "revocation",
    "owner_verification_failed",
})


def _public_exponent():
    from cryptography.hazmat.primitives.asymmetric import ed25519

    return ed25519.Ed25519PrivateKey


def canonical_json(value: dict) -> str:
    """Deterministic JSON shared with the Ubuntu verifier."""
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def b64u(raw: bytes) -> str:
    return base64.urlsafe_b64encode(raw).decode("ascii").rstrip("=")


def unb64u(value: str) -> bytes:
    if not isinstance(value, str) or not re.fullmatch(r"[A-Za-z0-9_-]+={0,2}", value):
        raise ValueError("invalid base64url value")
    return base64.urlsafe_b64decode(value + "=" * (-len(value) % 4))


def _key_path() -> Path:
    return Path(os.environ["LOCALAPPDATA"]) / "Charlie" / "owner-authority-signing.key"


def _protect(raw: bytes) -> bytes:
    from charlie.rakazo import _crypt

    return _crypt(raw, protect=True)


def _unprotect(raw: bytes) -> bytes:
    from charlie.rakazo import _crypt

    return _crypt(raw, protect=False)


def generate_signing_key() -> dict:
    """Generate a new local Ed25519 key pair. Returns only public material + private PEM."""
    from cryptography.hazmat.primitives import serialization

    private = _public_exponent().generate()
    private_pem = private.private_bytes(
        serialization.Encoding.PEM,
        serialization.PrivateFormat.PKCS8,
        serialization.NoEncryption(),
    ).decode("ascii")
    public_der = private.public_key().public_bytes(
        serialization.Encoding.DER,
        serialization.PublicFormat.SubjectPublicKeyInfo,
    )
    public_b64 = b64u(public_der)
    return {"kid": public_b64[:16], "publicKey": public_b64, "privatePem": private_pem}


def save_device_signing_key(key: dict) -> None:
    path = _key_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(_protect(canonical_json(key).encode("utf-8")))


def load_device_signing_key(*, create: bool = False) -> Optional[dict]:
    path = _key_path()
    if not path.exists():
        if not create:
            return None
        key = generate_signing_key()
        save_device_signing_key(key)
        return key
    try:
        data = json.loads(_unprotect(path.read_bytes()).decode("utf-8"))
        if not all(k in data for k in ("kid", "publicKey", "privatePem")):
            raise ValueError("invalid signing key record")
        return data
    except Exception:
        logger.warning("owner signing key unreadable; failing closed")
        return None


def _private_from_pem(pem: str):
    from cryptography.hazmat.primitives import serialization

    return serialization.load_pem_private_key(pem.encode("ascii"), password=None)


def _public_from_b64(value: str):
    from cryptography.hazmat.primitives import serialization

    return serialization.load_der_public_key(unb64u(value))


def sign_payload(payload: dict, private_pem: str) -> str:
    from cryptography.hazmat.primitives.asymmetric import padding as _padding  # noqa: F401

    private = _private_from_pem(private_pem)
    return b64u(private.sign(canonical_json(payload).encode("utf-8")))


def verify_signature(payload: dict, signature: str, public_key_b64: str) -> bool:
    try:
        public = _public_from_b64(public_key_b64)
        public.verify(unb64u(signature), canonical_json(payload).encode("utf-8"))
        return True
    except Exception:
        return False


def sign_computer_control_attestation(attestation: dict, *, challenge: str,
                                      ttl_seconds: int = _ATTESTATION_TTL_SECONDS,
                                      key: Optional[dict] = None) -> dict:
    """Return a fresh, signed attestation bound to a verifier challenge."""
    if not OPAQUE.fullmatch(str(challenge or "")):
        raise ValueError("challenge must be a short opaque nonce")
    signing_key = key or load_device_signing_key(create=True)
    if not signing_key:
        raise RuntimeError("no owner signing key available")
    now = int(time.time())
    payload = {
        "alg": ALG,
        "kind": "computerControlAttestation",
        "active": True,
        "version": int(attestation.get("version", 0)),
        "owner": str(attestation.get("owner", "")),
        "deviceId": str(attestation.get("deviceId", "")),
        "spaceId": str(attestation.get("spaceId", "")),
        "pairingFingerprint": str(attestation.get("pairingFingerprint", "")),
        "authorityId": str(attestation.get("authorityId", "")),
        "activationTxn": str(attestation.get("activationTxn", "")),
        "operations": sorted(str(op) for op in attestation.get("operations", [])),
        "grantedAt": int(attestation.get("grantedAt", 0)),
        "issuedAt": now,
        "expiresAt": now + int(ttl_seconds),
        "nonce": challenge,
    }
    if not all(payload[k] for k in ("owner", "deviceId", "spaceId", "pairingFingerprint",
                                     "authorityId", "activationTxn", "operations")):
        raise ValueError("attestation is missing required identity bindings")
    signed = dict(payload)
    signed["kid"] = signing_key["kid"]
    signed["signature"] = sign_payload(payload, signing_key["privatePem"])
    return signed


class ReplayGuard:
    """Single-use event ids/nonces with bounded retention."""

    def __init__(self, *, ttl_seconds: int = 600, max_entries: int = 4096) -> None:
        self.ttl_seconds = int(ttl_seconds)
        self.max_entries = int(max_entries)
        self._seen: dict[str, float] = {}

    def consume(self, nonce: str, *, now: Optional[int] = None) -> bool:
        current = int(now if now is not None else time.time())
        if not OPAQUE.fullmatch(str(nonce or "")):
            return False
        for key, expires in list(self._seen.items()):
            if expires <= current:
                self._seen.pop(key, None)
        if nonce in self._seen:
            return False
        self._seen[nonce] = current + self.ttl_seconds
        if len(self._seen) > self.max_entries:
            oldest = sorted(self._seen.items(), key=lambda item: item[1])[:len(self._seen) - self.max_entries]
            for key, _ in oldest:
                self._seen.pop(key, None)
        return True


_NONCE = re.compile(r"^[A-Za-z0-9_-]{16,128}$")


@contextlib.contextmanager
def _exclusive_file_lock(path: Path) -> Iterator[None]:
    """OS-level cross-process lock; the OS releases it if a process dies."""
    handle = path.open("a+b")
    try:
        handle.seek(0)
        if sys.platform == "win32":
            import msvcrt

            msvcrt.locking(handle.fileno(), msvcrt.LK_LOCK, 1)
        else:
            import fcntl

            fcntl.flock(handle.fileno(), fcntl.LOCK_EX)
        yield
    finally:
        try:
            handle.seek(0)
            if sys.platform == "win32":
                import msvcrt

                msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
            else:
                import fcntl

                fcntl.flock(handle.fileno(), fcntl.LOCK_UN)
        except OSError:
            pass
        handle.close()


class FileReplayGuard:
    """Durable single-use guard: the claim decision is made under an OS lock.

    Two processes can never both spend a nonce because the read-and-write is
    serialized by a per-nonce lock; expired claims are replaced in place rather
    than deleted and recreated. Removal lives only in cleanup(), never consume().
    """

    def __init__(self, directory: Optional[os.PathLike] = None, *,
                 ttl_seconds: int = _REPLAY_TTL_SECONDS) -> None:
        base = directory or Path(os.environ["LOCALAPPDATA"]) / "Charlie" / "owner-replay"
        self.directory = Path(base)
        self.ttl_seconds = max(int(ttl_seconds), _AUTHORIZATION_TTL_SECONDS)
        self._lock = threading.Lock()

    def _claim_paths(self, nonce: str) -> tuple[Path, Path]:
        digest = hashlib.sha256(nonce.encode("utf-8")).hexdigest()
        return self.directory / f"{digest}.lock", self.directory / f"{digest}.json"

    def consume(self, nonce: str, *, now: Optional[int] = None) -> bool:
        current = int(now if now is not None else time.time())
        if not _NONCE.fullmatch(str(nonce or "")):
            return False
        try:
            self.directory.mkdir(parents=True, exist_ok=True)
            lock_path, claim_path = self._claim_paths(nonce)
            with self._lock, _exclusive_file_lock(lock_path):
                if claim_path.exists():
                    try:
                        record = json.loads(claim_path.read_text(encoding="utf-8"))
                        if str(record.get("nonce")) != nonce:
                            return False
                        expires = int(record["expiresAt"])
                    except (OSError, ValueError, KeyError, TypeError):
                        return False  # A partial claim must never be spent again.
                    if expires > current:
                        return False
                payload = json.dumps(
                    {"nonce": nonce, "expiresAt": current + self.ttl_seconds},
                    sort_keys=True, separators=(",", ":"),
                )
                tmp = self.directory / f".{claim_path.name}.{os.getpid()}.{os.urandom(8).hex()}.tmp"
                try:
                    with tmp.open("x", encoding="utf-8") as handle:
                        handle.write(payload)
                        handle.flush()
                        os.fsync(handle.fileno())
                    os.replace(tmp, claim_path)
                except OSError:
                    with contextlib.suppress(OSError):
                        tmp.unlink(missing_ok=True)
                    return False
                return True
        except (OSError, ValueError):
            return False

    def cleanup(self, *, now: Optional[int] = None) -> int:
        """Remove expired claims only; lock files stay so claims remain atomic."""
        current = int(now if now is not None else time.time())
        try:
            claims = sorted(self.directory.glob("*.json"))
        except OSError:
            return 0
        removed = 0
        for claim in claims:
            try:
                with self._lock, _exclusive_file_lock(claim.with_suffix(".lock")):
                    try:
                        if int(json.loads(claim.read_text(encoding="utf-8"))["expiresAt"]) <= current:
                            claim.unlink(missing_ok=True)
                            removed += 1
                    except (OSError, ValueError, KeyError, TypeError):
                        continue
            except OSError:
                continue
        return removed


def _dev_replay_allowed(env=None) -> bool:
    env = os.environ if env is None else env
    return (env.get("NODE_ENV") == "development"
            and env.get("CHARLIE_ENV") != "production")


def _default_replay_guard(env=None):
    env = os.environ if env is None else env
    try:
        return FileReplayGuard(Path(env["LOCALAPPDATA"]) / "Charlie" / "owner-replay")
    except (KeyError, OSError) as exc:
        if _dev_replay_allowed(env):
            logger.warning("durable replay storage unavailable; using in-memory guard (development only)")
            return ReplayGuard()
        raise RuntimeError(
            "durable replay storage unavailable; in-memory replay protection is forbidden for authority operations"
        ) from exc


class _LazyOwnerReplayGuard:
    """Defer fail-closed storage resolution until an authority operation needs it."""

    def __init__(self) -> None:
        self._guard = None

    def consume(self, nonce: str, *, now: Optional[int] = None) -> bool:
        if self._guard is None:
            self._guard = _default_replay_guard()
        return self._guard.consume(nonce, now=now)


_OWNER_REPLAY_GUARD = _LazyOwnerReplayGuard()


def create_owner_activation_authorization(
    *,
    owner: str,
    space_id: str,
    device_id: str,
    scopes: Iterable[str],
    challenge: str,
    correlation_id: str,
    private_pem: str,
    key_id: str,
    ttl_seconds: int = _AUTHORIZATION_TTL_SECONDS,
    now: Optional[int] = None,
) -> dict:
    """Create a single-use, owner-bound activation authorization (owner operation)."""
    issued = int(now if now is not None else time.time())
    payload = {
        "alg": ALG,
        "kind": "ownerActivationAuthorization",
        "owner": str(owner),
        "spaceId": str(space_id),
        "deviceId": str(device_id),
        "scopes": sorted({str(s).lower() for s in scopes}),
        "challenge": str(challenge),
        "correlationId": str(correlation_id),
        "issuedAt": issued,
        "expiresAt": issued + int(ttl_seconds),
        "issuer": "ubuntu-owner",
    }
    if not all([payload["owner"], payload["spaceId"], payload["deviceId"],
                payload["challenge"], payload["correlationId"], payload["scopes"]]):
        raise ValueError("authorization is missing required bindings")
    if not OPAQUE.fullmatch(payload["challenge"]):
        raise ValueError("invalid authorization challenge")
    result = dict(payload)
    result["kid"] = str(key_id)
    result["signature"] = sign_payload(payload, private_pem)
    return result


def verify_owner_activation_authorization(
    authorization: dict,
    *,
    public_keys: dict[str, str],
    authenticated_owner: str,
    authenticated_space_id: str,
    authenticated_device_id: str,
    expected_scopes: Iterable[str],
    challenge: str,
    now: Optional[int] = None,
    guard: Optional[ReplayGuard] = None,
) -> tuple[bool, str]:
    """Verify exact owner/space/device/scope binding, signature, freshness and single use."""
    current = int(now if now is not None else time.time())
    required = set(expected_scopes)
    if not isinstance(authorization, dict):
        return False, "authorization must be an object"
    if authorization.get("alg") != ALG or authorization.get("kind") != "ownerActivationAuthorization":
        return False, "wrong authorization type"
    kid = str(authorization.get("kid", ""))
    public_key = public_keys.get(kid)
    if not public_key:
        return False, "untrusted authorization key"
    signed_fields = ("alg", "kind", "owner", "spaceId", "deviceId", "scopes", "challenge", "correlationId", "issuedAt", "expiresAt", "issuer")
    if not all(field in authorization for field in signed_fields):
        return False, "missing signed fields"
    payload = {field: authorization[field] for field in signed_fields}
    if not verify_signature(payload, str(authorization.get("signature", "")), public_key):
        return False, "invalid signature"
    if str(authorization.get("owner", "")) != authenticated_owner:
        return False, "wrong owner"
    if str(authorization.get("spaceId", "")) != authenticated_space_id:
        return False, "wrong workspace"
    if str(authorization.get("deviceId", "")) != authenticated_device_id:
        return False, "wrong device"
    if set(authorization.get("scopes", [])) != required:
        return False, "scope mismatch"
    if str(authorization.get("challenge", "")) != challenge:
        return False, "challenge mismatch"
    issued = int(authorization.get("issuedAt", 0))
    expires = int(authorization.get("expiresAt", 0))
    if expires <= current or issued > current + 30:
        return False, "expired or future authorization"
    # Match the Ubuntu verifier: no arbitrary long-lived proof is accepted.
    if expires - issued > _AUTHORIZATION_TTL_SECONDS:
        return False, "invalid authorization lifetime"
    if not OPAQUE.fullmatch(str(authorization.get("correlationId", ""))):
        return False, "invalid correlation id"
    active_guard = guard or _OWNER_REPLAY_GUARD
    if not active_guard.consume(str(authorization.get("correlationId")), now=current):
        return False, "authorization replay"
    return True, "verified"


# --- Owner-run session and production bypass gate (Phase 5.4 pre-deployment) ---

_SESSION_KIND = "ownerRunContext"
_SESSION_ISSUER = "ubuntu-owner-session"
_SESSION_PROOF_ENV = "CHARLIE_OWNER_SESSION_PROOF"
_SESSION_KEYS_ENV = "CHARLIE_OWNER_SESSION_PUBLIC_KEYS"
_SESSION_SIGNED_FIELDS = ("alg", "kind", "owner", "spaceId", "issuedAt", "expiresAt", "nonce", "issuer")


def owner_keys_path() -> Path:
    """Trusted store of enrolled owner-authorization public keys (owner-authorized)."""
    return Path(os.environ["LOCALAPPDATA"]) / "Charlie" / "owner-authority-keys.json"


def load_enrolled_owner_keys() -> dict:
    """Read enrolled keys as the flat ``{kid: publicKey}`` map the verifier expects.

    Missing/corrupt entries fail closed (empty map). Issuer metadata is stored
    separately and is not a verification input.
    """
    try:
        data = json.loads(owner_keys_path().read_text(encoding="utf-8"))
        keys = data.get("keys", {}) if isinstance(data, dict) else {}
        return {str(k): v for k, v in keys.items() if isinstance(v, str) and v} if isinstance(keys, dict) else {}
    except (OSError, ValueError):
        return {}


def owner_session_keys_path() -> Path:
    return Path(os.environ["LOCALAPPDATA"]) / "Charlie" / "owner-session-keys.json"


def load_enrolled_owner_session_keys() -> dict:
    """Flat ``{kid: publicKey}`` map of enrolled owner-run session keys (fail closed)."""
    try:
        data = json.loads(owner_session_keys_path().read_text(encoding="utf-8"))
        keys = data.get("keys", {}) if isinstance(data, dict) else {}
        return {str(k): v for k, v in keys.items() if isinstance(v, str) and v} if isinstance(keys, dict) else {}
    except (OSError, ValueError):
        return {}


def enroll_owner_session_key(key_id: str, public_key: str) -> None:
    """Owner-authorized enrollment of a session key (development/test use)."""
    if not _EXACT.fullmatch(key_id) or not isinstance(public_key, str) or not public_key:
        raise ValueError("invalid owner session key enrollment")
    path = owner_session_keys_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    keys = load_enrolled_owner_session_keys()
    keys[key_id] = public_key
    path.write_text(json.dumps({"keys": keys}, sort_keys=True), encoding="utf-8")


def enroll_owner_key(key_id: str, public_key: str, *, issuer: str = "ubuntu-owner") -> None:
    """Owner-authorized enrollment helper (development/test use)."""
    if not _EXACT.fullmatch(key_id) or not isinstance(public_key, str) or not public_key:
        raise ValueError("invalid owner key enrollment")
    path = owner_keys_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    data = {"keys": load_enrolled_owner_keys(), "issuers": {}}
    try:
        existing = json.loads(path.read_text(encoding="utf-8"))
        if isinstance(existing, dict) and isinstance(existing.get("issuers"), dict):
            data["issuers"] = existing["issuers"]
    except (OSError, ValueError):
        pass
    data["keys"][key_id] = public_key
    data["issuers"][key_id] = issuer
    path.write_text(json.dumps(data, sort_keys=True), encoding="utf-8")


def assert_production_bypass_disabled(argv=None, env=None, run_origin: Optional[str] = None) -> None:
    """Fail closed for legacy proof bypasses unless explicitly development-labelled."""
    argv = list(sys.argv if argv is None else argv)
    environ = dict(os.environ if env is None else env)
    bypass = "--allow-unverified-owner" in argv or environ.get("CHARLIE_ALLOW_UNVERIFIED_OWNER") == "1"
    if not bypass:
        return
    if run_origin is not None and run_origin != "owner":
        raise ValueError("verification bypass is forbidden for non-owner-originated execution")
    explicit_dev = environ.get("NODE_ENV") == "development" and environ.get("CHARLIE_ENV") != "production"
    if not explicit_dev:
        raise ValueError("insecure owner-verification bypass is forbidden outside explicit development")


def create_owner_run_session_proof(*, owner: str, space_id: str, nonce: str, private_pem: str,
                                   key_id: str, ttl_seconds: int = 300, now: Optional[int] = None) -> str:
    """Dev/test issuer of a signed owner-run session statement."""
    issued = int(now if now is not None else time.time())
    payload = {
        "alg": ALG, "kind": _SESSION_KIND, "owner": str(owner), "spaceId": str(space_id),
        "issuedAt": issued, "expiresAt": issued + int(ttl_seconds), "nonce": str(nonce),
        "issuer": _SESSION_ISSUER,
    }
    if not _NONCE.fullmatch(str(nonce)) or not payload["owner"] or not payload["spaceId"]:
        raise ValueError("invalid owner-run session proof input")
    signed = dict(payload)
    signed["kid"] = str(key_id)
    signed["signature"] = sign_payload(payload, private_pem)
    return b64u(json.dumps(signed, separators=(",", ":"), sort_keys=True).encode("utf-8"))


def verified_owner_run_context(env=None, now: Optional[int] = None) -> Optional[dict]:
    """Verify the signed session statement; env values only transport it."""
    environ = dict(os.environ if env is None else env)
    raw = environ.get(_SESSION_PROOF_ENV)
    if not raw:
        return None
    keys_raw = environ.get(_SESSION_KEYS_ENV)
    current = int(now if now is not None else time.time())
    try:
        proof = json.loads(unb64u(raw).decode("utf-8"))
        # Production always uses the trusted enrolled store. A caller-supplied
        # key map is accepted only in an explicit development environment.
        dev_env = (environ.get("NODE_ENV") == "development"
                   and environ.get("CHARLIE_ENV") != "production")
        enrolled = load_enrolled_owner_session_keys()
        keys = enrolled or (json.loads(keys_raw) if (keys_raw and dev_env) else {})
        if not isinstance(proof, dict) or not isinstance(keys, dict):
            return None
        if (proof.get("alg") != ALG or proof.get("kind") != _SESSION_KIND
                or proof.get("issuer") != _SESSION_ISSUER):
            return None
        if not _NONCE.fullmatch(str(proof.get("nonce", ""))):
            return None
        record = keys.get(str(proof.get("kid", "")))
        if isinstance(record, str):
            session_public_key = record
        elif isinstance(record, dict) and record.get("issuer") == _SESSION_ISSUER:
            session_public_key = str(record.get("publicKey", ""))
        else:
            return None
        if not session_public_key:
            return None
        issued, expires = int(proof.get("issuedAt", 0)), int(proof.get("expiresAt", 0))
        if (expires <= current or issued > current + 30 or expires - issued > 300):
            return None
        if not _EXACT.fullmatch(str(proof.get("owner", ""))) or not _EXACT.fullmatch(str(proof.get("spaceId", ""))):
            return None
        payload = {field: proof[field] for field in _SESSION_SIGNED_FIELDS}
        if not verify_signature(payload, str(proof.get("signature", "")), session_public_key):
            return None
    except (ValueError, KeyError, TypeError):
        return None
    return {
        "owner": str(proof["owner"]), "spaceId": str(proof["spaceId"]),
        "nonce": str(proof["nonce"]), "issuer": str(proof["issuer"]),
    }


def authorize_owner_run_origin(user_id: str, space_id: str, consume_nonce,
                               env=None, now: Optional[int] = None) -> tuple[str, str]:
    """Owner origin requires a verified, single-use signed session statement."""
    context = verified_owner_run_context(env, now)
    if not context:
        return "agent", "missing or invalid signed owner session"
    if context["owner"] != user_id or context["spaceId"] != space_id:
        return "agent", "owner session scope mismatch"
    if not consume_nonce(context["nonce"], now=now):
        return "agent", "owner session replay"
    return "owner", "verified signed owner session"


# Sensitive field names are never persisted in audit records.
_SENSITIVE_FIELD = re.compile(
    r"token|secret|password|private|signature|authorization|key|credential|bearer|proof|challenge|nonce|correlation",
    re.I,
)


def public_audit_fields(event: dict) -> dict:
    return {k: v for k, v in event.items() if not _SENSITIVE_FIELD.search(str(k))}


def audit_authority_event(event: dict, *, dedupe_window: int = 500) -> bool:
    """Append a redacted, idempotent authority event. Returns False on duplicate."""
    kind = str(event.get("event", ""))
    if kind not in _AUDIT_EVENTS:
        raise ValueError("unknown authority audit event")
    event_id = str(event.get("eventId", ""))
    if not OPAQUE.fullmatch(event_id):
        raise ValueError("invalid audit event id")
    path = Path(os.environ["LOCALAPPDATA"]) / "Charlie" / _AUDIT_NAME
    path.parent.mkdir(parents=True, exist_ok=True)
    with _AUDIT_LOCK:
        existing = path.read_text(encoding="utf-8").splitlines()[-dedupe_window:] if path.exists() else []
        for line in existing:
            try:
                if json.loads(line).get("eventId") == event_id:
                    return False
            except Exception:
                continue
        record = public_audit_fields(event)
        record.setdefault("ts", int(time.time()))
        with path.open("a", encoding="utf-8") as handle:
            handle.write(json.dumps(record, separators=(",", ":"), sort_keys=True) + "\n")
        return True


def safe_computer_control_status(authority: Optional[dict], *, last_verification: str = "",
                                 now: Optional[int] = None) -> dict:
    """Read-only status from stored fields, not cryptographic verification; no key material."""
    if not authority:
        return {"exists": False, "active": False, "lastVerificationOutcome": last_verification,
                "authorizationBasis": "persisted-state"}
    current = int(now if now is not None else time.time())
    expiry = int(authority.get("expires_at", 0) or 0)
    version = int(authority.get("version", 0))
    revoked = bool(authority.get("revoked", False))
    active = (bool(authority.get("active")) and not revoked and version == 1
              and (expiry <= 0 or expiry > current))
    return {
        "exists": True,
        "active": active,
        "owner": str(authority.get("owner", "")),
        "deviceId": str(authority.get("device_id", "")),
        "spaceId": str(authority.get("space_id", "")),
        "authorityId": str(authority.get("authority_id", "")),
        "activationTxn": str(authority.get("activation_txn", "")),
        "version": version,
        "operations": sorted(str(op) for op in authority.get("operations", [])),
        "grantedAt": int(authority.get("granted_at", 0)),
        "expiresAt": expiry,
        "revoked": revoked,
        "lastVerificationOutcome": last_verification,
        "authorizationBasis": "persisted-state",
    }

"""Durable, append-only local authority-revocation tombstones (Windows side).

The JSONL is the local source of truth for "this authority was revoked here".
A record stays on disk until it is acknowledged by the paired Ubuntu service,
so a crash or restart can never lose a pending propagation. All records are
allowlisted: no key, token or other secret material is persisted.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
import threading
import time
from pathlib import Path
from typing import Any, Optional

# Owners, spaces and devices use the same opaque identity shape as the Ubuntu
# revocation protocol; scoped identifiers never contain path or shell syntax.
_ID = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$")
_NONCE = re.compile(r"^[A-Za-z0-9_-]{16,128}$")
_ISSUER = "charlie-global-revocation-v1"
_ALG = "Ed25519"
_KIND = "authorityRevocation"

# Only these fields are durable. Anything else in an incoming event (private
# keys, bearer tokens, proofs, raw headers) is dropped before writing.
_EVENT_FIELDS = (
    "eventId", "id", "authorityId", "activationTxn", "userId", "spaceId",
    "deviceId", "pairingId", "scopes", "origin", "nonce", "issuedAt", "expiresAt",
)
_DIRECTIVE_FIELDS = (
    "alg", "kind", "issuer", "id", "eventId", "authorityId", "activationTxn", "userId",
    "spaceId", "deviceId", "pairingId", "scopes", "origin", "nonce",
    "issuedAt", "expiresAt",
)
_LOCAL_FIELDS = ("acknowledged", "ackedAt", "writtenAt")

# Everything except the two freshness timestamps is immutable for one event id.
_IMMUTABLE_DIRECTIVE_FIELDS = (
    "nonce", "authorityId", "activationTxn", "userId", "spaceId", "deviceId",
    "pairingId", "scopes", "origin",
)

# Pinned Ubuntu signing key. It is provisioned only by an explicit local owner
# action on this device; it is never taken from a revocation message.
_PIN_FILE = "ubuntu-revocation-public-key.json"
_PUBKEY = re.compile(r"^[A-Za-z0-9_-]{32,1024}$")

_WRITE_LOCK = threading.Lock()


def ubuntu_public_key_path() -> Path:
    return Path(os.environ["LOCALAPPDATA"]) / "Charlie" / _PIN_FILE


def load_pinned_ubuntu_public_key() -> str:
    """Return the DPAPI-protected, owner-provisioned Ubuntu public key pin.

    Missing, malformed or unreadable pins fail closed with an empty string.
    No revocation message can supply or replace this key.
    """
    from charlie import owner_authority as oa

    path = ubuntu_public_key_path()
    if not path.exists():
        return ""
    try:
        data = json.loads(oa._unprotect(path.read_bytes()).decode("utf-8"))
        key = str(data.get("publicKey") or "")
        kid = str(data.get("kid") or "")
        if not _PUBKEY.fullmatch(key) or not re.fullmatch(r"[0-9a-f]{32}", kid):
            return ""
        der = oa.unb64u(key)
        fingerprint = hashlib.sha256(der).hexdigest()
        if fingerprint[:32] != kid or str(data.get("fingerprint") or "") != fingerprint:
            return ""
        _assert_ed25519_public_der(der)
        return key
    except Exception:
        return ""


def _assert_ed25519_public_der(der: bytes) -> None:
    """Accept only a well-formed DER SPKI Ed25519 public key."""
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric import ed25519

    try:
        key = serialization.load_der_public_key(der)
    except Exception as exc:
        raise ValueError("invalid Ubuntu public key DER") from exc
    if not isinstance(key, ed25519.Ed25519PublicKey):
        raise ValueError("Ubuntu public key must be Ed25519")


def _ubuntu_key_fingerprint(public_key: str) -> tuple[bytes, str]:
    from charlie import owner_authority as oa

    if not isinstance(public_key, str) or not _PUBKEY.fullmatch(public_key):
        raise ValueError("invalid Ubuntu public key")
    der = oa.unb64u(public_key)
    _assert_ed25519_public_der(der)
    return der, hashlib.sha256(der).hexdigest()


def _atomic_write_bytes(path: Path, data: bytes) -> None:
    """Durably replace a small file via a unique temp file, fsync and rename."""
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.{os.getpid()}.{os.urandom(6).hex()}.tmp")
    try:
        with tmp.open("xb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp, path)
    finally:
        try:
            tmp.unlink(missing_ok=True)
        except OSError:
            pass


def describe_ubuntu_public_key(public_key: str) -> str:
    """Display the proposed key's SHA-256 fingerprint before any enrollment."""
    fingerprint = _ubuntu_key_fingerprint(public_key)[1]
    print(f"Proposed Ubuntu revocation public key SHA-256 fingerprint: {fingerprint}")
    return fingerprint


def enroll_ubuntu_public_key(
    public_key: str,
    *,
    confirm_owner: bool = False,
    confirm_fingerprint: Optional[str] = None,
    replace: bool = False,
    replace_confirm: bool = False,
    expected_previous_fingerprint: Optional[str] = None,
) -> str:
    """Narrow, owner-authorized local provisioning interface.

    Run this only on the Windows host, out of band. It is never exposed as a
    remote gateway request, a bot tool, or a field of a revocation message.

    The fingerprint is displayed first; the owner must then repeat it in
    ``confirm_fingerprint``. An existing pin that cannot be decrypted, parsed
    or validated is never overwritten: an explicit owner-authorized recovery
    (or rotation with its verified previous fingerprint) is required.

    Returns the SHA-256 fingerprint of the installed DER public key.
    """
    from charlie import owner_authority as oa

    fingerprint = describe_ubuntu_public_key(public_key)
    if not confirm_owner or not confirm_fingerprint:
        raise ValueError("explicit owner confirmation with the displayed fingerprint is required")
    if confirm_fingerprint.strip().lower() != fingerprint:
        raise ValueError("confirmation fingerprint does not match the proposed key")

    path = ubuntu_public_key_path()
    existing: Optional[dict] = None
    if path.exists():
        try:
            data = json.loads(oa._unprotect(path.read_bytes()).decode("utf-8"))
        except Exception as exc:
            raise ValueError(
                "existing Ubuntu pin is unreadable; explicit owner-authorized recovery is required"
            ) from exc
        if not isinstance(data, dict):
            raise ValueError("existing Ubuntu pin is invalid; explicit owner-authorized recovery is required")
        existing = data
        existing_key = str(existing.get("publicKey") or "")
        # Validate the installed key itself, then its stored metadata.
        try:
            existing_fingerprint = _ubuntu_key_fingerprint(existing_key)[1]
        except ValueError as exc:
            raise ValueError(
                "existing Ubuntu pin is invalid; explicit owner-authorized recovery is required"
            ) from exc
        stored_fingerprint = str(existing.get("fingerprint") or "")
        stored_kid = str(existing.get("kid") or "")
        if (stored_fingerprint.lower() != existing_fingerprint
                or stored_kid != existing_fingerprint[:32]):
            raise ValueError(
                "existing Ubuntu pin metadata is inconsistent; explicit owner-authorized recovery is required"
            )
        if existing_key == public_key:
            print(f"Ubuntu revocation public key already pinned: {fingerprint}")
            return fingerprint
        if not replace or not replace_confirm:
            raise ValueError("explicit replacement confirmation is required")
        if not expected_previous_fingerprint:
            raise ValueError("expected previous fingerprint is required for rotation")
        if expected_previous_fingerprint.strip().lower() != existing_fingerprint:
            raise ValueError("expected previous fingerprint does not match the current pin")

    record = {"publicKey": public_key, "kid": fingerprint[:32], "fingerprint": fingerprint}
    _atomic_write_bytes(path, oa._protect(oa.canonical_json(record).encode("utf-8")))
    return fingerprint


def revocation_path() -> Path:
    return Path(os.environ["LOCALAPPDATA"]) / "Charlie" / "authority-revocations.jsonl"


def _lock_path() -> Path:
    return Path(os.environ["LOCALAPPDATA"]) / "Charlie" / "authority-revocations.lock"


def _normalize(event: dict) -> dict:
    """Build the allowlisted record for one revocation event; drop all other fields."""
    record: dict[str, Any] = {}
    event_id = str(event.get("eventId") or event.get("id") or "")
    record["eventId"] = event_id
    record["id"] = event_id
    for field in _EVENT_FIELDS:
        if field in ("eventId", "id"):
            continue
        value = event.get(field)
        if field == "scopes":
            record[field] = sorted({str(s) for s in (value or []) if str(s)})
        elif field in ("issuedAt", "expiresAt"):
            try:
                record[field] = int(value or 0)
            except (TypeError, ValueError, OverflowError):
                record[field] = 0
        elif isinstance(value, (str, int)):
            record[field] = str(value)
        else:
            record[field] = ""
    # Caller-supplied local metadata survives; anything else is dropped.
    for field in _LOCAL_FIELDS:
        if field in event:
            record[field] = event[field]
    return record


def _read_records(path: Path, *, strict: bool = True) -> tuple[list[dict], list[str]]:
    """Return parsed records plus any unparseable raw lines preserved verbatim.

    Only a genuinely absent file is an empty journal. Permission, I/O and
    decoding failures propagate. By default a malformed/non-object record also
    fails: its nonce and revocation history cannot be verified, so no caller
    may treat it as absence of a revocation. ``strict=False`` is reserved for
    non-security-critical diagnostics that must preserve raw lines verbatim.
    """
    records: list[dict] = []
    raw_lines: list[str] = []
    try:
        content = path.read_text(encoding="utf-8")
    except FileNotFoundError:
        if path.exists():
            raise  # The file disappeared mid-read; that is not an empty journal.
        return records, raw_lines
    for line in content.splitlines():
        if not line.strip():
            continue
        try:
            parsed = json.loads(line)
        except (ValueError, TypeError) as exc:
            if strict:
                raise ValueError("revocation journal contains malformed JSONL") from exc
            raw_lines.append(line)
            continue
        if isinstance(parsed, dict):
            records.append(parsed)
        else:
            if strict:
                raise ValueError("revocation journal contains a non-object record")
            raw_lines.append(line)
    return records, raw_lines


def _atomic_write(path: Path, lines: list[str]) -> None:
    """Write the whole JSONL via a unique temp file then os.replace (atomic)."""
    path.parent.mkdir(parents=True, exist_ok=True)
    temp = path.with_name(f".{path.name}.{os.getpid()}.{os.urandom(6).hex()}.tmp")
    try:
        with temp.open("x", encoding="utf-8") as handle:
            handle.write("".join(line + "\n" for line in lines))
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temp, path)
    finally:
        try:
            temp.unlink(missing_ok=True)
        except OSError:
            pass


def _rewrite(records: list[dict], raw_lines: list[str]) -> None:
    from charlie import owner_authority as oa

    path = revocation_path()
    lines = list(raw_lines)
    lines.extend(oa.canonical_json(record) for record in records)
    _atomic_write(path, lines)


def write_local_revocation(event: dict) -> bool:
    """Durably append one tombstone + pending event. Idempotent by event id."""
    from charlie import owner_authority as oa

    record = _normalize(event)
    event_id = record["eventId"]
    if not event_id or not event_id.startswith("rv-"):
        raise ValueError("revocation event id must be an rv- identifier")
    lock_path = _lock_path()
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    with _WRITE_LOCK, oa._exclusive_file_lock(lock_path):
        records, raw_lines = _read_records(revocation_path())
        if any(str(r.get("eventId") or r.get("id")) == event_id for r in records):
            return False
        record.setdefault("writtenAt", int(time.time()))
        record.setdefault("acknowledged", False)
        record.setdefault("ackedAt", 0)
        records.append(record)
        _rewrite(records, raw_lines)
    return True


def apply_directive_event(event: dict) -> str:
    """Atomically apply a signed inbound directive using the tombstone store.

    The append-only tombstone is the single durable source of truth for both
    event-id and nonce deduplication. Both checks and the append happen under
    the existing cross-process lock, and the record (including its nonce) is
    written in one atomic replace, so a crash can never spend a nonce without
    persisting its revocation.

    Returns "applied" or "duplicate"; raises on any conflicting event/nonce.
    """
    from charlie import owner_authority as oa

    record = _normalize(event)
    event_id = record["eventId"]
    if not event_id or not event_id.startswith("rv-"):
        raise ValueError("revocation event id must be an rv- identifier")
    nonce = str(record.get("nonce") or "")
    if not _NONCE.fullmatch(nonce):
        raise ValueError("invalid revocation directive nonce")
    lock_path = _lock_path()
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    with _WRITE_LOCK, oa._exclusive_file_lock(lock_path):
        # Strict read: a malformed record hides nonce history, so fail closed.
        records, raw_lines = _read_records(revocation_path(), strict=True)
        for existing in records:
            existing_id = str(existing.get("eventId") or existing.get("id") or "")
            existing_nonce = str(existing.get("nonce") or "")
            if existing_id == event_id:
                if all(existing.get(field) == record.get(field)
                       for field in _IMMUTABLE_DIRECTIVE_FIELDS):
                    return "duplicate"
                raise ValueError("revocation directive event id conflict")
            if existing_nonce == nonce:
                raise ValueError("revocation directive nonce replay")
        record.setdefault("writtenAt", int(time.time()))
        record.setdefault("acknowledged", False)
        record.setdefault("ackedAt", 0)
        records.append(record)
        _rewrite(records, raw_lines)
    return "applied"


def get_event(event_id: str) -> Optional[dict]:
    """Return one durable event by id, or None. Used for idempotent redelivery."""
    target = str(event_id or "")
    if not target:
        return None
    records, _ = _read_records(revocation_path())
    for record in records:
        if str(record.get("eventId") or record.get("id")) == target:
            return dict(record)
    return None


def list_pending() -> list[dict]:
    """Return every durable event that has not been acknowledged yet."""
    records, _ = _read_records(revocation_path())
    return [dict(r) for r in records if not bool(r.get("acknowledged", False))]


def mark_acknowledged(event_id: str) -> bool:
    """Atomically mark one durable event acknowledged. Returns False if unknown."""
    from charlie import owner_authority as oa

    target = str(event_id or "")
    if not target:
        return False
    lock_path = _lock_path()
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    with _WRITE_LOCK, oa._exclusive_file_lock(lock_path):
        records, raw_lines = _read_records(revocation_path())
        changed = False
        for record in records:
            if str(record.get("eventId") or record.get("id")) == target:
                if not record.get("acknowledged"):
                    record["acknowledged"] = True
                    record["ackedAt"] = int(time.time())
                    changed = True
        if changed:
            _rewrite(records, raw_lines)
        return changed


def is_locally_revoked(authority_id: str, activation_txn: str = "") -> bool:
    """Fail closed: True when revoked, or when journal integrity is unknown."""
    wanted_authority = str(authority_id or "")
    wanted_txn = str(activation_txn or "")
    if not wanted_authority and not wanted_txn:
        return False
    try:
        records, _ = _read_records(revocation_path())
    except (OSError, ValueError, UnicodeError):
        # A corrupt/unreadable journal cannot prove absence of revocation.
        # Deny protected actions and refuse to mint attestations.
        return True
    for record in records:
        authority = str(record.get("authorityId", ""))
        txn = str(record.get("activationTxn", ""))
        if wanted_authority and authority != wanted_authority:
            continue
        if wanted_txn and txn and txn != wanted_txn:
            continue
        return True
    return False


def public_event(event: dict) -> dict:
    """Return only the signed, non-secret fields used for a report payload."""
    return {field: event.get(field) for field in _EVENT_FIELDS}


def sign_report(event: dict, private_pem: str) -> str:
    """Sign a pending event with the device Ed25519 key (canonical JSON)."""
    from charlie import owner_authority as oa

    payload = dict(public_event(event))
    payload.update({"alg": _ALG, "kind": _KIND, "issuer": _ISSUER})
    return oa.sign_payload(payload, private_pem)


def verify_report_signature(event: dict, signature: str, public_key_b64: str) -> bool:
    """Verify a device report signature with the enrolled device public key."""
    from charlie import owner_authority as oa

    payload = dict(public_event(event))
    payload.update({"alg": _ALG, "kind": _KIND, "issuer": _ISSUER})
    return oa.verify_signature(payload, str(signature or ""), public_key_b64)


def _valid_directive(directive: dict) -> bool:
    """Match the Ubuntu verifier's identity and freshness shape, fail closed."""
    for field in ("id", "authorityId", "activationTxn", "userId", "spaceId",
                  "deviceId", "pairingId"):
        if not _ID.fullmatch(str(directive.get(field) or "")):
            return False
    if not _NONCE.fullmatch(str(directive.get("nonce") or "")):
        return False
    scopes = directive.get("scopes")
    if not isinstance(scopes, list) or not scopes:
        return False
    if any(not re.fullmatch(r"[A-Za-z0-9_.:@-]{1,256}", str(s)) for s in scopes):
        return False
    try:
        issued, expires = int(directive.get("issuedAt", 0)), int(directive.get("expiresAt", 0))
    except (TypeError, ValueError, OverflowError):
        return False
    # Short-lived delivery envelopes only; a stale event never grants replay.
    return expires > issued and expires - issued <= 300


def verify_directive(envelope: Any, public_key_b64: str, now: int,
                     expected: Optional[dict] = None) -> Optional[dict]:
    """Verify an Ed25519 revocation directive and its exact identity binding.

    Returns the verified directive dict, or None on any mismatch. ``expected``
    compares only the supplied fields; array values are compared order-free.
    """
    from charlie import owner_authority as oa

    try:
        if isinstance(envelope, dict):
            directive = envelope
        else:
            directive = json.loads(oa.unb64u(str(envelope)).decode("utf-8"))
        if not isinstance(directive, dict):
            return None
        if (directive.get("alg") != _ALG or directive.get("kind") != _KIND
                or directive.get("issuer") != _ISSUER):
            return None
        if not _valid_directive(directive):
            return None
        current = int(now)
        issued, expires = int(directive["issuedAt"]), int(directive["expiresAt"])
        if expires <= current or issued > current + 60:
            return None
        for key, want in (expected or {}).items():
            if want is None:
                continue
            got = directive.get(key)
            if isinstance(want, (list, tuple, set)):
                if not isinstance(got, (list, tuple, set)):
                    return None
                if sorted(str(s) for s in want) != sorted(str(s) for s in got):
                    return None
            elif str(got or "") != str(want):
                return None
        payload = {field: directive[field] for field in _DIRECTIVE_FIELDS if directive.get(field) is not None}
        if not oa.verify_signature(payload, str(directive.get("signature", "")), str(public_key_b64)):
            return None
        return directive
    except Exception:
        return None

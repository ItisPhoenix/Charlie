"""Owner-controlled, durable, revocable device consent policy.

This is NOT an authentication bypass. It is explicit standing authority granted
by the owner, stored per-user via DPAPI, scoped, audited, and instantly revocable.
Default remains DENY. Nothing here elevates privileges or touches credentials.
"""
from __future__ import annotations

import argparse
import contextlib
import hashlib
import json
import logging
import os
import re
import sys
import time
from pathlib import Path
from typing import Any, Iterator, Optional

logger = logging.getLogger("charlie.consent_policy")

REQUIRED_KEYS = ("mode", "granted_by", "granted_at", "scopes", "version")
_APP_LABEL = re.compile(r"^[A-Za-z0-9][A-Za-z0-9 .&'_+-]{0,119}$")
_DEVICE_ID = re.compile(r"^[A-Za-z0-9_-]{1,128}$")
_APP_CLOSE_FORCE_FIELDS = ("force", "force_kill", "kill", "terminate",
                           "dismiss", "dismiss_dialog", "dismissUnsaved")
_MAX_GRANT_MINUTES = 24 * 60
MODE_DENY = "deny"
MODE_BOUNDED = "bounded"
MODE_STANDING = "standing"

# Dedicated persistent owner authority for routine app/window control. It is
# separate from standing scopes and from the temporary appClose grants, and is
# bound to the owner, the paired device, and the current pairing session.
_CC_VERSION = 1
_CC_OPERATIONS = frozenset({"appClose", "appLaunch", "appFocus", "windowList",
                            "windowManage", "appDiscover", "appVerify"})
# New Owner Mode grants get a bounded lifetime; "no expiry" is never indefinite.
_CC_DEFAULT_TTL_SECONDS = 90 * 24 * 60 * 60
_OWNER_ID = re.compile(r"^[A-Za-z0-9_.:@-]{1,256}$")


def consent_path() -> Path:
    return Path(os.environ["LOCALAPPDATA"]) / "Charlie" / "consent.json"


def _dpapi(data: bytes, *, protect: bool) -> bytes:
    from charlie.rakazo import _crypt

    return _crypt(data, protect=protect)


def load_policy() -> dict:
    return _load_from_bytes(_read_consent_bytes())


@contextlib.contextmanager
def _consent_lock() -> Iterator[None]:
    """Serialize supported consent writers so a grant cannot clobber a concurrent change."""
    path = consent_path().with_name(consent_path().name + ".lock")
    path.parent.mkdir(parents=True, exist_ok=True)
    handle = path.open("a+b")
    try:
        if sys.platform == "win32":
            import msvcrt
            msvcrt.locking(handle.fileno(), msvcrt.LK_LOCK, 1)
        yield
    finally:
        if sys.platform == "win32":
            import msvcrt
            try:
                msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
            except OSError:
                pass
        handle.close()


def _load_from_bytes(raw: Optional[bytes]) -> dict:
    if not raw:
        return {"mode": MODE_DENY, "granted_by": "", "granted_at": 0,
                "scopes": [], "version": 1, "restrictions": {"appClose": []}}
    try:
        data = json.loads(_dpapi(raw, protect=False).decode("utf-8"))
        if not isinstance(data, dict) or not all(k in data for k in REQUIRED_KEYS):
            raise ValueError("invalid consent policy")
        data.setdefault("restrictions", {"appClose": []})
        return data
    except Exception as exc:
        logger.warning("consent policy unreadable; failing closed (%s)", type(exc).__name__)
        return {"mode": MODE_DENY, "granted_by": "", "granted_at": 0,
                "scopes": [], "version": 1, "restrictions": {"appClose": []}}


def _read_consent_bytes() -> Optional[bytes]:
    path = consent_path()
    return path.read_bytes() if path.exists() else None


def _save_unlocked(policy: dict) -> None:
    path = consent_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(".tmp")
    tmp.write_bytes(_dpapi(json.dumps(policy).encode("utf-8"), protect=True))
    tmp.replace(path)


def save_policy(policy: dict) -> None:
    with _consent_lock():
        _save_unlocked(policy)


def mutate_policy(mutator) -> dict:
    """Read-modify-write under the consent lock; never overwrite concurrent changes."""
    with _consent_lock():
        policy = _load_from_bytes(_read_consent_bytes())
        result = mutator(policy)
        _save_unlocked(policy)
        return result


def consent_fingerprint() -> str:
    raw = _read_consent_bytes()
    return hashlib.sha256(raw or b"").hexdigest()


def _device_auth() -> tuple[str, str]:
    """Return (device_id, pairing_fingerprint) from the local DPAPI-protected pairing.

    Both values come only from local authenticated state. No request-supplied
    identity is ever accepted as proof of device or owner.
    """
    path = Path(os.environ["LOCALAPPDATA"]) / "Charlie" / "device.json"
    if not path.exists():
        return "", ""
    try:
        data = json.loads(_dpapi(path.read_bytes(), protect=False).decode("utf-8"))
        device_id = str(data.get("deviceId") or "")
        token = str(data.get("token") or "")
    except Exception:
        return "", ""
    if not device_id or not token:
        return "", ""
    return device_id, hashlib.sha256(token.encode("utf-8")).hexdigest()


def _computer_control(policy: dict) -> Optional[dict]:
    value = policy.get("computer_control")
    return value if isinstance(value, dict) else None


def _expiry_valid(authority: dict, now: int) -> bool:
    """Owner Mode requires a well-formed, positive, still-future expiry."""
    try:
        return int(authority.get("expires_at", 0)) > now
    except (TypeError, ValueError, OverflowError):
        return False


def _pairing_valid(authority: dict, device_id: str, *, now: Optional[int] = None) -> bool:
    """Reject stale, tampered or expired authority after re-pairing."""
    current = int(now if now is not None else time.time())
    try:
        version = int(authority.get("version", 0))
    except (TypeError, ValueError, OverflowError):
        return False
    if not authority.get("active") or version != _CC_VERSION or not _expiry_valid(authority, current):
        return False
    _, fingerprint = _device_auth()
    if not device_id or not fingerprint:
        return False
    return (str(authority.get("device_id")) == device_id
            and str(authority.get("pairing_fingerprint")) == fingerprint)


def computer_control_attestation(*, challenge: str = "", now: Optional[int] = None) -> Optional[dict]:
    """Return a device/owner-bound statement of the local standing authority, or None.

    Derived entirely from local protected state; request fields are never echoed
    back as identity. A verifier challenge adds a short-lived Ed25519 signature
    bound to owner, device, pairing, authority id, activation txn and operations.
    """
    authority = _computer_control(load_policy())
    if not authority:
        return None
    from charlie import revocation_tombstone as rt

    # A revoked authority can never produce a fresh, replayable attestation.
    if rt.is_locally_revoked(str(authority.get("authority_id", "")),
                             str(authority.get("activation_txn", ""))):
        return None
    device_id, fingerprint = _device_auth()
    if not device_id or not _pairing_valid(authority, device_id, now=now):
        return None
    operations = sorted(str(op) for op in authority.get("operations", []))
    if not operations or not set(operations).issubset(_CC_OPERATIONS):
        return None
    attestation = {
        "active": True,
        "authorityId": str(authority.get("authority_id")),
        "version": _CC_VERSION,
        "owner": str(authority.get("owner")),
        "deviceId": device_id,
        "grantedBy": str(authority.get("granted_by")),
        "grantedAt": int(authority.get("granted_at", 0)),
        "operations": operations,
    }
    if challenge:
        from charlie import owner_authority as oa

        signed = oa.sign_computer_control_attestation(
            {**attestation,
             "pairingFingerprint": fingerprint,
             "activationTxn": str(authority.get("activation_txn", "")),
             "spaceId": str(authority.get("space_id", ""))},
            challenge=challenge,
        )
        return {**attestation, "kind": "computerControlAttestation",
                "pairingFingerprint": fingerprint,
                "activationTxn": str(authority.get("activation_txn", "")),
                "spaceId": str(authority.get("space_id", "")),
                "alg": signed["alg"], "kid": signed["kid"], "nonce": signed["nonce"],
                "issuedAt": signed["issuedAt"], "expiresAt": signed["expiresAt"],
                "signature": signed["signature"]}
    return attestation


def _validate_activation_txn(value: object) -> str:
    """Normalize an optional durable activation transaction id. Empty stays valid."""
    txn = str(value or "")
    if txn and (len(txn) > 128 or not re.fullmatch(r"[A-Za-z0-9_-]+", txn)):
        raise ValueError("activation_txn must be a short opaque identifier")
    return txn


def grant_computer_control(*, owner: str, granted_by: str = "owner",
                           activation_txn: str = "", space_id: str = "",
                           challenge: str = "", owner_authorization: Optional[dict] = None,
                           owner_public_keys: Optional[dict] = None,
                           require_owner_authorization: Optional[bool] = None,
                           expires_at: int = 0) -> dict:
    """Activate one persistent, revocable computerControl authority. Owner action only.

    Phase 5.4: an explicit flag alone is insufficient when owner-authorization
    verification is required by the caller/gate.
    """
    if require_owner_authorization is None:
        # Secure default: proof is required unless an explicit development
        # environment declares otherwise. The CLI always passes it explicitly.
        require_owner_authorization = not (
            os.environ.get("NODE_ENV") == "development"
            and os.environ.get("CHARLIE_ENV") != "production"
        )
    owner_id = str(owner or "").strip()
    if not _OWNER_ID.fullmatch(owner_id):
        raise ValueError("owner must be a verified principal id")
    if not str(granted_by or "").strip():
        raise ValueError("granted_by is required")
    txn = _validate_activation_txn(activation_txn)
    device_id, fingerprint = _device_auth()
    if not device_id or not fingerprint:
        raise ValueError("no authenticated paired device; cannot grant computer control")
    if require_owner_authorization or owner_authorization is not None:
        from charlie import owner_authority as oa

        ok, reason = oa.verify_owner_activation_authorization(
            owner_authorization or {},
            public_keys=owner_public_keys or {},
            authenticated_owner=owner_id,
            authenticated_space_id=space_id,
            authenticated_device_id=device_id,
            expected_scopes={"computer_control"},
            challenge=challenge,
        )
        if not ok:
            oa.audit_authority_event({
                "event": "owner_verification_failed", "eventId": f"ovf-{txn or int(time.time())}",
                "owner": owner_id, "deviceId": device_id, "spaceId": space_id,
                "outcome": "denied", "reason": reason,
            })
            raise ValueError(f"owner authorization rejected: {reason}")
    def apply(policy: dict) -> dict:
        now = int(time.time())
        authority = {
            "authority_id": f"cc-{now}-{os.urandom(4).hex()}",
            "version": _CC_VERSION,
            "owner": owner_id,
            "device_id": device_id,
            "pairing_fingerprint": fingerprint,
            "granted_by": str(granted_by),
            "granted_at": now,
            "operations": sorted(_CC_OPERATIONS),
            "active": True,
            # A non-positive request becomes a bounded default, never "indefinite".
            "expires_at": (int(expires_at) if expires_at and int(expires_at) > 0
                           else now + _CC_DEFAULT_TTL_SECONDS),
            "revoked": False,
            # Stored atomically with the grant so recovery can revoke this exact
            # authority even if the caller crashes before reading authority_id.
            "activation_txn": txn,
            "space_id": str(space_id),
        }
        policy["computer_control"] = authority
        logger.info("computerControl authority granted | owner=%s device=%s", owner_id, device_id)
        from charlie import owner_authority as oa

        oa.audit_authority_event({
            "event": "grant_created", "eventId": f"gc-{authority['authority_id']}",
            "owner": owner_id, "deviceId": device_id, "authorityId": authority["authority_id"],
            "activationTxn": txn, "outcome": "allowed", "reason": "owner authorization verified",
        })
        oa.audit_authority_event({
            "event": "activation_success", "eventId": f"as-{authority['authority_id']}",
            "owner": owner_id, "deviceId": device_id, "authorityId": authority["authority_id"],
            "activationTxn": txn, "outcome": "allowed", "reason": "authority active",
        })
        return authority

    return mutate_policy(apply)


def revoke_computer_control(*, authority_id: Optional[str] = None,
                            activation_txn: Optional[str] = None) -> int:
    """Revoke only the computerControl authority, leaving all other permissions intact."""
    # F6: local denial is immediate; propagation to Ubuntu stays pending until
    # the durable event is acknowledged as delivered by the paired service.
    txn = _validate_activation_txn(activation_txn)
    from charlie import owner_authority as oa
    from charlie import revocation_tombstone as rt

    # Resolve the target before changing consent so the tombstone is durable
    # even if the local consent write fails or the process crashes afterwards.
    current = _computer_control(load_policy())
    target = None
    if current and current.get("active"):
        if not authority_id or str(current.get("authority_id")) == authority_id:
            if not txn or str(current.get("activation_txn") or "") == txn:
                target = current
    if target is None:
        return 0

    issued = int(time.time())
    event_id = f"rv-{target.get('authority_id')}-{issued}-{os.urandom(4).hex()}"
    device_id, fingerprint = _device_auth()
    rt.write_local_revocation({
        "eventId": event_id, "id": event_id,
        "authorityId": str(target.get("authority_id", "")),
        "activationTxn": str(target.get("activation_txn", "")),
        "userId": str(target.get("owner", "")),
        "spaceId": str(target.get("space_id", "")),
        "deviceId": device_id,
        "pairingId": fingerprint,
        "scopes": sorted(str(op) for op in target.get("operations", [])),
        "origin": "windows",
        "nonce": oa.b64u(os.urandom(18)),
        "issuedAt": issued,
        "expiresAt": issued + 300,
    })

    def apply(policy: dict) -> int:
        authority = _computer_control(policy)
        if not authority or not authority.get("active"):
            return 0
        if authority_id and str(authority.get("authority_id")) != authority_id:
            return 0
        if txn and str(authority.get("activation_txn") or "") != txn:
            return 0
        authority["active"] = False
        authority["revoked"] = True
        logger.info("computerControl authority revoked | id=%s txn=%s",
                    authority.get("authority_id"), authority.get("activation_txn"))
        from charlie import owner_authority as oa

        oa.audit_authority_event({
            "event": "revocation", "eventId": f"rv-{authority.get('authority_id')}-{int(time.time())}",
            "owner": str(authority.get("owner", "")),
            "deviceId": str(authority.get("device_id", "")),
            "authorityId": str(authority.get("authority_id", "")),
            "activationTxn": str(authority.get("activation_txn", "")),
            "outcome": "allowed", "reason": "explicit revoke-computer-control",
        })
        return 1

    return mutate_policy(apply)


def _computer_control_allows(method: str, device_id: str, *, now: Optional[int] = None) -> bool:
    """Fresh execution-time check; never caches, so revocation/expiry takes effect immediately."""
    if method not in _CC_OPERATIONS or not device_id:
        return False
    authority = _computer_control(load_policy())
    if not authority or not _pairing_valid(authority, device_id, now=now):
        return False
    from charlie import revocation_tombstone as rt

    if rt.is_locally_revoked(str(authority.get("authority_id", "")),
                             str(authority.get("activation_txn", ""))):
        return False
    return method in set(str(op) for op in authority.get("operations", []))


def set_standing(scopes: list[str], *, granted_by: str = "owner") -> dict:
    """Enable standing consent for explicit scopes. Owner action only."""
    def apply(policy: dict) -> dict:
        policy.update({
            "mode": MODE_STANDING,
            "granted_by": granted_by,
            "granted_at": int(time.time()),
            "scopes": sorted(set(str(s) for s in scopes)),
        })
        logger.info("standing consent enabled | scopes=%s by=%s", policy["scopes"], granted_by)
        return dict(policy)

    return mutate_policy(apply)


def set_bounded(scopes: list[str], *, granted_by: str = "owner") -> dict:
    def apply(policy: dict) -> dict:
        policy.update({
            "mode": MODE_BOUNDED,
            "granted_by": granted_by,
            "granted_at": int(time.time()),
            "scopes": sorted(set(str(s) for s in scopes)),
        })
        return dict(policy)

    return mutate_policy(apply)


def _app_close_grants(policy: dict) -> list[dict]:
    restrictions = policy.get("restrictions")
    if not isinstance(restrictions, dict):
        return []
    grants = restrictions.get("appClose")
    return [g for g in grants if isinstance(g, dict)] if isinstance(grants, list) else []


def _valid_grant(grant: dict, device_id: str, app: str, now: int) -> bool:
    return bool(
        grant.get("active", True)
        and str(grant.get("device_id", "")) == device_id
        and str(grant.get("app", "")).casefold() == app.casefold()
        and grant.get("operation") == "graceful_close"
        and int(grant.get("granted_at", 0)) <= now < int(grant.get("expires_at", 0))
        and str(grant.get("granted_by", "")).strip()
    )


def grant_app_close(*, device_id: str, app: str, minutes: int,
                    granted_by: str = "owner", activation_txn: str = "") -> dict:
    """Add one narrowly scoped, revocable, time-bounded appClose grant.

    Owner action only through the CLI below. Existing standing scopes are preserved.
    """
    if not _DEVICE_ID.fullmatch(str(device_id or "")):
        raise ValueError("device must be an exact paired device id")
    if not _APP_LABEL.fullmatch(str(app or "")):
        raise ValueError("app must be a plain application label")
    duration = int(minutes)
    if duration <= 0 or duration > _MAX_GRANT_MINUTES:
        raise ValueError(f"minutes must be between 1 and {_MAX_GRANT_MINUTES}")
    if not str(granted_by or "").strip():
        raise ValueError("granted_by is required")
    def apply(policy: dict) -> dict:
        policy.setdefault("restrictions", {}).setdefault("appClose", [])
        # The expiry window starts here, at actual activation, not at preparation.
        now = int(time.time())
        grant = {
            "grant_id": f"ac-{now}-{os.urandom(4).hex()}",
            "device_id": str(device_id),
            "app": str(app),
            "operation": "graceful_close",
            "granted_by": str(granted_by),
            "granted_at": now,
            "expires_at": now + duration * 60,
            "active": True,
            # Durable activation identity: lets recovery revoke exactly this grant
            # even when the caller never received the generated grant_id.
            "activation_txn": str(activation_txn),
        }
        policy["restrictions"]["appClose"].append(grant)
        logger.info("scoped appClose grant added | app=%s expires_at=%s", grant["app"], grant["expires_at"])
        return grant

    return mutate_policy(apply)


def revoke_app_close(*, grant_id: Optional[str] = None,
                     device_id: Optional[str] = None, app: Optional[str] = None) -> int:
    """Revoke matching appClose grants without touching any other permission."""
    def apply(policy: dict) -> int:
        grants = _app_close_grants(policy)
        matched = 0
        for grant in grants:
            if grant_id and str(grant.get("grant_id")) != grant_id:
                continue
            if device_id and str(grant.get("device_id")) != device_id:
                continue
            if app and str(grant.get("app", "")).casefold() != app.casefold():
                continue
            grant["active"] = False
            matched += 1
        if matched:
            logger.info("scoped appClose grants revoked | count=%s", matched)
        return matched

    return mutate_policy(apply)


def revoke_app_close_by_txn(activation_txn: str) -> int:
    """Revoke only grants created by one activation transaction. Never touches others."""
    txn = str(activation_txn or "")
    if not txn or len(txn) > 128 or not re.fullmatch(r"[A-Za-z0-9_-]+", txn):
        raise ValueError("activation_txn must be a short opaque identifier")

    def apply(policy: dict) -> int:
        matched = 0
        for grant in _app_close_grants(policy):
            if str(grant.get("activation_txn") or "") != txn:
                continue
            grant["active"] = False
            matched += 1
        if matched:
            logger.info("scoped appClose grants revoked by activation txn | count=%s", matched)
        return matched

    return mutate_policy(apply)


def revoke() -> None:
    """Instantly revoke standing consent. Next request fails closed."""
    with _consent_lock():
        path = consent_path()
        if path.exists():
            path.unlink()
    logger.info("device consent revoked")


def audit_decision(request: dict, allowed: bool, reason: str) -> None:
    path = Path(os.environ["LOCALAPPDATA"]) / "Charlie" / "consent-audit.jsonl"
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        record = {"ts": int(time.time()), "method": request.get("method"),
                  "bot_id_len": len(str(request.get("botId", ""))),
                  "run_id_len": len(str(request.get("runId", ""))),
                  "device_id": str(request.get("_device_id", "")),
                  "app": str(request.get("app", "")),
                  "allowed": allowed, "reason": reason[:200]}
        with path.open("a", encoding="utf-8") as f:
            f.write(json.dumps(record, separators=(",", ":")) + "\n")
    except Exception:
        pass


def decide(request: dict) -> tuple[bool, str]:
    """Return (allowed, reason). Fails closed on anything unknown/sensitive."""
    method = request.get("method", "")
    policy = load_policy()
    now = int(time.time())
    mode = policy.get("mode", MODE_DENY)

    from charlie import revocation_tombstone as rt

    authority = _computer_control(policy)
    locally_revoked = bool(
        authority and rt.is_locally_revoked(
            str(authority.get("authority_id", "")),
            str(authority.get("activation_txn", "")),
        )
    )
    claimed_id = str(request.get("authorityId") or "")
    claimed_txn = str(request.get("activationTxn") or request.get("authorityTxn") or "")
    if (claimed_id or claimed_txn) and rt.is_locally_revoked(claimed_id, claimed_txn):
        locally_revoked = True
    # Unrelated scoped grants stay valid; only the revoked authority's own paths
    # fail closed. appClose also routes through _computer_control_allows below.
    if locally_revoked and ((method in _CC_OPERATIONS and method != "appClose") or claimed_id):
        audit_decision(request, False, "computerControl locally revoked")
        return False, "computerControl authority locally revoked"

    # Absolute refusals regardless of mode — never autonomous.
    if method in {"stop", "destroy", "exportWorkspace"}:
        return False, "destructive method always requires fresh consent"
    argv = " ".join(str(a).lower() for a in request.get("command", {}).get("argv", []))
    if any(token in argv for token in ("uac", "runas", "bypassuac", "-enc", "-encodedcommand", "invoke-expression", "iex ")):
        return False, "elevation/encoded-command always refused"
    content = str(request.get("file", {}).get("content", "")).lower()
    if "password" in content or "api_key" in content or "token=" in content:
        return False, "credential-like file content refused"

    # appClose is never covered by a generic scope. It needs one matching, active,
    # unexpired, device-bound, app-specific grant, and the local gateway injects
    # the trusted device id before this call.
    if method == "appClose":
        if any(request.get(field) for field in _APP_CLOSE_FORCE_FIELDS):
            audit_decision(request, False, "appClose forced termination refused")
            return False, "forced termination or dialog dismissal refused"
        device_id = str(request.get("_device_id", ""))
        app = str(request.get("app", "")).strip()
        if not device_id or not _APP_LABEL.fullmatch(app):
            audit_decision(request, False, "appClose identity missing")
            return False, "appClose requires verified device and app identity"
        for grant in _app_close_grants(policy):
            if _valid_grant(grant, device_id, app, now):
                audit_decision(request, True, "appClose scoped grant " + str(grant.get("grant_id")))
                return True, "scoped appClose grant"
        if _computer_control_allows("appClose", device_id, now=now):
            audit_decision(request, True, "computerControl standing authority")
            return True, "owner computerControl standing authority"
        audit_decision(request, False, "appClose no matching scoped grant")
        return False, "no matching scoped appClose grant"

    # Persistent owner authority for routine app/window control. Checked fresh at
    # every decision and bound to the locally authenticated device and pairing.
    if method in _CC_OPERATIONS:
        device_id = str(request.get("_device_id", ""))
        if device_id and _computer_control_allows(method, device_id, now=now):
            audit_decision(request, True, "computerControl standing authority")
            return True, "owner computerControl standing authority"

    if mode == MODE_STANDING:
        scopes = set(policy.get("scopes", []))
        allowed_methods = {"environment", "isRunning", "snapshot", "provision", "prepare",
                           "listFiles", "readFile", "screenObserve"}
        if "shell" in scopes and method == "execute":
            allowed_methods.add("execute")
        if "files" in scopes:
            allowed_methods.add("writeFile")
        if "screen" in scopes:
            allowed_methods.add("screenAct")
        if "apps" in scopes:
            allowed_methods.update({"appDiscover", "appVerify", "appLaunch", "appFocus",
                                    "windowList", "windowManage"})
        # Browser is an explicit opt-in scope: shell/screen/apps never imply it.
        if "browser" in scopes:
            allowed_methods.update({"browserObserve", "browserFind", "browserAct", "browserSession"})
        if method in allowed_methods:
            audit_decision(request, True, f"standing:{','.join(sorted(scopes))}")
            return True, f"owner standing consent ({','.join(sorted(scopes))})"
        audit_decision(request, False, "standing scope miss")
        return False, "not in standing consent scopes"

    if mode == MODE_BOUNDED:
        scopes = set(policy.get("scopes", []))
        if method in {"environment", "isRunning", "snapshot", "provision", "prepare",
                      "listFiles", "readFile", "screenObserve", "screenAct"} and "screen" in scopes:
            audit_decision(request, True, "bounded:screen")
            return True, "bounded consent"
        if method == "execute" and "shell" in scopes:
            audit_decision(request, True, "bounded:shell")
            return True, "bounded consent"
        if method in {"appDiscover", "appVerify", "appLaunch", "appFocus",
                      "windowList", "windowManage"} and "apps" in scopes:
            audit_decision(request, True, "bounded:apps")
            return True, "bounded consent"
        if method == "writeFile" and "files" in scopes:
            audit_decision(request, True, "bounded:files")
            return True, "bounded consent"
        if "browser" in scopes and method.startswith("browser"):
            audit_decision(request, True, "bounded:browser")
            return True, "bounded browser consent"
        audit_decision(request, False, "bounded scope miss")
        return False, "not in bounded consent scopes"

    audit_decision(request, False, "no policy")
    return False, "no owner consent configured (default deny)"


def main(argv: Optional[list[str]] = None) -> int:
    parser = argparse.ArgumentParser(prog="charlie.consent_policy", allow_abbrev=False)
    sub = parser.add_subparsers(dest="action", required=True)

    grant = sub.add_parser("grant-app-close", help="create one scoped appClose grant (owner action)")
    grant.add_argument("--device", required=True, help="exact paired device id")
    grant.add_argument("--app", required=True, help="exact application label")
    grant.add_argument("--minutes", type=int, required=True, help="validity period in minutes")
    grant.add_argument("--granted-by", default="owner")
    grant.add_argument("--activation-txn", default="",
                       help="durable transaction id for targeted failure recovery")
    grant.add_argument("--confirm-explicit-owner-grant", action="store_true",
                       help="required explicit confirmation for this specific grant")

    revoke_parser = sub.add_parser("revoke-app-close", help="revoke scoped appClose grants")
    revoke_parser.add_argument("--grant-id")
    revoke_parser.add_argument("--device")
    revoke_parser.add_argument("--app")
    revoke_parser.add_argument("--activation-txn",
                               help="revoke only grants from this activation transaction")

    cc_grant = sub.add_parser("grant-computer-control",
                              help="activate persistent owner computerControl authority")
    cc_grant.add_argument("--owner", required=True, help="verified owner principal id")
    cc_grant.add_argument("--granted-by", default="owner")
    cc_grant.add_argument("--activation-txn", default="",
                          help="durable transaction id stored atomically with the grant")
    cc_grant.add_argument("--space", default="", help="target workspace/space id")
    cc_grant.add_argument("--challenge", default="", help="single-use activation challenge")
    cc_grant.add_argument("--expires-at", type=int, default=0,
                          help="epoch-second expiry for the local authority; 0 uses the bounded default")
    cc_grant.add_argument("--owner-proof", default="", help="JSON owner activation authorization")
    cc_grant.add_argument("--owner-public-key", default="",
                          help="JSON map of trusted key id to base64url public key")
    cc_grant.add_argument("--allow-unverified-owner", action="store_true",
                          help="explicit legacy escape hatch; owner proof is required by default")
    cc_grant.add_argument("--require-owner-proof", action="store_true",
                          help="explicitly require proof; proof is required by default regardless")
    cc_grant.add_argument("--confirm-explicit-owner-grant", action="store_true",
                          help="required explicit confirmation for this authority")
    cc_revoke = sub.add_parser("revoke-computer-control",
                               help="revoke only the computerControl authority")
    cc_revoke.add_argument("--authority-id")
    cc_revoke.add_argument("--activation-txn",
                           help="revoke only the authority from this activation transaction")
    sub.add_parser("computer-control-status", help="print the local attestation or inactive state")

    args = parser.parse_args(argv)
    if args.action == "grant-app-close":
        if not args.confirm_explicit_owner_grant:
            parser.error("refusing to grant without --confirm-explicit-owner-grant")
        result = grant_app_close(device_id=args.device, app=args.app, minutes=args.minutes,
                                 granted_by=args.granted_by,
                                 activation_txn=args.activation_txn)
        print(json.dumps(result, separators=(",", ":")))
        return 0
    if args.action == "grant-computer-control":
        from charlie import owner_authority as oa

        oa.assert_production_bypass_disabled(argv, os.environ)
        if not args.confirm_explicit_owner_grant:
            parser.error("refusing to grant without --confirm-explicit-owner-grant")
        origin, reason = oa.authorize_owner_run_origin(
            args.owner, args.space,
            lambda nonce, now=None: oa._OWNER_REPLAY_GUARD.consume(nonce, now=now),
        )
        if origin != "owner":
            raise ValueError(f"owner identity not established: {reason}")
        oa.assert_production_bypass_disabled(argv, os.environ, origin)
        explicit_dev = (os.environ.get("NODE_ENV") == "development"
                        and os.environ.get("CHARLIE_ENV") != "production")
        if args.owner_public_key and not explicit_dev:
            raise ValueError("caller-supplied owner keys are only allowed in explicit development")
        proof = json.loads(args.owner_proof) if args.owner_proof else None
        keys = json.loads(args.owner_public_key) if args.owner_public_key else oa.load_enrolled_owner_keys()
        require_proof = (args.require_owner_proof
                         or (not args.allow_unverified_owner
                             and os.environ.get("CHARLIE_ALLOW_UNVERIFIED_OWNER") != "1"))
        result = grant_computer_control(
            owner=args.owner, granted_by=args.granted_by, activation_txn=args.activation_txn,
            space_id=args.space, challenge=args.challenge, owner_authorization=proof,
            owner_public_keys=keys, require_owner_authorization=require_proof,
            expires_at=args.expires_at,
        )
        print(json.dumps(result, separators=(",", ":")))
        return 0
    if args.action == "revoke-computer-control":
        count = revoke_computer_control(authority_id=args.authority_id,
                                        activation_txn=args.activation_txn)
        print(json.dumps({"revoked": count}, separators=(",", ":")))
        return 0
    if args.action == "computer-control-status":
        print(json.dumps(computer_control_attestation() or {"active": False},
                         separators=(",", ":")))
        return 0
    if args.activation_txn:
        count = revoke_app_close_by_txn(args.activation_txn)
    else:
        count = revoke_app_close(grant_id=args.grant_id, device_id=args.device, app=args.app)
    print(json.dumps({"revoked": count}, separators=(",", ":")))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

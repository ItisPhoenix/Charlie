"""Interop verifier driven by the TypeScript signDirective test.

Not a pytest module (name does not start with ``test_``). It reads one JSON
payload with a TypeScript-generated envelope and reports boolean outcomes from
the real Python ``revocation_tombstone.verify_directive`` implementation.
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from charlie import owner_authority as oa  # noqa: E402
from charlie import revocation_tombstone as rt  # noqa: E402


def main() -> None:
    payload = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
    envelope = str(payload["envelope"])
    public_key = str(payload["publicKey"])
    expected = payload["expected"]
    now = int(payload["now"])

    results = {
        "valid": rt.verify_directive(envelope, public_key, now, expected) is not None,
    }

    obj = json.loads(oa.unb64u(envelope).decode("utf-8"))
    obj["deviceId"] = "tampered-device"
    tampered = oa.b64u(oa.canonical_json(obj).encode("utf-8"))
    results["modifiedPayload"] = rt.verify_directive(tampered, public_key, now, expected) is None

    results["wrongKey"] = (
        rt.verify_directive(envelope, str(payload["wrongPublicKey"]), now, expected) is None
    )
    results["expired"] = rt.verify_directive(envelope, public_key, int(payload["expiredNow"]), expected) is None
    results["identityMismatch"] = (
        rt.verify_directive(envelope, public_key, now, {**expected, "userId": "other-user"}) is None
    )
    print(json.dumps(results, sort_keys=True))


if __name__ == "__main__":
    main()

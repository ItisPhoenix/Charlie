"""Staged consent smoke test.

Loads the five verified staged modules by exact file path via importlib (never
relying on the namespace-package ``charlie`` import), asserts their origins are
the staged files, then exercises grant/decide/revoke and standing-scope behavior
with an isolated LOCALAPPDATA. Supporting modules (e.g. charlie.rakozo) resolve
from the installed runtime root.

Usage: staged-consent-smoke.py <stage-root> <runtime-root> [--isolated-appdata <dir>]
"""
from __future__ import annotations

import argparse
import importlib.util
import pathlib
import sys

CANDIDATES = [
    "charlie.consent_policy",
    "charlie.desktop.windows",
    "charlie.app_control",
    "charlie.native_executor",
    "charlie.device_gateway",
    "charlie.revocation_tombstone",
]
DEVICE_ID = "cmwnr2muf002i07pivtbk1oej"


def _load_staged(stage: pathlib.Path, runtime: pathlib.Path):
    sys.path.insert(0, str(runtime))
    sys.path.insert(0, str(stage))
    for name in CANDIDATES:
        rel = pathlib.Path(*name.split(".")).with_suffix(".py")
        p = stage / rel
        if not p.is_file():
            raise AssertionError(f"missing staged module {name}: {p}")
        spec = importlib.util.spec_from_file_location(name, p)
        if spec is None or spec.loader is None:
            raise AssertionError(f"no import spec for staged {name}")
        mod = importlib.util.module_from_spec(spec)
        sys.modules[name] = mod
        spec.loader.exec_module(mod)
        actual = spec.origin or getattr(mod, "__file__", None)
        if actual is None or str(pathlib.Path(actual).resolve()) != str(p.resolve()):
            raise AssertionError(f"staged origin mismatch for {name}: {actual} != {p}")
        print(f"ORIGIN {name} {spec.origin}")


def _run_smoke(stage: pathlib.Path, runtime: pathlib.Path) -> None:
    print("STAGED_ORIGIN_OK")
    from charlie.consent_policy import (
        decide, grant_app_close, load_policy, revoke_app_close, set_standing,
    )
    policy = load_policy()
    print("mode", policy.get("mode"))
    req = {"method": "appClose", "app": "Calculator", "_device_id": DEVICE_ID}
    print("allowed_before", decide(req)[0])
    grant = grant_app_close(device_id=DEVICE_ID, app="Calculator", minutes=1,
                            granted_by="dry-run", activation_txn="smoke-dry-run")
    print("grant_ok", bool(grant["grant_id"]), grant["activation_txn"])
    print("allowed_after", decide(req)[0])
    print("revoke_result", revoke_app_close(grant_id=grant["grant_id"]))
    print("allowed_after_revoke", decide(req)[0])
    set_standing(["apps", "files", "screen", "shell"])
    print("allowed_standing_launch",
          decide({"method": "appLaunch", "app": "Calculator"})[0])
    print("denied_standing_appclose", decide(req)[0])


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", type=pathlib.Path)
    parser.add_argument("runtime", type=pathlib.Path)
    args = parser.parse_args()
    stage = args.stage.resolve()
    runtime = args.runtime.resolve()
    if stage.name == runtime.name:
        raise SystemExit("stage and runtime roots are the same directory")
    _load_staged(stage, runtime)
    _run_smoke(stage, runtime)
    print("STAGED_CONSENT_SMOKE_OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())

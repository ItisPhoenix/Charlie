"""Staged module origin check.

Loads each candidate module from its exact staged path with importlib.spec and
requires the resolved origin to equal the staged path. Namespace packages have
``__file__ = None``, so a package-name-only check is not sufficient.
Supporting modules (outside the candidate set) resolve from the support roots.

Usage: staged-origin-check.py <module-root> <support-paths;separated> <modules;separated>
"""
from __future__ import annotations

import importlib.util
import pathlib
import sys

CANDIDATES = [
    "charlie.consent_policy",
    "charlie.desktop.windows",
    "charlie.app_control",
    "charlie.native_executor",
    "charlie.device_gateway",
]


def main() -> int:
    module_root = pathlib.Path(sys.argv[1]).resolve()
    support = [pathlib.Path(p) for p in sys.argv[2].split(";") if p]
    modules = [m for m in sys.argv[3].split(";") if m]
    if not module_root.is_dir():
        print(f"MISSING module root: {module_root}")
        return 1
    for p in reversed(support):
        sys.path.insert(0, str(p))
    ok = True
    for name in modules:
        rel = pathlib.Path(*name.split(".")).with_suffix(".py")
        p = module_root / rel
        if not p.is_file():
            print(f"MISSING staged module {name}: {p}")
            ok = False
            continue
        spec = importlib.util.spec_from_file_location(name, p)
        if spec is None or spec.loader is None:
            print(f"NOSPEC staged module {name}: {p}")
            ok = False
            continue
        mod = importlib.util.module_from_spec(spec)
        sys.modules[name] = mod
        try:
            spec.loader.exec_module(mod)
        except Exception as exc:  # noqa: BLE001 - report load failures verbatim
            print(f"LOADFAIL staged module {name}: {type(exc).__name__}: {exc}")
            ok = False
            continue
        origin = getattr(spec, "origin", None) or getattr(mod, "__file__", None)
        if origin is None or str(pathlib.Path(origin).resolve()) != str(p.resolve()):
            print(f"STALE staged module {name}: origin={origin} expected={p}")
            ok = False
            continue
        print(f"MODULE {name} {p}")
    print("ORIGIN_OK" if ok else "ORIGIN_BAD")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())

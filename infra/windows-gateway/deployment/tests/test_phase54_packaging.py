"""Phase 5.4 deployment-packaging regression tests (TEST/MOCK).

Verifies that modules dynamically imported by the Windows gateway are present in
the installation package and covered by every release manifest and the legacy
installer's hardcoded expected-file map. All hashes are recomputed from files.
"""
from __future__ import annotations

import ast
import hashlib
import json
import re
from pathlib import Path

def _gateway_root(start: Path) -> Path:
    """Discover the gateway root from either test location via its distinctive files."""
    for candidate in (start, *start.parents):
        if ((candidate / "deployment" / "windows-deploy.ps1").is_file()
                and (candidate / "charlie" / "device_gateway.py").is_file()):
            return candidate
    raise AssertionError(f"gateway root not found from {start}")


ROOT = _gateway_root(Path(__file__).resolve().parent)
DEP = ROOT / "deployment"
INSTALL = DEP / "windows-install"
REPO = ROOT.parent.parent
MODULE_REL = "charlie/revocation_tombstone.py"
WINDOWS_MODULE_REL = "windows-install/" + MODULE_REL
SOURCE_MODULE_REL = "infra/windows-gateway/" + MODULE_REL
MANIFESTS = (
    "windows-gateway-manifest.json",
    "windows-phase54-manifest.json",
    "windows-manifest.json",
)


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _artifacts(name: str) -> dict[str, str]:
    data = json.loads((DEP / name).read_text(encoding="utf-8"))
    return {row["artifact"]: row["sha256"].lower() for row in data}


def _resolve(rel: str) -> Path:
    for base in (INSTALL, DEP, REPO):
        candidate = base / rel
        if candidate.is_file():
            return candidate
    raise AssertionError(f"artifact not found: {rel}")


def _sums() -> dict[str, str]:
    pairs: dict[str, str] = {}
    for line in (DEP / "SHA256SUMS.txt").read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        parts = line.split("  ", 1)
        if len(parts) == 2 and re.fullmatch(r"[0-9a-f]{64}", parts[0].strip()):
            pairs[parts[1].strip()] = parts[0].strip().lower()
    return pairs


def test_gateway_manifest_includes_required_module() -> None:
    artifacts = _artifacts("windows-gateway-manifest.json")
    assert MODULE_REL in artifacts
    assert artifacts[MODULE_REL] == _sha(INSTALL / MODULE_REL)


def test_phase54_manifest_includes_required_module() -> None:
    artifacts = _artifacts("windows-phase54-manifest.json")
    assert MODULE_REL in artifacts
    assert artifacts[MODULE_REL] == _sha(INSTALL / MODULE_REL)


def test_windows_manifest_includes_required_module() -> None:
    artifacts = _artifacts("windows-manifest.json")
    assert WINDOWS_MODULE_REL in artifacts
    assert artifacts[WINDOWS_MODULE_REL] == _sha(INSTALL / MODULE_REL)


def test_legacy_installer_includes_required_module() -> None:
    text = (DEP / "windows-deploy.ps1").read_text(encoding="utf-8")
    expected = re.search(
        r'"charlie\\revocation_tombstone\.py"\s*=\s*"([0-9a-f]{64})"', text, re.IGNORECASE,
    )
    assert expected is not None
    assert expected.group(1).lower() == _sha(INSTALL / MODULE_REL)
    compile_block = text[text.index("Invoke-StagedCompile"):]
    assert "charlie\\revocation_tombstone.py" in compile_block


def test_sha256sums_covers_every_deployable_module_copy() -> None:
    sums = _sums()
    for rel in (MODULE_REL, WINDOWS_MODULE_REL, SOURCE_MODULE_REL):
        assert rel in sums
        assert sums[rel] == _sha(_resolve(rel))


def test_all_manifest_checksums_match_actual_files() -> None:
    for rel, want in _sums().items():
        assert _sha(_resolve(rel)) == want, rel
    for name in MANIFESTS:
        for rel, want in _artifacts(name).items():
            assert _sha(_resolve(rel)) == want, f"{name}: {rel}"


def test_dynamic_gateway_imports_are_installed_and_manifested() -> None:
    tree = ast.parse((ROOT / "charlie" / "device_gateway.py").read_text(encoding="utf-8"))
    names: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.ImportFrom) and node.module == "charlie":
            names.update(alias.name for alias in node.names)
    assert "revocation_tombstone" in names
    covered: set[str] = set()
    for name in MANIFESTS:
        covered.update(_artifacts(name))
    installer = (DEP / "windows-deploy.ps1").read_text(encoding="utf-8")
    for name in sorted(names):
        rel = f"charlie/{name}.py"
        assert (INSTALL / rel).is_file(), rel
        assert rel in covered or "windows-install/" + rel in covered, rel
    # The new module must be in both current component manifests and the legacy map.
    assert MODULE_REL in _artifacts("windows-gateway-manifest.json")
    assert MODULE_REL in _artifacts("windows-phase54-manifest.json")
    assert "charlie\\revocation_tombstone.py" in installer

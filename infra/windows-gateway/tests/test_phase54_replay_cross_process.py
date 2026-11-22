"""FileReplayGuard tests driven by real, separate Python processes (TEST/MOCK).

Each worker is a fresh interpreter; no in-process state or thread is shared with
the parent, so a success requires a genuinely cross-process exclusive claim.
"""
from __future__ import annotations

import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path

from charlie import owner_authority as oa

_GATEWAY_ROOT = str(Path(__file__).resolve().parent.parent)
_NONCE = "nonce-cross-process-abcdef123"

_WORKER = """
import hashlib, json, os, sys, time
from charlie import owner_authority as oa
directory, nonce, now, mode = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4]
guard = oa.FileReplayGuard(directory, ttl_seconds=600)
if mode == "claim_then_exit":
    print(json.dumps({"ok": guard.consume(nonce, now=now), "pid": os.getpid()}), flush=True)
    os._exit(0)
if mode == "hold_lock":
    digest = hashlib.sha256(nonce.encode("utf-8")).hexdigest()
    guard.directory.mkdir(parents=True, exist_ok=True)
    with guard._lock, oa._exclusive_file_lock(guard.directory / (digest + ".lock")):
        print(json.dumps({"locked": True, "pid": os.getpid()}), flush=True)
        time.sleep(20)
    os._exit(0)
print(json.dumps({"ok": guard.consume(nonce, now=now), "pid": os.getpid()}), flush=True)
"""


def _worker_env() -> dict:
    env = os.environ.copy()
    env["PYTHONPATH"] = _GATEWAY_ROOT + os.pathsep + env.get("PYTHONPATH", "")
    return env


def _run_worker(directory: Path, nonce: str, now: int = 1000, mode: str = "consume") -> dict:
    proc = subprocess.run(
        [sys.executable, "-c", _WORKER, str(directory), nonce, str(now), mode],
        cwd=_GATEWAY_ROOT, env=_worker_env(), capture_output=True, text=True, timeout=60,
    )
    assert proc.returncode == 0, proc.stderr
    return json.loads(proc.stdout.strip().splitlines()[-1])


def test_concurrent_processes_spend_same_nonce_exactly_once(tmp_path):
    directory = tmp_path / "replay"
    procs = [
        subprocess.Popen(
            [sys.executable, "-c", _WORKER, str(directory), _NONCE, "1000", "consume"],
            cwd=_GATEWAY_ROOT, env=_worker_env(), stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, text=True,
        )
        for _ in range(8)
    ]
    results = []
    for proc in procs:
        out, err = proc.communicate(timeout=60)
        assert proc.returncode == 0, err
        results.append(json.loads(out.strip().splitlines()[-1]))
    assert sum(bool(r["ok"]) for r in results) == 1
    assert len({r["pid"] for r in results}) == 8


def test_restart_process_sees_prior_claim_and_expiry(tmp_path):
    directory = tmp_path / "replay"
    assert _run_worker(directory, _NONCE, 1000)["ok"] is True
    assert _run_worker(directory, _NONCE, 1000)["ok"] is False
    assert oa.FileReplayGuard(directory).consume(_NONCE, now=1000) is False
    assert _run_worker(directory, _NONCE, 1700)["ok"] is True


def test_interrupted_claiming_process_blocks_replay(tmp_path):
    directory = tmp_path / "replay"
    nonce = "nonce-interrupted-abcdef1234"
    assert _run_worker(directory, nonce, 1000, "claim_then_exit")["ok"] is True
    assert _run_worker(directory, nonce, 1000)["ok"] is False


def test_killed_lock_holder_does_not_block_next_process(tmp_path):
    directory = tmp_path / "replay"
    nonce = "nonce-holder-abcdef123456"
    holder = subprocess.Popen(
        [sys.executable, "-c", _WORKER, str(directory), nonce, "1000", "hold_lock"],
        cwd=_GATEWAY_ROOT, env=_worker_env(), stdout=subprocess.PIPE,
        stderr=subprocess.PIPE, text=True,
    )
    try:
        assert json.loads(holder.stdout.readline())["locked"] is True
    finally:
        holder.kill()
        holder.communicate(timeout=10)
    assert _run_worker(directory, "nonce-after-kill-abcdef123", 1000)["ok"] is True


def test_partial_claim_file_fails_closed_without_deletion(tmp_path):
    directory = tmp_path / "replay"
    directory.mkdir()
    nonce = "nonce-partial-abcdef123456"
    digest = hashlib.sha256(nonce.encode("utf-8")).hexdigest()
    claim = directory / f"{digest}.json"
    claim.write_text('{"nonce": "nonce-partial-abcdef', encoding="utf-8")
    assert oa.FileReplayGuard(directory).consume(nonce, now=1000) is False
    assert claim.read_text(encoding="utf-8").startswith('{"nonce"')
    assert _run_worker(directory, nonce, 1000)["ok"] is False


def test_storage_error_fails_closed(tmp_path):
    blocker = tmp_path / "not-a-directory"
    blocker.write_text("x", encoding="utf-8")
    guard = oa.FileReplayGuard(blocker / "replay")
    assert guard.consume("nonce-storage-abcdef123456", now=1000) is False


def test_replay_ttl_never_shorter_than_proof_ttl(tmp_path):
    guard = oa.FileReplayGuard(tmp_path / "replay", ttl_seconds=1)
    assert guard.ttl_seconds >= oa._AUTHORIZATION_TTL_SECONDS


def test_expired_authorization_never_reaches_replay_guard():
    key = oa.generate_signing_key()
    payload = oa.create_owner_activation_authorization(
        owner="user-owner-1", space_id="space-1", device_id="test-device-owner-activation-001",
        scopes=("computer_control",), challenge="challenge-abcdef123456",
        correlation_id="corr-abcdef123456", ttl_seconds=-1,
        private_pem=key["privatePem"], key_id=key["kid"], now=1000,
    )

    class Spy:
        calls = 0

        def consume(self, nonce, *, now=None):
            self.calls += 1
            return True

    spy = Spy()
    ok, reason = oa.verify_owner_activation_authorization(
        payload, public_keys={key["kid"]: key["publicKey"]},
        authenticated_owner="user-owner-1", authenticated_space_id="space-1",
        authenticated_device_id="test-device-owner-activation-001",
        expected_scopes={"computer_control"}, challenge="challenge-abcdef123456",
        now=1000, guard=spy,
    )
    assert not ok and spy.calls == 0

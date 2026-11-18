"""LAN-first connection tests (TEST/MOCK; no network or Gateway start)."""
from __future__ import annotations

import asyncio
import socket
import ssl

import pytest

from charlie import device_gateway as dg

PAIRED = "paired.example.test"
LAN_HOST = "192.0.2.10"
LAN_PORT = 9443
URL = f"https://{PAIRED}:8443"


class FakeResponse:
    def __init__(self, status):
        self.status_code = status


class FakeStatus(Exception):
    def __init__(self, status):
        self.response = FakeResponse(status)


class FakeExit:
    async def __call__(self, *args):
        return False


def gateway(monkeypatch):
    monkeypatch.setattr(dg, "load_device_state", lambda: {
        "deviceId": "device-1", "url": URL, "token": "not-a-real-token"})
    return dg.DeviceGateway()


def capture_connect(monkeypatch, recorded, *, on_enter=None):
    class Connect:
        def __init__(self, *args, **kwargs):
            recorded["url"] = args[0]
            recorded.update(kwargs)

        async def __aenter__(self):
            if on_enter:
                on_enter()
            return object()

        async def __aexit__(self, *args):
            return False

    monkeypatch.setattr(dg.websockets, "connect", Connect)


def run_connect(gw):
    async def run():
        async with gw._connect():
            pass

    asyncio.run(run())


def test_lan_endpoint_parses_env_and_rejects_credentials(monkeypatch):
    monkeypatch.setenv(dg.LAN_ENDPOINT_ENV, f"{LAN_HOST}:{LAN_PORT}")
    assert dg.lan_endpoint() == (LAN_HOST, LAN_PORT)
    monkeypatch.setenv(dg.LAN_ENDPOINT_ENV, f"user:pass@{LAN_HOST}:{LAN_PORT}")
    assert dg.lan_endpoint() is None
    monkeypatch.setenv(dg.LAN_ENDPOINT_ENV, f"{LAN_HOST}/api:{LAN_PORT}")
    assert dg.lan_endpoint() is None


def test_no_global_dns_modification_and_custom_port(monkeypatch):
    gw = gateway(monkeypatch)
    monkeypatch.setattr(dg, "lan_endpoint", lambda: (LAN_HOST, LAN_PORT))
    recorded = {}
    before = socket.getaddrinfo
    capture_connect(monkeypatch, recorded)

    run_connect(gw)
    assert socket.getaddrinfo is before  # resolver untouched
    assert not hasattr(dg, "socket")  # no global DNS shim in gateway module
    assert recorded["host"] == LAN_HOST
    assert recorded["port"] == LAN_PORT  # configured port actually used
    assert recorded["proxy"] is False  # no proxy for LAN


def test_verified_tls_identity_preserved(monkeypatch):
    gw = gateway(monkeypatch)
    monkeypatch.setattr(dg, "lan_endpoint", lambda: (LAN_HOST, LAN_PORT))
    recorded = {}
    capture_connect(monkeypatch, recorded)

    run_connect(gw)
    assert recorded["url"] == f"wss://{PAIRED}:8443/api/devices/connect"
    assert "server_hostname" not in recorded  # URI host used for SNI/cert
    assert "ssl" not in recorded or recorded["ssl"] is not False


def test_concurrent_unrelated_dns_lookup_is_unaffected(monkeypatch):
    gw = gateway(monkeypatch)
    monkeypatch.setattr(dg, "lan_endpoint", lambda: (LAN_HOST, LAN_PORT))
    seen = {}

    def unrelated_lookup():
        seen["address"] = socket.getaddrinfo("unrelated.example.test", 443)

    recorded = {}
    capture_connect(monkeypatch, recorded, on_enter=unrelated_lookup)
    sentinel = [("REAL", 0, 0, "", ("203.0.113.10", 443))]
    monkeypatch.setattr(socket, "getaddrinfo", lambda *a, **k: sentinel)

    run_connect(gw)
    assert seen["address"] == sentinel


def collect(gw, monkeypatch, outcomes):
    monkeypatch.setattr(dg, "lan_endpoint", lambda: (LAN_HOST, LAN_PORT))
    attempted = []

    async def open_connection(*, lan=None, open_timeout=15):
        attempted.append((lan, open_timeout))
        outcome = outcomes.pop(0)
        if isinstance(outcome, Exception):
            raise outcome
        return outcome, FakeExit()

    monkeypatch.setattr(gw, "_open_connection", open_connection)
    return attempted


def test_lan_failure_falls_back_to_paired(monkeypatch):
    gw = gateway(monkeypatch)
    attempted = collect(gw, monkeypatch, [OSError("lan unavailable"), object()])
    run_connect(gw)
    assert attempted == [((LAN_HOST, LAN_PORT), 5), (None, 15)]


def test_auth_rejection_stops_without_fallback(monkeypatch):
    gw = gateway(monkeypatch)
    attempted = collect(gw, monkeypatch, [FakeStatus(401)])
    with pytest.raises(FakeStatus):
        run_connect(gw)
    assert attempted == [((LAN_HOST, LAN_PORT), 5)]


def test_certificate_mismatch_falls_back_securely(monkeypatch):
    gw = gateway(monkeypatch)
    attempted = collect(gw, monkeypatch, [ssl.SSLCertVerificationError("wrong host"), object()])
    run_connect(gw)
    assert attempted == [((LAN_HOST, LAN_PORT), 5), (None, 15)]

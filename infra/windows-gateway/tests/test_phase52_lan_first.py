"""LAN-first connection selection tests (TEST/MOCK; no network or Gateway start)."""
from __future__ import annotations

import asyncio
import ssl

import pytest

from charlie import device_gateway as dg

PAIRED = "paired.example.test"
LAN_IP = "192.0.2.10"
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


def collect(monkeypatch, attempts, *, lan=True):
    gw = gateway(monkeypatch)
    monkeypatch.setattr(dg, "lan_endpoint", lambda: (LAN_IP, 8443) if lan else None)

    async def open_connection(*, dial_ip="", open_timeout=15):
        if attempts:
            outcome = attempts.pop(0)
            if isinstance(outcome, Exception):
                raise outcome
            return outcome
        return object(), FakeExit()

    monkeypatch.setattr(gw, "_open_connection", open_connection)

    async def run():
        async with gw._connect() as ws:
            return ws

    return asyncio.run(run())


def test_lan_endpoint_parses_env_and_rejects_credentials(monkeypatch):
    monkeypatch.setenv(dg.LAN_ENDPOINT_ENV, f"{LAN_IP}:8443")
    assert dg.lan_endpoint() == (LAN_IP, 8443)
    monkeypatch.setenv(dg.LAN_ENDPOINT_ENV, f"user:pass@{LAN_IP}:8443")
    assert dg.lan_endpoint() is None
    monkeypatch.setenv(dg.LAN_ENDPOINT_ENV, f"{LAN_IP}/api:8443")
    assert dg.lan_endpoint() is None


def test_lan_is_selected_first_with_default_tls(monkeypatch):
    gw = gateway(monkeypatch)
    monkeypatch.setattr(dg, "lan_endpoint", lambda: (LAN_IP, 8443))
    recorded = {}
    resolved = []

    class Connect:
        def __init__(self, *args, **kwargs):
            recorded.update(kwargs)
            recorded["url"] = args[0]

        async def __aenter__(self):
            dg.socket.getaddrinfo(PAIRED, 8443)
            return object()

        async def __aexit__(self, *args):
            return False

    monkeypatch.setattr(dg.websockets, "connect", Connect)
    monkeypatch.setattr(dg.socket, "getaddrinfo",
                        lambda host, port, *a, **k: resolved.append(host) or
                        [("REAL", 0, 0, "", ("0.0.0.0", 0))])

    async def run():
        async with gw._connect():
            pass

    asyncio.run(run())
    assert recorded["url"] == f"wss://{PAIRED}:8443/api/devices/connect"
    assert resolved == [LAN_IP]  # dial LAN, but URL/Host/SNI/cert stay paired
    assert recorded.get("open_timeout") == 5
    assert "ssl" not in recorded  # default verification, never a bypass


def test_lan_failure_falls_back_to_paired(monkeypatch):
    attempted = []
    gw = gateway(monkeypatch)
    monkeypatch.setattr(dg, "lan_endpoint", lambda: (LAN_IP, 8443))

    async def open_connection(*, dial_ip="", open_timeout=15):
        attempted.append((dial_ip, open_timeout))
        if dial_ip:
            raise OSError("lan unavailable")
        return object(), FakeExit()

    monkeypatch.setattr(gw, "_open_connection", open_connection)

    async def run():
        async with gw._connect():
            pass

    asyncio.run(run())
    assert attempted == [(LAN_IP, 5), ("", 15)]


def test_auth_failure_stops_without_fallback(monkeypatch):
    attempted = []
    gw = gateway(monkeypatch)
    monkeypatch.setattr(dg, "lan_endpoint", lambda: (LAN_IP, 8443))

    async def open_connection(*, dial_ip="", open_timeout=15):
        attempted.append(dial_ip)
        raise FakeStatus(401)

    monkeypatch.setattr(gw, "_open_connection", open_connection)

    async def run():
        async with gw._connect():
            pass

    with pytest.raises(FakeStatus):
        asyncio.run(run())
    assert attempted == [LAN_IP]


def test_endpoint_mismatch_falls_back_securely(monkeypatch):
    attempted = []
    gw = gateway(monkeypatch)
    monkeypatch.setattr(dg, "lan_endpoint", lambda: (LAN_IP, 8443))

    async def open_connection(*, dial_ip="", open_timeout=15):
        attempted.append(dial_ip)
        if dial_ip:
            raise ssl.SSLCertVerificationError("wrong host")
        return object(), FakeExit()

    monkeypatch.setattr(gw, "_open_connection", open_connection)

    async def run():
        async with gw._connect():
            pass

    asyncio.run(run())
    assert attempted == [LAN_IP, ""]

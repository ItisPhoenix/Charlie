"""Real websockets==16.0 LAN integration test against a local TLS server.

Uses a locally generated CA and a fake hostname. No production credentials,
no network access outside localhost, and certificate verification stays enabled.
"""
from __future__ import annotations

import asyncio
import datetime
import ssl
from pathlib import Path

import pytest
import websockets
from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import rsa
from cryptography.x509.oid import NameOID
from websockets.exceptions import InvalidProxy

from charlie import device_gateway as dg

PAIRED = "paired.example.test"
PAIRED_URL = f"https://{PAIRED}:8443"


def _certs(tmp_path: Path) -> tuple[Path, Path, Path]:
    now = datetime.datetime.now(datetime.timezone.utc)
    ca_key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    ca_name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "test-ca")])
    ca = (x509.CertificateBuilder()
          .subject_name(ca_name).issuer_name(ca_name)
          .public_key(ca_key.public_key())
          .serial_number(x509.random_serial_number())
          .not_valid_before(now - datetime.timedelta(days=1))
          .not_valid_after(now + datetime.timedelta(days=1))
          .add_extension(x509.BasicConstraints(ca=True, path_length=None), critical=True)
          .add_extension(x509.SubjectKeyIdentifier.from_public_key(ca_key.public_key()),
                         critical=False)
          .add_extension(x509.KeyUsage(
              digital_signature=False, content_commitment=False, key_encipherment=False,
              data_encipherment=False, key_agreement=False, key_cert_sign=True, crl_sign=True,
              encipher_only=False, decipher_only=False), critical=True)
          .sign(ca_key, hashes.SHA256()))
    server_key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    server = (x509.CertificateBuilder()
              .subject_name(x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, PAIRED)]))
              .issuer_name(ca_name)
              .public_key(server_key.public_key())
              .serial_number(x509.random_serial_number())
              .not_valid_before(now - datetime.timedelta(days=1))
              .not_valid_after(now + datetime.timedelta(days=1))
              .add_extension(x509.SubjectAlternativeName([x509.DNSName(PAIRED)]), critical=False)
              .add_extension(x509.AuthorityKeyIdentifier.from_issuer_public_key(
                  ca_key.public_key()), critical=False)
              .add_extension(x509.KeyUsage(
                  digital_signature=True, content_commitment=False, key_encipherment=True,
                  data_encipherment=False, key_agreement=False, key_cert_sign=False,
                  crl_sign=False, encipher_only=False, decipher_only=False), critical=True)
              .add_extension(x509.ExtendedKeyUsage(
                  [x509.oid.ExtendedKeyUsageOID.SERVER_AUTH]), critical=False)
              .sign(ca_key, hashes.SHA256()))
    ca_path = tmp_path / "ca.pem"
    cert_path = tmp_path / "server.pem"
    key_path = tmp_path / "server.key"
    ca_path.write_bytes(ca.public_bytes(serialization.Encoding.PEM))
    cert_path.write_bytes(server.public_bytes(serialization.Encoding.PEM))
    key_path.write_bytes(server_key.private_bytes(
        serialization.Encoding.PEM, serialization.PrivateFormat.TraditionalOpenSSL,
        serialization.NoEncryption()))
    return ca_path, cert_path, key_path


@pytest.fixture
def tls(tmp_path, monkeypatch):
    ca, cert, key = _certs(tmp_path)
    real_default = ssl.create_default_context

    def trusted_default(*args, **kwargs):
        ctx = real_default(*args, **kwargs)
        ctx.load_verify_locations(cafile=str(ca))
        return ctx

    monkeypatch.setattr(ssl, "create_default_context", trusted_default)
    server_ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    server_ctx.load_cert_chain(certfile=str(cert), keyfile=str(key))
    return server_ctx, trusted_default()


def test_real_client_connects_to_lan_with_paired_tls_identity(monkeypatch, tls):
    server_ctx, client_ctx = tls
    gateway_state = {"deviceId": "device-1", "url": PAIRED_URL, "token": "not-a-real-token"}
    monkeypatch.setattr(dg, "load_device_state", lambda: gateway_state)
    seen = {}

    async def handler(websocket):
        seen["host"] = websocket.request.headers.get("Host", "")
        await websocket.recv()

    async def run():
        async with websockets.serve(handler, "127.0.0.1", 0, ssl=server_ctx) as server:
            port = server.sockets[0].getsockname()[1]
            monkeypatch.setattr(dg, "lan_endpoint", lambda: ("127.0.0.1", port))
            calls = []
            real_connect = websockets.connect

            def spy(*args, **kwargs):
                calls.append({"url": args[0], **kwargs})
                return real_connect(*args, **kwargs)

            monkeypatch.setattr(dg.websockets, "connect", spy)
            gateway = dg.DeviceGateway()
            async with gateway._connect() as ws:
                await ws.send("ping")
            return port, calls

    port, calls = asyncio.run(run())
    assert seen["host"] == f"{PAIRED}:8443"
    assert calls[0]["host"] == "127.0.0.1"
    assert calls[0]["port"] == port
    assert calls[0]["proxy"] is None
    assert calls[0]["url"] == f"wss://{PAIRED}:8443/api/devices/connect"
    assert "ssl" not in calls[0] or calls[0]["ssl"] is not False


def test_proxy_false_is_rejected_by_installed_library(tls):
    _, client_ctx = tls

    async def run():
        async with websockets.serve(lambda ws: ws.wait_closed(), "127.0.0.1", 0,
                                    ssl=tls[0]) as server:
            port = server.sockets[0].getsockname()[1]
            try:
                async with websockets.connect(
                    f"wss://{PAIRED}:8443/api/devices/connect",
                    host="127.0.0.1", port=port, proxy=False, ssl=client_ctx,
                    open_timeout=3,
                ):
                    return "connected"
            except InvalidProxy:
                return "invalid-proxy"

    assert asyncio.run(run()) == "invalid-proxy"

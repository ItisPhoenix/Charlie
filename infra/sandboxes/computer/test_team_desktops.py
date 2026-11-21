"""Offline Docker lifecycle smoke, invoked by team-desktops.docker.test.ts."""

from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread
from urllib.request import urlopen
import base64
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import time


def run(commands, key):
    result = subprocess.run(
        ["bash", "-c", commands[key]], text=True, capture_output=True, timeout=90
    )
    if result.returncode:
        raise RuntimeError(f"{key} failed: {result.stderr} {result.stdout}")



import select
import struct
from websockify.websocket import (
    WebSocket,
    WebSocketWantReadError,
    WebSocketWantWriteError,
)


class RFBWebSocketClient(WebSocket):
    """A real RFB viewer with WebSocket heartbeat support."""

    def __init__(self, token):
        super().__init__()
        self.token = token
        self.rfb_buffer = bytearray()
        self.pongs = []

    def _queue_str(self, value):
        if value == "GET /websockify HTTP/1.1\r\n":
            value = f"GET /websockify?token={self.token} HTTP/1.1\r\n"
        super()._queue_str(value)

    def _sendmsg(self, opcode, msg):
        # Installed websockify incorrectly concatenates int to bytes
        # when generating the client masking key.
        # Fix only this disposable test client's outbound frames.
        mask = os.urandom(4)
        return self._send(self._encode_hybi(opcode, msg, mask))

    def handle_pong(self, data):
        self.pongs.append(data)

    def write(self, method, payload):
        deadline = time.monotonic() + 5
        while True:
            try:
                method(payload)
                return
            except WebSocketWantWriteError:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise TimeoutError("WebSocket write timed out")
                _, ready, _ = select.select(
                    [], [self.socket], [], remaining
                )
                if not ready:
                    raise TimeoutError("WebSocket write timed out")

    def next_message(self, timeout=5):
        deadline = time.monotonic() + timeout

        while True:
            if self.socket is None:
                raise ConnectionError("WebSocket disconnected")

            # The HTTP upgrade may already have received RFB frames.
            while self._recv_buffer:
                frame = self._decode_hybi(self._recv_buffer)
                if frame is None:
                    break
                self._recv_buffer = self._recv_buffer[
                    frame["length"]:
                ]
                self._recv_queue.append(frame)

            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError("WebSocket receive timed out")

            if not self.pending():
                ready, _, _ = select.select(
                    [self.socket], [], [], remaining
                )
                if not ready:
                    raise TimeoutError("WebSocket receive timed out")

            try:
                message = self.recvmsg()
            except WebSocketWantReadError:
                # Server PINGs are handled and answered by this library.
                return b""

            if message is None:
                raise ConnectionError("WebSocket disconnected")

            return message

    def exact(self, count):
        while len(self.rfb_buffer) < count:
            message = self.next_message()
            if message:
                self.rfb_buffer.extend(message)

        result = bytes(self.rfb_buffer[:count])
        del self.rfb_buffer[:count]
        return result

    def negotiate_rfb(self):
        version = self.exact(12)

        assert version.startswith(b"RFB "), version
        major = int(version[4:7])
        minor = int(version[8:11])
        assert major == 3 and minor >= 3, version

        self.write(self.sendmsg, version)

        if minor == 3:
            security = int.from_bytes(self.exact(4), "big")
            assert security == 1, security
        else:
            count = self.exact(1)[0]
            if count == 0:
                length = int.from_bytes(self.exact(4), "big")
                reason = self.exact(length)
                raise AssertionError(f"RFB rejected: {reason!r}")

            options = self.exact(count)
            assert 1 in options, options
            self.write(self.sendmsg, b"\x01")

            if minor >= 8:
                result = int.from_bytes(self.exact(4), "big")
                assert result == 0, f"RFB security failed: {result}"

        self.write(self.sendmsg, b"\x01")

        server_init = self.exact(24)
        width, height = struct.unpack(">HH", server_init[:4])
        name_length = struct.unpack(">I", server_init[20:24])[0]

        assert width > 0 and height > 0
        assert name_length <= 1_048_576

        self.exact(name_length)
        print(f"RFB_CONNECTED:{self.token}:{width}x{height}", flush=True)

    def ping_and_wait(self):
        payload = b"peer"
        self.write(self.ping, payload)
        deadline = time.monotonic() + 8

        while payload not in self.pongs:
            remaining = deadline - time.monotonic()
            assert remaining > 0, "peer viewer did not answer PING"
            self.next_message(remaining)

    def wait_for_close(self):
        deadline = time.monotonic() + 5

        while True:
            remaining = deadline - time.monotonic()
            assert remaining > 0, "released viewer stayed connected"

            try:
                self.next_message(remaining)
            except (ConnectionError, ConnectionResetError, BrokenPipeError):
                return

    def close_socket(self):
        if self.socket is not None:
            self.socket.close()
            self.socket = None


def websocket(port, token, allow_rejected=False):
    client = RFBWebSocketClient(token)
    uri = f"ws://127.0.0.1:{port}/websockify"
    deadline = time.monotonic() + 8

    try:
        while True:
            assert time.monotonic() < deadline, "WebSocket upgrade timed out"

            try:
                client.connect(uri)
                break
            except WebSocketWantReadError:
                remaining = deadline - time.monotonic()
                assert remaining > 0, "WebSocket upgrade timed out"
                select.select([client.socket], [], [], remaining)
            except WebSocketWantWriteError:
                remaining = deadline - time.monotonic()
                assert remaining > 0, "WebSocket upgrade timed out"
                select.select([], [client.socket], [], remaining)

        client.negotiate_rfb()
        return client

    except Exception as error:
        client.close_socket()

        if allow_rejected and (
            "WebSocket request denied:" in str(error)
            or "Socket closed unexpectedly" in str(error)
        ):
            return None

        raise


class Page(BaseHTTPRequestHandler):
    def do_GET(self):
        bot = self.path.strip("/")
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        setting = "" if bot == "read" else f"document.cookie='bot_{bot}=saved; Max-Age=86400; Path=/';"
        self.wfile.write(f"<script>{setting} document.title=document.cookie;</script>".encode())

    def log_message(self, *_args):
        pass


def running_programs():
    names = set()
    for proc in Path("/proc").iterdir():
        if not proc.name.isdigit():
            continue
        try:
            argv = (proc / "cmdline").read_bytes().split(b"\0", 1)[0]
        except OSError:
            continue
        if argv:
            names.add(argv.decode(errors="replace").rsplit("/", 1)[-1])
    return names


def assert_file_chooser_portals():
    # Basename match: xdg-desktop-portal-gtk contains the frontend name.
    required = ("xdg-desktop-portal", "xdg-desktop-portal-gtk")
    missing = list(required)
    for _ in range(50):
        running = running_programs()
        missing = [name for name in required if name not in running]
        if not missing:
            return
        time.sleep(0.1)
    raise AssertionError(
        f"file-chooser portal daemons not running: {', '.join(missing)}; see /tmp/rakazo/portal.log and /tmp/rakazo/portal-gtk.log"
    )


def assert_browser_cookies(commands, bot):
    pages = []
    for _ in range(100):
        try:
            with urlopen(f"http://127.0.0.1:{commands['debug' + bot]}/json/list", timeout=1) as response:
                pages = json.load(response)
            if any(f"bot_{bot}=saved" in page.get("title", "") for page in pages):
                assert all(f"bot_{other}=saved" not in page.get("title", "") for page in pages for other in "abc" if other != bot), pages
                return
        except OSError:
            pass
        time.sleep(0.1)
    raise AssertionError(f"Bot {bot}'s independent browser cookie did not load: {pages}")


def main():
    with open(sys.argv[1]) as source:
        commands = json.load(source)
    for port in [8090, 8091]:
        server = ThreadingHTTPServer(("127.0.0.1", port), Page)
        Thread(target=server.serve_forever, daemon=True).start()
    run(commands, "reset")
    run(commands, "gh")
    run(commands, "ensurea")
    assert_file_chooser_portals()
    run(commands, "seed")
    run(commands, "ensureb")
    menu = Path(f"/tmp/fluxbox-home-{commands['displayb']}/.fluxbox/menu").read_text()
    assert "(Terminal)" in menu, f"generated screen menu is missing its Terminal entry: {menu}"
    with ThreadPoolExecutor(2) as pool:
        list(pool.map(lambda step: run(commands, step), ["opena", "openb"]))
    for bot in "ab":
        assert_browser_cookies(commands, bot)
    run(commands, "controla")
    view_port, control_port = int(commands["viewPort"]), int(commands["controlPort"])
    viewer = websocket(view_port, "view-a")
    peer = websocket(view_port, "view-b")
    old_targets = [
        line.split(": ", 1)[1].strip().split(":", 1)[1]
        for file in Path("/tmp/rakazo/desktop-targets").glob("*")
        for line in file.read_text().splitlines()
        if line.startswith(("view-a: ", "control-a: "))
    ]
    assert len(old_targets) == 2
    controller = websocket(control_port, "control-a")

    profile = Path(commands["profilea"])
    login = profile / "fake-login"
    login.write_text("preserved-after-browser-restart")
    # Reopen the same bot after Chromium stops, before any checkpoint/release.
    key = profile.name.removeprefix("chromium-bot-")
    pid = int(Path(f"/tmp/rakazo/browser-pid-{key}").read_text())
    os.kill(pid, 15)
    for _ in range(100):
        if not Path(f"/proc/{pid}/cmdline").exists():
            break
        if not Path(f"/proc/{pid}/cmdline").read_bytes():
            break
        time.sleep(0.1)
    run(commands, "ensurea")
    assert login.read_text() == "preserved-after-browser-restart"
    run(commands, "opena")
    assert_browser_cookies(commands, "a")
    run(commands, "stopa")
    assert login.read_text() == "preserved-after-browser-restart"

    # Old clients must disconnect before the primary slot is reused.
    for connection in [viewer, controller]:
        connection.wait_for_close()
        connection.close_socket()
    run(commands, "ensurec")
    run(commands, "controlc")
    run(commands, "openc")
    assert_browser_cookies(commands, "c")
    assert not (Path(commands["profilec"]) / "fake-login").exists()
    assert_browser_cookies(commands, "b")
    # A delayed lookup of an old mapping must not reach the recycled display.
    for target in old_targets:
        assert not Path(target).exists(), target
    # A peer viewer must stay connected while A is released and C starts.
    peer.ping_and_wait()
    peer.close_socket()
    for port, old, current in [(view_port, "view-a", "view-c"), (control_port, "control-a", "control-c")]:
        rejected = websocket(port, old, allow_rejected=True)
        assert rejected is None, f"revoked token accepted: {old}"
        connection = websocket(port, current)
        connection.close_socket()
    assert Path(commands["profileb"]).is_dir()
    run(commands, "closeall")
    run(commands, "ensureb")
    commands["readb"] = commands["openb"].replace("/b </dev/null", "/read </dev/null")
    run(commands, "readb")
    assert_browser_cookies(commands, "b")
    run(commands, "stopb")
    run(commands, "stopc")
    run(commands, "ensurea")
    commands["reada"] = commands["opena"].replace("/a </dev/null", "/read </dev/null")
    run(commands, "reada")
    assert_browser_cookies(commands, "a")
    assert login.read_text() == "preserved-after-browser-restart"
    run(commands, "opena")
    assert_browser_cookies(commands, "a")
    run(commands, "stopa")
    print("PASS: parallel desktops, independent cookies, persistent profiles, desktop cleanup, stale view/control token rejection, and file-chooser portals")


if __name__ == "__main__":
    main()

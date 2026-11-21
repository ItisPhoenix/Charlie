"""Authenticated Windows voice and dashboard transport for Rakazo's RPC contract."""

from __future__ import annotations

import asyncio
import ctypes
import ipaddress
import json
import logging
import os
import time
from ctypes import wintypes
from pathlib import Path
from urllib.parse import urlsplit
from uuid import uuid4

import httpx

logger = logging.getLogger("charlie.rakazo")


class RakazoError(RuntimeError):
    """Safe, owner-facing transport failure; never contains credentials."""


class RakazoOwnershipError(RakazoError):
    """Another channel changed the shared remote thread."""


def state_path() -> Path:
    return Path(os.environ["LOCALAPPDATA"]) / "Charlie" / "rakazo-session.bin"


def _crypt(data: bytes, *, protect: bool) -> bytes:
    class Blob(ctypes.Structure):
        _fields_ = [("size", wintypes.DWORD), ("data", ctypes.POINTER(ctypes.c_ubyte))]

    buffer = ctypes.create_string_buffer(data)
    source = Blob(len(data), ctypes.cast(buffer, ctypes.POINTER(ctypes.c_ubyte)))
    target = Blob()
    api = ctypes.WinDLL("crypt32", use_last_error=True)
    function = api.CryptProtectData if protect else api.CryptUnprotectData
    if not function(ctypes.byref(source), None, None, None, None, 1, ctypes.byref(target)):
        raise RakazoError("Windows could not unlock the Rakazo session.")
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.LocalFree.argtypes = [ctypes.c_void_p]
    try:
        return ctypes.string_at(target.data, target.size)
    finally:
        ctypes.memset(target.data, 0, target.size)
        kernel.LocalFree(target.data)


def load_state() -> dict:
    path = state_path()
    return json.loads(_crypt(path.read_bytes(), protect=False)) if path.exists() else {}


def save_state(state: dict) -> None:
    path = state_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(".tmp")
    temporary.write_bytes(_crypt(json.dumps(state).encode(), protect=True))
    temporary.replace(path)


class RakazoClient:
    def __init__(self, state: dict | None = None):
        self.state = load_state() if state is None else state
        endpoint = urlsplit(self.state.get("url", ""))
        if endpoint.scheme != "https" or not endpoint.hostname or endpoint.username or endpoint.password:
            raise RakazoError("Configure an authenticated HTTPS Rakazo connection first.")
        if endpoint.path not in ("", "/") or endpoint.query or endpoint.fragment:
            raise RakazoError("Rakazo address must be an HTTPS origin.")
        self.hostname = endpoint.hostname
        self.port = endpoint.port or 443
        try:
            if not ipaddress.IPv4Address(self.state.get("lan_host", "")).is_private:
                raise ValueError("public address")
        except ValueError as exc:
            raise RakazoError("Rakazo LAN route must be a private IPv4 address.") from exc
        self.http = httpx.AsyncClient(
            trust_env=False, follow_redirects=False, timeout=httpx.Timeout(10, connect=3, read=45),
        )
        self.route = None
        self.response = None
        self.stream_idle_timeout = float(os.getenv("CHARLIE_RAKAZO_STREAM_IDLE_TIMEOUT", "45"))
        if not 0.1 <= self.stream_idle_timeout <= 120:
            raise RakazoError("Rakazo stream idle timeout must be between 0.1 and 120 seconds.")

    async def close(self):
        if self.response is not None:
            await self.response.aclose()
        await self.http.aclose()

    def _request(self, path: str, body: dict, host: str, *, authenticated: bool = True):
        headers = {"Host": f"{self.hostname}:{self.port}", "Origin": self.state["url"]}
        if authenticated:
            headers["Authorization"] = "Bearer " + self.state["token"]
            if self.state.get("space_id"):
                headers["x-rakazo-space-id"] = self.state["space_id"]
        request = self.http.build_request(
            "POST", f"https://{host}:{self.port}{path}", json=body, headers=headers,
        )
        # Authenticate the original hostname even when connecting through its LAN address.
        request.extensions["sni_hostname"] = self.hostname
        if path == "/rpc/threads/subscribe":
            request.headers["Accept"] = "text/event-stream"
            request.extensions["timeout"]["read"] = self.stream_idle_timeout
        return request

    async def _open(self, path: str, body: dict, *, stream=False, authenticated=True):
        hosts = [self.hostname] if os.getenv("CHARLIE_RAKAZO_TAILNET_ONLY") == "1" else [
            self.state["lan_host"], self.hostname,
        ]
        for host in hosts:
            started = time.monotonic()
            try:
                response = await self.http.send(
                    self._request(path, body, host, authenticated=authenticated), stream=stream,
                )
            except httpx.TransportError:
                logger.warning("rakazo_connection_failed | route=%s", "lan" if host != self.hostname else "tailnet")
                continue
            if response.status_code in (401, 403):
                status = response.status_code
                logger.warning("rakazo_auth_rejected | path=%s | status=%s", path, status)
                await response.aclose()
                if not authenticated:
                    raise RakazoError(f"Rakazo owner sign-in rejected (HTTP {status}). No session stored.")
                raise RakazoError("Rakazo rejected this session. Sign in again; no standalone fallback was used.")
            if response.status_code >= 300:
                status = response.status_code
                await response.aclose()
                raise RakazoError(f"Rakazo refused this request (HTTP {status}).")
            self.route = host
            logger.info("rakazo_connected | route=%s | headers_ms=%.1f",
                        "lan" if host != self.hostname else "tailnet", (time.monotonic() - started) * 1000)
            return response
        raise RakazoError("Rakazo is unreachable. Any accepted request remains saved; no result was invented.")

    async def rpc(self, procedure: str, body: dict):
        started = time.monotonic()
        response = await self._open("/rpc/" + procedure, {"json": body})
        try:
            data = response.json()
            return data["json"]
        except (ValueError, KeyError) as exc:
            raise RakazoError("Rakazo returned an invalid RPC response.") from exc
        finally:
            await response.aclose()
            logger.info("rakazo_rpc_complete | procedure=%s | elapsed_ms=%.1f",
                        procedure, (time.monotonic() - started) * 1000)

    @property
    def target(self):
        return {"botId": self.state["chief_id"]}

    async def configure_conversation(self, chief_name: str):
        bots = await self.rpc("bots/list", {})
        matches = [bot for bot in bots if bot["name"] == chief_name]
        if len(matches) != 1:
            raise RakazoError(f"Select one existing agent named {chief_name}.")
        self.state["chief_id"] = matches[0]["id"]
        self.state["space_id"] = matches[0]["spaceId"]
        head = await self.rpc("threads/head", self.target)
        self.state["thread_id"] = head["threadId"]
        save_state(self.state)

    def cancel_local(self, turn_id: str):
        pending = self.state.get("pending")
        if pending and pending["turn_id"] == turn_id:
            pending["cancelled"] = True
            save_state(self.state)
            logger.info("rakazo_local_cancel | turn_id=%s | run_id=%s | remote_stop=not_called",
                        turn_id, pending.get("run_id"))

    def stop_local_playback(self, turn_id: str) -> bool:
        pending = self.state.get("pending")
        if not pending or pending.get("turn_id") != turn_id:
            return False
        pending["playback_stopped"] = True
        save_state(self.state)
        logger.info("rakazo_local_playback_stop | turn_id=%s | run_id=%s | remote_stop=not_called",
                    turn_id, pending.get("run_id"))
        return True

    async def chat_stream(self, text: str, *, turn_request, diagnostic_trace=None, **_):
        request = turn_request
        if request.channel not in {"voice", "web", "console"}:
            raise RakazoError("This Rakazo connection supports Windows voice, dashboard, and console turns only.")
        pending = self.state.get("pending")
        if pending and not pending.get("cancelled") and not pending.get("done"):
            if pending["turn_id"] != request.turn_id:
                raise RakazoError("Your earlier Rakazo request is saved. Resume it before sending another request.")
            if pending.get("channel") != request.channel:
                raise RakazoOwnershipError("This saved Rakazo request belongs to another input channel.")
        else:
            snapshot = await self.rpc("threads/get", self.target)
            active = snapshot.get("activeRuns") or ([snapshot["run"]] if snapshot.get("run") else [])
            if any(run.get("status") not in {"completed", "failed", "cancelled"} for run in active):
                raise RakazoError("The Chief conversation still has active work. I will not steer or stop it.")
            pending = {
                "turn_id": request.turn_id, "session_id": request.session_id, "channel": request.channel,
                "device_id": self.state["device_id"], "text": text, "cursor": snapshot["cursor"],
                "nonce": "windows-" + request.channel + ":" + self.state["device_id"] + ":" + request.turn_id,
                "spoken": "", "live": "", "cancelled": False, "done": False,
                "playback_stopped": False,
            }
            self.state["pending"] = pending
            save_state(self.state)
        started = time.monotonic()
        accepted_at = None
        if not pending.get("run_id"):
            submit_started = time.monotonic()
            accepted = await self.rpc("threads/send", {
                **self.target, "text": pending["text"], "clientNonce": pending["nonce"],
                "mentions": [self.state["chief_id"]],
            })
            accepted_at = time.monotonic()
            pending["run_id"] = accepted["runId"]
            pending["run_ids"] = accepted.get("runIds") or [accepted["runId"]]
            pending["task_id"] = accepted["taskId"]
            pending["source_message_seq"] = accepted["seq"]
            save_state(self.state)
            logger.info(
                "rakazo_accepted | turn_id=%s | run_id=%s | thread_id=%s | channel=%s | "
                "submit_ms=%.1f | device=%s",
                request.turn_id, pending["run_id"], self.state["thread_id"], request.channel,
                (accepted_at - submit_started) * 1000, self.state["device_id"],
            )
        if not pending.get("source_message_id"):
            page = await self.rpc("threads/messages", {
                **self.target, "around": {"seq": pending["source_message_seq"]},
            })
            source = [message for message in page["messages"]
                      if message.get("seq") == pending["source_message_seq"] and message.get("role") == "user"]
            if len(source) != 1:
                raise RakazoError("Accepted request is saved, but its source message could not be verified.")
            pending["source_message_id"] = source[0]["id"]
            save_state(self.state)
        failures = 0
        first = True
        try:
            while failures < 3 and not pending["cancelled"]:
                try:
                    response = await self._open("/rpc/threads/subscribe", {
                        "json": {**self.target, "cursor": pending["cursor"]},
                    }, stream=True)
                    self.response = response
                    if not response.headers.get("content-type", "").startswith("text/event-stream"):
                        await response.aclose()
                        raise RakazoError("Rakazo did not return an authenticated event stream.")
                    frame = []
                    frame_size = 0
                    try:
                        async for line in response.aiter_lines():
                            if len(line) > 1_000_000:
                                raise RakazoError("Rakazo stream frame exceeds its allowed size.")
                            if line.startswith("data:"):
                                frame.append(line[5:].strip())
                                frame_size += len(line)
                                if frame_size > 1_000_000:
                                    raise RakazoError("Rakazo stream frame exceeds its allowed size.")
                            if line or not frame:
                                continue
                            envelope = json.loads("".join(frame))
                            frame.clear()
                            frame_size = 0
                            event = envelope.get("json", {})
                            if time.monotonic() - started > 180:
                                raise RakazoError(
                                    "Rakazo work is still pending. Its accepted request remains saved in Chief chat."
                                )
                            if event.get("type") == "heartbeat":
                                continue
                            if event.get("threadId") != self.state["thread_id"]:
                                raise RakazoError("Rakazo stream conversation identity changed.")
                            seq = event.get("seq")
                            if not isinstance(seq, int) or seq <= pending["cursor"]:
                                continue
                            payload = event.get("payload", {})
                            if (event.get("type") == "thread.message.created" and payload.get("role") == "user"
                                    and payload.get("messageId") != pending["source_message_id"]):
                                linked = False
                                expected = pending.get("awaiting_replies", {})
                                if expected and any(b.get("kind") == "bot_message_received"
                                                    for b in payload.get("blocks", [])):
                                    page = await self.rpc("threads/messages", {
                                        **self.target, "around": {"messageId": payload["messageId"]},
                                    })
                                    messages = [m for m in page["messages"] if m["id"] == payload["messageId"]]
                                    parent = messages[0].get("replyToMessageId") if len(messages) == 1 else None
                                    for block in payload.get("blocks", []):
                                        if (parent in expected and block.get("kind") == "bot_message_received"
                                                and block.get("fromBotId") == expected[parent]
                                                and messages[0].get("runId") == event.get("runId")):
                                            pending["run_ids"].append(event["runId"])
                                            if block.get("intent") in {"result", "question"}:
                                                del expected[parent]
                                            linked = True
                                            logger.info("rakazo_peer_reply_linked | turn_id=%s | run_id=%s",
                                                        request.turn_id, event["runId"])
                                            break
                                if not linked:
                                    self.cancel_local(request.turn_id)
                                    raise RakazoOwnershipError(
                                        "Another channel changed Chief's conversation. I stopped local playback; "
                                        "remote work was not stopped."
                                    )
                            if event.get("runId") not in pending["run_ids"]:
                                pending["cursor"] = seq
                                save_state(self.state)
                                logger.info("rakazo_foreign_event_ignored | seq=%s", seq)
                                continue
                            kind = event.get("type")
                            if event.get("spaceId") != self.state.get("space_id"):
                                raise RakazoError("Rakazo stream space identity changed.")
                            muted = event["runId"] in pending.get("muted_runs", [])
                            candidate = None
                            next_live = None
                            if kind == "thread.progress" and payload.get("streaming") is True and not muted:
                                next_live = (pending["live"] + payload["delta"]
                                             if isinstance(payload.get("delta"), str)
                                             else str(payload.get("text", "")))
                                candidate = next_live
                            elif kind == "thread.message.created" and payload.get("role") == "bot":
                                for block in payload.get("blocks", []):
                                    if (block.get("kind") == "bot_message_sent"
                                            and block.get("intent") in {"request", "question"}):
                                        awaiting = pending.setdefault("awaiting_replies", {})
                                        awaiting[payload["messageId"]] = block["toBotId"]
                                        pending.setdefault("muted_runs", []).append(event["runId"])
                                        pending["spoken"] = pending["live"] = ""
                                        muted = True
                                if not muted:
                                    candidate = "".join(block["text"] for block in payload.get("blocks", [])
                                                        if block.get("kind") == "text")
                            elif kind in ("run.failed", "run.cancelled", "run.waiting_input"):
                                pending["cursor"] = seq
                                pending["done"] = True
                                save_state(self.state)
                                raise RakazoError(
                                    "Rakazo paused or could not finish this request. Review its conversation."
                                )
                            if candidate is not None:
                                spoken = pending["spoken"]
                                if not candidate.startswith(spoken):
                                    raise RakazoError(
                                        "The answer changed after I started delivering it, so I stopped local playback "
                                        "to avoid repeating text. The remote task may still be running."
                                    )
                                chunk = candidate[len(spoken):]
                                if chunk:
                                    if first:
                                        first_content_at = time.monotonic()
                                        logger.info(
                                            "rakazo_first_content | turn_id=%s | channel=%s | "
                                            "accepted_to_first_content_ms=%s | request_to_first_content_ms=%.1f",
                                            request.turn_id, request.channel,
                                            f"{(first_content_at - accepted_at) * 1000:.1f}" if accepted_at else "resumed",
                                            (first_content_at - started) * 1000,
                                        )
                                        if diagnostic_trace is not None:
                                            diagnostic_trace.mark_once("first_llm_token", fields={"route": "rakazo"})
                                        first = False
                                    yield chunk
                                    logger.info("rakazo_text_handed_off | turn_id=%s | seq=%s | characters=%s",
                                                request.turn_id, seq, len(chunk))
                                # This cursor is consumer handoff, not audio playback completion.
                                if kind == "thread.message.created":
                                    pending["spoken"] = pending["live"] = ""
                                else:
                                    pending["spoken"] = candidate
                                    if next_live is not None:
                                        pending["live"] = next_live
                                pending["cursor"] = seq
                                save_state(self.state)
                            if kind == "run.completed":
                                pending["cursor"] = seq
                                completed = pending.setdefault("completed_runs", [])
                                completed.append(event["runId"])
                                if pending.get("awaiting_replies") or not set(pending["run_ids"]).issubset(completed):
                                    save_state(self.state)
                                    continue
                                pending["done"] = True
                                save_state(self.state)
                                logger.info("rakazo_response_complete | turn_id=%s | elapsed_ms=%.1f",
                                            request.turn_id, (time.monotonic() - started) * 1000)
                                return
                            pending["cursor"] = seq
                            save_state(self.state)
                    finally:
                        await response.aclose()
                    failures += 1
                except httpx.TransportError as exc:
                    failures += 1
                    self.route = None
                    logger.warning("rakazo_stream_disconnected | error=%s", type(exc).__name__)
                logger.info("rakazo_stream_resume | cursor=%s | attempt=%s", pending["cursor"], failures)
                await asyncio.sleep(min(failures, 2))
            if not pending["cancelled"]:
                raise RakazoError(
                    "Connection interrupted. Rakazo accepted this request; its task is saved for reconnection."
                )
        finally:
            self.response = None


async def login(url: str, lan_host: str, chief: str):
    class Info(ctypes.Structure):
        _fields_ = [("size", wintypes.DWORD), ("window", wintypes.HWND),
                    ("message", wintypes.LPCWSTR), ("caption", wintypes.LPCWSTR), ("banner", wintypes.HANDLE)]

    state = load_state()
    state.update(url=url.rstrip("/"), lan_host=lan_host, device_id=state.get("device_id", uuid4().hex))
    client = RakazoClient(state)
    username, password = ctypes.create_unicode_buffer(514), ctypes.create_unicode_buffer(257)
    info = Info(ctypes.sizeof(Info), None, "Enter existing Rakazo email and password. Password is not saved.",
                "Charlie — Rakazo owner sign-in", None)
    save = wintypes.BOOL(False)
    api = ctypes.WinDLL("credui", use_last_error=True)
    result = api.CredUIPromptForCredentialsW(
        ctypes.byref(info), ctypes.c_wchar_p(client.hostname), None, 0,
        username, len(username), password, len(password), ctypes.byref(save), 0x40000 | 0x2 | 0x80,
    )
    try:
        if result:
            raise RakazoError("Rakazo owner sign-in cancelled.")
        response = await client._open("/api/auth/sign-in/email", {
            "email": username.value, "password": password.value,
        }, authenticated=False)
        try:
            token = response.headers.get("set-auth-token") or response.json().get("token")
            if not isinstance(token, str) or not token:
                raise RakazoError("Rakazo sign-in did not return a supported session token.")
            client.state["token"] = token
            # A token from a new sign-in can belong to a different space than a
            # stale saved one. Clear space/thread so configure_conversation can
            # re-resolve them; otherwise the stale header causes a 401 first.
            client.state.pop("space_id", None)
            client.state.pop("thread_id", None)
            save_state(client.state)
        finally:
            await response.aclose()
        await client.configure_conversation(chief)
        print("Rakazo owner session encrypted with Windows DPAPI; original Chief conversation ready.")
    finally:
        ctypes.memset(ctypes.addressof(password), 0, ctypes.sizeof(password))
        await client.close()


if __name__ == "__main__":
    import argparse

    parser = argparse.ArgumentParser(description="Owner-authorized Rakazo voice sign-in")
    parser.add_argument("--url", required=True)
    parser.add_argument("--lan-host", required=True)
    parser.add_argument("--chief", default="Chief")
    args = parser.parse_args()
    from charlie.single_instance import SingleInstanceError, SingleInstanceLock

    try:
        with SingleInstanceLock():
            asyncio.run(login(args.url, args.lan_host, args.chief))
    except (RakazoError, SingleInstanceError) as error:
        print(str(error))
        raise SystemExit(1)

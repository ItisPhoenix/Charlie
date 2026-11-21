"""Tiny native Windows Charlie notch: two eyes, truthful state, three controls.

No heavy UI framework, no AI, no process control. It reads a state snapshot and
writes only whitelisted control requests consumed by charlie.notch_bridge.
"""
from __future__ import annotations

import argparse
import ctypes
import json
import logging
import os
import random
import time
import tkinter as tk
from pathlib import Path
from typing import Optional

from charlie.notch_bridge import command_path, state_path

logger = logging.getLogger("charlie.notch")

COMPACT = (196, 48)
EXPANDED = (384, 108)

_STATES = {
    "listening": ("Listening", "#7fc8ff"),
    "transcribing": ("Transcribing", "#9fd8ff"),
    "thinking": ("Thinking", "#ffd27f"),
    "executing": ("Working on it", "#d7a8ff"),
    "speaking": ("Speaking", "#9ce6b0"),
    "approval": ("Approval needed", "#ffb36b"),
    "error": ("Disconnected", "#ff9a9a"),
}


def _dpi_aware() -> None:
    if os.name != "nt":
        return
    try:
        ctypes.windll.shcore.SetProcessDpiAwareness(2)
    except Exception:
        try:
            ctypes.windll.user32.SetProcessDPIAware()
        except Exception:
            pass


def _monitor_rect(index: int) -> Optional[tuple[int, int, int, int]]:
    if os.name != "nt":
        return None

    class RECT(ctypes.Structure):
        _fields_ = [("left", ctypes.c_long), ("top", ctypes.c_long),
                    ("right", ctypes.c_long), ("bottom", ctypes.c_long)]

    class MONITORINFO(ctypes.Structure):
        _fields_ = [("cbSize", ctypes.c_ulong), ("rcMonitor", RECT),
                    ("rcWork", RECT), ("dwFlags", ctypes.c_ulong)]

    found: list[tuple[int, int, int, int]] = []

    @ctypes.WINFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p, ctypes.POINTER(RECT), ctypes.c_void_p)
    def callback(_hmonitor, _hdc, _rect, _data):
        info = MONITORINFO()
        info.cbSize = ctypes.sizeof(MONITORINFO)
        if ctypes.windll.user32.GetMonitorInfoW(_hmonitor, ctypes.byref(info)):
            work = info.rcWork
            found.append((work.left, work.top, work.right - work.left, work.bottom - work.top))
        return 1

    try:
        ctypes.windll.user32.EnumDisplayMonitors(None, None, callback, None)
    except Exception:
        return None
    if not found:
        return None
    return found[min(index, len(found) - 1)]


def _hide_from_taskbar(root: tk.Tk) -> None:
    if os.name != "nt":
        return
    try:
        root.update_idletasks()
        hwnd = int(root.frame(), 16)
        user32 = ctypes.windll.user32
        getter = getattr(user32, "GetWindowLongPtrW", user32.GetWindowLongW)
        setter = getattr(user32, "SetWindowLongPtrW", user32.SetWindowLongW)
        style = getter(hwnd, -20)
        setter(hwnd, -20, style | 0x80)  # WS_EX_TOOLWINDOW
    except Exception:
        pass


def _send(action: str) -> None:
    path = command_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    temp = path.with_suffix(".tmp")
    temp.write_text(json.dumps({"action": action, "id": os.urandom(6).hex(),
                                "ts": time.time()}, separators=(",", ":")), encoding="utf-8")
    os.replace(temp, path)


def _round_rect(canvas: tk.Canvas, x1: int, y1: int, x2: int, y2: int,
                radius: int, **kwargs) -> None:
    points = [x1 + radius, y1, x2 - radius, y1, x2, y1, x2, y1 + radius,
              x2, y2 - radius, x2, y2, x2 - radius, y2, x1 + radius, y2,
              x1, y2, x1, y2 - radius, x1, y1 + radius, x1, y1]
    canvas.create_polygon(points, smooth=True, **kwargs)


class Notch:
    def __init__(self, monitor: int = 0, *, transcript: bool = True) -> None:
        self.root = tk.Tk()
        self.root.title("Charlie")
        self.root.overrideredirect(True)
        self.root.attributes("-topmost", True)
        self.root.configure(bg="")
        self.transcript_enabled = transcript
        self.blink = False
        self.expanded = False
        self.label = "Connecting…"
        self.color = "#9aa3ad"
        self.text = ""
        width, height = COMPACT
        self.canvas = tk.Canvas(self.root, width=width, height=height,
                                highlightthickness=0, bd=0, bg="#141619")
        self.canvas.pack()
        self.controls = tk.Frame(self.root, bg="#141619")
        self.controls.place(relx=1.0, rely=0.5, anchor="e")
        self.ptt = tk.Label(self.controls, text="••", bg="#23262b", fg="#d7dde5",
                            font=("Consolas", 11), padx=7, pady=3, takefocus=False)
        self.ptt.pack(side="left", padx=2)
        self.ptt.bind("<ButtonPress-1>", lambda _e: _send("ptt_start"))
        self.ptt.bind("<ButtonRelease-1>", lambda _e: _send("ptt_stop"))
        self.mic = tk.Label(self.controls, text="♪", bg="#23262b", fg="#d7dde5",
                            font=("Consolas", 11), padx=7, pady=3, takefocus=False)
        self.mic.pack(side="left", padx=2)
        self.mic.bind("<Button-1>", lambda _e: _send("mic_toggle"))
        self.stop = tk.Label(self.controls, text="■", bg="#23262b", fg="#ff9a9a",
                             font=("Consolas", 9), padx=7, pady=3, takefocus=False)
        self.stop.pack(side="left", padx=2)
        self.stop.bind("<Button-1>", lambda _e: _send("stop"))
        self._place(monitor)
        _hide_from_taskbar(self.root)
        self._schedule_blink()
        self._poll()

    def _place(self, monitor: int) -> None:
        rect = _monitor_rect(monitor) or (0, 0, self.root.winfo_screenwidth(), 0)
        width = COMPACT[0]
        x = rect[0] + max(0, (rect[2] - width) // 2)
        y = rect[1] + 6
        self.root.geometry(f"{width}x{COMPACT[1]}+{x}+{y}")

    def _resize(self, expanded: bool) -> None:
        if expanded == self.expanded:
            return
        self.expanded = expanded
        width, height = EXPANDED if expanded else COMPACT
        info = self.root.geometry()
        x = int(info.split("+")[-2]) if "+" in info else 0
        y = int(info.split("+")[-1]) if "+" in info else 0
        self.canvas.config(width=width, height=height)
        self.root.geometry(f"{width}x{height}+{x}+{y}")

    def _read(self) -> dict:
        try:
            data = json.loads(state_path().read_text(encoding="utf-8"))
            if time.time() - float(data.get("ts") or 0) > 10:
                return {"state": "error", "ready": False}
            return data
        except (OSError, ValueError, TypeError):
            return {"state": "error", "ready": False}

    def _poll(self) -> None:
        data = self._read()
        state = str(data.get("state") or "idle")
        ready = bool(data.get("ready"))
        if state == "idle":
            self.label = "Ready" if ready else "Disconnected"
            self.color = "#9ce6b0" if ready else "#ff9a9a"
        else:
            self.label, self.color = _STATES.get(state, (state.title(), "#c7ced6"))
        self.text = str(data.get("transcript") or "") if self.transcript_enabled else ""
        self.mic.config(fg="#ff9a9a" if data.get("mic_muted") else "#d7dde5")
        self._resize(bool(self.text) or state in {"approval", "error", "transcribing"})
        self._draw()
        self.root.after(150, self._poll)

    def _draw(self) -> None:
        c = self.canvas
        c.delete("all")
        width, height = (EXPANDED if self.expanded else COMPACT)
        _round_rect(c, 2, 2, width - 3, height - 3, 18, fill="#141619", outline="#2c3138")
        eye_y = height // 2 - 3
        left_x, right_x = 34, 74
        for cx in (left_x, right_x):
            rx = 11
            ry = 3 if self.blink else 13
            c.create_oval(cx - rx, eye_y - ry, cx + rx, eye_y + ry,
                             fill="#f2f5f8", outline="")
            if not self.blink:
                c.create_oval(cx - 4, eye_y - 4, cx + 4, eye_y + 4, fill=self.color, outline="")
                c.create_oval(cx - 1, eye_y - 3, cx + 2, eye_y, fill="#ffffff", outline="")
        c.create_text(111, eye_y - 6, text=self.label, fill="#e7edf4",
                      font=("Segoe UI", 10, "bold"), anchor="w")
        detail = self.text or ("Voice, device and Ubuntu connected" if self.label == "Ready"
                               else "Waiting for voice, device and Ubuntu")
        c.create_text(111, eye_y + 11, text=detail[:14 if not self.expanded else 26],
                      fill="#8c96a3", font=("Segoe UI", 8), anchor="w")

    def _schedule_blink(self) -> None:
        self.blink = not self.blink
        self._draw()
        self.root.after(random.randint(2400, 5200), self._schedule_blink)

    def run(self) -> None:
        self.root.mainloop()


def main(argv: Optional[list[str]] = None) -> int:
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(name)s %(levelname)s %(message)s")
    parser = argparse.ArgumentParser(description="Charlie native Windows notch")
    parser.add_argument("--monitor", type=int, default=0, help="monitor index, 0 = primary")
    parser.add_argument("--no-transcript", action="store_true",
                        help="never display or hold a transcript in the notch")
    args = parser.parse_args(argv)
    _dpi_aware()
    Notch(args.monitor, transcript=not args.no_transcript).run()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

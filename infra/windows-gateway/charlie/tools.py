"""Gateway-scoped tool helpers.

Only the symbols the device gateway needs are present here; the assistant tool
registry stays in the main application and is not bundled with the gateway.
"""
from __future__ import annotations

import os
import tempfile
from dataclasses import dataclass, field
from pathlib import Path


@dataclass
class ToolExecutionResult:
    model_text: str = ""
    data: dict = field(default_factory=dict)
    tool_name: str = ""


class ToolRegistry:
    """Import compatibility only; the gateway does not dispatch tools."""

    def register_tool(self, *args, **kwargs):
        def decorator(fn):
            return fn

        return decorator


def file_write(path: str, content: str) -> str:
    target = Path(path).expanduser().resolve()
    home = Path.home().resolve()
    if target != home and home not in target.parents:
        raise ValueError("path must be inside the user's home folder")
    target.parent.mkdir(parents=True, exist_ok=True)
    fd, temporary = tempfile.mkstemp(dir=target.parent, prefix=".charlie-write-")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            handle.write(content)
        os.replace(temporary, target)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)
    return f"Wrote {target.name}"


def desktop_key(keys: str) -> str:
    from charlie.computer.backend import get_backend

    return get_backend().key_press(keys)


def desktop_click_at(x: int, y: int, button: str = "left", double: bool = False) -> str:
    from charlie.computer.backend import get_backend

    return get_backend().click_at(x, y, button=button, double=double)

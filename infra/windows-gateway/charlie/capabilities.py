"""Authoritative Capability Contract and Runtime Capability Index for Charlie V1.

Defines:
- CapabilityOperation: metadata, schema, risk, required leases, timeout, and verifier contract.
- CapabilityDescriptor: domain ownership, provenance, operations, availability, and health checks.
- CapabilityIndex: centralized discovery, registration, lookup, availability, and schema filtering
  for all built-in and extension capabilities.
"""

from __future__ import annotations

import logging
from dataclasses import dataclass, field
from typing import TYPE_CHECKING, Any, Callable, Dict, Iterable, List, Optional, Tuple

try:
    from charlie.desktop import DESKTOP_AVAILABLE as _DESKTOP_AVAILABLE
except ImportError:  # pragma: no cover - guard mirrors charlie/desktop/__init__.py
    _DESKTOP_AVAILABLE = False

try:
    from charlie.browser import BROWSER_AVAILABLE as _BROWSER_AVAILABLE
except ImportError:  # pragma: no cover - guard mirrors charlie/browser/__init__.py
    _BROWSER_AVAILABLE = False

if TYPE_CHECKING:
    from charlie.config import Config

logger = logging.getLogger("charlie.capabilities")

_VALID_RISK_CLASSES = frozenset({
    "safe",
    "reversible",
    "destructive",
    "irreversible",
    "security_sensitive",
})

_VALID_PROVENANCES = frozenset({
    "builtin",
    "extension",
})

_OWNER_LABELS: Dict[str, str] = {
    "tools": "General tools",
    "memory": "Memory",
    "desktop": "Desktop control",
    "browser": "Controlled browser",
    "extensions": "Extensions",
    "system": "System control & diagnostics",
    "research": "Web research",
    "terminal": "Terminal execution",
    "file": "File operations",
    "media": "Media control",
    "calendar": "Calendar",
    "weather": "Weather",
    "vision": "Vision",
    "task": "Task management",
}

_DEFAULT_DOMAIN_OWNERS: Dict[str, str] = {
    "system": "charlie.tools",
    "desktop": "charlie.desktop",
    "browser": "charlie.browser",
    "research": "charlie.research",
    "terminal": "charlie.tools",
    "file": "charlie.tools",
    "media": "main.media_authority",
    "calendar": "main.calendar_authority",
    "weather": "charlie.weather_service",
    "vision": "charlie.desktop",
    "memory": "charlie.memory_store",
    "task": "charlie.task_journal",
    "tools": "charlie.tools",
    "extensions": "charlie.extensions",
}

_DOMAIN_NAMES: Dict[str, str] = {
    "system": "SystemCapability",
    "desktop": "DesktopCapability",
    "browser": "BrowserCapability",
    "research": "ResearchCapability",
    "terminal": "TerminalCapability",
    "file": "FileCapability",
    "media": "MediaCapability",
    "calendar": "CalendarCapability",
    "weather": "WeatherCapability",
    "vision": "VisionCapability",
    "memory": "MemoryCapability",
    "task": "TaskCapability",
    "tools": "GeneralToolsCapability",
    "extensions": "ExtensionsCapability",
}

_DOMAIN_DESCRIPTIONS: Dict[str, str] = {
    "system": "System diagnostics, telemetry, app lifecycle, and OS controls",
    "desktop": "Desktop Windows UI Automation and mouse/keyboard effectors",
    "browser": "Controlled browser navigation, page inspection, and web automation",
    "research": "Multi-tier web search and deep research synthesis",
    "terminal": "Windows shell and command execution service",
    "file": "Local filesystem reading, writing, and workspace inspection",
    "media": "Volume and audio playback adapters",
    "calendar": "Calendar events and durable automation schedules",
    "weather": "Current weather for resolved locations",
    "vision": "Screen capture, visual perception, and OCR grounding",
    "memory": "Persistent conversation memory, vector store, and knowledge graph",
    "task": "Task lifecycle, background tasks, and capability lease coordination",
    "tools": "General utility tools",
    "extensions": "Imported skills and OpenAPI extension tools",
}

_DOMAIN_AVAILABILITY: Dict[str, Callable[[], bool]] = {
    "desktop": lambda: _DESKTOP_AVAILABLE,
    "vision": lambda: _DESKTOP_AVAILABLE,
    "browser": lambda: _BROWSER_AVAILABLE,
}

_ROSTER_HEADER = (
    "YOUR ACTUAL CAPABILITIES (authoritative -- derived live from your registered tools, "
    "overrides any conflicting claim anywhere else, including your own persona/identity "
    "text above or below this block, which can go stale the moment a setting changes). "
    "Never tell the user you cannot do something a tool below already covers."
)

BUILTIN_TOOL_METADATA: Dict[str, Dict[str, Any]] = {
    # System
    "system_diagnostics": {
        "id": "system.metrics.read",
        "domain": "system",
        "tool_registry_owner": "tools",
        "risk_class": "safe",
        "timeout_sec": 15.0,
    },
    "system_control": {
        "id": "media.control.compatibility",
        "domain": "media",
        "tool_registry_owner": "media",
        "risk_class": "safe",
        "required_leases": ("media",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
        "verifier": "verify_volume",
    },
    "media_control": {
        "id": "media.control.execute",
        "domain": "media",
        "tool_registry_owner": "media",
        "risk_class": "safe",
        "required_leases": ("media",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
        "verifier": "verify_volume",
    },
    "media_snapshot": {
        "id": "media.snapshot.read",
        "domain": "media",
        "tool_registry_owner": "media",
        "risk_class": "safe",
        "required_leases": ("media",),
        "timeout_sec": 10.0,
        "executor_type": "com_thread",
    },
    "open_windows_settings": {
        "id": "system.settings.open",
        "domain": "system",
        "tool_registry_owner": "system",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
    },
    "calendar_list": {
        "id": "calendar.events.list",
        "domain": "calendar",
        "tool_registry_owner": "calendar",
        "risk_class": "safe",
        "required_leases": ("calendar",),
        "timeout_sec": 15.0,
    },
    "calendar_create": {
        "id": "calendar.events.create",
        "domain": "calendar",
        "tool_registry_owner": "calendar",
        "risk_class": "reversible",
        "required_leases": ("calendar",),
        "timeout_sec": 15.0,
    },
    "calendar_update": {
        "id": "calendar.events.update",
        "domain": "calendar",
        "tool_registry_owner": "calendar",
        "risk_class": "reversible",
        "required_leases": ("calendar",),
        "timeout_sec": 15.0,
    },
    "calendar_delete": {
        "id": "calendar.events.delete",
        "domain": "calendar",
        "tool_registry_owner": "calendar",
        "risk_class": "destructive",
        "required_leases": ("calendar",),
        "timeout_sec": 15.0,
        "verifier": "verify_calendar_delete_readback",
    },
    "calendar_get": {
        "id": "calendar.events.get",
        "domain": "calendar",
        "tool_registry_owner": "calendar",
        "risk_class": "safe",
        "required_leases": ("calendar",),
        "timeout_sec": 15.0,
    },
    "timer_create": {
        "id": "calendar.timer.create",
        "domain": "calendar",
        "tool_registry_owner": "calendar",
        "risk_class": "reversible",
        "required_leases": ("calendar",),
        "timeout_sec": 15.0,
        "cacheable": False,
        "verifier": "verify_automation_readback",
    },
    "timer_cancel": {
        "id": "calendar.timer.cancel",
        "domain": "calendar",
        "tool_registry_owner": "calendar",
        "risk_class": "reversible",
        "required_leases": ("calendar",),
        "timeout_sec": 15.0,
        "cacheable": False,
        "verifier": "verify_automation_readback",
    },
    "stopwatch_control": {
        "id": "time.stopwatch.control",
        "domain": "tools",
        "tool_registry_owner": "tools",
        "risk_class": "safe",
        "timeout_sec": 5.0,
        "cacheable": False,
        "verifier": "verify_stopwatch_readback",
        "required_leases": ("stopwatch",),
    },
    "dashboard_widget_control": {
        "id": "dashboard.widget.visibility",
        "domain": "tools",
        "tool_registry_owner": "tools",
        "risk_class": "safe",
        "timeout_sec": 5.0,
        "cacheable": False,
        "verifier": "verify_widget_visibility_readback",
        "required_leases": ("dashboard_widgets",),
    },
    "weather_get": {
        "id": "weather.current.read",
        "domain": "weather",
        "tool_registry_owner": "weather",
        "risk_class": "safe",
        "timeout_sec": 12.0,
        "cacheable": False,
        "freshness_sec": 0.0,
    },
    "automation_create": {
        "id": "automation.schedule.create",
        "domain": "calendar",
        "tool_registry_owner": "calendar",
        "risk_class": "reversible",
        "required_leases": ("calendar",),
        "timeout_sec": 15.0,
        "verifier": "verify_automation_readback",
    },
    "automation_update": {
        "id": "automation.schedule.update",
        "domain": "calendar",
        "tool_registry_owner": "calendar",
        "risk_class": "reversible",
        "required_leases": ("calendar",),
        "timeout_sec": 15.0,
        "verifier": "verify_automation_readback",
    },
    "automation_get": {
        "id": "automation.schedule.get",
        "domain": "calendar",
        "tool_registry_owner": "calendar",
        "risk_class": "safe",
        "required_leases": ("calendar",),
        "timeout_sec": 15.0,
    },
    "automation_list": {
        "id": "automation.schedule.list",
        "domain": "calendar",
        "tool_registry_owner": "calendar",
        "risk_class": "safe",
        "required_leases": ("calendar",),
        "timeout_sec": 15.0,
    },
    "automation_cancel": {
        "id": "automation.schedule.cancel",
        "domain": "calendar",
        "tool_registry_owner": "calendar",
        "risk_class": "reversible",
        "required_leases": ("calendar",),
        "timeout_sec": 15.0,
        "verifier": "verify_automation_readback",
    },
    "capabilities": {
        "id": "system.capabilities.roster",
        "domain": "system",
        "tool_registry_owner": "",
        "risk_class": "safe",
        "timeout_sec": 15.0,
    },
    # Desktop
    "desktop_open_app": {
        "id": "desktop.app.open",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "reversible",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "verifier": "verify_app_launch",
    },
    "desktop_close_app": {
        "id": "desktop.app.close",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "destructive",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "verifier": "verify_app_close",
    },
    "desktop_open_url": {
        "id": "desktop.browser.open_url",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "reversible",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "verifier": "verify_browser_navigate",
    },
    "desktop_observe": {
        "id": "desktop.screen.observe",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
    },
    "desktop_read_screen": {
        "id": "desktop.screen.read",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
    },
    "desktop_click": {
        "id": "desktop.element.click",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
    },
    "desktop_type": {
        "id": "desktop.element.type",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
    },
    "desktop_invoke": {
        "id": "desktop.element.invoke",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
    },
    "desktop_key": {
        "id": "desktop.keyboard.press",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
    },
    "desktop_click_at": {
        "id": "desktop.cursor.click_at",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
    },
    "desktop_move": {
        "id": "desktop.cursor.move",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
    },
    "desktop_drag": {
        "id": "desktop.cursor.drag",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
    },
    "desktop_scroll": {
        "id": "desktop.cursor.scroll",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
    },
    "desktop_windows": {
        "id": "desktop.window.list",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
    },
    "desktop_focus": {
        "id": "desktop.window.focus",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
        "verifier": "verify_app_focus",
    },
    "desktop_window": {
        "id": "desktop.window.control",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
        "verifier": "verify_window_state",
    },
    "desktop_move_window": {
        "id": "desktop.window.move",
        "domain": "desktop",
        "tool_registry_owner": "desktop",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
    },
    # Vision
    "desktop_screenshot": {
        "id": "vision.screen.capture",
        "domain": "vision",
        "tool_registry_owner": "desktop",
        "risk_class": "safe",
        "required_leases": ("desktop",),
        "timeout_sec": 15.0,
        "executor_type": "com_thread",
    },
    # Browser
    "browser_task": {
        "id": "browser.task.execute",
        "domain": "browser",
        "tool_registry_owner": "browser",
        "risk_class": "reversible",
        "required_leases": ("browser",),
        "timeout_sec": 100.0,
    },
    "browser_read": {
        "id": "browser.page.read",
        "domain": "browser",
        "tool_registry_owner": "browser",
        "risk_class": "safe",
        "required_leases": ("browser",),
        "timeout_sec": 20.0,
    },
    # Research
    "web_search": {
        "id": "research.web.search",
        "domain": "research",
        "tool_registry_owner": "tools",
        "risk_class": "safe",
        # Leave time for the configured quick budget and its final synthesis.
        "timeout_sec": 50.0,
    },
    "web_research": {
        "id": "research.web.synthesize",
        "domain": "research",
        "tool_registry_owner": "research",
        "risk_class": "safe",
        "timeout_sec": 130.0,
    },
    # Terminal
    "shell_execute": {
        "id": "terminal.shell.execute",
        "domain": "terminal",
        "tool_registry_owner": "tools",
        "risk_class": "destructive",
        # A shell command mutates the filesystem as readily as it spawns
        # processes, so it must serialize against file_write rather than hold
        # process ownership alone.
        "required_leases": ("file", "terminal"),
        "timeout_sec": 30.0,
        "verifier": "verify_terminal_command",
    },
    # File
    "file_read": {
        "id": "file.system.read",
        "domain": "file",
        "tool_registry_owner": "tools",
        "risk_class": "safe",
        "timeout_sec": 10.0,
    },
    "file_write": {
        "id": "file.system.write",
        "domain": "file",
        "tool_registry_owner": "tools",
        "risk_class": "destructive",
        "required_leases": ("file",),
        "timeout_sec": 10.0,
        "verifier": "verify_file_write",
    },
    "download_public_pdf": {
        "id": "file.public_pdf.download",
        "domain": "file",
        "tool_registry_owner": "tools",
        "risk_class": "reversible",
        "required_leases": ("file",),
        "timeout_sec": 120.0,
    },
    # Memory
    "memory": {
        "id": "memory.core.manage",
        "domain": "memory",
        "tool_registry_owner": "memory",
        "risk_class": "destructive",
        "timeout_sec": 15.0,
        # The store and graph use thread-local connections, so concurrent mutation
        # of the same memory can interleave.
        "required_leases": ("memory",),
    },
    "vector_memory": {
        "id": "memory.vector.search",
        "domain": "memory",
        "tool_registry_owner": "memory",
        "risk_class": "safe",
        "timeout_sec": 15.0,
        "verifier": "unavailable",
    },
    "session_search": {
        "id": "memory.session.search",
        "domain": "memory",
        "tool_registry_owner": "memory",
        "risk_class": "safe",
        "timeout_sec": 15.0,
    },
    "recall_results": {
        "id": "memory.results.recall",
        "domain": "memory",
        "tool_registry_owner": "memory",
        "risk_class": "safe",
        "timeout_sec": 15.0,
    },
    "graph_add_fact": {
        "id": "memory.graph.add_fact",
        "domain": "memory",
        "tool_registry_owner": "memory",
        "risk_class": "reversible",
        "timeout_sec": 15.0,
        "required_leases": ("memory",),
    },
    "graph_query": {
        "id": "memory.graph.query",
        "domain": "memory",
        "tool_registry_owner": "memory",
        "risk_class": "safe",
        "timeout_sec": 15.0,
    },
    "graph_consolidate": {
        "id": "memory.graph.consolidate",
        "domain": "memory",
        "tool_registry_owner": "memory",
        "risk_class": "destructive",
        "timeout_sec": 15.0,
        "required_leases": ("memory",),
    },
    # Task
    "start_background_task": {
        "id": "task.background.start",
        "domain": "task",
        "tool_registry_owner": "tools",
        "risk_class": "reversible",
        "timeout_sec": 15.0,
        # Task admission mutates the shared journal and worker pool.
        "required_leases": ("task",),
    },
    "charlie_self_query": {
        "id": "system.charlie_self_query",
        "domain": "system",
        "tool_registry_owner": "system",
        "risk_class": "safe",
        "timeout_sec": 15.0,
    },
    "charlie_doctor_diagnose": {
        "id": "system.charlie_doctor_diagnose",
        "domain": "system",
        "tool_registry_owner": "system",
        "risk_class": "safe",
        "timeout_sec": 15.0,
    },
    "charlie_self_extension_propose": {
        "id": "extensions.charlie_self_extension_propose",
        "domain": "extensions",
        "tool_registry_owner": "extensions",
        "risk_class": "reversible",
        "timeout_sec": 15.0,
        "required_leases": ("file", "terminal"),
    },
}

# Every mutating builtin declares a verifier policy. Unsupported readback stays
# explicit so the shared execution boundary can report it as unavailable.
_SEMANTIC_ACTIONS = frozenset({
    "cancel", "click", "close", "compatibility", "control", "create", "delete", "drag", "execute",
    "focus", "invoke", "manage", "move", "navigate", "open", "press", "scroll", "type", "update",
    "visibility", "add_fact", "consolidate", "start",
})
for _builtin_metadata in BUILTIN_TOOL_METADATA.values():
    semantic_action = _builtin_metadata.get("id", "").rsplit(".", 1)[-1] in _SEMANTIC_ACTIONS
    if _builtin_metadata.get("risk_class") != "safe" or semantic_action:
        _builtin_metadata.setdefault("verifier", "unavailable")

# Non-cacheable operations must execute through the current capability owner.
_NON_CACHEABLE_TOOLS = frozenset({
    "system_diagnostics",
    "capabilities",
    "desktop_open_app",
    "desktop_close_app",
    "desktop_open_url",
    "desktop_observe",
    "desktop_read_screen",
    "desktop_click",
    "desktop_type",
    "desktop_invoke",
    "desktop_key",
    "desktop_click_at",
    "desktop_move",
    "desktop_drag",
    "desktop_scroll",
    "desktop_windows",
    "desktop_focus",
    "desktop_window",
    "desktop_move_window",
    "desktop_screenshot",
    "browser_read",
    "media_snapshot",
    "file_read",
    "calendar_list",
    "calendar_get",
    "automation_get",
    "automation_list",
    "timer_create",
    "timer_cancel",
    "stopwatch_control",
    "dashboard_widget_control",
    "vector_memory",
    "session_search",
    "recall_results",
    "graph_query",
    "web_search",
    "web_research",
    "weather_get",
})
_POLLABLE_OBSERVATION_TOOLS = frozenset({
    "system_diagnostics",
    "desktop_observe",
    "desktop_read_screen",
    "desktop_windows",
    "desktop_screenshot",
    "browser_read",
    "media_snapshot",
    "calendar_list",
    "calendar_get",
    "automation_get",
    "automation_list",
})
for _tool_name in _NON_CACHEABLE_TOOLS:
    BUILTIN_TOOL_METADATA[_tool_name].update(cacheable=False)
for _tool_name in _POLLABLE_OBSERVATION_TOOLS:
    BUILTIN_TOOL_METADATA[_tool_name].update(cacheable=False, freshness_sec=0.0)
for _tool_name in _POLLABLE_OBSERVATION_TOOLS:
    BUILTIN_TOOL_METADATA[_tool_name]["poll_interval_sec"] = (
        0.5 if _tool_name.startswith("desktop_") else 1.0
    )


def get_builtin_tool_metadata(name: str) -> Optional[Dict[str, Any]]:
    """Return a copy of canonical metadata for a known built-in tool."""
    metadata = BUILTIN_TOOL_METADATA.get(name)
    return dict(metadata) if metadata is not None else None


@dataclass
class CapabilityOperation:
    """Metadata and execution contract for a single capability operation / tool."""

    id: str
    name: str
    description: str
    parameters_schema: Dict[str, Any]
    risk_class: str = "security_sensitive"
    required_leases: Tuple[str, ...] = ()
    timeout_sec: float = 15.0
    is_interactive: bool = False
    verifier: Optional[str] = None
    executor_type: Optional[str] = None
    func: Optional[Callable[..., Any]] = None
    cacheable: bool = False
    freshness_sec: Optional[float] = None
    poll_interval_sec: Optional[float] = None

    def __post_init__(self) -> None:
        self.id = str(self.id).strip()
        if not self.id:
            raise ValueError("Operation ID cannot be empty")
        self.name = str(self.name).strip()
        if not self.name:
            raise ValueError("Operation name cannot be empty")
        if self.risk_class not in _VALID_RISK_CLASSES:
            raise ValueError(
                f"Invalid risk_class '{self.risk_class}'. Must be one of {_VALID_RISK_CLASSES}"
            )
        if isinstance(self.required_leases, list):
            self.required_leases = tuple(self.required_leases)
        if not isinstance(self.parameters_schema, dict):
            self.parameters_schema = {"type": "object", "properties": {}}

    def to_tool_definition(self) -> Dict[str, Any]:
        """Format as OpenAI / Anthropic function definition schema."""
        return {
            "type": "function",
            "function": {
                "name": self.name,
                "description": self.description,
                "parameters": self.parameters_schema,
            },
        }


@dataclass
class CapabilityDescriptor:
    """Contract and metadata for a capability domain."""

    id: str
    name: str
    description: str
    owner: str
    provenance: str = "builtin"
    source: Optional[str] = None
    operations: Dict[str, CapabilityOperation] = field(default_factory=dict)
    availability_check: Optional[Callable[[], bool]] = None
    health_check: Optional[Callable[[], Dict[str, Any]]] = None

    def __post_init__(self) -> None:
        self.id = str(self.id).strip()
        if not self.id:
            raise ValueError("Capability ID cannot be empty")
        self.name = str(self.name).strip()
        if not self.name:
            raise ValueError("Capability name cannot be empty")
        if self.provenance not in _VALID_PROVENANCES:
            raise ValueError(
                f"Invalid provenance '{self.provenance}'. Must be one of {_VALID_PROVENANCES}"
            )
        if not self.owner:
            raise ValueError("Capability owner cannot be empty")

    def is_available(self) -> bool:
        """Check if this capability is available in the current runtime/environment."""
        if self.availability_check is not None:
            try:
                return bool(self.availability_check())
            except Exception as e:
                logger.warning("Availability check for capability '%s' failed: %s", self.id, e)
                return False
        return True

    def get_health(self) -> Dict[str, Any]:
        """Return diagnostic health snapshot for this capability."""
        available = self.is_available()
        status = "ok" if available else "degraded"
        details: Dict[str, Any] = {"status": status, "available": available}
        if self.health_check is not None:
            try:
                custom = self.health_check()
                if isinstance(custom, dict):
                    details.update(custom)
                    if "status" in custom:
                        details["status"] = custom["status"]
                    elif not available:
                        details["status"] = "degraded"
            except Exception as e:
                logger.warning("Health check for capability '%s' failed: %s", self.id, e)
                details["status"] = "error"
                details["error"] = str(e)
        return details

    def add_operation(self, operation: CapabilityOperation) -> None:
        self.operations[operation.name] = operation


class CapabilityIndex:
    """Runtime central authority for discovering, registering, and querying capabilities."""

    def __init__(self) -> None:
        self._capabilities: Dict[str, CapabilityDescriptor] = {}
        # Secondary indexes for rapid O(1) lookup
        self._op_by_name: Dict[str, Tuple[str, CapabilityOperation]] = {}
        self._op_by_id: Dict[str, Tuple[str, CapabilityOperation]] = {}
        # Names synchronized from ToolRegistry. Direct capability descriptors
        # are useful for introspection/classification but are not model-callable
        # tools unless they also arrive through register_tool_in_index().
        self._tool_registry_names: set[str] = set()

    def _detach_operation(
        self,
        operation: CapabilityOperation,
        domain: Optional[str] = None,
    ) -> None:
        """Remove one operation without disturbing a newer replacement."""
        descriptor = self._capabilities.get(domain) if domain is not None else None
        if descriptor is not None and descriptor.operations.get(operation.name) is operation:
            descriptor.operations.pop(operation.name, None)

        current = self._op_by_name.get(operation.name)
        if current is not None and current[1] is operation:
            self._op_by_name.pop(operation.name, None)

        current = self._op_by_id.get(operation.id)
        if current is not None and current[1] is operation:
            self._op_by_id.pop(operation.id, None)

        if operation.name not in self._op_by_name:
            self._tool_registry_names.discard(operation.name)

    def register_capability(self, descriptor: CapabilityDescriptor) -> None:
        """Register a new capability domain with its operations."""
        if descriptor.id in self._capabilities:
            raise ValueError(f"Capability with ID '{descriptor.id}' is already registered")

        # A descriptor must not silently shadow an operation owned by another
        # descriptor. The tool-registration helper performs explicit
        # replacement cleanup for reloadable ToolRegistry operations.
        for op in descriptor.operations.values():
            existing = self._op_by_name.get(op.name)
            if existing is not None:
                raise ValueError(f"Operation with name '{op.name}' is already registered")
            existing = self._op_by_id.get(op.id)
            if existing is not None:
                raise ValueError(f"Operation with ID '{op.id}' is already registered")

        self._capabilities[descriptor.id] = descriptor
        for op in descriptor.operations.values():
            self._op_by_name[op.name] = (descriptor.id, op)
            self._op_by_id[op.id] = (descriptor.id, op)
        logger.debug(
            "Registered capability '%s' (%s) with %d operations",
            descriptor.id,
            descriptor.name,
            len(descriptor.operations),
        )

    def unregister_capability(self, capability_id: str) -> bool:
        """Remove a capability and its operations from the index."""
        desc = self._capabilities.pop(capability_id, None)
        if desc is None:
            return False

        for op in desc.operations.values():
            self._detach_operation(op, capability_id)
        logger.debug("Unregistered capability '%s'", capability_id)
        return True

    def get_capability(self, capability_id: str) -> Optional[CapabilityDescriptor]:
        return self._capabilities.get(capability_id)

    def list_capabilities(self, include_unavailable: bool = True) -> List[CapabilityDescriptor]:
        if include_unavailable:
            return list(self._capabilities.values())
        return [c for c in self._capabilities.values() if c.is_available()]

    def get_operation(self, name_or_id: str) -> Optional[CapabilityOperation]:
        """Look up operation by tool name (e.g. 'file_read') or semantic ID (e.g. 'file.read')."""
        if name_or_id in self._op_by_name:
            return self._op_by_name[name_or_id][1]
        if name_or_id in self._op_by_id:
            return self._op_by_id[name_or_id][1]
        return None

    def get_operation_domain(self, name_or_id: str) -> Optional[str]:
        if name_or_id in self._op_by_name:
            return self._op_by_name[name_or_id][0]
        if name_or_id in self._op_by_id:
            return self._op_by_id[name_or_id][0]
        return None

    def is_tool_registered(self, name: str) -> bool:
        """Return whether a callable tool was synchronized from ToolRegistry."""
        return name in self._tool_registry_names

    def find_operations(
        self,
        domain: Optional[str] = None,
        available_only: bool = True,
    ) -> List[CapabilityOperation]:
        """Find operations matching criteria."""
        ops: List[CapabilityOperation] = []
        for cap_id, desc in self._capabilities.items():
            if domain is not None and cap_id != domain:
                continue
            if available_only and not desc.is_available():
                continue
            ops.extend(desc.operations.values())
        return ops

    def is_available(self, capability_id_or_op: str) -> bool:
        """Check availability of either a capability domain or a specific operation."""
        if capability_id_or_op in self._capabilities:
            return self._capabilities[capability_id_or_op].is_available()

        domain = self.get_operation_domain(capability_id_or_op)
        if domain is not None and domain in self._capabilities:
            return self._capabilities[domain].is_available()

        return False

    def get_health(self, capability_id: Optional[str] = None) -> Dict[str, Any]:
        """Get health for one capability or aggregated summary across all capabilities."""
        if capability_id is not None:
            cap = self._capabilities.get(capability_id)
            if cap is None:
                return {"status": "unknown", "error": f"Capability '{capability_id}' not found"}
            return cap.get_health()

        results: Dict[str, Any] = {}
        overall = "ok"
        for cid, cap in self._capabilities.items():
            h = cap.get_health()
            results[cid] = h
            if h.get("status") == "error":
                overall = "error"
            elif h.get("status") == "degraded" and overall != "error":
                overall = "degraded"
        return {"status": overall, "capabilities": results}

    def filter_schemas(
        self,
        domains: Optional[Iterable[str]] = None,
        available_only: bool = True,
        registered_only: bool = False,
        config: Optional["Config"] = None,
    ) -> List[Dict[str, Any]]:
        """Return OpenAI-compatible schemas for matching active capabilities.

        ``registered_only`` is used by model-facing projections. Direct
        capability descriptors can exist for introspection/classification
        without representing a callable ToolRegistry operation.
        """
        domain_set = set(domains) if domains is not None else None
        schemas: List[Dict[str, Any]] = []
        desktop_ok = config is None or (config.desktop_control_enabled and _DESKTOP_AVAILABLE)
        browser_ok = config is None or (config.browser_enabled and _BROWSER_AVAILABLE)
        for cap_id, desc in self._capabilities.items():
            if domain_set is not None and cap_id not in domain_set:
                continue
            if available_only and not desc.is_available():
                continue
            for op in desc.operations.values():
                if registered_only and not self.is_tool_registered(op.name):
                    continue
                if config is not None and not _operation_enabled_for_config(
                    op, cap_id, desktop_ok, browser_ok
                ):
                    continue
                schemas.append(op.to_tool_definition())
        return schemas


# Global authoritative capability index
capability_index = CapabilityIndex()


def get_capability_index() -> CapabilityIndex:
    """Return Charlie's process-authoritative capability registry."""
    return capability_index


def register_tool_in_index(
    name: str,
    description: str,
    schema: Dict[str, Any],
    func: Optional[Callable[..., Any]] = None,
    owner: str = "tools",
    risk_class: Optional[str] = None,
    is_interactive: bool = False,
    index: Optional[CapabilityIndex] = None,
    cacheable: Optional[bool] = None,
    freshness_sec: Optional[float] = None,
    poll_interval_sec: Optional[float] = None,
    required_leases: Optional[Tuple[str, ...]] = None,
) -> CapabilityOperation:
    """Register a tool into CapabilityIndex, creating domain descriptor on-demand if needed."""
    if index is None:
        index = capability_index

    meta = get_builtin_tool_metadata(name)
    if meta is not None:
        domain = meta["domain"]
        op_id = meta["id"]
        eff_risk = meta["risk_class"]
        required_leases = meta.get("required_leases", ())
        timeout_sec = meta.get("timeout_sec", 15.0)
        executor_type = meta.get("executor_type")
        verifier = meta.get("verifier")
        if verifier is not None:
            from charlie.verifiers import is_registered_verifier

            if not is_registered_verifier(verifier):
                raise ValueError(
                    f"Tool '{name}' declares unregistered verifier '{verifier}'"
                )
        eff_cacheable = meta.get("cacheable", executor_type != "com_thread")
        eff_freshness_sec = meta.get("freshness_sec", freshness_sec)
        eff_poll_interval_sec = meta.get("poll_interval_sec", poll_interval_sec)
    else:
        domain = owner or "tools"
        if owner == "extensions":
            domain = "extensions"

        op_id = f"{domain}.{name}"
        eff_risk = risk_class or "security_sensitive"
        required_leases = required_leases or ()
        timeout_sec = 15.0
        executor_type = None
        verifier = None
        eff_cacheable = cacheable is True
        eff_freshness_sec = freshness_sec
        eff_poll_interval_sec = poll_interval_sec

    op = CapabilityOperation(
        id=op_id,
        name=name,
        description=description,
        parameters_schema=schema,
        risk_class=eff_risk,
        required_leases=required_leases,
        timeout_sec=timeout_sec,
        is_interactive=is_interactive,
        verifier=verifier,
        executor_type=executor_type,
        func=func,
        cacheable=eff_cacheable,
        freshness_sec=eff_freshness_sec,
        poll_interval_sec=eff_poll_interval_sec,
    )

    cap_desc = index.get_capability(domain)
    if cap_desc is None:
        provenance = "builtin"
        source = None
        # A skill registration reaches this path with owner="skills", so matching
        # only the extensions domain would let skill tools execute unleased.
        if domain in {"extensions", "skills"} or domain.startswith("extension"):
            provenance = "extension"

        owner_module = _DEFAULT_DOMAIN_OWNERS.get(domain, f"charlie.{domain}")
        cap_name = _DOMAIN_NAMES.get(domain, f"{domain.capitalize()}Capability")
        cap_desc = CapabilityDescriptor(
            id=domain,
            name=cap_name,
            description=_DOMAIN_DESCRIPTIONS.get(domain, f"{cap_name} domain"),
            owner=owner_module,
            provenance=provenance,
            source=source,
            operations={},
            availability_check=_DOMAIN_AVAILABILITY.get(domain),
        )
        index.register_capability(cap_desc)

    # Update secondary index lookup tables
    existing = index._op_by_name.get(op.name)
    if existing is not None:
        index._detach_operation(existing[1], existing[0])
    existing = index._op_by_id.get(op.id)
    if existing is not None:
        index._detach_operation(existing[1], existing[0])
    cap_desc.add_operation(op)
    index._op_by_name[op.name] = (domain, op)
    index._op_by_id[op.id] = (domain, op)
    if func is not None:
        index._tool_registry_names.add(op.name)
    return op


def unregister_tool_from_index(name: str, index: Optional[CapabilityIndex] = None) -> bool:
    """Remove a tool from CapabilityIndex."""
    if index is None:
        index = capability_index
    if name not in index._op_by_name:
        return False
    domain, op = index._op_by_name.pop(name)
    index._detach_operation(op, domain)
    return True


# ---------------------------------------------------------------------------
# Roster & Snapshot views
# ---------------------------------------------------------------------------


def _operation_enabled_for_config(
    operation: CapabilityOperation,
    domain: str,
    desktop_ok: bool,
    browser_ok: bool,
) -> bool:
    """Apply runtime config gates to an operation projected from CapabilityIndex."""
    if not desktop_ok and (domain in {"desktop", "vision"} or "desktop" in operation.required_leases):
        return False
    if not browser_ok and (domain == "browser" or "browser" in operation.required_leases):
        return False
    return True


def build_capability_roster(
    registry_or_index: Any,
    config: "Config",
) -> str:
    """Group every registered tool by its owner/domain into one compact line per group.

    Supports either legacy ToolRegistry or CapabilityIndex.
    """
    desktop_ok = config.desktop_control_enabled and _DESKTOP_AVAILABLE
    browser_ok = config.browser_enabled and _BROWSER_AVAILABLE

    groups: Dict[str, List[str]] = {}

    if hasattr(registry_or_index, "get_tool_definitions"):
        for defn in registry_or_index.get_tool_definitions():
            name = defn["function"]["name"]
            owner = registry_or_index.get_owner(name) or "tools"
            if owner == "desktop" and not desktop_ok:
                continue
            if owner == "browser" and not browser_ok:
                continue
            groups.setdefault(owner, []).append(f"{name} ({defn['function']['description']})")
    elif isinstance(registry_or_index, CapabilityIndex):
        for desc in registry_or_index.list_capabilities(include_unavailable=False):
            if desc.id == "desktop" and not desktop_ok:
                continue
            if desc.id == "browser" and not browser_ok:
                continue
            for op in desc.operations.values():
                if not registry_or_index.is_tool_registered(op.name):
                    continue
                if not _operation_enabled_for_config(op, desc.id, desktop_ok, browser_ok):
                    continue
                owner = desc.id
                groups.setdefault(owner, []).append(f"{op.name} ({op.description})")

    if not groups:
        return ""

    lines = [_ROSTER_HEADER]
    for owner in sorted(groups):
        label = _OWNER_LABELS.get(owner, owner.capitalize())
        lines.append(f"- {label}: " + "; ".join(groups[owner]))
    return "\n".join(lines)


def build_capability_snapshot(
    registry_or_index: Any,
    config: "Config",
) -> dict:
    """Return a secret-free, machine-readable view of currently usable capabilities."""
    desktop_ok = config.desktop_control_enabled and _DESKTOP_AVAILABLE
    browser_ok = config.browser_enabled and _BROWSER_AVAILABLE
    tools = []

    if hasattr(registry_or_index, "get_tool_definitions"):
        for definition in registry_or_index.get_tool_definitions():
            function = definition["function"]
            name = function["name"]
            owner = registry_or_index.get_owner(name) or "tools"
            if owner == "desktop" and not desktop_ok:
                continue
            if owner == "browser" and not browser_ok:
                continue
            tools.append({
                "name": name,
                "description": function["description"],
                "owner": owner,
                "risk_class": registry_or_index.get_risk_class(name),
            })
    elif isinstance(registry_or_index, CapabilityIndex):
        for desc in registry_or_index.list_capabilities(include_unavailable=False):
            if desc.id == "desktop" and not desktop_ok:
                continue
            if desc.id == "browser" and not browser_ok:
                continue
            for op in desc.operations.values():
                if not registry_or_index.is_tool_registered(op.name):
                    continue
                if not _operation_enabled_for_config(op, desc.id, desktop_ok, browser_ok):
                    continue
                tools.append({
                    "name": op.name,
                    "description": op.description,
                    "owner": desc.id,
                    "risk_class": op.risk_class,
                })

    return {
        "tools": tools,
        "subsystems": {
            "desktop": {"enabled": config.desktop_control_enabled, "available": _DESKTOP_AVAILABLE},
            "browser": {"enabled": config.browser_enabled, "available": _BROWSER_AVAILABLE},
            "telegram": {
                "enabled": config.telegram_enabled,
                "configured": bool(config.telegram_bot_token and config.telegram_user_id > 0),
            },
        },
    }

"""Small contracts for one assistant interaction.

These types define the boundary between channel ingress, orchestration, and
execution results.  They deliberately contain no routing, persistence, or
renderer behavior.  Existing runtime callers can adopt them incrementally;
    ``ResultEnvelope`` retains the fields used by runtime result and verification rules.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from enum import StrEnum
from typing import Any, Mapping, Optional
from uuid import uuid4

from charlie.utils import utc_now_iso
from charlie.request_context import RequestOriginContext, seal_context, unseal_context


class TurnContractError(ValueError):
    """Raised when a turn boundary object violates its correlation contract."""


class ResultStatus(StrEnum):
    """Supported statuses for a capability operation result."""

    COMPLETED = "completed"
    FAILED = "failed"
    PARTIALLY_COMPLETED = "partially_completed"
    UNVERIFIED = "unverified"
    CANCELLED = "cancelled"
    BLOCKED = "blocked"


class RoutingSource(StrEnum):
    """Small vocabulary describing which routing boundary selected a turn."""

    DETERMINISTIC = "deterministic"
    FASTPATH = "fastpath"
    RESEARCH_ROUTER = "research_router"
    BROWSER_CONTEXT = "browser_context"
    MODEL = "model"
    CONVERSATION = "conversation"
    CONTROL = "control"


class FreshnessRequirement(StrEnum):
    """Freshness levels recorded when request wording requires live information."""

    LIVE = "live"


class ExecutionPolicy(StrEnum):
    """Internal execution semantics selected for one conversational turn."""

    CONVERSATION = "conversation"
    GROUNDED_ANSWER = "grounded_answer"
    RESEARCH = "research"
    ACTION = "action"
    WORK = "work"
    AUTOMATION = "automation"
    LIVE_ASSIST = "live_assist"


class VerificationStatus(StrEnum):
    """Semantic postcondition state for one executed operation."""

    VERIFIED_SUCCESS = "verified_success"
    EXECUTED_UNVERIFIED = "executed_unverified"
    VERIFIED_FAILURE = "verified_failure"
    VERIFICATION_UNAVAILABLE = "verification_unavailable"


_ROUTING_SOURCE_VALUES = frozenset(item.value for item in RoutingSource)
_FRESHNESS_REQUIREMENT_VALUES = frozenset(item.value for item in FreshnessRequirement)
_EXECUTION_POLICY_VALUES = frozenset(item.value for item in ExecutionPolicy)
_VERIFICATION_STATUS_VALUES = frozenset(item.value for item in VerificationStatus)


def _require_text(value: str, field_name: str) -> None:
    if not isinstance(value, str) or not value.strip():
        raise TurnContractError(f"{field_name} must be a non-empty string")


@dataclass(frozen=True)
class TurnRequest:
    """The single identity-bearing request created by a channel adapter."""

    turn_id: str
    session_id: str
    input: str
    channel: str
    created_at: str = field(default_factory=utc_now_iso)
    task_id: Optional[str] = None
    # Opaque to the contract layer; the runtime may attach an asyncio/event
    # handle without making the shared contract depend on a cancellation type.
    cancellation_context: Any = None
    input_quality: Mapping[str, Any] = field(default_factory=dict)
    origin_context_sealed: Optional[dict[str, Any]] = None

    @classmethod
    def allocate(
        cls,
        user_input: str,
        session_id: str,
        channel: str,
        *,
        cancellation_context: Any = None,
        input_quality: Optional[Mapping[str, Any]] = None,
        origin_context: Optional[RequestOriginContext] = None,
        delegation_key: Optional[bytes] = None,
    ) -> "TurnRequest":
        """Allocate one request identity at a normalized channel boundary."""

        return cls(
            turn_id=uuid4().hex,
            session_id=session_id,
            input=user_input,
            channel=channel,
            cancellation_context=cancellation_context,
            input_quality=dict(input_quality or {}),
            origin_context_sealed=seal_context(origin_context, delegation_key) if (origin_context and delegation_key) else None,
        )

    def origin_context(self, delegation_key: bytes) -> Optional[RequestOriginContext]:
        """Return the authenticated origin context for this request."""
        if self.origin_context_sealed is None:
            return None
        if not delegation_key:
            return None
        return unseal_context(self.origin_context_sealed, delegation_key)
    def __post_init__(self) -> None:
        _require_text(self.turn_id, "turn_id")
        _require_text(self.session_id, "session_id")
        _require_text(self.input, "input")
        _require_text(self.channel, "channel")
        if not isinstance(self.input_quality, Mapping):
            raise TurnContractError("input_quality must be a mapping")
        if self.task_id is not None:
            _require_text(self.task_id, "task_id")
        _require_text(self.created_at, "created_at")


@dataclass(frozen=True)
class TurnContext:
    """Read-only context assembled for one ``TurnRequest``."""

    turn_id: str
    session_id: str
    channel: str
    recent_conversation: tuple[Mapping[str, Any], ...] = ()
    relevant_memory: tuple[Mapping[str, Any], ...] = ()
    active_tasks: tuple[Mapping[str, Any], ...] = ()
    world_state: Mapping[str, Any] = field(default_factory=dict)
    permissions: Mapping[str, Any] = field(default_factory=dict)
    runtime_capabilities: tuple[str, ...] = ()

    def __post_init__(self) -> None:
        _require_text(self.turn_id, "turn_id")
        _require_text(self.session_id, "session_id")
        _require_text(self.channel, "channel")

    @classmethod
    def for_request(cls, request: TurnRequest, **kwargs: Any) -> "TurnContext":
        """Create a context with request identity copied exactly once."""

        return cls(
            turn_id=request.turn_id,
            session_id=request.session_id,
            channel=request.channel,
            **kwargs,
        )


@dataclass(frozen=True)
class IntentDecision:
    """The routing decision produced after deterministic/LLM classification."""

    turn_id: str
    session_id: str
    original_request: str
    intent: str
    capabilities: tuple[str, ...] = ()
    freshness_requirement: Optional[str] = None
    routing_source: str = RoutingSource.DETERMINISTIC.value
    confidence: Optional[float] = None
    rationale: str = ""
    execution_policy: str = ExecutionPolicy.CONVERSATION.value
    external_action_required: bool = False
    durable_work_required: bool = False

    def __post_init__(self) -> None:
        _require_text(self.turn_id, "turn_id")
        _require_text(self.session_id, "session_id")
        _require_text(self.original_request, "original_request")
        _require_text(self.intent, "intent")
        _require_text(self.routing_source, "routing_source")
        routing_source = (
            self.routing_source.value if isinstance(self.routing_source, RoutingSource) else self.routing_source
        )
        if routing_source not in _ROUTING_SOURCE_VALUES:
            raise TurnContractError(f"unsupported routing_source: {routing_source}")
        object.__setattr__(self, "routing_source", routing_source)
        if self.freshness_requirement is not None:
            freshness = (
                self.freshness_requirement.value
                if isinstance(self.freshness_requirement, FreshnessRequirement)
                else self.freshness_requirement
            )
            if freshness not in _FRESHNESS_REQUIREMENT_VALUES:
                raise TurnContractError(f"unsupported freshness_requirement: {freshness}")
            object.__setattr__(self, "freshness_requirement", freshness)
        if self.confidence is not None and not 0.0 <= self.confidence <= 1.0:
            raise TurnContractError("confidence must be between 0 and 1")
        if any(not isinstance(capability, str) or not capability.strip() for capability in self.capabilities):
            raise TurnContractError("capabilities must contain non-empty strings")
        execution_policy = (
            self.execution_policy.value
            if isinstance(self.execution_policy, ExecutionPolicy)
            else self.execution_policy
        )
        if execution_policy not in _EXECUTION_POLICY_VALUES:
            raise TurnContractError(f"unsupported execution_policy: {execution_policy}")
        object.__setattr__(self, "execution_policy", execution_policy)
        if type(self.external_action_required) is not bool:
            raise TurnContractError("external_action_required must be a bool")
        if type(self.durable_work_required) is not bool:
            raise TurnContractError("durable_work_required must be a bool")
        object.__setattr__(self, "capabilities", tuple(self.capabilities))

    @classmethod
    def for_request(cls, request: TurnRequest, **kwargs: Any) -> "IntentDecision":
        """Build a decision while copying request identity and wording exactly."""

        return cls(
            turn_id=request.turn_id,
            session_id=request.session_id,
            original_request=request.input,
            **kwargs,
        )

    def to_dict(self) -> dict[str, Any]:
        """Return the metadata-safe form used by runtime observers."""

        return {
            "turn_id": self.turn_id,
            "session_id": self.session_id,
            "original_request": self.original_request,
            "intent": self.intent,
            "capabilities": list(self.capabilities),
            "execution_policy": self.execution_policy,
            "freshness_requirement": self.freshness_requirement,
            "external_action_required": self.external_action_required,
            "durable_work_required": self.durable_work_required,
            "routing_source": self.routing_source,
            "confidence": self.confidence,
            "rationale": self.rationale,
        }


@dataclass
class ResultEnvelope:
    """Execution/lifecycle result shared by runtime channels.

    ``turn_id``, evidence, artifacts, and errors are part of the canonical
    runtime result contract.
    """

    request: str = ""
    task_id: Optional[str] = None
    session_id: Optional[str] = None
    capability: Optional[str] = None
    operation: Optional[str] = None
    status: str = ResultStatus.COMPLETED.value
    progress: float = 1.0
    result: Any = None
    verification: Optional[dict[str, Any]] = None
    verification_status: Optional[str] = None
    risk_class: str = "safe"
    requires_approval: bool = False
    reason: str = ""
    source: str = "direct"
    data: dict[str, Any] = field(default_factory=dict)
    turn_id: Optional[str] = None
    evidence: list[Any] = field(default_factory=list)
    artifacts: list[Any] = field(default_factory=list)
    errors: list[str] = field(default_factory=list)

    def __post_init__(self) -> None:
        if self.turn_id is not None:
            _require_text(self.turn_id, "turn_id")
        if self.task_id is not None:
            _require_text(self.task_id, "task_id")
        if self.session_id is not None:
            _require_text(self.session_id, "session_id")
        if self.verification_status is not None:
            verification_status = (
                self.verification_status.value
                if isinstance(self.verification_status, VerificationStatus)
                else self.verification_status
            )
            if verification_status not in _VERIFICATION_STATUS_VALUES:
                raise TurnContractError(f"unsupported verification_status: {verification_status}")
            object.__setattr__(self, "verification_status", verification_status)

    def to_dict(self) -> dict[str, Any]:
        """Return the JSON-shaped form used at process/event boundaries."""

        return {
            "request": self.request,
            "turn_id": self.turn_id,
            "task_id": self.task_id,
            "session_id": self.session_id,
            "capability": self.capability,
            "operation": self.operation,
            "status": self.status,
            "progress": self.progress,
            "result": self.result,
            "evidence": list(self.evidence),
            "artifacts": list(self.artifacts),
            "verification": self.verification,
            "verification_status": self.verification_status,
            "errors": list(self.errors),
            "risk_class": self.risk_class,
            "requires_approval": self.requires_approval,
            "reason": self.reason,
            "source": self.source,
            "data": dict(self.data),
        }

    @classmethod
    def from_dict(cls, data: Mapping[str, Any]) -> "ResultEnvelope":
        """Hydrate a result without inventing missing correlation IDs."""

        return cls(
            request=str(data.get("request", "")),
            turn_id=data.get("turn_id"),
            task_id=data.get("task_id"),
            session_id=data.get("session_id"),
            capability=data.get("capability"),
            operation=data.get("operation") or data.get("tool_name"),
            status=str(data.get("status", "completed")),
            progress=float(data.get("progress", 1.0)),
            result=data.get("result"),
            evidence=list(data.get("evidence") or []),
            artifacts=list(data.get("artifacts") or []),
            verification=data.get("verification"),
            verification_status=data.get("verification_status"),
            errors=[str(error) for error in (data.get("errors") or [])],
            risk_class=str(data.get("risk_class", "safe")),
            requires_approval=bool(data.get("requires_approval", False)),
            reason=str(data.get("reason", "")),
            source=str(data.get("source", "direct")),
            data=dict(data.get("data") or {}),
        )


def validate_turn_chain(
    request: TurnRequest,
    *,
    context: Optional[TurnContext] = None,
    decision: Optional[IntentDecision] = None,
    result: Optional[ResultEnvelope] = None,
    executable: bool = False,
) -> None:
    """Validate identity continuity across the turn's planned boundaries."""

    if context is not None and (
        context.turn_id != request.turn_id
        or context.session_id != request.session_id
        or context.channel != request.channel
    ):
        raise TurnContractError("TurnContext identity does not match TurnRequest")

    if decision is not None and (
        decision.turn_id != request.turn_id
        or decision.session_id != request.session_id
        or decision.original_request != request.input
    ):
        raise TurnContractError("IntentDecision identity does not match TurnRequest")

    if result is not None:
        if result.turn_id != request.turn_id or result.session_id != request.session_id:
            raise TurnContractError("ResultEnvelope identity does not match TurnRequest")
        if request.task_id is not None and result.task_id != request.task_id:
            raise TurnContractError("ResultEnvelope task_id does not match TurnRequest")

    if executable and request.task_id is None:
        raise TurnContractError("executable turns require a task_id")


__all__ = [
    "ExecutionPolicy",
    "IntentDecision",
    "FreshnessRequirement",
    "ResultEnvelope",
    "ResultStatus",
    "RoutingSource",
    "TurnContext",
    "TurnContractError",
    "TurnRequest",
    "VerificationStatus",
    "validate_turn_chain",
]

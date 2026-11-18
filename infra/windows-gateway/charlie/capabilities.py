"""Gateway-scoped capability placeholder.

The gateway never dispatches capabilities directly; every operation arrives as
an authenticated UserDevices request and is checked against consent/policy.
"""

capability_index: dict[str, object] = {}

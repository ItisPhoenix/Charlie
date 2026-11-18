"""Consent-scope regression tests for the Windows device gateway (TEST/MOCK).

The policy file and audit sink are redirected to isolated fakes; no real consent
record is read or written and no command is executed.
"""
from __future__ import annotations

import pytest

from charlie import consent_policy as cp

APP_METHODS = ("appDiscover", "appLaunch", "appFocus", "appVerify")


@pytest.fixture
def policy(tmp_path, monkeypatch):
    path = tmp_path / "consent.json"
    monkeypatch.setattr(cp, "consent_path", lambda: path)
    monkeypatch.setattr(cp, "_dpapi", lambda data, *, protect: data)
    audits: list[tuple] = []
    monkeypatch.setattr(
        cp, "audit_decision",
        lambda request, allowed, reason: audits.append((request.get("method"), allowed, reason)),
    )
    return audits


def execute_request():
    return {"method": "execute", "command": {"argv": ["cmd.exe", "/c", "whoami"]}}


@pytest.mark.parametrize("setter", [cp.set_standing, cp.set_bounded])
def test_apps_scope_never_authorizes_execution(policy, setter):
    setter(["apps"])
    allowed, _ = cp.decide(execute_request())
    assert not allowed, "app consent must not grant arbitrary shell execution"
    assert any(a[0] == "execute" and not a[1] for a in policy)


@pytest.mark.parametrize("setter", [cp.set_standing, cp.set_bounded])
def test_apps_scope_authorizes_all_typed_app_operations(policy, setter):
    setter(["apps"])
    for method in APP_METHODS:
        allowed, _ = cp.decide({"method": method, "app": "Calculator"})
        assert allowed, f"apps consent must authorize {method}"


@pytest.mark.parametrize("setter", [cp.set_standing, cp.set_bounded])
def test_shell_scope_is_required_for_execution(policy, setter):
    setter(["shell"])
    assert cp.decide(execute_request())[0]
    for method in APP_METHODS:
        assert not cp.decide({"method": method, "app": "Calculator"})[0]


@pytest.mark.parametrize("setter", [cp.set_standing, cp.set_bounded])
def test_combined_scopes_keep_operations_separate(policy, setter):
    setter(["apps", "shell"])
    assert cp.decide(execute_request())[0]
    for method in APP_METHODS:
        assert cp.decide({"method": method, "app": "Calculator"})[0]


def test_revocation_closes_both_scopes(policy):
    cp.set_standing(["apps", "shell"])
    cp.revoke()
    assert not cp.decide(execute_request())[0]
    assert not cp.decide({"method": "appLaunch", "app": "Calculator"})[0]


def test_default_deny_and_absolute_refusals_remain(policy):
    assert not cp.decide(execute_request())[0]
    assert not cp.decide({"method": "appLaunch", "app": "Calculator"})[0]
    cp.set_standing(["shell"])
    assert not cp.decide({"method": "execute", "command": {"argv": ["runas", "calc"]}})[0]
    assert not cp.decide({"method": "stop"})[0]
    assert policy  # every decision is audited

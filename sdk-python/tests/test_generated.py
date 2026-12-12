"""The generated files against the description: none out of date, and a
method for every operation an application calls.
"""

from __future__ import annotations

import inspect
import json
import re
import subprocess
import sys
from pathlib import Path
from typing import Any

from agentfellows import AsyncClient, Client

ROOT = Path(__file__).resolve().parent.parent
SPEC = ROOT.parent / "control-plane" / "server" / "openapi.json"

# As scripts/generate.py leaves them out (RFC 0063, section 2).
LEFT_OUT = {
    "toolsMcp",
    "receiveHook",
    "oauthCallback",
    "getRunInput",
    "getRunSkillFile",
    "relayMessages",
    "relayCountTokens",
}


def operation_ids() -> set[str]:
    spec: dict[str, Any] = json.loads(SPEC.read_text())
    return {
        op["operationId"]
        for item in spec["paths"].values()
        for method, op in item.items()
        if method in ("get", "post", "put", "delete", "patch")
    }


def methods(client: type) -> dict[str, inspect.Signature]:
    return {
        name: inspect.signature(f)
        for name, f in vars(client).items()
        if inspect.isfunction(f) and not name.startswith("_")
    }


def test_the_files_match_the_description() -> None:
    done = subprocess.run(
        [sys.executable, "scripts/generate.py", "--check"], cwd=ROOT, capture_output=True, text=True
    )
    assert done.returncode == 0, done.stderr or done.stdout


def test_every_operation_is_a_method_or_left_out() -> None:
    ids = operation_ids()
    assert LEFT_OUT <= ids, "an operation left out is no longer in the description"
    expected = {re.sub(r"(?<!^)(?=[A-Z])", "_", i).lower() for i in ids - LEFT_OUT}
    assert set(methods(Client)) == expected
    assert len(expected) == len(ids - LEFT_OUT), "two operations make one method name"


def test_the_async_client_has_the_same_methods() -> None:
    sync, later = methods(Client), methods(AsyncClient)
    assert sync.keys() == later.keys()
    for name, signature in sync.items():
        assert str(signature) == str(later[name]), name
        assert inspect.iscoroutinefunction(getattr(AsyncClient, name)), name


def test_a_field_that_does_not_exist_fails_the_type_check() -> None:
    done = subprocess.run(
        [sys.executable, "-m", "pyright", "wrong/a_field_that_is_not.py"],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    assert done.returncode != 0, "pyright took a field the description does not have"
    # Each of the three wrong lines is refused: they are lines 10 to 12.
    for line in (10, 11, 12):
        assert f"a_field_that_is_not.py:{line}:" in done.stdout, done.stdout

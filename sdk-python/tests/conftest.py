"""A fella-server for the tests: built from this repository, on a database
of its own, with one project and a key with every scope. Started once for
the whole run, as the TypeScript SDK's tests start theirs.
"""

from __future__ import annotations

import os
import socket
import subprocess
import tempfile
import time
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path

import httpx
import psycopg
import pytest
from psycopg import sql

ROOT = Path(__file__).resolve().parent.parent.parent
BINARY = ROOT / "target" / "debug" / "fella-server"


@dataclass
class Server:
    base_url: str
    key: str


def free_port() -> int:
    """A port nothing listens on yet."""
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


@pytest.fixture(scope="session")
def server() -> Iterator[Server]:
    subprocess.run(
        ["cargo", "build", "-q", "-p", "agentfellows-server", "--bin", "fella-server"],
        cwd=ROOT,
        check=True,
    )
    admin = os.environ.get(
        "AGENTFELLOWS_CONTROL_PLANE_TEST_DATABASE_URL",
        "postgres://postgres:postgres@127.0.0.1:5439/postgres",
    )
    name = f"fella_sdk_python_test_{os.getpid()}_{int(time.time())}"
    # CREATE DATABASE cannot run inside a transaction, so autocommit.
    with psycopg.connect(admin, autocommit=True) as conn:
        conn.execute(sql.SQL("CREATE DATABASE {}").format(sql.Identifier(name)))
    port = free_port()
    env = {
        **os.environ,
        "FELLA_DATABASE_URL": f"{admin.rsplit('/', 1)[0]}/{name}",
        "FELLA_LISTEN": f"127.0.0.1:{port}",
        "FELLA_ORIGIN": f"http://localhost:{port}",
        # No broker runs: the tests need none.
        "FELLA_BROKER_SOCKET": str(Path(tempfile.mkdtemp()) / "broker.sock"),
    }
    subprocess.run([BINARY, "migrate"], env=env, check=True, capture_output=True)
    printed = subprocess.run(
        [BINARY, "init", "Desk"], env=env, check=True, capture_output=True, text=True
    ).stdout
    key = next((line for line in printed.splitlines() if line.startswith("af_")), None)
    assert key, f"fella-server init printed no key:\n{printed}"

    child = subprocess.Popen(
        [BINARY, "serve"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL
    )
    base_url = f"http://127.0.0.1:{port}"
    try:
        for _ in range(200):
            try:
                if httpx.get(f"{base_url}/v1/health").is_success:
                    break
            except httpx.TransportError:
                pass  # Not listening yet.
            time.sleep(0.05)
        else:
            raise AssertionError("fella-server did not start")
        yield Server(base_url, key)
    finally:
        child.kill()
        child.wait()

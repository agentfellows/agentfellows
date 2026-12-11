"""agentfellows: a typed client for fella-server's /v1 API, generated from
its OpenAPI description (control-plane RFC 0063).

    from agentfellows import Client

    af = Client(base_url="http://127.0.0.1:7080", key="af_...")
    project = af.get_project()

`AsyncClient` has the same methods, each to be awaited. The types of
bodies and answers are in `agentfellows.types`.
"""

from . import types
from ._base import OMIT, ApiError, Omit, idempotency_key
from ._client import AsyncClient, Client

__all__ = ["OMIT", "ApiError", "AsyncClient", "Client", "Omit", "idempotency_key", "types"]

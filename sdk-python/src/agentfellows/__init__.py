"""agentfellows: a typed client for fella-server's /v1 API, generated from
its OpenAPI description (control-plane RFC 0063).

    from agentfellows import Client

    af = Client(base_url="http://127.0.0.1:7080", key="af_...")
    project = af.get_project()

`AsyncClient` has the same methods, each to be awaited. The types of
bodies and answers are in `agentfellows.types`. `verify_webhook` checks the
signature of a call the server makes to the application.
"""

from . import types
from ._base import OMIT, ApiError, Omit, idempotency_key
from ._client import AsyncClient, Client
from .webhook import (
    SIGNATURE_HEADER,
    SIGNATURE_TOLERANCE_SECONDS,
    sign_webhook,
    verify_webhook,
)

__all__ = [
    "OMIT",
    "SIGNATURE_HEADER",
    "SIGNATURE_TOLERANCE_SECONDS",
    "ApiError",
    "AsyncClient",
    "Client",
    "Omit",
    "idempotency_key",
    "sign_webhook",
    "types",
    "verify_webhook",
]

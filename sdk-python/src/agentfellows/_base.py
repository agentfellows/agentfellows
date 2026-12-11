"""What every method of the clients shares: how a request is built from a
method's arguments, and how the server's answer becomes a value or an
`ApiError`. Written by hand; `_client.py`, generated, holds the methods.
"""

from __future__ import annotations

import json
import uuid
from collections.abc import Mapping
from types import TracebackType
from typing import IO, Any, Final, Literal, Self
from urllib.parse import quote

import httpx

#: Seconds a request may take, unless the client is given another.
DEFAULT_TIMEOUT: Final = 30.0
#: Seconds allowed beyond a request's own `wait`, for one that waits.
WAIT_MARGIN: Final = 10.0


class Omit:
    """The type of `OMIT`: an argument that was left out."""

    def __repr__(self) -> str:
        return "OMIT"

    def __bool__(self) -> bool:
        return False


#: The default of every optional argument. A field left as `OMIT` is not
#: sent, so `None` always means JSON's `null`.
OMIT: Final = Omit()


class ApiError(Exception):
    """A refusal or failure, as the server answered it."""

    def __init__(self, status: int, code: str, message: str, request_id: str | None) -> None:
        super().__init__(message)
        #: The HTTP status, such as 403.
        self.status = status
        #: The server's code: `invalid`, `unauthenticated`, `forbidden`,
        #: `not_found`, `conflict`, `limit`, `broker` or `internal`.
        self.code = code
        #: The server's sentence.
        self.message = message
        #: The `X-Request-Id` the answer carried, to find the request in
        #: the server's log.
        self.request_id = request_id

    def __str__(self) -> str:
        return f"{self.status} {self.code}: {self.message}"


def idempotency_key() -> str:
    """A new idempotency key. Send the same one when retrying a create, and
    the server answers with the first answer instead of doing the work twice.
    """
    return str(uuid.uuid4())


def segment(value: object) -> str:
    """A path parameter as one segment of a path."""
    return quote(str(value), safe="")


def _sent(values: Mapping[str, Any]) -> dict[str, Any]:
    """The values that were given: those left as `OMIT` are dropped."""
    return {k: v for k, v in values.items() if not isinstance(v, Omit)}


def _query(values: Mapping[str, Any]) -> dict[str, str]:
    """Query parameters as the server reads them: `true`, not `True`."""
    out: dict[str, str] = {}
    for k, v in _sent(values).items():
        if v is None:
            continue
        out[k] = ("true" if v else "false") if isinstance(v, bool) else str(v)
    return out


def build(
    method: str,
    path: str,
    *,
    query: Mapping[str, Any] | None,
    fields: Mapping[str, Any] | None,
    body: object,
    content: bytes | IO[bytes] | None,
    content_type: str | Omit,
    idempotency_key: str | Omit,
    wait: int | Omit,
) -> dict[str, Any]:
    """The arguments of `httpx`'s `request` for one call.

    `fields` are a JSON object's fields, each sent unless it is `OMIT`;
    `body` is a whole JSON body, for the operations that take one.
    """
    request: dict[str, Any] = {"method": method, "url": path}
    if query:
        request["params"] = _query(query)
    if fields is not None or not isinstance(body, Omit):
        # Written here and not by httpx, which sends no body at all for
        # `json=None`: a body of `null` clears a tier.
        value = _sent(fields) if fields is not None else body
        request["content"] = json.dumps(value, separators=(",", ":")).encode()
        request["headers"] = {"Content-Type": "application/json"}
    elif content is not None:
        request["content"] = content
        # The file's media type, when the caller knows it.
        kind = "application/octet-stream" if isinstance(content_type, Omit) else content_type
        request["headers"] = {"Content-Type": kind}
    if not isinstance(idempotency_key, Omit):
        request.setdefault("headers", {})["Idempotency-Key"] = idempotency_key
    if not isinstance(wait, Omit):
        # The server holds the request for up to `wait` seconds.
        request["timeout"] = wait + WAIT_MARGIN
    return request


def read(response: httpx.Response, answer: Literal["json", "text"]) -> Any:
    """The answer's value, or an `ApiError` raised."""
    if response.is_success:
        if answer == "text":
            return response.text
        # An answer with no body, such as 204, is None.
        return response.json() if response.content else None
    code, message = "unknown", f"the server answered {response.status_code}"
    try:
        error = response.json()["error"]
        code, message = str(error["code"]), str(error["message"])
    except (ValueError, KeyError, TypeError):
        # Not the server's own refusal: a proxy's page, perhaps.
        pass
    raise ApiError(response.status_code, code, message, response.headers.get("X-Request-Id"))


def _headers(key: str | None) -> dict[str, str]:
    return {"Authorization": f"Bearer {key}"} if key else {}


class SyncBase:
    """The sync client's connection. `Client` adds a method for each operation."""

    def __init__(
        self,
        base_url: str,
        key: str | None = None,
        *,
        timeout: float = DEFAULT_TIMEOUT,
        http_client: httpx.Client | None = None,
    ) -> None:
        """`base_url` is where fella-server answers, such as
        `http://127.0.0.1:7080`. `key` is an application's API key (`af_...`)
        or a person's session (`fs_...`); the few operations that take none
        need none. `http_client` is an `httpx.Client` of the application's
        own, for a proxy, retries or tests; it is not closed with this one.
        """
        self._base_url = base_url.rstrip("/")
        self._auth = _headers(key)
        self._owned = http_client is None
        self._http = http_client or httpx.Client(timeout=timeout)

    def _request(
        self,
        method: str,
        path: str,
        *,
        query: Mapping[str, Any] | None = None,
        fields: Mapping[str, Any] | None = None,
        body: object = OMIT,
        content: bytes | IO[bytes] | None = None,
        content_type: str | Omit = OMIT,
        idempotency_key: str | Omit = OMIT,
        wait: int | Omit = OMIT,
        answer: Literal["json", "text"] = "json",
    ) -> Any:
        request = build(
            method,
            self._base_url + path,
            query=query,
            fields=fields,
            body=body,
            content=content,
            content_type=content_type,
            idempotency_key=idempotency_key,
            wait=wait,
        )
        request["headers"] = {**self._auth, **request.get("headers", {})}
        return read(self._http.request(**request), answer)

    def close(self) -> None:
        """Closes the connections, unless the `httpx.Client` was handed in."""
        if self._owned:
            self._http.close()

    def __enter__(self) -> Self:
        return self

    def __exit__(
        self,
        kind: type[BaseException] | None,
        error: BaseException | None,
        trace: TracebackType | None,
    ) -> None:
        self.close()


class AsyncBase:
    """The async client's connection. `AsyncClient` adds a method for each operation."""

    def __init__(
        self,
        base_url: str,
        key: str | None = None,
        *,
        timeout: float = DEFAULT_TIMEOUT,
        http_client: httpx.AsyncClient | None = None,
    ) -> None:
        """As `Client`, with an `httpx.AsyncClient`."""
        self._base_url = base_url.rstrip("/")
        self._auth = _headers(key)
        self._owned = http_client is None
        self._http = http_client or httpx.AsyncClient(timeout=timeout)

    async def _request(
        self,
        method: str,
        path: str,
        *,
        query: Mapping[str, Any] | None = None,
        fields: Mapping[str, Any] | None = None,
        body: object = OMIT,
        content: bytes | IO[bytes] | None = None,
        content_type: str | Omit = OMIT,
        idempotency_key: str | Omit = OMIT,
        wait: int | Omit = OMIT,
        answer: Literal["json", "text"] = "json",
    ) -> Any:
        request = build(
            method,
            self._base_url + path,
            query=query,
            fields=fields,
            body=body,
            content=content,
            content_type=content_type,
            idempotency_key=idempotency_key,
            wait=wait,
        )
        request["headers"] = {**self._auth, **request.get("headers", {})}
        return read(await self._http.request(**request), answer)

    async def close(self) -> None:
        """Closes the connections, unless the `httpx.AsyncClient` was handed in."""
        if self._owned:
            await self._http.aclose()

    async def __aenter__(self) -> Self:
        return self

    async def __aexit__(
        self,
        kind: type[BaseException] | None,
        error: BaseException | None,
        trace: TracebackType | None,
    ) -> None:
        await self.close()

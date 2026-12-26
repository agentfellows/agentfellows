"""What the clients send, read from a transport that stands in for the
server: the calls whose server side needs more than a fresh project, such
as a files folder only a person's passkey sets.
"""

from __future__ import annotations

import asyncio
import io
import json

import httpx

from agentfellows import AsyncClient, Client


class Seen:
    """A transport that keeps each request and answers with `answer`."""

    def __init__(self, answer: object = None) -> None:
        self.requests: list[httpx.Request] = []
        self.answer = answer

    def __call__(self, request: httpx.Request) -> httpx.Response:
        request.read()
        self.requests.append(request)
        return httpx.Response(200, json=self.answer)

    def client(self) -> Client:
        http = httpx.Client(transport=httpx.MockTransport(self))
        return Client("http://server.test/", "af_key", http_client=http)

    @property
    def last(self) -> httpx.Request:
        return self.requests[-1]


def test_an_upload_sends_the_bytes_with_their_type() -> None:
    seen = Seen({"path": "in/a.pdf"})
    af = seen.client()
    af.upload_file(folder="in", name="a.pdf", content=b"%PDF-1.7")
    assert (seen.last.method, seen.last.url.path) == ("POST", "/v1/files/upload")
    assert dict(seen.last.url.params) == {"folder": "in", "name": "a.pdf"}
    assert seen.last.headers["content-type"] == "application/octet-stream"
    assert seen.last.headers["authorization"] == "Bearer af_key"
    assert seen.last.content == b"%PDF-1.7"

    # A binary file, and the media type the caller knows.
    af.upload_agent_file(
        "a g/1", name="notes.md", content=io.BytesIO(b"# Notes"), content_type="text/markdown"
    )
    assert seen.last.url.raw_path == b"/v1/agents/a%20g%2F1/uploads?name=notes.md"
    assert seen.last.headers["content-type"] == "text/markdown"
    assert seen.last.content == b"# Notes"


def test_a_reserved_word_is_sent_as_the_field_it_names() -> None:
    seen = Seen({})
    af = seen.client()
    af.move_file(from_="a.md", to="b.md")
    assert json.loads(seen.last.content) == {"from": "a.md", "to": "b.md"}
    # None is null; what is left out is not sent.
    af.set_wake_settings(from_=None, on=True)
    assert json.loads(seen.last.content) == {"from": None, "on": True}


def test_a_whole_body_and_a_null_one() -> None:
    seen = Seen({})
    af = seen.client()
    af.set_tier(2, body=None)
    assert (seen.last.method, seen.last.url.path) == ("PUT", "/v1/tiers/2")
    assert seen.last.content == b"null"
    assert seen.last.headers["content-type"] == "application/json"
    af.set_connector_settings("web", body={"region": "eu"})
    assert json.loads(seen.last.content) == {"region": "eu"}


def test_a_query_is_written_as_the_server_reads_it() -> None:
    seen = Seen({"runs": []})
    seen.client().list_runs(status="running", limit=5)
    assert dict(seen.last.url.params) == {"status": "running", "limit": "5"}
    seen.client().check_settings(dry_run=True, agentfellows_settings=1, sections={})
    assert dict(seen.last.url.params) == {"dry_run": "true"}


def test_a_request_that_waits_is_given_longer() -> None:
    seen = Seen({"notifications": []})
    af = seen.client()
    af.notification_feed(after=3, wait=30)
    assert dict(seen.last.url.params) == {"after": "3", "wait": "30"}
    # The server may hold it 30 seconds: the client allows 10 more.
    assert seen.last.extensions["timeout"]["read"] == 40.0
    af.notification_feed()
    assert seen.last.extensions["timeout"]["read"] == 5.0  # httpx's own, of the client handed in


def test_an_idempotency_key_is_a_header() -> None:
    seen = Seen({})
    seen.client().request_run(agent_id="a", task="x", idempotency_key="k-1")
    assert seen.last.headers["idempotency-key"] == "k-1"
    assert json.loads(seen.last.content) == {"agent_id": "a", "task": "x"}


def test_the_async_client_sends_the_same() -> None:
    seen = Seen({})

    async def calls() -> None:
        http = httpx.AsyncClient(transport=httpx.MockTransport(seen))
        async with AsyncClient("http://server.test", "af_key", http_client=http) as af:
            await af.move_file(from_="a.md", to="b.md")
            await af.upload_file(folder="in", name="a.txt", content=b"hello")
        await http.aclose()

    asyncio.run(calls())
    assert json.loads(seen.requests[0].content) == {"from": "a.md", "to": "b.md"}
    assert seen.requests[1].content == b"hello"


def test_an_answer_to_a_canvas_sends_only_what_is_given() -> None:
    seen = Seen({"status": "answered", "answer": {"choice": "pg"}, "woken": True})
    af = seen.client()
    kept = af.answer_run_canvas("r1", 2, "decision_1", choice="pg", idempotency_key="k-1")
    assert seen.last.method == "PUT"
    assert seen.last.url.path == "/v1/runs/r1/canvases/2/answers/decision_1"
    assert json.loads(seen.last.content) == {"choice": "pg"}
    assert seen.last.headers["idempotency-key"] == "k-1"
    assert kept.get("woken") is True

    # None is a null choice, which is how none of the options is said.
    af.answer_run_canvas("r1", 2, "decision_1", choice=None, declined=True, note="I want both.")
    sent = {"choice": None, "declined": True, "note": "I want both."}
    assert json.loads(seen.last.content) == sent


def test_a_runs_canvases_are_read_by_the_run_and_its_number() -> None:
    seen = Seen({"canvases": []})
    af = seen.client()
    assert af.list_run_canvases("r1") == {"canvases": []}
    assert seen.last.url.path == "/v1/runs/r1/canvases"
    af.get_run_canvas("r1", 3)
    assert (seen.last.method, seen.last.url.path) == ("GET", "/v1/runs/r1/canvases/3")


def test_questions_are_listed_with_their_filters_and_canvas_days_is_set() -> None:
    seen = Seen({"questions": [], "summary": {}, "cursor": None})
    af = seen.client()
    af.list_questions(state="open", outcome="declined", limit=5, cursor="c1")
    assert (seen.last.method, seen.last.url.path) == ("GET", "/v1/questions")
    assert dict(seen.last.url.params) == {
        "state": "open",
        "outcome": "declined",
        "limit": "5",
        "cursor": "c1",
    }
    af.set_canvas_settings(canvas_days=90)
    assert (seen.last.method, seen.last.url.path) == ("PUT", "/v1/canvases/settings")
    assert json.loads(seen.last.content) == {"canvas_days": 90}
    af.set_canvas_settings(canvas_days=None)
    assert json.loads(seen.last.content) == {"canvas_days": None}


def test_the_async_client_answers_a_canvas_too() -> None:
    seen = Seen({"status": "answered", "answer": {"choice": "stop"}})

    async def call() -> None:
        http = httpx.AsyncClient(transport=httpx.MockTransport(seen))
        async with AsyncClient("http://server.test/", "af_key", http_client=http) as af:
            await af.answer_run_canvas("r1", 1, "root", choice="stop")
        await http.aclose()

    asyncio.run(call())
    assert seen.last.url.path == "/v1/runs/r1/canvases/1/answers/root"
    assert json.loads(seen.last.content) == {"choice": "stop"}

import dataclasses
import json
import re
from typing import Any

import httpx
import pytest

from doxland_scanner import tracing
from doxland_scanner.config import CoreEndpoint
from doxland_scanner.core import (
    CoreClient,
    CoreError,
    FetchOutcome,
    Judgement,
    RefusedTargetError,
    ScanTarget,
    SubmitOutcome,
    Verdict,
    VerdictOutcome,
)
from doxland_scanner.findings import Finding, FlagType, LineEvidence, Severity
from doxland_scanner.signing import Signer
from tests.helpers import (
    BLOB,
    EMPTY_TITLE,
    ENDPOINT,
    TEST_KEY,
    VERDICT_FAMILIES,
    FakeCore,
    StoredPaste,
    content_tag,
    title_tag,
)

PASTE = "Ab3dE5gH9jK1"
FINDING = Finding(
    "secret.aws_access_key",
    FlagType.SECRET_LEAK,
    Severity.HIGH,
    "AWS access key id",
    (LineEvidence(3, "AKIA************MPLE"),),
)


def _client(handler: httpx.MockTransport) -> CoreClient:
    return CoreClient(ENDPOINT, Signer("scanner-1", TEST_KEY), transport=handler)


def _target_body(**changes: object) -> dict[str, object]:
    body: dict[str, object] = {
        "paste_id": PASTE,
        "blob_hash": BLOB,
        "status": "active",
        "visibility": "public",
        "content": "hello",
        "blocklist": {"exact": False, "normalized": True},
        "revision": 1,
        "title": "",
        "title_tag": EMPTY_TITLE,
        "content_tag": content_tag("hello"),
    }
    body.update(changes)
    return body


CLEAN_VERDICT = Verdict(
    paste_id=PASTE,
    revision=1,
    blob_hash=BLOB,
    title_tag=EMPTY_TITLE,
    ruleset="2026.11.3",
    outcome=Judgement.CLEAN,
    findings=0,
    families=VERDICT_FAMILIES,
)


def _verdict(**changes: Any) -> Verdict:
    return dataclasses.replace(CLEAN_VERDICT, **changes)


@pytest.mark.asyncio
async def test_fetch_signs_and_parses() -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("print(1)\n", normalized=True)
    client = core.client()
    target = await client.fetch(PASTE)
    await client.aclose()
    assert isinstance(target, ScanTarget)
    assert target.content == "print(1)\n"
    assert target.blocklist_normalized
    assert not target.blocklist_exact
    assert core.failures == []
    request = core.requests[0]
    assert request.url.path == f"/internal/v1/scanner/pastes/{PASTE}"
    assert re.fullmatch(r"[0-9a-f]{32}", request.headers["x-request-id"])
    assert "cookie" not in request.headers
    assert "print(1)" not in repr(target)


@pytest.mark.asyncio
@pytest.mark.parametrize(
    ("status", "outcome"),
    [(404, FetchOutcome.GONE), (410, FetchOutcome.GONE), (409, FetchOutcome.NOT_SCANNABLE)],
)
async def test_fetch_terminal_statuses(status: int, outcome: FetchOutcome) -> None:
    client = _client(httpx.MockTransport(lambda _: httpx.Response(status, json={"error": {}})))
    assert await client.fetch(PASTE) is outcome
    await client.aclose()


@pytest.mark.asyncio
@pytest.mark.parametrize("status", [302, 400, 401, 403, 429, 500, 503, 504])
async def test_fetch_failures_raise(status: int) -> None:
    calls: list[httpx.Request] = []

    def handler(request: httpx.Request) -> httpx.Response:
        calls.append(request)
        return httpx.Response(
            status, headers={"location": "http://203.0.113.9/"}, json={"error": {"code": "x"}}
        )

    client = _client(httpx.MockTransport(handler))
    with pytest.raises(CoreError) as caught:
        await client.fetch(PASTE)
    await client.aclose()
    assert caught.value.stage == "fetch"
    assert caught.value.request_id == calls[0].headers["x-request-id"]
    assert len(calls) == 1


@pytest.mark.asyncio
@pytest.mark.parametrize(
    "body",
    [
        _target_body(paste_id="Zz3dE5gH9jK1"),
        _target_body(blob_hash="AB" * 32),
        _target_body(blob_hash="ab" * 31),
        _target_body(status="deleted"),
        _target_body(visibility="secret"),
        _target_body(content=7),
        _target_body(content=""),
        _target_body(content="x" * (2 * 1024 * 1024 + 1)),
        _target_body(blocklist={"exact": 1, "normalized": False}),
        _target_body(blocklist={"exact": False}),
        _target_body(blocklist=None),
        _target_body(revision=None),
        _target_body(revision=0),
        _target_body(revision=True),
        {k: v for k, v in _target_body().items() if k != "revision"},
        {k: v for k, v in _target_body().items() if k != "title"},
        {k: v for k, v in _target_body().items() if k != "title_tag"},
        _target_body(title=None),
        _target_body(title="x" * 121, title_tag=title_tag("x" * 121)),
        _target_body(title="two\nlines", title_tag=title_tag("two\nlines")),
        _target_body(title="cr\rhere", title_tag=title_tag("cr\rhere")),
        _target_body(title_tag=EMPTY_TITLE.upper()),
        _target_body(title_tag=EMPTY_TITLE[:62]),
        {k: v for k, v in _target_body().items() if k != "content_tag"},
        _target_body(content_tag=None),
        _target_body(content_tag="ab" * 31),
        _target_body(content_tag="AB" * 32),
    ],
)
async def test_fetch_rejects_invalid_bodies(body: dict[str, object]) -> None:
    client = _client(httpx.MockTransport(lambda _: httpx.Response(200, json=body)))
    with pytest.raises(CoreError):
        await client.fetch(PASTE)
    await client.aclose()


@pytest.mark.asyncio
@pytest.mark.parametrize(
    "raw",
    [
        b'{"paste_id":"Ab3dE5gH9jK1","paste_id":"Ab3dE5gH9jK1"}',
        b'{"paste_id": NaN}',
        b"[1, 2]",
        b"\xff\xfe",
    ],
)
async def test_fetch_rejects_malformed_json(raw: bytes) -> None:
    transport = httpx.MockTransport(
        lambda _: httpx.Response(200, content=raw, headers={"content-type": "application/json"})
    )
    client = _client(transport)
    with pytest.raises(CoreError):
        await client.fetch(PASTE)
    await client.aclose()


@pytest.mark.asyncio
async def test_fetch_rejects_lone_surrogates() -> None:
    raw = json.dumps(_target_body(content="SURROGATE")).replace("SURROGATE", "\\ud800").encode()
    transport = httpx.MockTransport(
        lambda _: httpx.Response(200, content=raw, headers={"content-type": "application/json"})
    )
    client = _client(transport)
    with pytest.raises(CoreError) as caught:
        await client.fetch(PASTE)
    await client.aclose()
    assert caught.value.code == "invalid_content"


@pytest.mark.asyncio
async def test_non_json_content_type_is_refused() -> None:
    transport = httpx.MockTransport(
        lambda _: httpx.Response(200, content=json.dumps(_target_body()).encode())
    )
    client = _client(transport)
    with pytest.raises(CoreError) as caught:
        await client.fetch(PASTE)
    await client.aclose()
    assert caught.value.code == "unexpected_content_type"


@pytest.mark.asyncio
async def test_oversized_responses_are_cut_off() -> None:
    declared = httpx.MockTransport(
        lambda _: httpx.Response(200, headers={"content-length": str(300 * 1024)}, content=b"{}")
    )
    client = _client(declared)
    with pytest.raises(CoreError) as caught:
        await client.request("GET", "/languages")
    await client.aclose()
    assert caught.value.code == "response_too_large"
    streamed = httpx.MockTransport(lambda _: httpx.Response(200, content=b" " * (300 * 1024)))
    client = _client(streamed)
    with pytest.raises(CoreError):
        await client.request("GET", "/languages")
    await client.aclose()


@pytest.mark.asyncio
@pytest.mark.parametrize(
    "url",
    [
        "http://203.0.113.9:21091/internal/v1/languages",
        "http://127.0.0.1:21092/internal/v1/languages",
        "https://127.0.0.1:21091/internal/v1/languages",
        "http://localhost:21091/internal/v1/languages",
        "http://127.0.0.1:21091/metrics",
        "http://127.0.0.1:21091/internal/v1/languages?x=1",
        "http://user:pw@127.0.0.1:21091/internal/v1/languages",
        "http://example.com/",
    ],
)
async def test_transport_refuses_every_other_target(url: str) -> None:
    calls: list[httpx.Request] = []

    def handler(request: httpx.Request) -> httpx.Response:
        calls.append(request)
        return httpx.Response(200, json={})

    client = _client(httpx.MockTransport(handler))
    with pytest.raises(RefusedTargetError):
        await client.http.get(url)
    await client.aclose()
    assert calls == []


@pytest.mark.asyncio
async def test_client_ignores_proxy_environment_and_cookies(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setenv("HTTP_PROXY", "http://203.0.113.50:3128")
    monkeypatch.setenv("ALL_PROXY", "http://203.0.113.50:3128")
    seen: list[httpx.Request] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(
            200,
            json={"languages": []},
            headers={"set-cookie": "session=abc; Path=/"},
        )

    client = _client(httpx.MockTransport(handler))
    assert client.http.trust_env is False
    assert await client.ready()
    assert await client.ready()
    await client.aclose()
    assert all("cookie" not in request.headers for request in seen)
    assert len(client.http.cookies) == 0


@pytest.mark.asyncio
async def test_redirects_are_never_followed() -> None:
    calls: list[httpx.Request] = []

    def handler(request: httpx.Request) -> httpx.Response:
        calls.append(request)
        return httpx.Response(307, headers={"location": "/internal/v1/languages"})

    client = _client(httpx.MockTransport(handler))
    reply = await client.request("GET", "/scanner/pastes/Ab3dE5gH9jK1")
    await client.aclose()
    assert reply.status == 307
    assert len(calls) == 1


@pytest.mark.asyncio
async def test_submit_outcomes() -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("x")
    client = core.client()
    assert await client.submit(FINDING, PASTE, BLOB) is SubmitOutcome.CREATED
    assert await client.submit(FINDING, PASTE, BLOB) is SubmitOutcome.EXISTING
    assert await client.submit(FINDING, PASTE, "cd" * 32) is SubmitOutcome.STALE
    assert await client.submit(FINDING, "Zz3dE5gH9jK1", BLOB) is SubmitOutcome.GONE
    await client.aclose()
    assert core.failures == []
    body = json.loads(core.requests[0].content)
    assert body == {
        "paste_id": PASTE,
        "blob_hash": BLOB,
        "flag_type": "secret_leak",
        "severity": "high",
        "detector": "secret.aws_access_key",
        "summary": "AWS access key id",
        "evidence": [{"line": 3, "excerpt": "AKIA************MPLE"}],
    }
    assert core.requests[0].headers["content-type"] == "application/json"


@pytest.mark.asyncio
@pytest.mark.parametrize(
    ("status", "expected"),
    [(400, SubmitOutcome.REJECTED), (413, SubmitOutcome.REJECTED), (422, SubmitOutcome.REJECTED)],
)
async def test_submit_rejections(status: int, expected: SubmitOutcome) -> None:
    client = _client(httpx.MockTransport(lambda _: httpx.Response(status, json={"error": {}})))
    assert await client.submit(FINDING, PASTE, BLOB) is expected
    await client.aclose()


@pytest.mark.asyncio
@pytest.mark.parametrize("status", [401, 403, 429, 500, 503])
async def test_submit_transient_failures_raise(status: int) -> None:
    transport = httpx.MockTransport(
        lambda _: httpx.Response(status, json={"error": {"code": "rate_limited"}})
    )
    client = _client(transport)
    with pytest.raises(CoreError) as caught:
        await client.submit(FINDING, PASTE, BLOB)
    await client.aclose()
    assert caught.value.stage == "submit"


@pytest.mark.asyncio
async def test_submit_requires_a_flag_object() -> None:
    client = _client(httpx.MockTransport(lambda _: httpx.Response(201, json={"created": True})))
    with pytest.raises(CoreError):
        await client.submit(FINDING, PASTE, BLOB)
    await client.aclose()


@pytest.mark.asyncio
async def test_ready_reports_failures() -> None:
    def broken(request: httpx.Request) -> httpx.Response:
        raise httpx.ConnectError("refused", request=request)

    client = _client(httpx.MockTransport(broken))
    assert not await client.ready()
    await client.aclose()
    client = _client(httpx.MockTransport(lambda _: httpx.Response(500, json={})))
    assert not await client.ready()
    await client.aclose()


@pytest.mark.asyncio
async def test_invalid_paste_ids_are_never_requested() -> None:
    client = FakeCore().client()
    for paste_id in ["../../x", "Ab3dE5gH9jK", "Ab3dE5gH9jK1/", "Ab3dE5gH9j%2F"]:
        with pytest.raises(ValueError, match=re.escape(paste_id)):
            await client.fetch(paste_id)
    await client.aclose()


@pytest.mark.asyncio
async def test_real_transport_cannot_reach_other_hosts() -> None:
    client = CoreClient(CoreEndpoint("127.0.0.1", 1), Signer("scanner-1", TEST_KEY))
    with pytest.raises(RefusedTargetError):
        await client.http.get("http://198.51.100.7/")
    with pytest.raises(CoreError) as caught:
        await client.request("GET", "/languages")
    await client.aclose()
    assert caught.value.stage == "transport"


@pytest.mark.asyncio
async def test_core_calls_carry_the_trace_context() -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("x")
    finished: list[tracing.Span] = []
    tracer = tracing.Tracer(1.0, finished.append)
    client = core.client()
    root = tracer.start("scanner.entry", tracing.SpanKind.CONSUMER)
    with tracing.activate(root):
        await client.fetch(PASTE)
        await client.submit(FINDING, PASTE, "cd" * 32)
    assert await client.ready()
    await client.aclose()
    fetched, submitted, ready = core.requests
    for request in (fetched, submitted):
        context = tracing.parse_traceparent(request.headers["traceparent"])
        assert context is not None
        assert context.trace_id == root.context.trace_id
        assert context.span_id != root.context.span_id
    assert "traceparent" not in ready.headers
    assert core.failures == []
    routes = [span.attributes["http.route"] for span in finished]
    assert routes == ["/internal/v1/scanner/pastes/{id}", "/internal/v1/scanner/flags"]
    assert [span.attributes["http.response.status_code"] for span in finished] == [200, 409]
    assert all(span.parent_span_id == root.context.span_id for span in finished)


@pytest.mark.asyncio
async def test_failed_core_calls_close_their_span() -> None:
    def broken(request: httpx.Request) -> httpx.Response:
        raise httpx.ConnectError("refused", request=request)

    finished: list[tracing.Span] = []
    root = tracing.Tracer(1.0, finished.append).start("scanner.entry", tracing.SpanKind.CONSUMER)
    client = _client(httpx.MockTransport(broken))
    with tracing.activate(root), pytest.raises(CoreError):
        await client.fetch(PASTE)
    await client.aclose()
    assert [span.error for span in finished] == ["transport"]


@pytest.mark.asyncio
@pytest.mark.parametrize("declared", [b"\xb2", b"1e3", b"-1", b"9" * 20, b"\xd9\xa3"])
async def test_malformed_content_length_is_refused(declared: bytes) -> None:
    transport = httpx.MockTransport(
        lambda _: httpx.Response(200, headers=[(b"content-length", declared)], content=b"{}")
    )
    client = _client(transport)
    with pytest.raises(CoreError) as caught:
        await client.request("GET", "/languages")
    await client.aclose()
    assert caught.value.code in {"response_too_large", "LocalProtocolError", "RemoteProtocolError"}


@pytest.mark.asyncio
async def test_fetch_returns_the_title_and_the_tags_from_core() -> None:
    core = FakeCore()
    title = "nginx notes \u2014 \u0645\u0644\u0627\u062d\u0638\u0627\u062a"
    core.pastes[PASTE] = StoredPaste("hello\n", title=title)
    client = core.client()
    target = await client.fetch(PASTE)
    await client.aclose()
    assert isinstance(target, ScanTarget)
    assert target.title == title
    assert target.title_tag == title_tag(title)
    assert target.content_tag == content_tag("hello\n")
    assert target.revision == 1
    assert title not in repr(target)


@pytest.mark.asyncio
async def test_fetch_accepts_a_120_character_title() -> None:
    title = "\u00e9" * 120
    body = _target_body(title=title, title_tag=title_tag(title))
    client = _client(httpx.MockTransport(lambda _: httpx.Response(200, json=body)))
    target = await client.fetch(PASTE)
    await client.aclose()
    assert isinstance(target, ScanTarget)
    assert target.title == title


@pytest.mark.asyncio
async def test_verdict_is_signed_and_exact() -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("hello\n")
    client = core.client()
    assert await client.verdict(_verdict()) is VerdictOutcome.STORED
    await client.aclose()
    assert core.failures == []
    request = core.requests[-1]
    assert request.method == "POST"
    assert request.url.path == "/internal/v1/scanner/verdicts"
    assert request.headers["content-type"] == "application/json"
    assert json.loads(request.content) == {
        "paste_id": PASTE,
        "revision": 1,
        "blob_hash": BLOB,
        "title_tag": EMPTY_TITLE,
        "ruleset": "2026.11.3",
        "outcome": "clean",
        "findings": 0,
        "families": ["secret", "link", "spam", "pii", "title"],
    }


@pytest.mark.asyncio
@pytest.mark.parametrize(
    ("status", "outcome"),
    [(409, VerdictOutcome.STALE), (404, VerdictOutcome.GONE), (410, VerdictOutcome.GONE)],
)
async def test_verdict_terminal_statuses(status: int, outcome: VerdictOutcome) -> None:
    client = _client(httpx.MockTransport(lambda _: httpx.Response(status, json={"error": {}})))
    assert await client.verdict(_verdict()) is outcome
    await client.aclose()


@pytest.mark.asyncio
@pytest.mark.parametrize("status", [400, 401, 403, 422, 429, 500, 503])
async def test_verdict_failures_raise_and_stay_pending(status: int) -> None:
    body = {"error": {"code": "unauthorized" if status == 401 else "x"}}
    client = _client(httpx.MockTransport(lambda _: httpx.Response(status, json=body)))
    with pytest.raises(CoreError) as caught:
        await client.verdict(_verdict())
    await client.aclose()
    assert caught.value.stage == "verdict"


@pytest.mark.asyncio
@pytest.mark.parametrize("reply", [{}, {"stored": False}, {"stored": 1}, []])
async def test_verdict_success_needs_stored_true(reply: object) -> None:
    client = _client(httpx.MockTransport(lambda _: httpx.Response(200, json=reply)))
    with pytest.raises(CoreError) as caught:
        await client.verdict(_verdict())
    await client.aclose()
    assert caught.value.code == "invalid_body"


@pytest.mark.parametrize(
    "changes",
    [
        {"outcome": Judgement.CLEAN, "findings": 1},
        {"outcome": Judgement.CLEAN, "families": VERDICT_FAMILIES[:4]},
        {"outcome": Judgement.FLAGGED, "findings": 0},
        {"outcome": Judgement.INCOMPLETE, "findings": 0},
        {"outcome": Judgement.INCOMPLETE, "findings": 2, "families": ("secret",)},
        {"families": ("title", "secret", "link", "spam", "pii")},
        {"families": ("secret", "secret", "link", "spam", "pii")},
        {"findings": 1001, "outcome": Judgement.FLAGGED},
        {"revision": 0},
        {"revision": 101},
        {"paste_id": "short"},
        {"blob_hash": BLOB.upper()},
        {"title_tag": "00"},
    ],
)
def test_verdicts_that_core_would_refuse_cannot_be_built(changes: dict[str, Any]) -> None:
    with pytest.raises(ValueError, match=r".+"):
        _verdict(**changes)


def test_verdict_outcomes_that_core_accepts() -> None:
    assert _verdict().outcome is Judgement.CLEAN
    flagged = _verdict(outcome=Judgement.FLAGGED, findings=3, families=("secret", "title"))
    assert flagged.findings == 3
    incomplete = _verdict(outcome=Judgement.INCOMPLETE, families=())
    assert incomplete.families == ()

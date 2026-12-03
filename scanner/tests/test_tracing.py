import asyncio
import json
import re

import httpx
import pytest

from doxland_scanner import tracing
from doxland_scanner.config import OtlpEndpoint
from doxland_scanner.metrics import ScannerMetrics
from doxland_scanner.otlp import MAX_BATCH, QUEUE_LIMIT, OtlpExporter, RefusedExportError, encode

PARENT = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"
ENDPOINT = OtlpEndpoint("http", "127.0.0.1", 4318, "/otlp")


@pytest.mark.parametrize(
    "raw",
    [
        None,
        5,
        "",
        PARENT.upper(),
        PARENT.replace("00-", "01-", 1),
        PARENT + "-extra",
        "00-" + "0" * 32 + "-00f067aa0ba902b7-01",
        "00-4bf92f3577b34da6a3ce929d0e0e4736-" + "0" * 16 + "-01",
        "00-4bf92f3577b34da6a3ce929d0e0e473-00f067aa0ba902b7-01",
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-0g",
        " " + PARENT[1:],
    ],
)
def test_invalid_traceparents_are_discarded(raw: object) -> None:
    assert tracing.parse_traceparent(raw) is None


def test_valid_traceparent_round_trips() -> None:
    context = tracing.parse_traceparent(PARENT)
    assert context == tracing.SpanContext(
        "4bf92f3577b34da6a3ce929d0e0e4736", "00f067aa0ba902b7", True
    )
    assert context.traceparent == PARENT
    unsampled = tracing.parse_traceparent(PARENT[:-2] + "00")
    assert unsampled is not None
    assert not unsampled.sampled


def test_new_ids_are_random_hex() -> None:
    traces = {tracing.new_trace_id() for _ in range(50)}
    spans = {tracing.new_span_id() for _ in range(50)}
    assert len(traces) == 50
    assert len(spans) == 50
    assert all(re.fullmatch(r"[0-9a-f]{32}", value) for value in traces)
    assert all(re.fullmatch(r"[0-9a-f]{16}", value) for value in spans)


def test_spans_continue_parents_and_sample() -> None:
    finished: list[tracing.Span] = []
    tracer = tracing.Tracer(0.0, finished.append)
    parent = tracing.parse_traceparent(PARENT)
    span = tracer.start("scanner.entry", tracing.SpanKind.CONSUMER, parent)
    assert span.context.trace_id == "4bf92f3577b34da6a3ce929d0e0e4736"
    assert span.parent_span_id == "00f067aa0ba902b7"
    assert span.context.sampled
    child = span.child("GET /x", tracing.SpanKind.CLIENT)
    assert child.parent_span_id == span.context.span_id
    assert child.context.trace_id == span.context.trace_id
    child.finish()
    span.finish("core_unavailable")
    span.finish()
    assert finished == [child, span]
    assert span.attributes["error.type"] == "core_unavailable"
    root = tracer.start("scanner.entry", tracing.SpanKind.CONSUMER)
    assert not root.context.sampled
    root.finish()
    assert len(finished) == 2
    assert tracing.Tracer(1.0).start("x", tracing.SpanKind.INTERNAL).context.sampled


def test_tracer_rejects_bad_ratios() -> None:
    for ratio in (-0.1, 1.5, float("nan"), float("inf")):
        with pytest.raises(ValueError, match=r"."):
            tracing.Tracer(ratio)


def test_attributes_are_allow_listed() -> None:
    span = tracing.Tracer().start("x", tracing.SpanKind.INTERNAL)
    span.set("http.route", "/internal/v1/scanner/pastes/{id}" + "x" * 300)
    span.set("http.response.status_code", 200)
    span.set("paste.content", "secret")
    span.set("http.request.method", True)
    assert set(span.attributes) == {"http.route", "http.response.status_code"}
    assert len(str(span.attributes["http.route"])) == tracing.MAX_ATTRIBUTE
    span.finish("Weird Error: with details")
    assert span.attributes["error.type"] == "error"
    span.set("doxland.job", "late")
    assert "doxland.job" not in span.attributes


def test_activation_restores_the_previous_span() -> None:
    tracer = tracing.Tracer()
    outer = tracer.start("outer", tracing.SpanKind.INTERNAL)
    inner = tracer.start("inner", tracing.SpanKind.INTERNAL)
    assert tracing.current() is None
    with tracing.activate(outer):
        with tracing.activate(inner):
            assert tracing.current() is inner
        assert tracing.current() is outer
    assert tracing.current() is None


def _sampled_span(name: str = "scanner.entry") -> tracing.Span:
    span = tracing.Tracer(1.0).start(name, tracing.SpanKind.CONSUMER)
    span.set("doxland.job", "scan")
    span.set("http.response.status_code", 201)
    span.finish()
    return span


def test_encoding_follows_otlp_json() -> None:
    span = _sampled_span()
    body = json.loads(encode([span]))
    resource = body["resourceSpans"][0]
    assert resource["resource"]["attributes"] == [
        {"key": "service.name", "value": {"stringValue": "doxland-scanner"}}
    ]
    encoded = resource["scopeSpans"][0]["spans"][0]
    assert encoded["traceId"] == span.context.trace_id
    assert encoded["spanId"] == span.context.span_id
    assert "parentSpanId" not in encoded
    assert encoded["kind"] == 5
    assert int(encoded["endTimeUnixNano"]) >= int(encoded["startTimeUnixNano"])
    assert {"key": "http.response.status_code", "value": {"intValue": "201"}} in encoded[
        "attributes"
    ]
    assert encoded["status"] == {"code": 1}


class Collector:
    def __init__(self, status: int = 200) -> None:
        self.status = status
        self.requests: list[httpx.Request] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        self.requests.append(request)
        return httpx.Response(self.status, json={})

    def spans(self) -> int:
        return sum(
            len(json.loads(request.content)["resourceSpans"][0]["scopeSpans"][0]["spans"])
            for request in self.requests
        )


@pytest.mark.asyncio
async def test_exporter_batches_and_counts() -> None:
    collector = Collector()
    metrics = ScannerMetrics()
    exporter = OtlpExporter(ENDPOINT, metrics, httpx.MockTransport(collector))
    for _ in range(MAX_BATCH + 10):
        exporter.submit(_sampled_span())
    assert await exporter.flush() == MAX_BATCH + 10
    await exporter.aclose()
    assert [request.url.path for request in collector.requests] == ["/otlp/v1/traces"] * 2
    assert collector.spans() == MAX_BATCH + 10
    assert metrics.spans_exported.value() == MAX_BATCH + 10
    headers = collector.requests[0].headers
    assert headers["content-type"] == "application/json"
    assert "cookie" not in headers


@pytest.mark.asyncio
async def test_exporter_drops_on_overflow_and_failure() -> None:
    metrics = ScannerMetrics()
    exporter = OtlpExporter(ENDPOINT, metrics, httpx.MockTransport(Collector(503)))
    for _ in range(QUEUE_LIMIT + 5):
        exporter.submit(_sampled_span())
    assert metrics.spans_dropped.value() == 5
    assert await exporter.flush() == 0
    assert metrics.export_failures.value("status_5xx") == 1
    assert metrics.spans_dropped.value() == 5 + MAX_BATCH
    await exporter.aclose()

    def broken(request: httpx.Request) -> httpx.Response:
        raise httpx.ConnectError("refused", request=request)

    failing = OtlpExporter(ENDPOINT, metrics, httpx.MockTransport(broken))
    failing.submit(_sampled_span())
    assert await failing.flush() == 0
    assert metrics.export_failures.value("transport") == 1
    await failing.aclose()


@pytest.mark.asyncio
async def test_exporter_flushes_on_interval_and_close() -> None:
    collector = Collector()
    metrics = ScannerMetrics()
    exporter = OtlpExporter(ENDPOINT, metrics, httpx.MockTransport(collector), interval=0.05)
    stop = asyncio.Event()
    task = asyncio.create_task(exporter.run(stop))
    exporter.submit(_sampled_span())
    async with asyncio.timeout(5):
        while not collector.requests:
            await asyncio.sleep(0.01)
    stop.set()
    await asyncio.wait_for(task, 5)
    exporter.submit(_sampled_span())
    await exporter.aclose()
    assert collector.spans() == 2


@pytest.mark.asyncio
@pytest.mark.parametrize(
    "url",
    [
        "http://127.0.0.1:4318/otlp/v1/logs",
        "http://127.0.0.1:4319/otlp/v1/traces",
        "http://203.0.113.9:4318/otlp/v1/traces",
        "https://127.0.0.1:4318/otlp/v1/traces",
        "http://user:pw@127.0.0.1:4318/otlp/v1/traces",
    ],
)
async def test_export_transport_is_pinned(url: str) -> None:
    collector = Collector()
    exporter = OtlpExporter(ENDPOINT, ScannerMetrics(), httpx.MockTransport(collector))
    with pytest.raises(RefusedExportError):
        await exporter._http.post(url, content=b"{}")
    with pytest.raises(RefusedExportError):
        await exporter._http.get(ENDPOINT.url)
    await exporter.aclose()
    assert collector.requests == []

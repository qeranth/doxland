import asyncio
import json
from collections import deque
from http.cookiejar import CookieJar, DefaultCookiePolicy

import httpx

from doxland_scanner import __version__
from doxland_scanner.config import OtlpEndpoint
from doxland_scanner.metrics import ScannerMetrics
from doxland_scanner.tracing import Span

SERVICE_NAME = "doxland-scanner"
MAX_BATCH = 512
QUEUE_LIMIT = 2048
FLUSH_INTERVAL = 5.0
EXPORT_TIMEOUT = 10.0
CLOSE_GRACE = 2.0
STATUS_OK = 1
STATUS_ERROR = 2


class RefusedExportError(httpx.TransportError):
    pass


class PinnedExportTransport(httpx.AsyncBaseTransport):
    def __init__(self, endpoint: OtlpEndpoint, inner: httpx.AsyncBaseTransport) -> None:
        self._target = httpx.URL(endpoint.url)
        self._inner = inner

    def _allowed(self, request: httpx.Request) -> bool:
        url = request.url
        return (
            request.method == "POST"
            and url.scheme == self._target.scheme
            and url.host == self._target.host
            and url.port == self._target.port
            and url.raw_path == self._target.raw_path
            and url.userinfo == b""
            and url.fragment == ""
        )

    async def handle_async_request(self, request: httpx.Request) -> httpx.Response:
        if not self._allowed(request):
            raise RefusedExportError("refused", request=request)
        return await self._inner.handle_async_request(request)

    async def aclose(self) -> None:
        await self._inner.aclose()


def _attribute(key: str, value: str | int) -> dict[str, object]:
    if isinstance(value, int):
        return {"key": key, "value": {"intValue": str(value)}}
    return {"key": key, "value": {"stringValue": value}}


def _span(span: Span) -> dict[str, object]:
    encoded: dict[str, object] = {
        "traceId": span.context.trace_id,
        "spanId": span.context.span_id,
        "name": span.name,
        "kind": int(span.kind),
        "startTimeUnixNano": str(span.start_ns),
        "endTimeUnixNano": str(span.end_ns),
        "attributes": [_attribute(key, value) for key, value in sorted(span.attributes.items())],
        "status": {"code": STATUS_ERROR if span.error else STATUS_OK},
    }
    if span.parent_span_id is not None:
        encoded["parentSpanId"] = span.parent_span_id
    return encoded


def encode(batch: list[Span]) -> bytes:
    payload = {
        "resourceSpans": [
            {
                "resource": {"attributes": [_attribute("service.name", SERVICE_NAME)]},
                "scopeSpans": [
                    {
                        "scope": {"name": "doxland_scanner", "version": __version__},
                        "spans": [_span(span) for span in batch],
                    }
                ],
            }
        ]
    }
    return json.dumps(payload, separators=(",", ":"), ensure_ascii=True).encode("ascii")


class OtlpExporter:
    def __init__(
        self,
        endpoint: OtlpEndpoint,
        metrics: ScannerMetrics,
        transport: httpx.AsyncBaseTransport | None = None,
        interval: float = FLUSH_INTERVAL,
    ) -> None:
        inner = transport or httpx.AsyncHTTPTransport(
            retries=0, limits=httpx.Limits(max_connections=2, max_keepalive_connections=1)
        )
        self._url = endpoint.url
        self._metrics = metrics
        self._interval = interval
        self._queue: deque[Span] = deque()
        self._wake = asyncio.Event()
        self._lock = asyncio.Lock()
        self._http = httpx.AsyncClient(
            transport=PinnedExportTransport(endpoint, inner),
            follow_redirects=False,
            trust_env=False,
            timeout=httpx.Timeout(EXPORT_TIMEOUT, connect=2.0),
            cookies=CookieJar(policy=DefaultCookiePolicy(allowed_domains=[])),
            headers={
                "User-Agent": f"doxland-scanner/{__version__}",
                "Content-Type": "application/json",
                "Accept-Encoding": "identity",
            },
        )

    def submit(self, span: Span) -> None:
        if len(self._queue) >= QUEUE_LIMIT:
            self._metrics.spans_dropped.inc()
            return
        self._queue.append(span)
        if len(self._queue) >= MAX_BATCH:
            self._wake.set()

    async def run(self, stop: asyncio.Event) -> None:
        while not stop.is_set():
            try:
                async with asyncio.timeout(self._interval):
                    await self._wake.wait()
            except TimeoutError:
                pass
            self._wake.clear()
            await self.flush()

    async def flush(self) -> int:
        sent = 0
        async with self._lock:
            while self._queue:
                batch = [self._queue.popleft() for _ in range(min(MAX_BATCH, len(self._queue)))]
                if not await self._send(batch):
                    self._metrics.spans_dropped.inc(amount=len(batch))
                    break
                sent += len(batch)
        return sent

    async def _send(self, batch: list[Span]) -> bool:
        body = encode(batch)
        try:
            async with asyncio.timeout(EXPORT_TIMEOUT):
                async with self._http.stream("POST", self._url, content=body) as response:
                    status = response.status_code
        except httpx.HTTPError, TimeoutError, OSError:
            self._metrics.export_failures.inc("transport")
            return False
        if not 200 <= status < 300:
            self._metrics.export_failures.inc(f"status_{status // 100}xx")
            return False
        self._metrics.spans_exported.inc(amount=len(batch))
        return True

    async def aclose(self, grace: float = CLOSE_GRACE) -> None:
        try:
            async with asyncio.timeout(grace):
                await self.flush()
        except TimeoutError:
            self._metrics.spans_dropped.inc(amount=len(self._queue))
            self._queue.clear()
        finally:
            await self._http.aclose()

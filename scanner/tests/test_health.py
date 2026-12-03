import asyncio
from collections.abc import AsyncIterator

import pytest
import pytest_asyncio

from doxland_scanner import health
from doxland_scanner.config import ListenAddress
from doxland_scanner.health import HealthServer
from doxland_scanner.metrics import ScannerMetrics


class Readiness:
    def __init__(self) -> None:
        self.ready = True
        self.calls = 0

    async def __call__(self) -> bool:
        self.calls += 1
        return self.ready


@pytest_asyncio.fixture
async def server() -> AsyncIterator[tuple[HealthServer, Readiness]]:
    readiness = Readiness()
    metrics = ScannerMetrics()
    metrics.events.inc("paste.created")
    instance = HealthServer(ListenAddress("127.0.0.1", 0), metrics, readiness)
    await instance.start()
    try:
        yield instance, readiness
    finally:
        await instance.close()


async def _raw(port: int, payload: bytes) -> bytes:
    reader, writer = await asyncio.open_connection("127.0.0.1", port)
    writer.write(payload)
    await writer.drain()
    data = await asyncio.wait_for(reader.read(), 10)
    writer.close()
    return data


async def _get(port: int, path: str, method: str = "GET", host: str | None = None) -> bytes:
    host_header = f"127.0.0.1:{port}" if host is None else host
    return await _raw(port, f"{method} {path} HTTP/1.1\r\nHost: {host_header}\r\n\r\n".encode())


def _status(response: bytes) -> int:
    return int(response.split(b" ", 2)[1])


@pytest.mark.asyncio
async def test_health_endpoints(server: tuple[HealthServer, Readiness]) -> None:
    instance, readiness = server
    alive = await _get(instance.port, "/healthz")
    assert _status(alive) == 200
    assert alive.endswith(b"\r\n\r\nok\n")
    assert b"Cache-Control: no-store" in alive
    assert b"X-Content-Type-Options: nosniff" in alive
    assert _status(await _get(instance.port, "/readyz")) == 200
    metrics = await _get(instance.port, "/metrics")
    assert b"Content-Type: text/plain; version=0.0.4; charset=utf-8" in metrics
    assert b'doxland_scanner_events_total{type="paste.created"} 1' in metrics
    head = await _get(instance.port, "/healthz", "HEAD")
    assert _status(head) == 200
    assert head.endswith(b"\r\n\r\n")
    assert readiness.calls == 1


@pytest.mark.asyncio
async def test_readiness_failures_and_cache(
    server: tuple[HealthServer, Readiness], monkeypatch: pytest.MonkeyPatch
) -> None:
    instance, readiness = server
    monkeypatch.setattr(health, "READY_TTL", 0.0)
    readiness.ready = False
    assert _status(await _get(instance.port, "/readyz")) == 503
    readiness.ready = True
    assert _status(await _get(instance.port, "/readyz")) == 200
    assert readiness.calls == 2


@pytest.mark.asyncio
@pytest.mark.parametrize(
    ("path", "method", "status"),
    [
        ("/", "GET", 404),
        ("/healthz?verbose=1", "GET", 404),
        ("/metrics/", "GET", 404),
        ("/../metrics", "GET", 404),
        ("/healthz", "POST", 405),
        ("/metrics", "DELETE", 405),
    ],
)
async def test_unknown_routes_and_methods(
    server: tuple[HealthServer, Readiness], path: str, method: str, status: int
) -> None:
    instance, _ = server
    assert _status(await _get(instance.port, path, method)) == status


@pytest.mark.asyncio
async def test_foreign_host_headers_are_refused(server: tuple[HealthServer, Readiness]) -> None:
    instance, _ = server
    assert _status(await _get(instance.port, "/metrics", host="evil.example")) == 403
    assert _status(await _get(instance.port, "/metrics", host=f"localhost:{instance.port}")) == 200
    double = (
        f"GET /metrics HTTP/1.1\r\nHost: 127.0.0.1:{instance.port}\r\nHost: evil.example\r\n\r\n"
    )
    assert _status(await _raw(instance.port, double.encode())) == 403


@pytest.mark.asyncio
@pytest.mark.parametrize(
    "payload",
    [
        b"GARBAGE\r\n\r\n",
        b"GET /healthz\r\n\r\n",
        b"GET /healthz HTTP/2.0\r\n\r\n",
        b"\xff\r\n\r\n",
    ],
)
async def test_malformed_requests(server: tuple[HealthServer, Readiness], payload: bytes) -> None:
    instance, _ = server
    assert _status(await _raw(instance.port, payload)) == 400


@pytest.mark.asyncio
async def test_oversized_and_slow_requests_are_dropped(
    server: tuple[HealthServer, Readiness], monkeypatch: pytest.MonkeyPatch
) -> None:
    instance, _ = server
    huge = b"GET /healthz HTTP/1.1\r\nX-Pad: " + b"a" * 20_000 + b"\r\n\r\n"
    assert await _raw(instance.port, huge) == b""
    monkeypatch.setattr(health, "READ_TIMEOUT", 0.2)
    reader, writer = await asyncio.open_connection("127.0.0.1", instance.port)
    writer.write(b"GET /healthz HTTP/1.1\r\n")
    await writer.drain()
    assert await asyncio.wait_for(reader.read(), 5) == b""
    writer.close()

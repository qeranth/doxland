import asyncio
import time
from collections.abc import Awaitable, Callable

from doxland_scanner.config import ListenAddress
from doxland_scanner.metrics import ScannerMetrics

MAX_HEAD = 8192
MAX_CONNECTIONS = 32
READ_TIMEOUT = 5.0
WRITE_TIMEOUT = 5.0
READY_TTL = 2.0
READY_TIMEOUT = 4.0
METRICS_TYPE = "text/plain; version=0.0.4; charset=utf-8"
TEXT_TYPE = "text/plain; charset=utf-8"
REASONS = {
    200: "OK",
    400: "Bad Request",
    403: "Forbidden",
    404: "Not Found",
    405: "Method Not Allowed",
    503: "Service Unavailable",
}

type ReadyCheck = Callable[[], Awaitable[bool]]


def _response(status: int, body: bytes, content_type: str, head_only: bool) -> bytes:
    headers = [
        f"HTTP/1.1 {status} {REASONS[status]}",
        f"Content-Type: {content_type}",
        f"Content-Length: {len(body)}",
        "Cache-Control: no-store",
        "X-Content-Type-Options: nosniff",
        "Connection: close",
    ]
    if status == 405:
        headers.append("Allow: GET, HEAD")
    head = ("\r\n".join(headers) + "\r\n\r\n").encode("ascii")
    return head if head_only else head + body


class HealthServer:
    def __init__(self, listen: ListenAddress, metrics: ScannerMetrics, ready: ReadyCheck) -> None:
        self._listen = listen
        self._metrics = metrics
        self._ready = ready
        self._server: asyncio.Server | None = None
        self._active = 0
        self._ready_lock = asyncio.Lock()
        self._ready_cache: tuple[float, bool] | None = None
        self.port = listen.port

    async def start(self) -> None:
        self._server = await asyncio.start_server(
            self._serve, self._listen.host, self._listen.port, limit=MAX_HEAD, backlog=64
        )
        self.port = self._server.sockets[0].getsockname()[1]

    async def close(self) -> None:
        if self._server is not None:
            self._server.close()
            await self._server.wait_closed()
            self._server = None

    def _allowed_hosts(self) -> frozenset[str]:
        host = f"[{self._listen.host}]" if ":" in self._listen.host else self._listen.host
        return frozenset({f"{host}:{self.port}", f"localhost:{self.port}"})

    async def _is_ready(self) -> bool:
        async with self._ready_lock:
            now = time.monotonic()
            if self._ready_cache is not None and now - self._ready_cache[0] < READY_TTL:
                return self._ready_cache[1]
            try:
                async with asyncio.timeout(READY_TIMEOUT):
                    ready = await self._ready()
            except TimeoutError:
                ready = False
            self._ready_cache = (time.monotonic(), ready)
            return ready

    async def route(self, head: bytes) -> tuple[int, bytes, str, bool]:
        try:
            text = head.decode("ascii")
        except UnicodeDecodeError:
            return 400, b"bad request\n", TEXT_TYPE, False
        lines = text.split("\r\n")
        parts = lines[0].split(" ")
        if len(parts) != 3 or parts[2] not in {"HTTP/1.0", "HTTP/1.1"}:
            return 400, b"bad request\n", TEXT_TYPE, False
        method, path, _ = parts
        head_only = method == "HEAD"
        hosts = [line[5:].strip() for line in lines[1:] if line[:5].lower() == "host:"]
        if len(hosts) > 1 or (hosts and hosts[0].lower() not in self._allowed_hosts()):
            return 403, b"forbidden\n", TEXT_TYPE, head_only
        if path not in {"/healthz", "/readyz", "/metrics"}:
            return 404, b"not found\n", TEXT_TYPE, head_only
        if method not in {"GET", "HEAD"}:
            return 405, b"method not allowed\n", TEXT_TYPE, False
        if path == "/healthz":
            return 200, b"ok\n", TEXT_TYPE, head_only
        if path == "/readyz":
            if await self._is_ready():
                return 200, b"ready\n", TEXT_TYPE, head_only
            return 503, b"not ready\n", TEXT_TYPE, head_only
        return 200, self._metrics.render().encode("utf-8"), METRICS_TYPE, head_only

    async def _serve(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        if self._active >= MAX_CONNECTIONS:
            writer.close()
            return
        self._active += 1
        try:
            try:
                async with asyncio.timeout(READ_TIMEOUT):
                    head = await reader.readuntil(b"\r\n\r\n")
            except TimeoutError, asyncio.IncompleteReadError, asyncio.LimitOverrunError:
                return
            status, body, content_type, head_only = await self.route(head)
            writer.write(_response(status, body, content_type, head_only))
            async with asyncio.timeout(WRITE_TIMEOUT):
                await writer.drain()
        except ConnectionError, TimeoutError:
            return
        finally:
            self._active -= 1
            writer.close()

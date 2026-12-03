import asyncio
import hashlib
import hmac
import json
import os
import re
import signal
import sys
from collections.abc import Mapping
from dataclasses import dataclass, field
from enum import StrEnum
from pathlib import Path

from doxland_scanner.childsafety import (
    REQUEST_HEAD,
    Answer,
    FrameError,
    MatchVerdict,
    encode_answer,
    parse_request_head,
)
from doxland_scanner.config import ConfigError, ListenAddress, parse_listen

FAKE_REFERENCE = "qa-fake"
READ_TIMEOUT = 5.0
SILENT_HOLD = 60.0
MAX_HASH_FILE = 1024 * 1024
MAX_HASHES = 10_000
MAX_CONTROL_HEAD = 4096
MAX_CONTROL_BODY = 64 * 1024
MIN_TOKEN = 32
_HASH_LINE = re.compile(r"[0-9a-f]{64}", re.ASCII)
_CONTENT_LENGTH = re.compile(r"[0-9]{1,6}", re.ASCII)
REASONS = {200: "OK", 400: "Bad Request", 404: "Not Found", 413: "Content Too Large"}


class Mode(StrEnum):
    OK = "ok"
    UNAVAILABLE = "unavailable"
    SILENT = "silent"
    MALFORMED = "malformed"


class HashFileError(ValueError):
    pass


def parse_hashes(data: bytes) -> frozenset[bytes]:
    if len(data) > MAX_HASH_FILE:
        raise HashFileError("size")
    try:
        text = data.decode("ascii")
    except UnicodeDecodeError as exc:
        raise HashFileError("encoding") from exc
    hashes: set[bytes] = set()
    for line in text.splitlines():
        value = line.strip()
        if not value or value.startswith("#"):
            continue
        if _HASH_LINE.fullmatch(value) is None or len(hashes) >= MAX_HASHES:
            raise HashFileError("line")
        hashes.add(bytes.fromhex(value))
    return frozenset(hashes)


@dataclass
class FakeState:
    hashes_path: Path | None = None
    mode: Mode = Mode.OK
    added: set[bytes] = field(default_factory=set)
    hit_next: int = 0
    checks: int = 0
    hits: int = 0
    _file: tuple[int, int, frozenset[bytes]] | None = None

    def listed(self) -> frozenset[bytes]:
        if self.hashes_path is None:
            return frozenset(self.added)
        try:
            stat = self.hashes_path.stat()
        except FileNotFoundError:
            return frozenset(self.added)
        marker = (stat.st_mtime_ns, stat.st_size)
        if self._file is None or self._file[:2] != marker:
            self._file = (*marker, parse_hashes(self.hashes_path.read_bytes()))
        return self._file[2] | self.added

    def decide(self, image: bytes) -> Answer:
        self.checks += 1
        if self.mode is Mode.UNAVAILABLE:
            return Answer(MatchVerdict.UNAVAILABLE)
        try:
            listed = self.listed()
        except HashFileError, OSError:
            return Answer(MatchVerdict.UNAVAILABLE)
        hit = self.hit_next > 0 or hashlib.sha256(image).digest() in listed
        if not hit:
            return Answer(MatchVerdict.CLEAR)
        self.hit_next = max(0, self.hit_next - 1)
        self.hits += 1
        return Answer(MatchVerdict.HIT, FAKE_REFERENCE)

    def snapshot(self) -> dict[str, object]:
        return {
            "mode": self.mode.value,
            "checks": self.checks,
            "hits": self.hits,
            "hit_next": self.hit_next,
            "hashes": len(self.added if self._file is None else self._file[2] | self.added),
        }


class FakeAdapter:
    def __init__(self, state: FakeState) -> None:
        self.state = state

    async def serve(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        try:
            async with asyncio.timeout(READ_TIMEOUT):
                length = parse_request_head(await reader.readexactly(REQUEST_HEAD))
                image = await reader.readexactly(length)
            mode = self.state.mode
            if mode is Mode.SILENT:
                async with asyncio.timeout(SILENT_HOLD):
                    while await reader.read(1):
                        continue
                return
            if mode is Mode.MALFORMED:
                writer.write(b"DXCR\x02\x00\x00")
            else:
                writer.write(encode_answer(self.state.decide(image)))
            await writer.drain()
        except TimeoutError, FrameError, asyncio.IncompleteReadError, ConnectionError:
            return
        finally:
            writer.close()


def _response(status: int, body: bytes) -> bytes:
    head = (
        f"HTTP/1.1 {status} {REASONS[status]}\r\n"
        "Content-Type: application/json\r\n"
        f"Content-Length: {len(body)}\r\n"
        "Cache-Control: no-store\r\n"
        "Connection: close\r\n\r\n"
    )
    return head.encode("ascii") + body


class ControlServer:
    def __init__(self, state: FakeState, token: str) -> None:
        if len(token) < MIN_TOKEN:
            raise ValueError("token")
        self.state = state
        self._token = token.encode("ascii")

    def _authorized(self, headers: Mapping[str, str]) -> bool:
        raw = headers.get("authorization", "")
        scheme, _, value = raw.partition(" ")
        return scheme == "Bearer" and hmac.compare_digest(value.encode("ascii"), self._token)

    def route(
        self, method: str, path: str, headers: Mapping[str, str], body: bytes
    ) -> tuple[int, dict[str, object]]:
        if not self._authorized(headers):
            return 404, {"error": "not_found"}
        if method == "GET" and path == "/state":
            return 200, self.state.snapshot()
        if method != "POST":
            return 404, {"error": "not_found"}
        if path.startswith("/mode/") and path[6:] in set(Mode):
            self.state.mode = Mode(path[6:])
        elif path == "/hit-next":
            self.state.hit_next += 1
        elif path == "/hashes":
            try:
                self.state.added |= parse_hashes(body)
            except HashFileError:
                return 400, {"error": "invalid_hashes"}
        elif path == "/reset":
            self.state.mode, self.state.hit_next = Mode.OK, 0
            self.state.added.clear()
            self.state.checks = self.state.hits = 0
        else:
            return 404, {"error": "not_found"}
        return 200, self.state.snapshot()

    async def serve(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        try:
            async with asyncio.timeout(READ_TIMEOUT):
                head = await reader.readuntil(b"\r\n\r\n")
                status, payload = await self._handle(head, reader)
            writer.write(_response(status, json.dumps(payload).encode("ascii")))
            await writer.drain()
        except (
            TimeoutError,
            asyncio.IncompleteReadError,
            asyncio.LimitOverrunError,
            ConnectionError,
            UnicodeDecodeError,
        ):
            return
        finally:
            writer.close()

    async def _handle(
        self, head: bytes, reader: asyncio.StreamReader
    ) -> tuple[int, dict[str, object]]:
        lines = head.decode("ascii").split("\r\n")
        parts = lines[0].split(" ")
        if len(parts) != 3 or parts[2] != "HTTP/1.1":
            return 400, {"error": "bad_request"}
        headers: dict[str, str] = {}
        for line in lines[1:]:
            name, sep, value = line.partition(":")
            if sep:
                headers[name.strip().lower()] = value.strip()
        length_text = headers.get("content-length", "0")
        if _CONTENT_LENGTH.fullmatch(length_text) is None:
            return 400, {"error": "bad_request"}
        length = int(length_text)
        if length > MAX_CONTROL_BODY:
            return 413, {"error": "too_large"}
        body = await reader.readexactly(length) if length else b""
        return self.route(parts[0], parts[1], headers, body)


@dataclass(frozen=True, slots=True)
class FakeConfig:
    adapter: ListenAddress
    control: ListenAddress
    token: str
    hashes: Path | None


def load(env: Mapping[str, str]) -> FakeConfig:
    if env.get("DOXLAND_ENV") == "production":
        raise ConfigError("DOXLAND_ENV")
    token = env.get("DOXLAND_FAKES_CONTROL_TOKEN", "")
    if len(token) < MIN_TOKEN or not token.isascii() or not token.isprintable() or " " in token:
        raise ConfigError("DOXLAND_FAKES_CONTROL_TOKEN")
    raw_hashes = env.get("DOXLAND_CHILD_SAFETY_FAKE_HASHES")
    hashes = None if not raw_hashes else Path(raw_hashes)
    if hashes is not None:
        if not hashes.is_absolute():
            raise ConfigError("DOXLAND_CHILD_SAFETY_FAKE_HASHES")
        try:
            if hashes.exists():
                parse_hashes(hashes.read_bytes())
        except (HashFileError, OSError) as exc:
            raise ConfigError("DOXLAND_CHILD_SAFETY_FAKE_HASHES") from exc
    return FakeConfig(
        adapter=parse_listen(
            env.get("DOXLAND_CHILD_SAFETY_FAKE_LISTEN", ""), "DOXLAND_CHILD_SAFETY_FAKE_LISTEN"
        ),
        control=parse_listen(
            env.get("DOXLAND_CHILD_SAFETY_FAKE_CONTROL", ""), "DOXLAND_CHILD_SAFETY_FAKE_CONTROL"
        ),
        token=token,
        hashes=hashes,
    )


async def run(config: FakeConfig, stop: asyncio.Event) -> None:
    state = FakeState(hashes_path=config.hashes)
    adapter = await asyncio.start_server(
        FakeAdapter(state).serve, config.adapter.host, config.adapter.port, backlog=64
    )
    control = await asyncio.start_server(
        ControlServer(state, config.token).serve,
        config.control.host,
        config.control.port,
        limit=MAX_CONTROL_HEAD,
        backlog=16,
    )
    try:
        await stop.wait()
    finally:
        adapter.close()
        control.close()
        await adapter.wait_closed()
        await control.wait_closed()


async def _main(config: FakeConfig) -> None:
    stop = asyncio.Event()
    loop = asyncio.get_running_loop()
    for signum in (signal.SIGTERM, signal.SIGINT):
        loop.add_signal_handler(signum, stop.set)
    await run(config, stop)


def main() -> int:
    try:
        config = load(os.environ)
    except ConfigError as exc:
        sys.stderr.write(f"doxland-childsafety-fake: invalid configuration {exc.variable}\n")
        return 2
    os.environ.pop("DOXLAND_FAKES_CONTROL_TOKEN", None)
    asyncio.run(_main(config))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

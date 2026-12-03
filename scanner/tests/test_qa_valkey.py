import io
import os
import secrets
from collections.abc import AsyncIterator, Awaitable, Callable

import pytest
import pytest_asyncio
import valkey.asyncio as avalkey
from valkey.exceptions import NoPermissionError

from doxland_scanner import RULESET
from doxland_scanner.childsafety import ChildSafety
from doxland_scanner.config import LogLevel, parse_valkey_url
from doxland_scanner.crews import CrewScanner
from doxland_scanner.events import GROUP, STREAM
from doxland_scanner.logs import Telemetry, configure
from doxland_scanner.metrics import ScannerMetrics
from doxland_scanner.photos import PhotoChecker
from doxland_scanner.pool import DetectorPool
from doxland_scanner.processor import Processor
from doxland_scanner.service import valkey_client
from doxland_scanner.store import ScanStore
from doxland_scanner.stream import Handlers, StreamConsumer
from tests.helpers import BLOB, EMPTY_TITLE, FakeCore

VARIABLE = "DOXLAND_SCANNER_TEST_VALKEY_URL"


@pytest_asyncio.fixture
async def qa_client() -> AsyncIterator[avalkey.Valkey]:
    raw = os.environ.get(VARIABLE)
    if raw is None:
        pytest.skip(f"{VARIABLE} is not set")
    settings = parse_valkey_url(raw, VARIABLE)
    assert settings.db == 3
    client = valkey_client(settings)
    try:
        yield client
    finally:
        await client.aclose()


@pytest.mark.asyncio
async def test_qa_acl_allows_every_scanner_command(
    qa_client: avalkey.Valkey, pool: DetectorPool
) -> None:
    metrics = ScannerMetrics()
    telemetry = Telemetry(metrics, configure(LogLevel.DEBUG, io.StringIO()))
    store = ScanStore(qa_client, RULESET)
    core = FakeCore().client()
    handlers = Handlers(
        Processor(core, store, pool, telemetry),
        PhotoChecker(core, ChildSafety(None, metrics), telemetry),
        CrewScanner(core, store, pool, telemetry),
    )
    consumer = StreamConsumer(qa_client, handlers, telemetry, "qa-acl-test")
    await consumer.ensure_group()
    await consumer.ensure_group()
    reply = await qa_client.xreadgroup(GROUP, consumer.name, {STREAM: ">"}, count=1, block=10)
    assert reply == [] or all(entries == [] for _, entries in reply)
    assert await consumer.claim_once() == 0
    summary = await qa_client.xpending(STREAM, GROUP)
    assert int(summary["pending"]) >= 0
    assert await qa_client.xlen(STREAM) >= 0
    paste_id = "Qa" + secrets.token_hex(5)
    digest = secrets.token_hex(32)
    try:
        assert not await store.is_done(paste_id, BLOB, EMPTY_TITLE)
        await store.mark_done(paste_id, BLOB, EMPTY_TITLE)
        assert await store.is_done(paste_id, BLOB, EMPTY_TITLE)
        assert await store.duplicates(digest, paste_id) == 1
        assert await store.duplicates(digest, paste_id) == 1
        assert await store.ping()
    finally:
        await qa_client.delete(
            store.done_key(paste_id, BLOB, EMPTY_TITLE), f"doxland:scan:dup:{digest}"
        )


@pytest.mark.asyncio
async def test_qa_acl_denies_everything_else(qa_client: avalkey.Valkey) -> None:
    attempts: list[Callable[[], Awaitable[object]]] = [
        lambda: qa_client.xadd(STREAM, {"type": "x"}),
        lambda: qa_client.set("doxland:core:x", "1"),
        lambda: qa_client.keys("*"),
        qa_client.flushdb,
        lambda: qa_client.delete(STREAM),
    ]
    for attempt in attempts:
        with pytest.raises(NoPermissionError):
            await attempt()

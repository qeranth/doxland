import asyncio
import hashlib
import io
import json
import re
from collections.abc import AsyncIterator, Callable
from dataclasses import dataclass

import pytest
import pytest_asyncio
import valkey.asyncio as avalkey
from valkey.exceptions import NoPermissionError

from doxland_scanner import RULESET, tracing
from doxland_scanner.childsafety import ChildSafety, Policy
from doxland_scanner.childsafety_fake import FakeAdapter, FakeState, Mode
from doxland_scanner.config import AdapterAddress, LogLevel
from doxland_scanner.crews import CrewScanner
from doxland_scanner.events import GROUP, STREAM
from doxland_scanner.logs import Telemetry, configure
from doxland_scanner.metrics import ScannerMetrics
from doxland_scanner.photos import PhotoChecker
from doxland_scanner.pool import DetectorPool
from doxland_scanner.processor import Processor
from doxland_scanner.store import DONE_TTL, ScanStore
from doxland_scanner.stream import (
    MAX_DELIVERIES,
    ConsumerFailedError,
    Handlers,
    StreamConsumer,
    Timing,
)
from tests.conftest import PrivateValkey
from tests.helpers import (
    BLOB,
    EMPTY_TITLE,
    FakeCore,
    StoredCrew,
    StoredPaste,
    StoredPhoto,
    joined,
)

FAST = Timing(
    block_ms=100, claim_interval=0.2, claim_idle_ms=150, pending_interval=0.1, drain_timeout=10
)
SECRET = joined("deploy key: ", "gl", "pat-", "x7Rk2mQ9vLp3Ws8Tz1Nb", "\n")


@dataclass
class Harness:
    core: FakeCore
    metrics: ScannerMetrics
    client: avalkey.Valkey
    producer: avalkey.Valkey
    consumer: StreamConsumer
    stop: asyncio.Event
    logs: io.StringIO
    adapter: FakeState
    task: asyncio.Task[None] | None = None

    async def add_photo(self, paste_id: str, position: int) -> str:
        data = json.dumps({"paste_id": paste_id, "position": position})
        fields = {"type": "photo.created", "v": "1", "paste_id": paste_id, "data": data}
        return str((await self.producer.xadd(STREAM, fields)).decode())

    async def add_crew(self, crew_id: str, version: int) -> str:
        data = json.dumps({"crew_id": crew_id, "version": version})
        fields = {"type": "crew.text", "v": "1", "crew_id": crew_id, "data": data}
        return str((await self.producer.xadd(STREAM, fields)).decode())

    async def add(
        self,
        paste_id: str,
        event_type: str = "paste.created",
        traceparent: str | None = None,
        **data: object,
    ) -> str:
        payload = {"paste_id": paste_id, "blob_hash": BLOB, "encrypted": False, **data}
        fields = {
            "type": event_type,
            "v": "1",
            "paste_id": paste_id,
            "at": "2026-10-31T09:00:00Z",
            "outbox_id": "1",
            "data": json.dumps(payload),
        }
        if traceparent is not None:
            fields["traceparent"] = traceparent
        entry = await self.producer.xadd(STREAM, fields)
        return str(entry.decode())

    def start(self) -> None:
        self.task = asyncio.create_task(self.consumer.run(self.stop))

    async def pending(self) -> int:
        summary = await self.client.xpending(STREAM, GROUP)
        return int(summary["pending"])


async def _until(check: Callable[[], bool], limit: float = 20.0) -> None:
    async with asyncio.timeout(limit):
        while not check():
            await asyncio.sleep(0.05)


async def _drained(harness: Harness, limit: float = 20.0) -> None:
    async with asyncio.timeout(limit):
        while await harness.pending() or harness.consumer._inflight:
            await asyncio.sleep(0.05)


@pytest_asyncio.fixture
async def harness(clean_valkey: PrivateValkey, pool: DetectorPool) -> AsyncIterator[Harness]:
    core = FakeCore()
    metrics = ScannerMetrics()
    logs = io.StringIO()
    telemetry = Telemetry(metrics, configure(LogLevel.DEBUG, logs))
    client = clean_valkey.client("scanner")
    store = ScanStore(client, RULESET)
    state = FakeState()
    server = await asyncio.start_server(FakeAdapter(state).serve, "127.0.0.1", 0)
    port = server.sockets[0].getsockname()[1]
    safety = ChildSafety(
        AdapterAddress(host="127.0.0.1", port=port),
        metrics,
        Policy(deadline=1.0, cooldown=0.0, sleep=_no_wait),
    )
    handlers = Handlers(
        Processor(core.client(), store, pool, telemetry),
        PhotoChecker(core.client(), safety, telemetry),
        CrewScanner(core.client(), store, pool, telemetry),
    )
    consumer = StreamConsumer(client, handlers, telemetry, "test-1", FAST)
    producer = clean_valkey.client("core")
    await consumer.ensure_group()
    await consumer.ensure_group()
    instance = Harness(core, metrics, client, producer, consumer, asyncio.Event(), logs, state)
    try:
        yield instance
    finally:
        instance.stop.set()
        if instance.task is not None:
            await asyncio.wait_for(instance.task, 30)
        server.close()
        await server.wait_closed()
        await client.aclose()
        await producer.aclose()


async def _no_wait(_: float) -> None:
    await asyncio.sleep(0)


@pytest.mark.asyncio
async def test_scanner_user_is_least_privileged(clean_valkey: PrivateValkey) -> None:
    with clean_valkey.sync("scanner") as scanner:
        attempts: list[Callable[[], object]] = [
            lambda: scanner.xadd(STREAM, {"type": "x"}),
            lambda: scanner.set("doxland:core:pow:x", "1"),
            lambda: scanner.get("doxland:web:cache:x"),
            lambda: scanner.keys("*"),
            scanner.flushdb,
            lambda: scanner.config_get("*"),
            lambda: scanner.publish("doxland", "x"),
            lambda: scanner.delete(STREAM),
        ]
        for attempt in attempts:
            with pytest.raises(NoPermissionError):
                attempt()
        assert scanner.set("doxland:scan:probe", "1", ex=5)


@pytest.mark.asyncio
async def test_stream_flow_end_to_end(harness: Harness) -> None:
    core = harness.core
    core.pastes["Sec000000001"] = StoredPaste(SECRET, kind="profile")
    core.pastes["Enc000000001"] = StoredPaste("ciphertext", encrypted=True)
    core.pastes["Cln000000001"] = StoredPaste("hello world\n", kind="text")
    await harness.add("Sec000000001")
    await harness.add("Enc000000001", encrypted=True)
    await harness.add("Cln000000001")
    await harness.add("Del000000001", "paste.deleted", reason="burned")
    await harness.add("Hid000000001", "paste.updated", change="status", status="hidden")
    await harness.producer.xadd(STREAM, {"type": "paste.created", "v": "1", "paste_id": "Bad"})
    harness.start()
    await _until(lambda: harness.metrics.scans.value("clean", "text") == 1)
    await _drained(harness)
    assert core.detectors("Sec000000001") == {"secret.gitlab_token"}
    fetched = {
        request.url.path.rsplit("/", 1)[1] for request in core.requests if request.method == "GET"
    }
    assert fetched == {"Sec000000001", "Cln000000001"}
    assert core.failures == []
    assert harness.metrics.scans.value("flagged", "none") == 1
    assert harness.metrics.scans.value("encrypted", "none") == 1
    assert harness.metrics.scans.value("ignored", "none") == 2
    assert harness.metrics.events.value("invalid") == 1
    assert harness.metrics.flags.value("secret_leak", "high") == 1
    store_key = f"doxland:scan:done:Sec000000001:{BLOB}:{EMPTY_TITLE[:16]}:{RULESET}"
    ttl = await harness.client.ttl(store_key)
    assert DONE_TTL - 30 < ttl <= DONE_TTL
    await _until(lambda: harness.metrics.pending.current == 0)


@pytest.mark.asyncio
async def test_redelivered_events_do_not_duplicate_flags(harness: Harness) -> None:
    harness.core.pastes["Sec000000002"] = StoredPaste(SECRET)
    await harness.add("Sec000000002")
    await harness.add("Sec000000002")
    harness.start()
    await _until(lambda: harness.metrics.scans.value("duplicate", "none") == 1)
    await _drained(harness)
    assert len(harness.core.created) == 1
    assert len(harness.consumer._handlers.pastes.locks) == 0


@pytest.mark.asyncio
async def test_failures_stay_pending_then_dead_letter(harness: Harness) -> None:
    harness.core.pastes["Sec000000003"] = StoredPaste(SECRET)
    harness.core.unavailable = True
    entry = await harness.add("Sec000000003")
    harness.start()
    await _until(lambda: harness.metrics.errors.value("fetch") >= 1)
    rows = await harness.client.xpending_range(STREAM, GROUP, min=entry, max=entry, count=1)
    assert len(rows) == 1
    await _until(lambda: harness.metrics.dead_letters.value() == 1, limit=30)
    await _drained(harness)
    assert harness.metrics.errors.value("fetch") == MAX_DELIVERIES
    assert harness.core.created == []


@pytest.mark.asyncio
async def test_retry_succeeds_when_core_returns(harness: Harness) -> None:
    harness.core.pastes["Sec000000004"] = StoredPaste(SECRET)
    harness.core.unavailable = True
    await harness.add("Sec000000004")
    harness.start()
    await _until(lambda: harness.metrics.errors.value("fetch") >= 1)
    harness.core.unavailable = False
    await _until(lambda: harness.metrics.scans.value("flagged", "none") == 1)
    await _drained(harness)
    assert harness.metrics.dead_letters.value() == 0
    assert harness.core.detectors("Sec000000004") == {"secret.gitlab_token"}


@pytest.mark.asyncio
async def test_entries_of_a_dead_consumer_are_claimed(harness: Harness) -> None:
    harness.core.pastes["Sec000000005"] = StoredPaste(SECRET)
    await harness.add("Sec000000005")
    stolen = await harness.client.xreadgroup(GROUP, "crashed-9", {STREAM: ">"}, count=10)
    assert len(stolen[0][1]) == 1
    assert await harness.pending() == 1
    harness.start()
    await _until(lambda: harness.metrics.scans.value("flagged", "none") == 1)
    await _drained(harness)
    assert harness.core.detectors("Sec000000005") == {"secret.gitlab_token"}


@pytest.mark.asyncio
async def test_graceful_shutdown(harness: Harness) -> None:
    harness.start()
    await asyncio.sleep(0.3)
    harness.stop.set()
    assert harness.task is not None
    await asyncio.wait_for(harness.task, 10)
    assert harness.consumer._inflight == set()


@pytest.mark.asyncio
async def test_heartbeat_keeps_inflight_entries_from_being_reclaimed(harness: Harness) -> None:
    entry = await harness.add("Slow00000001")
    reply = await harness.client.xreadgroup(GROUP, harness.consumer.name, {STREAM: ">"}, count=1)
    assert reply[0][1][0][0].decode() == entry
    harness.consumer._active.add(entry)
    await asyncio.sleep(0.3)
    await harness.consumer.heartbeat()
    rows = await harness.client.xpending_range(STREAM, GROUP, min=entry, max=entry, count=1)
    assert rows[0]["times_delivered"] == 1
    assert rows[0]["time_since_delivered"] < FAST.claim_idle_ms
    assert await harness.consumer.claim_once() == 0
    harness.consumer._active.discard(entry)
    await asyncio.sleep(0.3)
    assert await harness.consumer.claim_once() == 1
    await _drained(harness)


@pytest.mark.asyncio
async def test_a_crashed_loop_stops_the_consumer(
    harness: Harness, monkeypatch: pytest.MonkeyPatch
) -> None:
    async def broken(*_: object, **__: object) -> object:
        raise TypeError

    monkeypatch.setattr(harness.client, "xreadgroup", broken)
    with pytest.raises(ConsumerFailedError) as caught:
        await asyncio.wait_for(harness.consumer.run(harness.stop), 10)
    assert caught.value.loop == "read"


@pytest.mark.asyncio
async def test_loops_that_end_together_with_the_stop_signal_are_a_clean_shutdown(
    harness: Harness, monkeypatch: pytest.MonkeyPatch
) -> None:
    async def until_stopped(stop: asyncio.Event) -> None:
        await stop.wait()

    for loop in ("_read_loop", "_claim_loop", "_pending_loop"):
        monkeypatch.setattr(harness.consumer, loop, until_stopped)
    run = asyncio.create_task(harness.consumer.run(harness.stop))
    await asyncio.sleep(0)
    harness.stop.set()
    await asyncio.wait_for(run, 10)


@pytest.mark.asyncio
async def test_a_loop_that_crashes_while_stopping_is_still_a_failure(
    harness: Harness, monkeypatch: pytest.MonkeyPatch
) -> None:
    async def until_stopped(stop: asyncio.Event) -> None:
        await stop.wait()

    async def crashes_on_stop(stop: asyncio.Event) -> None:
        await stop.wait()
        raise TypeError

    monkeypatch.setattr(harness.consumer, "_read_loop", until_stopped)
    monkeypatch.setattr(harness.consumer, "_claim_loop", until_stopped)
    monkeypatch.setattr(harness.consumer, "_pending_loop", crashes_on_stop)
    run = asyncio.create_task(harness.consumer.run(harness.stop))
    await asyncio.sleep(0)
    harness.stop.set()
    with pytest.raises(ConsumerFailedError) as caught:
        await asyncio.wait_for(run, 10)
    assert caught.value.loop == "pending"


@pytest.mark.asyncio
async def test_trace_context_flows_from_the_stream_to_core_and_logs(harness: Harness) -> None:
    trace_id = "4bf92f3577b34da6a3ce929d0e0e4736"
    harness.core.pastes["Trc000000001"] = StoredPaste(SECRET)
    harness.core.pastes["Trc000000002"] = StoredPaste("clean text\n")
    await harness.add("Trc000000001", traceparent=f"00-{trace_id}-00f067aa0ba902b7-01")
    await harness.add("Trc000000002", traceparent="00-not-a-trace-01")
    harness.start()
    await _until(lambda: harness.metrics.scans.value("clean", "none") == 1)
    await _until(lambda: harness.metrics.scans.value("flagged", "none") == 1)
    await _drained(harness)
    traced = [
        tracing.parse_traceparent(request.headers.get("traceparent"))
        for request in harness.core.requests
        if "Trc000000001" in request.url.path or b"Trc000000001" in request.content
    ]
    assert traced
    assert all(context is not None and context.trace_id == trace_id for context in traced)
    assert harness.metrics.trace_contexts.value("stream") == 1
    assert harness.metrics.trace_contexts.value("invalid") == 1
    records = [json.loads(line) for line in harness.logs.getvalue().splitlines()]
    processed = [record for record in records if record["msg"] == "entry processed"]
    assert len(processed) == 2
    assert trace_id in {record.get("trace_id") for record in processed}
    assert all(len(str(record.get("trace_id"))) == 32 for record in processed)
    assert {record["level"] for record in processed} == {"info"}
    assert harness.metrics.valkey_up.current == 1.0


IDS = re.compile(
    r"(?=[0-9A-Za-z]*[0-9])[0-9A-Za-z]{12}|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|[0-9]{10,}-[0-9]+"
)
CREW = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"


def _logged_ids(harness: Harness) -> list[str]:
    found: list[str] = []
    for line in harness.logs.getvalue().splitlines():
        record = json.loads(line)
        for key, value in record.items():
            if key in {"ts", "trace_id", "span_id", "request_id", "msg"}:
                continue
            if isinstance(value, str) and IDS.fullmatch(value):
                found.append(f"{key}={value}")
    return found


@pytest.mark.asyncio
async def test_photo_events_reach_the_child_safety_adapter_and_core(harness: Harness) -> None:
    harness.core.photos[("Pho000000001", 0)] = StoredPhoto(b"\xff\xd8clear photo")
    harness.core.photos[("Pho000000001", 1)] = StoredPhoto(b"\xff\xd8listed photo")
    harness.adapter.added.add(hashlib.sha256(b"\xff\xd8listed photo").digest())
    await harness.add_photo("Pho000000001", 0)
    await harness.add_photo("Pho000000001", 1)
    await harness.add_photo("Gone00000001", 3)
    harness.start()
    await _until(lambda: len(harness.core.photo_verdicts) == 2)
    await _drained(harness)
    results = {v["position"]: (v["result"], v["reference"]) for v in harness.core.photo_verdicts}
    assert results == {0: ("clear", None), 1: ("match", "qa-fake")}
    assert harness.core.photos[("Pho000000001", 1)].state == "blocked"
    assert harness.metrics.child_safety.value("clear") == 1
    assert harness.metrics.child_safety.value("match") == 1
    assert harness.metrics.photo_events.value("gone") == 1
    assert _logged_ids(harness) == []
    assert "listed photo" not in harness.logs.getvalue()


@pytest.mark.asyncio
async def test_provider_outage_keeps_photos_pending_until_the_last_delivery(
    harness: Harness,
) -> None:
    harness.adapter.mode = Mode.UNAVAILABLE
    harness.core.photos[("Pho000000002", 0)] = StoredPhoto(b"\xff\xd8outage photo")
    await harness.add_photo("Pho000000002", 0)
    harness.start()
    await _until(lambda: harness.metrics.photo_events.value("retry") >= 2, limit=30)
    assert harness.core.photo_verdicts == []
    assert harness.core.photos[("Pho000000002", 0)].state == "pending"
    await _until(lambda: harness.metrics.child_safety.value("error") == 1, limit=30)
    await _drained(harness)
    assert harness.core.photo_verdicts == [
        {"paste_id": "Pho000000002", "position": 0, "result": "error", "reference": None}
    ]
    assert harness.core.photos[("Pho000000002", 0)].state == "pending"
    assert harness.metrics.child_safety_up.current == 0.0
    assert harness.metrics.errors.value("child_safety") == MAX_DELIVERIES - 1
    assert harness.metrics.dead_letters.value() == 0


@pytest.mark.asyncio
async def test_crew_texts_are_scanned_and_judged(harness: Harness) -> None:
    other = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c"
    harness.core.crews[CREW] = StoredCrew("Ink Collective", "we write short fiction.\n", 2)
    harness.core.crews[other] = StoredCrew("Deploy Keys", SECRET, 1)
    await harness.add_crew(CREW, 2)
    await harness.add_crew(other, 1)
    await harness.add_crew(CREW, 2)
    harness.start()
    await _until(lambda: harness.metrics.crew_scans.value("duplicate") == 1)
    await _drained(harness)
    outcomes = {v["crew_id"]: v["outcome"] for v in harness.core.crew_verdicts}
    assert outcomes == {CREW: "clean", other: "flagged"}
    flagged = next(v for v in harness.core.crew_verdicts if v["crew_id"] == other)
    findings = flagged["findings"]
    assert isinstance(findings, list)
    assert [finding["detector"] for finding in findings] == ["secret.gitlab_token"]
    assert _logged_ids(harness) == []


@pytest.mark.asyncio
async def test_a_deleted_group_is_recreated_and_acks_are_counted(
    harness: Harness, clean_valkey: PrivateValkey
) -> None:
    harness.core.pastes["Cln000000009"] = StoredPaste("hello again\n")
    harness.start()
    await asyncio.sleep(0.2)
    with clean_valkey.sync("admin") as admin:
        admin.xgroup_destroy(STREAM, GROUP)
    await _until(lambda: harness.metrics.stream_recoveries.value("group_created") >= 1)
    await harness.add("Cln000000009")
    await _until(lambda: harness.metrics.scans.value("clean", "none") == 1)
    await _drained(harness)
    assert harness.metrics.stream_acks.value("ok") == 1
    assert harness.metrics.stream_acks.value("failed") == 0

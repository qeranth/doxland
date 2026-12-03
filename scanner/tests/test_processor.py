import io

import pytest
import valkey.asyncio as avalkey

from doxland_scanner import RULESET, tracing
from doxland_scanner.config import LogLevel
from doxland_scanner.core import CoreError
from doxland_scanner.events import Event
from doxland_scanner.logs import Telemetry, configure
from doxland_scanner.metrics import ScannerMetrics
from doxland_scanner.pool import DetectorPool
from doxland_scanner.processor import Processor, Result, duplicate_finding
from doxland_scanner.store import DUPLICATE_CAP, ScanStore
from tests.helpers import BLOB, EMPTY_TITLE, FakeCore, StoredPaste, joined

PASTE = "Ab3dE5gH9jK1"
SECRET = joined("token: ", "gh", "p_", "aB3dE5fG7hJ9kL1mN3pQ5rS7tU9vW1xY3z5A", "\n")


class MemoryStore(ScanStore):
    def __init__(self) -> None:
        super().__init__(avalkey.Valkey(), RULESET)
        self.done: set[str] = set()
        self.sets: dict[str, set[str]] = {}

    async def is_done(self, paste_id: str, blob_hash: str, title_sha256: str) -> bool:
        return self.done_key(paste_id, blob_hash, title_sha256) in self.done

    async def mark_done(self, paste_id: str, blob_hash: str, title_sha256: str) -> None:
        self.done.add(self.done_key(paste_id, blob_hash, title_sha256))

    async def duplicates(self, digest: str, paste_id: str) -> int:
        members = self.sets.setdefault(digest, set())
        members.add(paste_id)
        return len(members)


def _event(
    event_type: str = "paste.created",
    encrypted: bool | None = False,
    blob_hash: str | None = BLOB,
    status: str | None = None,
    paste_id: str = PASTE,
) -> Event:
    return Event("1-0", event_type, paste_id, "1", encrypted, blob_hash, status)


def _setup(core: FakeCore, pool: DetectorPool) -> tuple[Processor, MemoryStore, ScannerMetrics]:
    store = MemoryStore()
    metrics = ScannerMetrics()
    logger = configure(LogLevel.DEBUG, io.StringIO())
    return Processor(core.client(), store, pool, Telemetry(metrics, logger)), store, metrics


@pytest.mark.asyncio
async def test_flags_are_submitted_and_marked_done(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste(SECRET)
    processor, store, metrics = _setup(core, pool)
    assert (await processor.process(_event())).result is Result.FLAGGED
    assert core.detectors(PASTE) == {"secret.github_token"}
    assert store.done_key(PASTE, BLOB, EMPTY_TITLE) in store.done
    assert metrics.flags.value("secret_leak", "high") == 1
    assert metrics.scan_seconds.observations == 1
    assert (await processor.process(_event())).result is Result.DUPLICATE
    assert len(core.created) == 1
    assert core.failures == []


@pytest.mark.asyncio
async def test_skips_without_fetching(pool: DetectorPool) -> None:
    core = FakeCore()
    processor, _, _ = _setup(core, pool)
    assert (await processor.process(_event(encrypted=True))).result is Result.ENCRYPTED
    assert (await processor.process(_event("paste.deleted"))).result is Result.IGNORED
    assert (
        await processor.process(_event("paste.updated", status="hidden"))
    ).result is Result.IGNORED
    assert (await processor.process(_event("other"))).result is Result.IGNORED
    assert core.requests == []


@pytest.mark.asyncio
async def test_terminal_core_answers(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes["Gone00000000"] = StoredPaste("x", status="deleted")
    core.pastes["Enc000000000"] = StoredPaste("x", encrypted=True)
    core.pastes["Hid000000000"] = StoredPaste(SECRET, status="hidden")
    processor, store, _ = _setup(core, pool)
    assert (await processor.process(_event(paste_id="Miss00000000"))).result is Result.GONE
    assert (await processor.process(_event(paste_id="Gone00000000"))).result is Result.GONE
    assert (await processor.process(_event(paste_id="Enc000000000"))).result is Result.NOT_SCANNABLE
    assert (await processor.process(_event(paste_id="Hid000000000"))).result is Result.INACTIVE
    assert core.created == []
    assert store.done == set()


@pytest.mark.asyncio
async def test_updated_event_uses_fetched_blob(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("clean text")
    processor, store, _ = _setup(core, pool)
    event = _event("paste.updated", encrypted=None, blob_hash=None, status="active")
    assert (await processor.process(event)).result is Result.CLEAN
    assert store.done_key(PASTE, BLOB, EMPTY_TITLE) in store.done


@pytest.mark.asyncio
async def test_blocklist_and_duplicate_flags(pool: DetectorPool) -> None:
    core = FakeCore()
    text = "the same spam text repeated across many pastes, long enough to count\n"
    for index in range(5):
        core.pastes[f"Dup{index:09d}"] = StoredPaste(text, blob_hash=f"{index:02d}" * 32)
    core.pastes["Dup000000004"].normalized = True
    processor, _, _ = _setup(core, pool)
    for index in range(5):
        await processor.process(_event(paste_id=f"Dup{index:09d}", blob_hash=None))
    assert core.detectors("Dup000000003") == set()
    assert core.detectors("Dup000000004") == {"blocklist.normalized", "spam.duplicate"}
    blocked = next(flag for flag in core.created if flag["detector"] == "blocklist.normalized")
    assert blocked["severity"] == "critical"
    assert blocked["flag_type"] == "blocked_hash_match"


@pytest.mark.asyncio
async def test_stale_blob_stops_without_marking_done(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste(SECRET)
    core.stale.add(PASTE)
    processor, store, _ = _setup(core, pool)
    assert (await processor.process(_event())).result is Result.STALE
    assert store.done == set()


@pytest.mark.asyncio
async def test_unavailable_core_raises_for_retry(pool: DetectorPool) -> None:
    core = FakeCore(unavailable=True)
    core.pastes[PASTE] = StoredPaste(SECRET)
    processor, store, _ = _setup(core, pool)
    with pytest.raises(CoreError):
        await processor.process(_event())
    assert store.done == set()


@pytest.mark.asyncio
async def test_detection_runs_in_a_child_span(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste(SECRET)
    processor, _, _ = _setup(core, pool)
    finished: list[tracing.Span] = []
    root = tracing.Tracer(1.0, finished.append).start("scanner.entry", tracing.SpanKind.CONSUMER)
    with tracing.activate(root):
        assert (await processor.process(_event())).result is Result.FLAGGED
    names = [span.name for span in finished]
    assert "scanner.detect" in names
    detect = finished[names.index("scanner.detect")]
    assert detect.attributes["doxland.job"] == "detect"
    assert detect.parent_span_id == root.context.span_id
    assert detect.error is None


def test_duplicate_summary_saturates_at_the_cap() -> None:
    assert duplicate_finding(7).summary == "Same content posted in 7 pastes within 24 hours"
    capped = duplicate_finding(DUPLICATE_CAP)
    assert (
        capped.summary == f"Same content posted in at least {DUPLICATE_CAP} pastes within 24 hours"
    )

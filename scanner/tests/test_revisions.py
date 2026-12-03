import base64
import io
import json

import httpx
import pytest

from doxland_scanner.config import LogLevel
from doxland_scanner.core import (
    CoreClient,
    CoreError,
    FetchOutcome,
    RefusedTargetError,
)
from doxland_scanner.events import Event, InvalidEventError, parse_event
from doxland_scanner.logs import Telemetry, configure
from doxland_scanner.metrics import ScannerMetrics
from doxland_scanner.pool import DetectorPool
from doxland_scanner.processor import Processor, Result
from doxland_scanner.signing import Signer
from tests.helpers import BLOB, EMPTY_TITLE, ENDPOINT, TEST_KEY, FakeCore, StoredPaste, joined
from tests.test_processor import MemoryStore

PASTE = "Ab3dE5gH9jK1"
BLOB_1, BLOB_2, BLOB_3 = "01" * 32, "02" * 32, "03" * 32
SECRET = joined("token: ", "gh", "p_", "aB3dE5fG7hJ9kL1mN3pQ5rS7tU9vW1xY3z5A", "\n")
AWS = joined("aws_access_key_id = ", "AKIA", "Q3EXAMPLEZ7Y4HWK", "\n")
CLEAN = "just some notes\n"


def _revision_event(revision: int, blob: str, encrypted: bool = False) -> Event:
    return Event(
        f"{revision}-0",
        "paste.updated",
        PASTE,
        str(revision),
        encrypted,
        blob,
        "active",
        change="revision",
        revision=revision,
    )


def _restore_event() -> Event:
    return Event("9-0", "paste.updated", PASTE, "9", None, None, "active", change="status")


def _created_event(blob: str = BLOB_1) -> Event:
    return Event("1-0", "paste.created", PASTE, "1", False, blob, None)


def _client(handler: httpx.MockTransport) -> CoreClient:
    return CoreClient(ENDPOINT, Signer("scanner-1", TEST_KEY), transport=handler)


def _setup(
    core: FakeCore, pool: DetectorPool, client: CoreClient | None = None
) -> tuple[Processor, MemoryStore, ScannerMetrics]:
    store = MemoryStore()
    metrics = ScannerMetrics()
    telemetry = Telemetry(metrics, configure(LogLevel.DEBUG, io.StringIO()))
    return Processor(client or core.client(), store, pool, telemetry), store, metrics


def _fetched(core: FakeCore) -> list[str]:
    return [
        request.url.query.decode("ascii")
        for request in core.requests
        if request.url.path.startswith("/internal/v1/scanner/pastes/")
    ]


@pytest.mark.asyncio
async def test_creation_scans_revision_one_even_after_a_quick_edit(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste(CLEAN, BLOB_2, revision=2, history={1: (SECRET, BLOB_1)})
    processor, store, _ = _setup(core, pool)
    assert (await processor.process(_created_event())).result is Result.FLAGGED
    assert _fetched(core) == ["revision=1"]
    assert {(pid, blob) for pid, blob, _ in core.flags} == {(PASTE, BLOB_1)}
    assert store.done_key(PASTE, BLOB_1, EMPTY_TITLE) in store.done
    assert (await processor.process(_revision_event(2, BLOB_2))).result is Result.CLEAN
    assert _fetched(core)[-1] == "revision=2"
    assert core.failures == []


@pytest.mark.asyncio
async def test_every_named_revision_is_scanned(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste(
        CLEAN, BLOB_3, revision=3, history={1: (CLEAN, BLOB_1), 2: (AWS, BLOB_2)}
    )
    processor, _, metrics = _setup(core, pool)
    assert (await processor.process(_revision_event(2, BLOB_2))).result is Result.FLAGGED
    assert (await processor.process(_revision_event(3, BLOB_3))).result is Result.CLEAN
    assert _fetched(core) == ["revision=2", "revision=3"]
    assert core.detectors(PASTE) == {"secret.aws_access_key"}
    assert {blob for _, blob, _ in core.flags} == {BLOB_2}
    assert metrics.flags.value("secret_leak", "high") == 1


@pytest.mark.asyncio
async def test_removed_and_unknown_revisions_are_acknowledged(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste(CLEAN, BLOB_3, revision=3, history={2: None})
    processor, store, _ = _setup(core, pool)
    assert (await processor.process(_revision_event(2, BLOB_2))).result is Result.GONE
    assert (await processor.process(_revision_event(1, BLOB_1))).result is Result.GONE
    assert core.flags == {}
    assert store.done == set()


@pytest.mark.asyncio
async def test_edits_back_to_scanned_content_and_title_are_not_rescanned(
    pool: DetectorPool,
) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste(SECRET, BLOB_1, revision=3, history={1: (SECRET, BLOB_1)})
    processor, _, _ = _setup(core, pool)
    assert (await processor.process(_created_event())).result is Result.FLAGGED
    assert (await processor.process(_revision_event(3, BLOB_1))).result is Result.DUPLICATE
    assert _fetched(core) == ["revision=1", "revision=3"]
    assert len(core.created) == 1
    assert len(core.verdicts) == 1


@pytest.mark.asyncio
async def test_encrypted_revisions_are_never_fetched(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste(SECRET, BLOB_2, revision=2)
    processor, _, _ = _setup(core, pool)
    assert (
        await processor.process(_revision_event(2, BLOB_2, encrypted=True))
    ).result is Result.ENCRYPTED
    assert core.requests == []


def _armor(tail: str) -> str:
    head = base64.urlsafe_b64encode(b"DXE2\x02\x01" + bytes(118)).decode().rstrip("=")
    return head + tail


@pytest.mark.parametrize(
    "content",
    [
        _armor(joined("-gh", "p_", "aB3dE5fG7hJ9kL1mN3pQ5rS7tU9vW1xY3z5A", "-", "A" * 40)),
        joined('{"v":1,"kdf":"none","salt":"', "A" * 22, '","ct":"x"}\n', SECRET),
    ],
)
@pytest.mark.asyncio
async def test_plain_pastes_shaped_like_an_envelope_are_still_scanned(
    pool: DetectorPool, content: str
) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste(content, BLOB_1)
    processor, store, metrics = _setup(core, pool)
    assert (await processor.process(_created_event())).result is Result.FLAGGED
    assert core.detectors(PASTE) == {"secret.github_token"}
    assert store.done_key(PASTE, BLOB_1, EMPTY_TITLE) in store.done
    assert metrics.errors.value("encrypted_content") == 0


def _body(**changes: object) -> dict[str, object]:
    body: dict[str, object] = {
        "paste_id": PASTE,
        "blob_hash": BLOB,
        "status": "active",
        "visibility": "public",
        "content": "hello",
        "blocklist": {"exact": False, "normalized": False},
    }
    body.update(changes)
    return body


@pytest.mark.parametrize("marker", [{"encrypted": True}, {"encrypted": "yes"}, {"e2e": {"v": 2}}])
@pytest.mark.asyncio
async def test_bodies_marked_encrypted_are_refused(marker: dict[str, object]) -> None:
    client = _client(httpx.MockTransport(lambda _: httpx.Response(200, json=_body(**marker))))
    assert await client.fetch(PASTE) is FetchOutcome.ENCRYPTED
    await client.aclose()


@pytest.mark.asyncio
async def test_a_different_revision_in_the_answer_is_an_error() -> None:
    client = _client(httpx.MockTransport(lambda _: httpx.Response(200, json=_body(revision=4))))
    with pytest.raises(CoreError) as caught:
        await client.fetch(PASTE, 3)
    assert caught.value.code == "invalid_revision"
    missing = _client(httpx.MockTransport(lambda _: httpx.Response(200, json=_body())))
    with pytest.raises(CoreError):
        await missing.fetch(PASTE, 3)
    await client.aclose()
    await missing.aclose()


@pytest.mark.asyncio
async def test_restores_rescan_the_whole_history(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste(
        CLEAN, BLOB_3, revision=3, history={1: (SECRET, BLOB_1), 2: None}
    )
    processor, _, metrics = _setup(core, pool)
    assert (await processor.process(_restore_event())).result is Result.CLEAN
    assert _fetched(core) == ["", "revision=2", "revision=1"]
    assert {blob for _, blob, _ in core.flags} == {BLOB_1}
    assert metrics.history.value("gone") == 1
    assert metrics.history.value("flagged") == 1
    assert (await processor.process(_restore_event())).result is Result.DUPLICATE
    assert metrics.history.value("duplicate") == 1


@pytest.mark.asyncio
async def test_history_walk_stops_when_the_paste_is_hidden_again(pool: DetectorPool) -> None:
    core = FakeCore()
    paste = StoredPaste(CLEAN, BLOB_3, revision=3, history={1: (SECRET, BLOB_1), 2: (AWS, BLOB_2)})
    core.pastes[PASTE] = paste

    def hide_after_first(request: httpx.Request) -> httpx.Response:
        response = core.handler(request)
        if request.url.path.startswith("/internal/v1/scanner/pastes/"):
            paste.status = "hidden"
        return response

    client = _client(httpx.MockTransport(hide_after_first))
    processor, _, metrics = _setup(core, pool, client)
    assert (await processor.process(_restore_event())).result is Result.CLEAN
    assert metrics.history.value("inactive") == 1
    assert core.flags == {}


@pytest.mark.parametrize(
    "target",
    [
        "/internal/v1/languages?revision=1",
        "/internal/v1/scanner/pastes/Ab3dE5gH9jK1?revision=101",
        "/internal/v1/scanner/pastes/Ab3dE5gH9jK1?revision=01",
        "/internal/v1/scanner/pastes/Ab3dE5gH9jK1?revision=1&x=2",
        "/internal/v1/scanner/pastes/Ab3dE5gH9jK1?unlock=ut1",
        "/internal/v1/scanner/pastes/Ab3dE5gH9jK1/x?revision=1",
    ],
)
@pytest.mark.asyncio
async def test_only_the_revision_query_of_paste_fetches_is_allowed(target: str) -> None:
    core = FakeCore()
    client = core.client()
    with pytest.raises(RefusedTargetError):
        await client.http.get(target)
    await client.aclose()
    assert core.requests == []


@pytest.mark.asyncio
async def test_revision_queries_are_signed() -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste(CLEAN, BLOB_2, revision=2, history={1: (SECRET, BLOB_1)})
    client = core.client()
    target = await client.fetch(PASTE, 1)
    await client.aclose()
    assert core.failures == []
    assert not isinstance(target, FetchOutcome)
    assert target.revision == 1
    assert target.blob_hash == BLOB_1
    with pytest.raises(ValueError, match="0"):
        await client.fetch(PASTE, 0)


def _fields(data: dict[str, object], event_type: str = "paste.updated") -> dict[bytes, bytes]:
    fields = {"type": event_type, "v": "1", "paste_id": PASTE, "data": json.dumps(data)}
    return {key.encode(): value.encode() for key, value in fields.items()}


def _revision_data(**changes: object) -> dict[str, object]:
    data: dict[str, object] = {
        "paste_id": PASTE,
        "change": "revision",
        "revision": 3,
        "blob_hash": BLOB,
        "status": "active",
        "visibility": "public",
        "encrypted": False,
        "syntax": "python",
    }
    data.update(changes)
    return data


def test_revision_events_parse() -> None:
    event = parse_event("1-0", _fields(_revision_data()))
    assert event.scannable
    assert event.target_revision == 3
    assert not event.restores
    created = parse_event("1-1", _fields({"paste_id": PASTE, "encrypted": False}, "paste.created"))
    assert created.target_revision == 1
    restore = parse_event(
        "1-2", _fields({"paste_id": PASTE, "change": "status", "status": "active"})
    )
    assert restore.restores
    assert restore.target_revision is None
    for change in ("revision_removed", "consumed", "pin"):
        other = parse_event("1-3", _fields({"paste_id": PASTE, "change": change, "revision": 2}))
        assert not other.scannable
        assert other.revision is None


@pytest.mark.parametrize(
    "changes",
    [
        {"revision": 0},
        {"revision": 101},
        {"revision": True},
        {"revision": "3"},
        {"revision": None},
        {"encrypted": None},
        {"encrypted": "no"},
        {"change": "Revision"},
        {"change": "x" * 40},
        {"change": 7},
    ],
)
def test_malformed_revision_events_are_refused(changes: dict[str, object]) -> None:
    with pytest.raises(InvalidEventError):
        parse_event("1-0", _fields(_revision_data(**changes)))

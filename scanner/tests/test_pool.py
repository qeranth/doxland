import asyncio
import multiprocessing

import pytest

from doxland_scanner import pool as pool_module
from doxland_scanner import worker
from doxland_scanner.pool import DetectorPool, Outcome
from doxland_scanner.text import KINDS, MAX_CONTENT_BYTES, Document, normalized_length
from tests.helpers import joined

SECRET_TEXT = joined("key = ", "AKIA", "Q7RTZ2KD5M3XWP4N", "\nhttps://bit.ly/abc\n")


@pytest.mark.asyncio
async def test_pool_runs_every_family(pool: DetectorPool) -> None:
    output = await pool.scan(SECRET_TEXT)
    assert [result.family for result in output.results] == ["secret", "link", "spam", "pii"]
    assert all(result.outcome is Outcome.OK for result in output.results)
    assert {finding.detector for finding in output.findings} == {
        "secret.aws_access_key",
        "link.shortener",
    }
    assert output.normalized_length == normalized_length(SECRET_TEXT)


@pytest.mark.asyncio
async def test_pool_scans_concurrently(pool: DetectorPool) -> None:
    outputs = await asyncio.gather(*(pool.scan(f"{SECRET_TEXT}{i}") for i in range(6)))
    assert all(len(output.findings) == 2 for output in outputs)


@pytest.mark.asyncio
async def test_pool_recovers_from_a_killed_worker(pool: DetectorPool) -> None:
    await pool.scan("warm up")
    slots = list(pool._slots)
    for slot in slots:
        process = slot._process
        assert process is not None
        process.kill()
        process.join(5)
    for _ in range(3):
        output = await pool.scan(SECRET_TEXT)
        assert all(result.outcome is Outcome.OK for result in output.results)
        assert len(output.findings) == 2
    assert all(slot._process is not None and slot._process.is_alive() for slot in slots)


@pytest.mark.asyncio
async def test_pool_enforces_the_time_budget() -> None:
    slow = DetectorPool(size=1, budget=0.02)
    await slow.start()
    try:
        output = await slow.scan(("eyJa." * 400_000)[:2_000_000])
        assert any(result.outcome is Outcome.TIMEOUT for result in output.results)
        assert all(result.findings == () for result in output.results if result.outcome != "ok")
    finally:
        await slow.close()


@pytest.mark.asyncio
async def test_pool_refuses_oversized_content(pool: DetectorPool) -> None:
    with pytest.raises(ValueError, match=str(MAX_CONTENT_BYTES + 1)):
        await pool.scan("x" * (MAX_CONTENT_BYTES + 1))


def test_pool_validates_arguments() -> None:
    with pytest.raises(ValueError, match="0"):
        DetectorPool(size=0)
    with pytest.raises(ValueError, match="1"):
        DetectorPool(size=1, families=("secret", "shell"))


def test_worker_protocol_rejects_unknown_commands() -> None:
    doc = Document("text")
    assert worker.handle(b"X", b"", doc)[0] == {"error": "protocol"}
    assert worker.handle(worker.RUN, b"secret", None)[0] == {"error": "protocol"}
    assert worker.handle(worker.RUN, b"shell", doc)[0] == {"error": "protocol"}
    response, loaded = worker.handle(worker.LOAD, worker.kind_code(None) + b"hello", None)
    assert response == {"ok": True}
    assert loaded is not None
    assert loaded.content == "hello"
    assert loaded.kind is None
    digest, _ = worker.handle(worker.FINGERPRINT, b"", loaded)
    assert digest["length"] == 5


@pytest.mark.parametrize("kind", [None, *KINDS])
def test_worker_loads_the_kind_with_the_content(kind: str | None) -> None:
    response, loaded = worker.handle(worker.LOAD, worker.kind_code(kind) + "çay\n".encode(), None)
    assert response == {"ok": True}
    assert loaded is not None
    assert (loaded.content, loaded.kind) == ("çay\n", kind)
    assert loaded.lexical.kind == kind
    assert loaded.numeric.kind == kind


@pytest.mark.parametrize("payload", [b"", bytes((len(KINDS) + 1,)) + b"x", b"\xffx", b"hello"])
def test_worker_refuses_a_malformed_load(payload: bytes) -> None:
    previous = Document("old")
    assert worker.handle(worker.LOAD, payload, previous) == ({"error": "protocol"}, None)


@pytest.mark.asyncio
async def test_pool_refuses_kinds_outside_the_closed_list(pool: DetectorPool) -> None:
    for kind in ("profile", "TEXT", "text "):
        with pytest.raises(ValueError, match=f"^{kind}$"):
            await pool.scan("hello", kind)
    output = await pool.scan(SECRET_TEXT, "code")
    assert all(result.outcome is Outcome.OK for result in output.results)


def test_documents_refuse_kinds_outside_the_closed_list() -> None:
    with pytest.raises(ValueError, match="dox"):
        Document("x", "dox")


@pytest.mark.parametrize(
    "reply",
    [
        {"digest": "ab" * 32, "length": 5},
        {"length": -1},
        {"length": True},
        {"length": 10_000},
        {"length": None},
        {},
    ],
)
def test_malformed_fingerprints_are_refused(
    monkeypatch: pytest.MonkeyPatch, reply: dict[str, object]
) -> None:
    slot = pool_module._Slot(multiprocessing.get_context("forkserver"))
    killed: list[bool] = []
    monkeypatch.setattr(slot, "_load", lambda content, budget: None)
    monkeypatch.setattr(slot, "_exchange", lambda request, budget: reply)
    monkeypatch.setattr(slot, "_kill", lambda: killed.append(True))
    assert slot._fingerprint(b"hello", 1.0) is None
    assert killed == [True]


@pytest.mark.asyncio
async def test_normalization_may_expand_the_fingerprinted_length(pool: DetectorPool) -> None:
    text = "\u0958" * 1000
    output = await pool.scan(text)
    assert output.normalized_length == normalized_length(text)
    assert output.normalized_length is not None
    assert output.normalized_length > len(text.encode("utf-8"))

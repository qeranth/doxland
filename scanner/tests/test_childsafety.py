import asyncio
import hashlib
import struct
from collections.abc import AsyncIterator
from dataclasses import dataclass
from pathlib import Path

import pytest
import pytest_asyncio

from doxland_scanner.childsafety import (
    MAX_IMAGE,
    RESPONSE_HEAD,
    UNAVAILABLE,
    Answer,
    ChildSafety,
    FrameError,
    MatchVerdict,
    Policy,
    backoff,
    encode_answer,
    parse_answer_head,
    parse_reference,
    parse_request_head,
    request_head,
)
from doxland_scanner.childsafety_fake import FakeAdapter, FakeState, Mode
from doxland_scanner.config import AdapterAddress
from doxland_scanner.metrics import ScannerMetrics

IMAGE = b"\xff\xd8synthetic colour field\xff\xd9"


@dataclass
class Clock:
    now: float = 100.0

    def __call__(self) -> float:
        return self.now


@dataclass
class Sleeps:
    calls: list[float]

    async def __call__(self, seconds: float) -> None:
        self.calls.append(seconds)
        await asyncio.sleep(0)


@dataclass
class Adapter:
    state: FakeState
    address: AdapterAddress
    connections: list[int]


@pytest_asyncio.fixture
async def adapter() -> AsyncIterator[Adapter]:
    state = FakeState()
    fake = FakeAdapter(state)
    connections: list[int] = []

    async def counted(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        connections.append(1)
        await fake.serve(reader, writer)

    server = await asyncio.start_server(counted, "127.0.0.1", 0)
    port = server.sockets[0].getsockname()[1]
    try:
        yield Adapter(state, AdapterAddress(host="127.0.0.1", port=port), connections)
    finally:
        server.close()
        await server.wait_closed()


def _client(
    address: AdapterAddress | None,
    metrics: ScannerMetrics,
    *,
    deadline: float = 1.0,
    attempts: int = 3,
    cooldown: float = 30.0,
) -> tuple[ChildSafety, Sleeps, Clock]:
    sleeps, clock = Sleeps([]), Clock()
    policy = Policy(deadline, attempts, cooldown, sleeps, clock)
    return ChildSafety(address, metrics, policy), sleeps, clock


def test_request_head_bounds() -> None:
    assert request_head(5) == b"DXCS\x01\x00\x00\x00\x05"
    assert parse_request_head(request_head(MAX_IMAGE)) == MAX_IMAGE
    for length in (0, MAX_IMAGE + 1):
        with pytest.raises(FrameError):
            request_head(length)
    for head in (
        b"DXCS\x01\x00\x00\x00",
        b"DXCX\x01\x00\x00\x00\x05",
        b"DXCS\x02\x00\x00\x00\x05",
        b"DXCS\x01" + struct.pack(">I", 0),
        b"DXCS\x01" + struct.pack(">I", MAX_IMAGE + 1),
    ):
        with pytest.raises(FrameError):
            parse_request_head(head)


def test_answer_frames_round_trip_and_refuse_malformed_heads() -> None:
    clear = encode_answer(Answer(MatchVerdict.CLEAR))
    assert clear == b"DXCR\x01\x00\x00"
    assert parse_answer_head(clear) == (MatchVerdict.CLEAR, 0)
    hit = encode_answer(Answer(MatchVerdict.HIT, "ref:42.a-b_c"))
    verdict, length = parse_answer_head(hit[:RESPONSE_HEAD])
    assert (verdict, parse_reference(hit[RESPONSE_HEAD:])) == (MatchVerdict.HIT, "ref:42.a-b_c")
    for head in (
        b"DXCR\x01\x00",
        b"DXCQ\x01\x00\x00",
        b"DXCR\x02\x00\x00",
        b"DXCR\x01\x03\x00",
        b"DXCR\x01\x01\x00",
        b"DXCR\x01\x00\x05",
        b"DXCR\x01\x02\x05",
        b"DXCR\x01\x01\x41",
    ):
        with pytest.raises(FrameError):
            parse_answer_head(head)
    for raw in (b"has space", b"x" * 65, "über".encode(), b""):
        with pytest.raises(FrameError):
            parse_reference(raw)
    with pytest.raises(FrameError):
        encode_answer(Answer(MatchVerdict.HIT))
    with pytest.raises(FrameError):
        encode_answer(Answer(MatchVerdict.CLEAR, "ref"))
    assert len(hit) == RESPONSE_HEAD + length


def test_backoff_is_jittered_and_capped() -> None:
    for attempt in range(20):
        ceiling = min(4.0, 0.5 * 2**attempt)
        delay = backoff(attempt)
        assert ceiling / 2 <= delay <= ceiling


@pytest.mark.asyncio
async def test_clear_and_hit_answers(adapter: Adapter) -> None:
    metrics = ScannerMetrics()
    client, sleeps, _ = _client(adapter.address, metrics)
    assert await client.check(IMAGE) == Answer(MatchVerdict.CLEAR)
    adapter.state.added.add(hashlib.sha256(IMAGE).digest())
    assert await client.check(bytearray(IMAGE)) == Answer(MatchVerdict.HIT, "qa-fake")
    adapter.state.added.clear()
    adapter.state.hit_next = 1
    assert (await client.check(IMAGE)).verdict is MatchVerdict.HIT
    assert (await client.check(IMAGE)).verdict is MatchVerdict.CLEAR
    assert sleeps.calls == []
    assert metrics.child_safety_attempts.value("clear") == 2
    assert metrics.child_safety_attempts.value("hit") == 2
    assert metrics.child_safety_up.current == 1.0
    assert metrics.child_safety_seconds.observations == 4


@pytest.mark.asyncio
async def test_unavailable_after_every_attempt_backs_off_and_opens_the_breaker(
    adapter: Adapter,
) -> None:
    metrics = ScannerMetrics()
    client, sleeps, clock = _client(adapter.address, metrics, cooldown=30.0)
    adapter.state.mode = Mode.UNAVAILABLE
    assert await client.check(IMAGE) is UNAVAILABLE
    assert len(sleeps.calls) == 2
    assert len(adapter.connections) == 3
    assert metrics.child_safety_up.current == 0.0
    assert await client.check(IMAGE) is UNAVAILABLE
    assert len(adapter.connections) == 3
    assert metrics.child_safety_attempts.value("skipped") == 1
    adapter.state.mode = Mode.OK
    clock.now += 31
    assert (await client.check(IMAGE)).verdict is MatchVerdict.CLEAR
    assert metrics.child_safety_up.current == 1.0


@pytest.mark.asyncio
async def test_a_recovering_provider_answers_on_a_later_attempt(adapter: Adapter) -> None:
    metrics = ScannerMetrics()
    client, sleeps, _ = _client(adapter.address, metrics)
    adapter.state.mode = Mode.UNAVAILABLE

    async def recover(seconds: float) -> None:
        sleeps.calls.append(seconds)
        adapter.state.mode = Mode.OK

    client._policy = Policy(deadline=1.0, sleep=recover, clock=Clock())
    assert (await client.check(IMAGE)).verdict is MatchVerdict.CLEAR
    assert len(sleeps.calls) == 1
    assert metrics.child_safety_attempts.value("unavailable") == 1


@pytest.mark.asyncio
async def test_timeouts_malformed_answers_and_closed_ports_are_unavailable(
    adapter: Adapter,
) -> None:
    metrics = ScannerMetrics()
    client, _, _ = _client(adapter.address, metrics, deadline=0.2, attempts=1, cooldown=0.0)
    adapter.state.mode = Mode.SILENT
    assert await client.check(IMAGE) is UNAVAILABLE
    assert metrics.child_safety_attempts.value("timeout") == 1
    adapter.state.mode = Mode.MALFORMED
    assert await client.check(IMAGE) is UNAVAILABLE
    assert metrics.child_safety_attempts.value("protocol") == 1
    closed, _, _ = _client(
        AdapterAddress(host="127.0.0.1", port=1), metrics, attempts=1, cooldown=0.0
    )
    assert await closed.check(IMAGE) is UNAVAILABLE
    assert metrics.child_safety_attempts.value("connect") == 1


@pytest.mark.asyncio
async def test_trailing_bytes_after_an_answer_are_refused() -> None:
    async def chatty(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        length = parse_request_head(await reader.readexactly(9))
        await reader.readexactly(length)
        writer.write(encode_answer(Answer(MatchVerdict.CLEAR)) + b"x")
        await writer.drain()
        writer.close()

    server = await asyncio.start_server(chatty, "127.0.0.1", 0)
    port = server.sockets[0].getsockname()[1]
    metrics = ScannerMetrics()
    try:
        client, _, _ = _client(
            AdapterAddress(host="127.0.0.1", port=port), metrics, attempts=1, cooldown=0.0
        )
        assert await client.check(IMAGE) is UNAVAILABLE
    finally:
        server.close()
        await server.wait_closed()
    assert metrics.child_safety_attempts.value("protocol") == 1


@pytest.mark.asyncio
async def test_unix_socket_adapter(tmp_path: Path) -> None:
    path = tmp_path / "adapter.sock"
    server = await asyncio.start_unix_server(FakeAdapter(FakeState()).serve, str(path))
    try:
        client, _, _ = _client(AdapterAddress(path=str(path)), ScannerMetrics())
        assert (await client.check(IMAGE)).verdict is MatchVerdict.CLEAR
    finally:
        server.close()
        await server.wait_closed()


@pytest.mark.asyncio
async def test_unconfigured_adapter_and_image_limits() -> None:
    metrics = ScannerMetrics()
    client, _, _ = _client(None, metrics)
    assert not client.configured
    assert await client.check(IMAGE) is UNAVAILABLE
    assert metrics.child_safety_attempts.value("unconfigured") == 1
    for image in (b"", b"\x00" * (MAX_IMAGE + 1)):
        with pytest.raises(ValueError, match=str(len(image))):
            await client.check(image)


@pytest.mark.asyncio
async def test_at_most_two_checks_reach_the_adapter_at_once() -> None:
    active, peak = 0, 0
    gate = asyncio.Event()

    async def slow(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        nonlocal active, peak
        active += 1
        peak = max(peak, active)
        length = parse_request_head(await reader.readexactly(9))
        await reader.readexactly(length)
        await gate.wait()
        writer.write(encode_answer(Answer(MatchVerdict.CLEAR)))
        await writer.drain()
        writer.close()
        active -= 1

    server = await asyncio.start_server(slow, "127.0.0.1", 0)
    port = server.sockets[0].getsockname()[1]
    try:
        client, _, _ = _client(AdapterAddress(host="127.0.0.1", port=port), ScannerMetrics())
        checks = [asyncio.create_task(client.check(IMAGE)) for _ in range(5)]
        await asyncio.sleep(0.2)
        assert peak == 2
        gate.set()
        answers = await asyncio.gather(*checks)
    finally:
        server.close()
        await server.wait_closed()
    assert {answer.verdict for answer in answers} == {MatchVerdict.CLEAR}
    assert peak == 2


@pytest.mark.parametrize(
    ("deadline", "attempts", "cooldown"), [(0.0, 3, 1.0), (1.0, 0, 1.0), (1.0, 3, -1.0)]
)
def test_policy_refuses_nonsense(deadline: float, attempts: int, cooldown: float) -> None:
    with pytest.raises(ValueError, match=r"\d"):
        Policy(deadline, attempts, cooldown)

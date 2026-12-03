import io
import json
from collections.abc import AsyncIterator
from dataclasses import dataclass

import httpx
import pytest
import pytest_asyncio

from doxland_scanner import RULESET
from doxland_scanner.childsafety import UNAVAILABLE, Answer, MatchVerdict
from doxland_scanner.config import LogLevel
from doxland_scanner.core import (
    CoreClient,
    CoreError,
    CrewOutcome,
    CrewVerdict,
    Judgement,
    PhotoOutcome,
    PhotoResult,
    VerdictOutcome,
    parse_crew_text,
)
from doxland_scanner.crews import CrewHandled, CrewScanner
from doxland_scanner.events import CrewEvent, PhotoEvent
from doxland_scanner.logs import Telemetry, configure
from doxland_scanner.metrics import ScannerMetrics
from doxland_scanner.photos import PhotoChecker, PhotoHandled, ProviderUnavailableError
from doxland_scanner.pool import DetectorPool
from doxland_scanner.signing import Signer
from doxland_scanner.store import ScanStore
from tests.helpers import ENDPOINT, TEST_KEY, FakeCore, StoredCrew, StoredPhoto, joined

PASTE = "Pho000000009"
CREW = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"
IMAGE = b"\xff\xd8\xff\xe0synthetic gradient"


@dataclass
class ScriptedSafety:
    answers: list[Answer]
    seen: list[bytes]

    async def check(self, image: bytes | bytearray) -> Answer:
        self.seen.append(bytes(image))
        return self.answers.pop(0)


def _telemetry() -> tuple[Telemetry, io.StringIO]:
    stream = io.StringIO()
    return Telemetry(ScannerMetrics(), configure(LogLevel.DEBUG, stream)), stream


def _checker(core: FakeCore, *answers: Answer) -> tuple[PhotoChecker, ScriptedSafety, Telemetry]:
    safety = ScriptedSafety(list(answers), [])
    telemetry, _ = _telemetry()
    return PhotoChecker(core.client(), safety, telemetry), safety, telemetry  # type: ignore[arg-type]


@pytest.mark.asyncio
async def test_clear_and_match_verdicts_reach_core() -> None:
    core = FakeCore()
    core.photos[(PASTE, 0)] = StoredPhoto(IMAGE)
    core.photos[(PASTE, 1)] = StoredPhoto(IMAGE, "image/webp")
    checker, safety, telemetry = _checker(
        core, Answer(MatchVerdict.CLEAR), Answer(MatchVerdict.HIT, "prov:1")
    )
    assert await checker.check(PhotoEvent("1-0", PASTE, 0), final=False) is PhotoHandled.CLEAR
    assert await checker.check(PhotoEvent("1-1", PASTE, 1), final=False) is PhotoHandled.MATCH
    assert safety.seen == [IMAGE, IMAGE]
    assert core.photo_verdicts == [
        {"paste_id": PASTE, "position": 0, "result": "clear", "reference": None},
        {"paste_id": PASTE, "position": 1, "result": "match", "reference": "prov:1"},
    ]
    assert telemetry.metrics.child_safety.value("clear") == 1
    assert telemetry.metrics.child_safety.value("match") == 1
    assert core.failures == []


@pytest.mark.asyncio
async def test_unavailable_retries_until_the_final_delivery_posts_error() -> None:
    core = FakeCore()
    core.photos[(PASTE, 2)] = StoredPhoto(IMAGE)
    checker, _, telemetry = _checker(core, UNAVAILABLE, UNAVAILABLE)
    with pytest.raises(ProviderUnavailableError):
        await checker.check(PhotoEvent("1-0", PASTE, 2), final=False)
    assert core.photo_verdicts == []
    assert await checker.check(PhotoEvent("1-0", PASTE, 2), final=True) is PhotoHandled.ERROR
    assert core.photo_verdicts[0]["result"] == "error"
    assert core.photos[(PASTE, 2)].state == "pending"
    assert telemetry.metrics.photo_events.value("retry") == 1


@pytest.mark.asyncio
async def test_gone_decided_and_stale_photos_post_nothing() -> None:
    core = FakeCore()
    core.photos[(PASTE, 3)] = StoredPhoto(IMAGE, state="public")
    checker, safety, _ = _checker(core)
    assert await checker.check(PhotoEvent("1-0", PASTE, 4), final=False) is PhotoHandled.GONE
    assert await checker.check(PhotoEvent("1-0", PASTE, 3), final=False) is PhotoHandled.DECIDED
    assert safety.seen == []
    core.photos[(PASTE, 5)] = StoredPhoto(IMAGE)

    async def decide_meanwhile(image: bytes | bytearray) -> Answer:
        del image
        core.photos[(PASTE, 5)].state = "review"
        return Answer(MatchVerdict.CLEAR)

    safety.check = decide_meanwhile  # type: ignore[method-assign]
    assert await checker.check(PhotoEvent("1-0", PASTE, 5), final=False) is PhotoHandled.STALE


@pytest.mark.asyncio
async def test_the_image_buffer_is_wiped_after_the_check() -> None:
    core = FakeCore()
    core.photos[(PASTE, 6)] = StoredPhoto(IMAGE)
    client = core.client()
    fetched = await client.photo(PASTE, 6)
    assert not isinstance(fetched, PhotoOutcome)
    kept = fetched.data
    fetched.wipe()
    assert kept == bytes(len(IMAGE))


def _client(handler: httpx.MockTransport) -> CoreClient:
    return CoreClient(ENDPOINT, Signer("scanner-1", TEST_KEY), transport=handler)


@pytest.mark.asyncio
async def test_photo_responses_are_checked_strictly() -> None:
    def svg(_: httpx.Request) -> httpx.Response:
        return httpx.Response(200, content=b"<svg/>", headers={"content-type": "image/svg+xml"})

    def huge(_: httpx.Request) -> httpx.Response:
        return httpx.Response(
            200, content=b"\x00" * (4 * 1024 * 1024 + 1), headers={"content-type": "image/jpeg"}
        )

    def broken(_: httpx.Request) -> httpx.Response:
        return httpx.Response(500, json={"error": {"code": "internal", "message": "x"}})

    def stateless(_: httpx.Request) -> httpx.Response:
        return httpx.Response(200, json={"state": "maybe"})

    for handler, code in (
        (svg, "unexpected_content_type"),
        (huge, "response_too_large"),
        (broken, "internal"),
    ):
        with pytest.raises(CoreError) as caught:
            await _client(httpx.MockTransport(handler)).photo(PASTE, 0)
        assert caught.value.code == code
    with pytest.raises(CoreError) as caught:
        await _client(httpx.MockTransport(stateless)).photo_verdict(
            PASTE, 0, PhotoResult.CLEAR, None
        )
    assert caught.value.code == "invalid_body"
    client = _client(httpx.MockTransport(stateless))
    for paste, position in (("short", 0), (PASTE, -1), (PASTE, 32), (PASTE, True)):
        with pytest.raises(ValueError, match=r"."):
            await client.photo(paste, position)
    for result, reference in (
        (PhotoResult.MATCH, None),
        (PhotoResult.CLEAR, "ref"),
        (PhotoResult.MATCH, "bad ref"),
    ):
        with pytest.raises(ValueError, match=r"."):
            await client.photo_verdict(PASTE, 0, result, reference)


@pytest_asyncio.fixture
async def scanner_parts(pool: DetectorPool) -> AsyncIterator[tuple[FakeCore, CrewScanner, Memory]]:
    core = FakeCore()
    memory = Memory()
    telemetry, _ = _telemetry()
    scanner = CrewScanner(core.client(), memory.store(), pool, telemetry)
    yield core, scanner, memory


class Memory:
    def __init__(self) -> None:
        self.keys: dict[str, bytes] = {}

    def store(self) -> ScanStore:
        memory = self

        class Client:
            def register_script(self, _: str) -> object:
                return None

            async def exists(self, key: str) -> int:
                return int(key in memory.keys)

            async def set(self, key: str, value: bytes, ex: int) -> bool:
                del ex
                memory.keys[key] = value
                return True

        return ScanStore(Client(), RULESET)  # type: ignore[arg-type]


@pytest.mark.asyncio
async def test_crew_texts_are_judged(
    scanner_parts: tuple[FakeCore, CrewScanner, Memory],
) -> None:
    core, scanner, memory = scanner_parts
    core.crews[CREW] = StoredCrew("Ink Collective", "short fiction and ascii art.", 3)
    assert await scanner.scan(CrewEvent("1-0", CREW, 3)) is CrewHandled.CLEAN
    assert await scanner.scan(CrewEvent("1-1", CREW, 3)) is CrewHandled.DUPLICATE
    assert core.crew_verdicts == [
        {"crew_id": CREW, "version": 3, "ruleset": RULESET, "outcome": "clean", "findings": []}
    ]
    leaky = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5d"
    core.crews[leaky] = StoredCrew(
        "Deploy Crew", joined("token: ", "gl", "pat-", "x7Rk2mQ9vLp3Ws8Tz1Nb"), 1
    )
    assert await scanner.scan(CrewEvent("1-2", leaky, 1)) is CrewHandled.FLAGGED
    flagged = core.crew_verdicts[-1]
    findings = flagged["findings"]
    assert isinstance(findings, list)
    assert flagged["outcome"] == "flagged"
    assert {finding["detector"] for finding in findings} == {"secret.gitlab_token"}
    assert len(memory.keys) == 2


@pytest.mark.asyncio
async def test_gone_and_stale_crews(scanner_parts: tuple[FakeCore, CrewScanner, Memory]) -> None:
    core, scanner, memory = scanner_parts
    assert await scanner.scan(CrewEvent("1-0", CREW, 1)) is CrewHandled.GONE
    core.crews[CREW] = StoredCrew("Ink Collective", "", 2, deleted=True)
    assert await scanner.scan(CrewEvent("1-0", CREW, 2)) is CrewHandled.GONE
    core.crews[CREW] = StoredCrew("Ink Collective", "", 2)
    original = core._crew

    def bump(request: httpx.Request, crew_id: str, verdict: str | None) -> httpx.Response:
        if verdict is not None:
            core.crews[crew_id].version = 3
        return original(request, crew_id, verdict)

    core._crew = bump  # type: ignore[method-assign]
    assert await scanner.scan(CrewEvent("1-0", CREW, 2)) is CrewHandled.STALE
    assert memory.keys == {}
    assert scanner.locks._locks == {}


def test_crew_bodies_are_checked() -> None:
    good = {"crew_id": CREW, "version": 1, "name": "Ink", "description": ""}
    assert parse_crew_text(good, CREW).name == "Ink"
    for body in (
        None,
        {**good, "extra": 1},
        {**good, "crew_id": "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c"},
        {**good, "version": 0},
        {**good, "version": True},
        {**good, "name": "ab"},
        {**good, "name": "x" * 41},
        {**good, "name": "two\nlines"},
        {**good, "description": "d" * 501},
        {**good, "name": "\ud800bad"},
    ):
        with pytest.raises(CoreError):
            parse_crew_text(body, CREW)


def test_crew_verdicts_are_consistent() -> None:
    CrewVerdict(CREW, 1, RULESET, Judgement.CLEAN, ())
    for outcome, findings, crew, version in (
        (Judgement.FLAGGED, (), CREW, 1),
        (Judgement.CLEAN, (), "not-a-uuid", 1),
        (Judgement.CLEAN, (), CREW, 0),
    ):
        with pytest.raises(ValueError, match=r"."):
            CrewVerdict(crew, version, RULESET, outcome, findings)


@pytest.mark.asyncio
async def test_crew_routes_map_statuses() -> None:
    def answer(status: int) -> httpx.MockTransport:
        def handler(_: httpx.Request) -> httpx.Response:
            return httpx.Response(status, json={"error": {"code": "x_y", "message": "m"}})

        return httpx.MockTransport(handler)

    assert await _client(answer(410)).crew(CREW) is CrewOutcome.GONE
    verdict = CrewVerdict(CREW, 1, RULESET, Judgement.CLEAN, ())
    assert await _client(answer(409)).crew_verdict(verdict) is VerdictOutcome.STALE
    assert await _client(answer(404)).crew_verdict(verdict) is VerdictOutcome.GONE
    with pytest.raises(CoreError) as caught:
        await _client(answer(503)).crew(CREW)
    assert caught.value.code == "x_y"
    with pytest.raises(ValueError, match="crew"):
        await _client(answer(200)).crew("crew")
    sent: list[bytes] = []

    def capture(request: httpx.Request) -> httpx.Response:
        sent.append(request.content)
        return httpx.Response(200, json={"stored": True})

    assert await _client(httpx.MockTransport(capture)).crew_verdict(verdict) is (
        VerdictOutcome.STORED
    )
    assert json.loads(sent[0]) == {
        "version": 1,
        "ruleset": RULESET,
        "outcome": "clean",
        "findings": [],
    }

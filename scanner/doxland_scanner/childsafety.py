import asyncio
import secrets
import struct
import time
from collections.abc import Awaitable, Callable
from dataclasses import dataclass
from enum import IntEnum, StrEnum

from doxland_scanner.config import AdapterAddress
from doxland_scanner.core import REFERENCE
from doxland_scanner.metrics import ScannerMetrics

REQUEST_MAGIC = b"DXCS"
RESPONSE_MAGIC = b"DXCR"
VERSION = 1
REQUEST_HEAD = 9
RESPONSE_HEAD = 7
MAX_IMAGE = 4 * 1024 * 1024
MAX_REFERENCE = 64
ATTEMPT_DEADLINE = 10.0
ATTEMPTS = 3
BACKOFF_BASE = 0.5
BACKOFF_CAP = 4.0
COOLDOWN = 30.0
CONCURRENCY = 2


class MatchVerdict(IntEnum):
    CLEAR = 0
    HIT = 1
    UNAVAILABLE = 2


class Attempt(StrEnum):
    CLEAR = "clear"
    HIT = "hit"
    UNAVAILABLE = "unavailable"
    TIMEOUT = "timeout"
    CONNECT = "connect"
    PROTOCOL = "protocol"
    SKIPPED = "skipped"
    UNCONFIGURED = "unconfigured"


@dataclass(frozen=True, slots=True)
class Answer:
    verdict: MatchVerdict
    reference: str | None = None


UNAVAILABLE = Answer(MatchVerdict.UNAVAILABLE)


class FrameError(ValueError):
    pass


def request_head(length: int) -> bytes:
    if not 0 < length <= MAX_IMAGE:
        raise FrameError(length)
    return REQUEST_MAGIC + bytes([VERSION]) + struct.pack(">I", length)


def parse_request_head(head: bytes) -> int:
    if len(head) != REQUEST_HEAD or head[:4] != REQUEST_MAGIC or head[4] != VERSION:
        raise FrameError("head")
    (length,) = struct.unpack(">I", head[5:])
    if not 0 < length <= MAX_IMAGE:
        raise FrameError("length")
    return int(length)


def encode_answer(answer: Answer) -> bytes:
    reference = (answer.reference or "").encode("ascii")
    if (answer.verdict is MatchVerdict.HIT) != bool(reference) or (
        reference and REFERENCE.fullmatch(reference.decode("ascii")) is None
    ):
        raise FrameError("reference")
    return RESPONSE_MAGIC + bytes([VERSION, answer.verdict, len(reference)]) + reference


def parse_answer_head(head: bytes) -> tuple[MatchVerdict, int]:
    if len(head) != RESPONSE_HEAD or head[:4] != RESPONSE_MAGIC or head[4] != VERSION:
        raise FrameError("head")
    if head[5] not in tuple(MatchVerdict) or head[6] > MAX_REFERENCE:
        raise FrameError("verdict")
    verdict = MatchVerdict(head[5])
    if (verdict is MatchVerdict.HIT) != (head[6] > 0):
        raise FrameError("reference")
    return verdict, head[6]


def parse_reference(raw: bytes) -> str:
    try:
        text = raw.decode("ascii")
    except UnicodeDecodeError as exc:
        raise FrameError("reference") from exc
    if REFERENCE.fullmatch(text) is None:
        raise FrameError("reference")
    return text


def backoff(attempt: int) -> float:
    ceiling = min(BACKOFF_CAP, BACKOFF_BASE * float(1 << min(attempt, 16)))
    return ceiling / 2 + ceiling / 2 * secrets.randbelow(1001) / 1000


type Sleep = Callable[[float], Awaitable[None]]
type Clock = Callable[[], float]


@dataclass(frozen=True, slots=True)
class Policy:
    deadline: float = ATTEMPT_DEADLINE
    attempts: int = ATTEMPTS
    cooldown: float = COOLDOWN
    sleep: Sleep = asyncio.sleep
    clock: Clock = time.monotonic

    def __post_init__(self) -> None:
        if self.deadline <= 0 or self.attempts < 1 or self.cooldown < 0:
            raise ValueError(self.attempts)


class ChildSafety:
    def __init__(
        self, address: AdapterAddress | None, metrics: ScannerMetrics, policy: Policy | None = None
    ) -> None:
        self._address = address
        self._metrics = metrics
        self._policy = policy or Policy()
        self._slots = asyncio.Semaphore(CONCURRENCY)
        self._down_until = 0.0

    @property
    def configured(self) -> bool:
        return self._address is not None

    async def check(self, image: bytes | bytearray) -> Answer:
        if not 0 < len(image) <= MAX_IMAGE:
            raise ValueError(len(image))
        if self._address is None:
            self._metrics.child_safety_attempts.inc(Attempt.UNCONFIGURED.value)
            self._metrics.child_safety_up.set(0.0)
            return UNAVAILABLE
        async with self._slots:
            if self._policy.clock() < self._down_until:
                self._metrics.child_safety_attempts.inc(Attempt.SKIPPED.value)
                return UNAVAILABLE
            for attempt in range(self._policy.attempts):
                answer = await self._attempt(self._address, image)
                if answer.verdict is not MatchVerdict.UNAVAILABLE:
                    self._metrics.child_safety_up.set(1.0)
                    self._down_until = 0.0
                    return answer
                if attempt + 1 < self._policy.attempts:
                    await self._policy.sleep(backoff(attempt))
            self._metrics.child_safety_up.set(0.0)
            self._down_until = self._policy.clock() + self._policy.cooldown
            return UNAVAILABLE

    async def _attempt(self, address: AdapterAddress, image: bytes | bytearray) -> Answer:
        started = self._policy.clock()
        try:
            async with asyncio.timeout(self._policy.deadline):
                answer = await self._exchange(address, image)
        except TimeoutError:
            return self._failed(Attempt.TIMEOUT, started)
        except FrameError, asyncio.IncompleteReadError:
            return self._failed(Attempt.PROTOCOL, started)
        except OSError:
            return self._failed(Attempt.CONNECT, started)
        outcome = {
            MatchVerdict.CLEAR: Attempt.CLEAR,
            MatchVerdict.HIT: Attempt.HIT,
            MatchVerdict.UNAVAILABLE: Attempt.UNAVAILABLE,
        }[answer.verdict]
        self._metrics.child_safety_attempts.inc(outcome.value)
        self._metrics.child_safety_seconds.observe(max(0.0, self._policy.clock() - started))
        return answer

    def _failed(self, outcome: Attempt, started: float) -> Answer:
        self._metrics.child_safety_attempts.inc(outcome.value)
        self._metrics.child_safety_seconds.observe(max(0.0, self._policy.clock() - started))
        return UNAVAILABLE

    async def _exchange(self, address: AdapterAddress, image: bytes | bytearray) -> Answer:
        if address.path is not None:
            reader, writer = await asyncio.open_unix_connection(address.path)
        else:
            reader, writer = await asyncio.open_connection(address.host, address.port)
        try:
            writer.write(request_head(len(image)))
            writer.write(image)
            await writer.drain()
            verdict, length = parse_answer_head(await reader.readexactly(RESPONSE_HEAD))
            reference = parse_reference(await reader.readexactly(length)) if length else None
            if await reader.read(1):
                raise FrameError("trailing")
        finally:
            writer.close()
        return Answer(verdict, reference)

import asyncio
import json
import multiprocessing
from dataclasses import dataclass
from enum import StrEnum
from multiprocessing.connection import Connection
from multiprocessing.context import ForkServerContext
from multiprocessing.process import BaseProcess

from doxland_scanner import worker
from doxland_scanner.detectors import FAMILIES, TITLE
from doxland_scanner.detectors.title import MAX_TITLE_CHARS
from doxland_scanner.findings import Finding, InvalidFindingError, finding_from_json
from doxland_scanner.text import KINDS, MAX_CONTENT_BYTES

MAX_RESPONSE = 1 << 20
NFC_EXPANSION = 3
DEFAULT_BUDGET = 5.0
DEFAULT_SIZE = 4
JOIN_TIMEOUT = 2.0


class Outcome(StrEnum):
    OK = "ok"
    TIMEOUT = "timeout"
    ERROR = "error"


@dataclass(frozen=True, slots=True)
class FamilyResult:
    family: str
    outcome: Outcome
    findings: tuple[Finding, ...]


@dataclass(frozen=True, slots=True)
class ScanOutput:
    results: tuple[FamilyResult, ...]
    normalized_length: int | None

    @property
    def findings(self) -> tuple[Finding, ...]:
        return tuple(finding for result in self.results for finding in result.findings)


class _WorkerTimeoutError(Exception):
    pass


class _WorkerBrokenError(Exception):
    pass


def _reject_constant(name: str) -> object:
    raise ValueError(name)


def _decode(raw: bytes) -> dict[str, object]:
    try:
        parsed = json.loads(raw.decode("ascii"), parse_constant=_reject_constant)
    except (UnicodeDecodeError, ValueError, RecursionError) as exc:
        raise _WorkerBrokenError from exc
    if not isinstance(parsed, dict):
        raise _WorkerBrokenError
    return parsed


def _findings(response: dict[str, object]) -> tuple[Finding, ...]:
    raw = response.get("findings")
    if not isinstance(raw, list):
        raise _WorkerBrokenError
    return tuple(finding_from_json(item) for item in raw)


class _Slot:
    def __init__(self, context: ForkServerContext) -> None:
        self._context = context
        self._process: BaseProcess | None = None
        self._conn: Connection | None = None
        self._loaded = False

    def _ensure(self) -> Connection:
        if self._conn is not None and self._process is not None and self._process.is_alive():
            return self._conn
        self.stop()
        parent, child = self._context.Pipe(duplex=True)
        process = self._context.Process(target=worker.serve, args=(child,), daemon=True)
        process.start()
        child.close()
        self._process, self._conn = process, parent
        return parent

    def stop(self, kill: bool = False) -> None:
        conn, process = self._conn, self._process
        self._process, self._conn, self._loaded = None, None, False
        if conn is not None:
            conn.close()
        if process is None:
            return
        if kill and process.is_alive():
            process.kill()
        process.join(JOIN_TIMEOUT)
        if process.is_alive():
            process.kill()
            process.join(JOIN_TIMEOUT)
        if not process.is_alive():
            process.close()

    def _kill(self) -> None:
        self.stop(kill=True)

    def _exchange(self, request: bytes, budget: float) -> dict[str, object]:
        conn = self._ensure()
        try:
            conn.send_bytes(request)
            if not conn.poll(budget):
                raise _WorkerTimeoutError
            response = _decode(conn.recv_bytes(MAX_RESPONSE))
        except (EOFError, OSError) as exc:
            raise _WorkerBrokenError from exc
        if "error" in response:
            raise _WorkerBrokenError
        return response

    def _load(self, content: bytes, budget: float) -> None:
        if not self._loaded:
            self._exchange(worker.LOAD + content, budget)
            self._loaded = True

    def _run(self, content: bytes, family: str, budget: float) -> FamilyResult:
        try:
            self._load(content, budget)
            findings = _findings(self._exchange(worker.RUN + family.encode("ascii"), budget))
        except _WorkerTimeoutError:
            self._kill()
            return FamilyResult(family, Outcome.TIMEOUT, ())
        except _WorkerBrokenError, InvalidFindingError:
            self._kill()
            return FamilyResult(family, Outcome.ERROR, ())
        return FamilyResult(family, Outcome.OK, findings)

    def _fingerprint(self, content: bytes, budget: float) -> int | None:
        try:
            self._load(content, budget)
            response = self._exchange(worker.FINGERPRINT, budget)
        except _WorkerTimeoutError, _WorkerBrokenError:
            self._kill()
            return None
        length = response.get("length")
        if (
            set(response) != {"length"}
            or isinstance(length, bool)
            or not isinstance(length, int)
            or not 0 <= length <= NFC_EXPANSION * len(content)
        ):
            self._kill()
            return None
        return length

    def scan(self, content: bytes, families: tuple[str, ...], budget: float) -> ScanOutput:
        self._loaded = False
        results = tuple(self._run(content, family, budget) for family in families)
        return ScanOutput(results, self._fingerprint(content, budget))

    def scan_title(self, request: bytes, budget: float) -> FamilyResult:
        self._loaded = False
        return self._run(request, TITLE, budget)

    def warm(self) -> None:
        self._ensure()


class DetectorPool:
    def __init__(
        self,
        size: int = DEFAULT_SIZE,
        budget: float = DEFAULT_BUDGET,
        families: tuple[str, ...] = tuple(FAMILIES),
    ) -> None:
        if size < 1 or budget <= 0 or not families or not set(families) <= set(FAMILIES):
            raise ValueError(size)
        context = multiprocessing.get_context("forkserver")
        context.set_forkserver_preload(["doxland_scanner.worker"])
        self._size = size
        self._budget = budget
        self._families = families
        self._slots = [_Slot(context) for _ in range(size)]
        self._free: asyncio.Queue[_Slot] = asyncio.Queue()
        for slot in self._slots:
            self._free.put_nowait(slot)

    @property
    def families(self) -> tuple[str, ...]:
        return self._families

    async def start(self) -> None:
        await asyncio.gather(*(asyncio.to_thread(slot.warm) for slot in self._slots))

    async def scan(self, content: str, kind: str | None = None) -> ScanOutput:
        data = content.encode("utf-8")
        if len(data) > MAX_CONTENT_BYTES:
            raise ValueError(len(data))
        if kind is not None and kind not in KINDS:
            raise ValueError(kind)
        request = worker.kind_code(kind) + data
        slot = await self._free.get()
        task = asyncio.ensure_future(
            asyncio.to_thread(slot.scan, request, self._families, self._budget)
        )
        task.add_done_callback(lambda _: self._free.put_nowait(slot))
        return await asyncio.shield(task)

    async def scan_title(self, title: str) -> FamilyResult:
        if len(title) > MAX_TITLE_CHARS or "\n" in title:
            raise ValueError(len(title))
        if not title:
            return FamilyResult(TITLE, Outcome.OK, ())
        request = worker.kind_code(None) + title.encode("utf-8")
        slot = await self._free.get()
        task = asyncio.ensure_future(asyncio.to_thread(slot.scan_title, request, self._budget))
        task.add_done_callback(lambda _: self._free.put_nowait(slot))
        return await asyncio.shield(task)

    async def close(self, grace: float = 30.0) -> None:
        idle: list[_Slot] = []
        try:
            async with asyncio.timeout(grace):
                while len(idle) < self._size:
                    idle.append(await self._free.get())
        except TimeoutError:
            idle = self._slots
        await asyncio.gather(*(asyncio.to_thread(slot.stop) for slot in idle))

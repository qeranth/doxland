import asyncio
import logging
import os
import re
import socket
from collections.abc import Sequence
from dataclasses import dataclass

import valkey.asyncio as valkey
from valkey.exceptions import ResponseError, ValkeyError

from doxland_scanner import tracing
from doxland_scanner.core import CoreError
from doxland_scanner.crews import CrewScanner
from doxland_scanner.events import (
    GROUP,
    STREAM,
    AnyEvent,
    CrewEvent,
    InvalidEventError,
    PhotoEvent,
    decode_entry_id,
    parse_entry,
)
from doxland_scanner.logs import Telemetry
from doxland_scanner.photos import PhotoChecker, ProviderUnavailableError
from doxland_scanner.processor import Processor

BLOCK_MS = 5000
BATCH = 16
WORKERS = 4
CLAIM_INTERVAL = 60.0
CLAIM_IDLE_MS = 120_000
CLAIM_PAGES = 64
MAX_DELIVERIES = 5
PENDING_INTERVAL = 15.0
DRAIN_TIMEOUT = 25.0
RETRY_DELAY = 2.0
_CONSUMER_CHARS = re.compile(r"[^A-Za-z0-9._-]", re.ASCII)

type Failure = (
    CoreError | ProviderUnavailableError | ValkeyError | OSError | TimeoutError | ValueError
)
FAILURES = (CoreError, ProviderUnavailableError, ValkeyError, OSError, TimeoutError, ValueError)


class ConsumerFailedError(Exception):
    def __init__(self, loop: str) -> None:
        super().__init__(loop)
        self.loop = loop


def consumer_name() -> str:
    host = _CONSUMER_CHARS.sub("_", socket.gethostname())[:64] or "host"
    return f"{host}-{os.getpid()}"


def _text(value: object) -> str:
    return value.decode("ascii", "replace") if isinstance(value, bytes) else str(value)


def _entry_order(entry_id: str) -> tuple[int, int]:
    millis, _, sequence = entry_id.partition("-")
    return (int(millis), int(sequence)) if millis.isdigit() and sequence.isdigit() else (0, 0)


def _stage(exc: BaseException) -> str:
    if isinstance(exc, CoreError | ProviderUnavailableError):
        return exc.stage
    if isinstance(exc, ValkeyError):
        return "valkey"
    if isinstance(exc, ValueError):
        return "content"
    return "transport"


@dataclass(frozen=True, slots=True)
class Handlers:
    pastes: Processor
    photos: PhotoChecker
    crews: CrewScanner


@dataclass(frozen=True, slots=True)
class Timing:
    block_ms: int = BLOCK_MS
    claim_interval: float = CLAIM_INTERVAL
    claim_idle_ms: int = CLAIM_IDLE_MS
    pending_interval: float = PENDING_INTERVAL
    drain_timeout: float = DRAIN_TIMEOUT


class StreamConsumer:
    def __init__(
        self,
        client: valkey.Valkey,
        handlers: Handlers,
        telemetry: Telemetry,
        name: str,
        timing: Timing | None = None,
    ) -> None:
        self._client = client
        self._handlers = handlers
        self._metrics = telemetry.metrics
        self._telemetry = telemetry
        self.name = name
        self._timing = timing or Timing()
        self._slots = asyncio.Semaphore(WORKERS)
        self._inflight: set[asyncio.Task[None]] = set()
        self._active: set[str] = set()
        self._capacity = asyncio.Event()
        self._capacity.set()

    async def ensure_group(self) -> None:
        try:
            await self._client.xgroup_create(STREAM, GROUP, id="0", mkstream=True)
        except ResponseError as exc:
            if not str(exc).startswith("BUSYGROUP"):
                raise

    async def run(self, stop: asyncio.Event) -> None:
        loops: dict[asyncio.Task[None], str] = {
            asyncio.create_task(self._read_loop(stop)): "read",
            asyncio.create_task(self._claim_loop(stop)): "claim",
            asyncio.create_task(self._pending_loop(stop)): "pending",
        }
        stopped: asyncio.Task[object] = asyncio.create_task(stop.wait())
        try:
            tasks: set[asyncio.Task[object]] = {stopped, *loops}
            done, _ = await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
        finally:
            for task in (stopped, *loops):
                task.cancel()
            await asyncio.gather(stopped, *loops, return_exceptions=True)
            await self._drain()
        failed = sorted(
            name
            for task, name in loops.items()
            if task in done and (task.exception() is not None or not stop.is_set())
        )
        if failed:
            self._telemetry.log(logging.ERROR, "consumer loop failed", stage=failed[0])
            raise ConsumerFailedError(failed[0])

    async def _drain(self) -> None:
        if not self._inflight:
            return
        _, still = await asyncio.wait(set(self._inflight), timeout=self._timing.drain_timeout)
        for task in still:
            task.cancel()
        await asyncio.gather(*still, return_exceptions=True)

    def _free(self) -> int:
        return BATCH - len(self._inflight)

    async def _wait_capacity(self) -> int:
        while self._free() <= 0:
            self._capacity.clear()
            await self._capacity.wait()
        return self._free()

    def _spawn(self, entry_id: str, fields: object, deliveries: int) -> bool:
        if entry_id in self._active:
            return False
        self._active.add(entry_id)
        task = asyncio.create_task(self._handle(entry_id, fields, deliveries))
        self._inflight.add(task)
        task.add_done_callback(lambda done: self._finished(entry_id, done))
        return True

    def _finished(self, entry_id: str, task: asyncio.Task[None]) -> None:
        self._inflight.discard(task)
        self._active.discard(entry_id)
        self._capacity.set()
        if not task.cancelled() and task.exception() is not None:
            self._metrics.errors.inc("internal")
            self._telemetry.log(
                logging.ERROR,
                "entry handler crashed",
                error=type(task.exception()).__name__,
            )

    async def _read_loop(self, stop: asyncio.Event) -> None:
        while not stop.is_set():
            count = await self._wait_capacity()
            try:
                response = await self._client.xreadgroup(
                    GROUP, self.name, {STREAM: ">"}, count=count, block=self._timing.block_ms
                )
            except ResponseError as exc:
                await self._recover(exc)
                continue
            except (ValkeyError, OSError) as exc:
                self._valkey_failure("read", exc)
                await asyncio.sleep(RETRY_DELAY)
                continue
            self._metrics.valkey_up.set(1.0)
            for _, entries in response or ():
                for entry_id, fields in entries:
                    self._spawn(_text(entry_id), fields, 1)

    async def _recover(self, exc: ResponseError) -> None:
        self._valkey_failure("read", exc)
        if not str(exc).startswith("NOGROUP"):
            self._metrics.stream_recoveries.inc("refused")
        else:
            try:
                await self.ensure_group()
            except (ValkeyError, OSError) as again:
                self._metrics.stream_recoveries.inc("failed")
                self._valkey_failure("group", again)
            else:
                self._metrics.stream_recoveries.inc("group_created")
                self._telemetry.log(logging.WARNING, "consumer group recreated", stage="group")
        await asyncio.sleep(RETRY_DELAY)

    def _valkey_failure(self, stage: str, exc: BaseException) -> None:
        self._metrics.errors.inc("valkey")
        self._metrics.valkey_up.set(0.0)
        self._telemetry.log(
            logging.WARNING,
            "valkey call failed",
            stage=stage,
            error=type(exc).__name__,
        )

    async def _claim_loop(self, stop: asyncio.Event) -> None:
        while not stop.is_set():
            try:
                await self.heartbeat()
                await self.claim_once()
            except (ValkeyError, OSError) as exc:
                self._valkey_failure("claim", exc)
            await asyncio.sleep(self._timing.claim_interval)

    async def heartbeat(self) -> None:
        active: list[str | bytes | int | memoryview[int]] = [*sorted(self._active)]
        if active:
            await self._client.xclaim(STREAM, GROUP, self.name, 0, active, justid=True)

    async def claim_once(self) -> int:
        claimed = 0
        start = "0-0"
        for _ in range(CLAIM_PAGES):
            count = await self._wait_capacity()
            reply = await self._client.xautoclaim(
                STREAM, GROUP, self.name, self._timing.claim_idle_ms, start_id=start, count=count
            )
            next_id, entries = _text(reply[0]), reply[1] or []
            live = [(entry_id, fields) for entry_id, fields in entries if entry_id is not None]
            deliveries = await self._deliveries([_text(entry_id) for entry_id, _ in live])
            for entry_id, fields in live:
                text = _text(entry_id)
                if self._spawn(text, fields, deliveries.get(text, MAX_DELIVERIES)):
                    claimed += 1
            if next_id == "0-0":
                break
            start = next_id
        return claimed

    async def _deliveries(self, entry_ids: Sequence[str]) -> dict[str, int]:
        wanted = set(entry_ids)
        if not wanted:
            return {}
        ordered = sorted(wanted, key=_entry_order)
        rows = await self._client.xpending_range(
            STREAM,
            GROUP,
            min=ordered[0],
            max=ordered[-1],
            count=len(wanted) + len(self._active) + BATCH,
            consumername=self.name,
        )
        counts: dict[str, int] = {}
        for row in rows or ():
            entry_id = _text(row["message_id"])
            if entry_id in wanted:
                counts[entry_id] = int(row["times_delivered"])
        return counts

    async def _pending_loop(self, stop: asyncio.Event) -> None:
        while not stop.is_set():
            try:
                summary = await self._client.xpending(STREAM, GROUP)
                self._metrics.pending.set(float(summary["pending"]))
            except (ValkeyError, OSError) as exc:
                self._valkey_failure("pending", exc)
            await asyncio.sleep(self._timing.pending_interval)

    async def _ack(self, entry_id: str) -> bool:
        try:
            acknowledged = int(await self._client.xack(STREAM, GROUP, entry_id))
        except (ValkeyError, OSError) as exc:
            self._metrics.stream_acks.inc("failed")
            self._valkey_failure("ack", exc)
            return False
        self._metrics.stream_acks.inc("ok" if acknowledged == 1 else "not_pending")
        return True

    async def _dead_letter(self, entry_id: str, deliveries: int, kind: str) -> None:
        if await self._ack(entry_id):
            self._metrics.dead_letters.inc()
            self._telemetry.log(
                logging.WARNING, "entry dead-lettered", kind=kind, deliveries=deliveries
            )

    async def _handle(self, raw_id: str, fields: object, deliveries: int) -> None:
        async with self._slots:
            try:
                entry_id = decode_entry_id(raw_id)
            except InvalidEventError:
                self._metrics.errors.inc("event")
                return
            if deliveries > MAX_DELIVERIES:
                await self._dead_letter(entry_id, deliveries, "unparsed")
                return
            try:
                event = parse_entry(entry_id, fields)
            except InvalidEventError:
                self._metrics.events.inc("invalid")
                self._metrics.errors.inc("event")
                self._telemetry.log(logging.WARNING, "invalid stream entry", kind="invalid")
                await self._ack(entry_id)
                return
            self._metrics.events.inc(event.event_type)
            self._metrics.trace_contexts.inc(event.trace_origin.value)
            span = self._telemetry.tracer.start(
                "scanner.entry", tracing.SpanKind.CONSUMER, event.trace
            )
            span.set("doxland.job", "scan")
            with tracing.activate(span):
                await self._run(entry_id, event, deliveries, span)

    async def _run(
        self, entry_id: str, event: AnyEvent, deliveries: int, span: tracing.Span
    ) -> None:
        code: str | None = "internal"
        try:
            if event.trace_origin is tracing.TraceOrigin.INVALID:
                self._telemetry.log(logging.DEBUG, "invalid trace context", origin="invalid")
            try:
                result = await self._dispatch(event, deliveries)
            except FAILURES as exc:
                code = _stage(exc)
                self._failed(event.event_type, deliveries, exc)
                if deliveries >= MAX_DELIVERIES:
                    await self._dead_letter(entry_id, deliveries, event.event_type)
                return
            self._telemetry.log(
                logging.INFO, "entry processed", kind=event.event_type, result=result
            )
            code = None if await self._ack(entry_id) else "ack_failed"
        finally:
            span.finish(code)

    async def _dispatch(self, event: AnyEvent, deliveries: int) -> str:
        if isinstance(event, PhotoEvent):
            final = deliveries >= MAX_DELIVERIES
            return (await self._handlers.photos.check(event, final)).value
        if isinstance(event, CrewEvent):
            return (await self._handlers.crews.scan(event)).value
        scanned = await self._handlers.pastes.process(event)
        self._metrics.scans.inc(scanned.result.value, scanned.kind or "none")
        return scanned.result.value

    def _failed(self, kind: str, deliveries: int, exc: Failure) -> None:
        stage = _stage(exc)
        self._metrics.errors.inc(stage)
        self._telemetry.log(
            logging.WARNING,
            "entry processing failed",
            kind=kind,
            deliveries=deliveries,
            stage=stage,
            code=exc.code if isinstance(exc, CoreError) else type(exc).__name__,
            request_id=exc.request_id if isinstance(exc, CoreError) else None,
        )

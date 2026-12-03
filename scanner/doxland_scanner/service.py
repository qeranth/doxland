import asyncio
import errno
import logging
import signal

import valkey.asyncio as valkey
from valkey.exceptions import ValkeyError

from doxland_scanner import RULESET
from doxland_scanner.childsafety import ChildSafety
from doxland_scanner.config import Config, ValkeySettings
from doxland_scanner.core import CoreClient
from doxland_scanner.crews import CrewScanner
from doxland_scanner.health import HealthServer
from doxland_scanner.logs import Telemetry, emit
from doxland_scanner.metrics import ScannerMetrics
from doxland_scanner.otlp import OtlpExporter
from doxland_scanner.photos import PhotoChecker
from doxland_scanner.pool import DetectorPool
from doxland_scanner.processor import Processor
from doxland_scanner.signing import Signer
from doxland_scanner.store import ScanStore
from doxland_scanner.stream import Handlers, StreamConsumer, consumer_name
from doxland_scanner.tracing import Tracer

STARTUP_RETRY = 2.0
PING_TIMEOUT = 2.0


class StartupError(Exception):
    def __init__(self, stage: str, code: str) -> None:
        super().__init__(stage, code)
        self.stage = stage
        self.code = code


def valkey_client(settings: ValkeySettings) -> valkey.Valkey:
    return valkey.Valkey(
        host=settings.host,
        port=settings.port,
        db=settings.db,
        username=settings.username,
        password=settings.password.reveal(),
        socket_timeout=10.0,
        socket_connect_timeout=2.0,
        health_check_interval=30,
        client_name="doxland-scanner",
        max_connections=32,
        decode_responses=False,
        protocol=2,
    )


class Service:
    def __init__(
        self,
        config: Config,
        logger: logging.Logger,
        client: valkey.Valkey,
        core: CoreClient,
        pool: DetectorPool,
    ) -> None:
        self.config = config
        self.logger = logger
        self.metrics = ScannerMetrics()
        endpoint = config.trace.otlp
        self.exporter = None if endpoint is None else OtlpExporter(endpoint, self.metrics)
        sink = None if self.exporter is None else self.exporter.submit
        self.telemetry = Telemetry(self.metrics, logger, Tracer(config.trace.sample_ratio, sink))
        self.client = client
        self.core = core
        self.pool = pool
        self.store = ScanStore(client, RULESET)
        self.processor = Processor(core, self.store, pool, self.telemetry)
        self.safety = ChildSafety(config.child_safety, self.metrics)
        handlers = Handlers(
            self.processor,
            PhotoChecker(core, self.safety, self.telemetry),
            CrewScanner(core, self.store, pool, self.telemetry),
        )
        self.consumer = StreamConsumer(client, handlers, self.telemetry, consumer_name())
        self.health = HealthServer(config.health, self.metrics, self.ready)

    @classmethod
    def build(cls, config: Config, logger: logging.Logger) -> Service:
        return cls(
            config,
            logger,
            valkey_client(config.valkey),
            CoreClient(config.core, Signer(config.key_id, config.key)),
            DetectorPool(),
        )

    async def ready(self) -> bool:
        try:
            async with asyncio.timeout(PING_TIMEOUT):
                if not await self.store.ping():
                    return False
        except ValkeyError, OSError, TimeoutError:
            return False
        return await self.core.ready()

    async def _join_group(self, stop: asyncio.Event) -> bool:
        while not stop.is_set():
            try:
                await self.consumer.ensure_group()
            except (ValkeyError, OSError) as exc:
                self.metrics.errors.inc("valkey")
                emit(
                    self.logger,
                    logging.WARNING,
                    "consumer group unavailable",
                    error=type(exc).__name__,
                )
                try:
                    async with asyncio.timeout(STARTUP_RETRY):
                        await stop.wait()
                except TimeoutError:
                    continue
            else:
                return True
        return False

    async def run(self, stop: asyncio.Event) -> None:
        try:
            await self.pool.start()
            try:
                await self.health.start()
            except OSError as exc:
                raise StartupError(
                    "health", errno.errorcode.get(exc.errno or 0, "OSError")
                ) from exc
            emit(
                self.logger,
                logging.INFO,
                "scanner started",
                consumer=self.consumer.name,
                listen=f"{self.config.health.host}:{self.health.port}",
                stage="child_safety" if self.safety.configured else "child_safety_off",
            )
            exporting = None if self.exporter is None else asyncio.create_task(self._export(stop))
            try:
                if await self._join_group(stop):
                    await self.consumer.run(stop)
            finally:
                if exporting is not None:
                    exporting.cancel()
                    await asyncio.gather(exporting, return_exceptions=True)
        finally:
            await self.health.close()
            await self.pool.close()
            await self.core.aclose()
            await self.client.aclose()
            if self.exporter is not None:
                await self.exporter.aclose()
            emit(self.logger, logging.INFO, "scanner stopped", consumer=self.consumer.name)

    async def _export(self, stop: asyncio.Event) -> None:
        if self.exporter is None:
            return
        while not stop.is_set():
            try:
                await self.exporter.run(stop)
            except (OSError, ValueError, RuntimeError) as exc:
                self.metrics.export_failures.inc("internal")
                emit(self.logger, logging.WARNING, "span export failed", error=type(exc).__name__)
                try:
                    async with asyncio.timeout(STARTUP_RETRY):
                        await stop.wait()
                except TimeoutError:
                    continue


async def serve(config: Config, logger: logging.Logger) -> int:
    stop = asyncio.Event()
    loop = asyncio.get_running_loop()
    for signum in (signal.SIGTERM, signal.SIGINT):
        loop.add_signal_handler(signum, stop.set)
    try:
        await Service.build(config, logger).run(stop)
    except StartupError as exc:
        emit(logger, logging.ERROR, "scanner failed to start", stage=exc.stage, code=exc.code)
        return 1
    return 0

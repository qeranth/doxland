import asyncio
import dataclasses
import io
import json
import os
import re
import signal
import socket
import subprocess
import sys
import time
from pathlib import Path

import pytest

from doxland_scanner.__main__ import main
from doxland_scanner.config import (
    Config,
    CoreEndpoint,
    ListenAddress,
    LogLevel,
    OtlpEndpoint,
    Secret,
    TraceSettings,
)
from doxland_scanner.events import STREAM
from doxland_scanner.logs import configure
from doxland_scanner.pool import DetectorPool
from doxland_scanner.service import Service, StartupError
from doxland_scanner.stream import consumer_name
from doxland_scanner.tracing import SpanKind
from tests.conftest import PrivateValkey
from tests.helpers import FakeCore, StoredPaste, joined


def test_main_refuses_to_start_without_configuration(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    for name in (
        "DOXLAND_SCANNER_VALKEY_URL",
        "DOXLAND_SCANNER_CORE_INTERNAL_URL",
        "DOXLAND_SCANNER_HEALTH_ADDR",
        "DOXLAND_SCANNER_LOG",
        "INTERNAL_HMAC_KEY_ID",
        "INTERNAL_HMAC_KEY",
    ):
        monkeypatch.delenv(name, raising=False)
    monkeypatch.setenv("INTERNAL_HMAC_KEY_ID", "scanner-1")
    assert main() == 2
    record = json.loads(capsys.readouterr().err.strip())
    assert record["msg"] == "invalid configuration"
    assert record["variable"] == "INTERNAL_HMAC_KEY"
    assert record["level"] == "error"


def test_consumer_name_is_host_and_pid() -> None:
    assert re.fullmatch(r"[A-Za-z0-9._-]{1,64}-[0-9]+", consumer_name())


async def _http(port: int, path: str) -> int:
    reader, writer = await asyncio.open_connection("127.0.0.1", port)
    writer.write(f"GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n".encode())
    await writer.drain()
    data = await asyncio.wait_for(reader.read(), 10)
    writer.close()
    return int(data.split(b" ", 2)[1])


@pytest.mark.asyncio
async def test_service_runs_and_stops_cleanly(clean_valkey: PrivateValkey) -> None:
    core = FakeCore()
    core.pastes["Svc000000001"] = StoredPaste(
        joined("hf", "_", "aB3dE5fG7hJ9kL1mN3pQ5rS7tU9vW1xY3z")
    )
    config = Config(
        valkey=clean_valkey.settings("scanner"),
        core=CoreEndpoint("127.0.0.1", 21091),
        health=ListenAddress("127.0.0.1", 0),
        log_level=LogLevel.DEBUG,
        key_id="scanner-1",
        key=Secret(bytes(32)),
    )
    stream = io.StringIO()
    service = Service(
        config,
        configure(LogLevel.DEBUG, stream),
        clean_valkey.client("scanner"),
        core.client(),
        DetectorPool(size=1),
    )
    stop = asyncio.Event()
    task = asyncio.create_task(service.run(stop))
    async with asyncio.timeout(20):
        while service.health._server is None:
            await asyncio.sleep(0.05)
    port = service.health.port
    assert await _http(port, "/healthz") == 200
    assert await _http(port, "/readyz") == 200
    with clean_valkey.sync("core") as producer:
        producer.xadd(
            STREAM,
            {
                "type": "paste.created",
                "v": "1",
                "paste_id": "Svc000000001",
                "data": json.dumps({"paste_id": "Svc000000001", "encrypted": False}),
            },
        )
    async with asyncio.timeout(20):
        while not core.created:
            await asyncio.sleep(0.05)
    stop.set()
    await asyncio.wait_for(task, 30)
    assert core.detectors("Svc000000001") == {"secret.huggingface_token"}
    with pytest.raises(OSError, match=str(port)):
        await asyncio.open_connection("127.0.0.1", port)
    messages = [json.loads(line)["msg"] for line in stream.getvalue().splitlines()]
    assert messages[0] == "scanner started"
    assert messages[-1] == "scanner stopped"
    assert "aB3dE5fG7hJ9" not in stream.getvalue()


@pytest.mark.asyncio
async def test_service_reports_a_busy_health_port(clean_valkey: PrivateValkey) -> None:
    blocker = await asyncio.start_server(lambda _r, w: w.close(), "127.0.0.1", 0)
    port = blocker.sockets[0].getsockname()[1]
    config = Config(
        valkey=clean_valkey.settings("scanner"),
        core=CoreEndpoint("127.0.0.1", 21091),
        health=ListenAddress("127.0.0.1", port),
        log_level=LogLevel.DEBUG,
        key_id="scanner-1",
        key=Secret(bytes(32)),
    )
    stream = io.StringIO()
    service = Service(
        config,
        configure(LogLevel.DEBUG, stream),
        clean_valkey.client("scanner"),
        FakeCore().client(),
        DetectorPool(size=1),
    )
    try:
        with pytest.raises(StartupError) as caught:
            await service.run(asyncio.Event())
    finally:
        blocker.close()
        await blocker.wait_closed()
    assert (caught.value.stage, caught.value.code) == ("health", "EADDRINUSE")
    assert json.loads(stream.getvalue().splitlines()[-1])["msg"] == "scanner stopped"


def _descendants(root: int) -> set[int]:
    parents: dict[int, int] = {}
    for stat in Path("/proc").glob("[0-9]*/stat"):
        try:
            text = stat.read_text()
        except OSError:
            continue
        parents[int(stat.parent.name)] = int(text.rsplit(")", 1)[1].split()[1])
    found: set[int] = set()
    frontier = {root}
    while frontier:
        children = {pid for pid, parent in parents.items() if parent in frontier} - found
        found |= children
        frontier = children
    return found


def test_process_scrubs_secrets_from_workers_and_stops_on_sigterm(
    clean_valkey: PrivateValkey, tmp_path: Path
) -> None:
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin"),
        "DOXLAND_SCANNER_VALKEY_URL": clean_valkey.url("scanner"),
        "DOXLAND_SCANNER_CORE_INTERNAL_URL": "http://127.0.0.1:9",
        "DOXLAND_SCANNER_HEALTH_ADDR": f"127.0.0.1:{port}",
        "DOXLAND_SCANNER_LOG": "info",
        "INTERNAL_HMAC_KEY_ID": "scanner-1",
        "INTERNAL_HMAC_KEY": "ab" * 32,
    }
    log = tmp_path / "scanner.log"
    with log.open("wb") as sink:
        process = subprocess.Popen(
            [sys.executable, "-I", "-m", "doxland_scanner"], env=env, stdout=sink, stderr=sink
        )
        try:
            deadline = time.monotonic() + 30
            while True:
                try:
                    with socket.create_connection(("127.0.0.1", port), timeout=1):
                        break
                except OSError:
                    assert time.monotonic() < deadline
                    time.sleep(0.1)
            workers = _descendants(process.pid)
            assert len(workers) >= 3
            for pid in workers:
                environ = Path(f"/proc/{pid}/environ").read_bytes()
                assert b"INTERNAL_HMAC_KEY=" not in environ
                assert b"DOXLAND_SCANNER_VALKEY_URL=" not in environ
                assert clean_valkey.passwords["scanner"].encode() not in environ
            process.send_signal(signal.SIGTERM)
            assert process.wait(30) == 0
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(10)
    lines = [json.loads(line) for line in log.read_text().splitlines()]
    assert [line["msg"] for line in lines] == ["scanner started", "scanner stopped"]
    assert "ab" * 32 not in log.read_text()


@pytest.mark.asyncio
async def test_service_wires_spans_into_the_exporter(clean_valkey: PrivateValkey) -> None:
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        closed_port = probe.getsockname()[1]
    config = Config(
        valkey=clean_valkey.settings("scanner"),
        core=CoreEndpoint("127.0.0.1", 21091),
        health=ListenAddress("127.0.0.1", 0),
        log_level=LogLevel.DEBUG,
        key_id="scanner-1",
        key=Secret(bytes(32)),
        trace=TraceSettings(1.0, OtlpEndpoint("http", "127.0.0.1", closed_port, "")),
    )
    service = Service(
        config,
        configure(LogLevel.DEBUG, io.StringIO()),
        clean_valkey.client("scanner"),
        FakeCore().client(),
        DetectorPool(size=1),
    )
    assert service.exporter is not None
    span = service.telemetry.tracer.start("scanner.entry", SpanKind.CONSUMER)
    assert span.context.sampled
    span.finish()
    await service.exporter.aclose()
    await service.client.aclose()
    await service.core.aclose()
    assert service.metrics.export_failures.value("transport") == 1
    assert service.metrics.spans_dropped.value() == 1
    plain = Service(
        dataclasses.replace(config, trace=TraceSettings()),
        configure(LogLevel.DEBUG, io.StringIO()),
        clean_valkey.client("scanner"),
        FakeCore().client(),
        DetectorPool(size=1),
    )
    assert plain.exporter is None
    await plain.client.aclose()
    await plain.core.aclose()

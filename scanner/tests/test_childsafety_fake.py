import asyncio
import hashlib
import json
from collections.abc import Callable
from pathlib import Path

import pytest

from doxland_scanner.childsafety import Answer, MatchVerdict
from doxland_scanner.childsafety_fake import (
    MAX_HASH_FILE,
    MAX_HASHES,
    ControlServer,
    FakeState,
    HashFileError,
    Mode,
    load,
    parse_hashes,
    run,
)
from doxland_scanner.config import ConfigError

TOKEN = "t" * 40
IMAGE = b"\x89PNGsynthetic pattern"
DIGEST = hashlib.sha256(IMAGE).hexdigest()


def _env(**changes: str) -> dict[str, str]:
    env = {
        "DOXLAND_ENV": "qa",
        "DOXLAND_FAKES_CONTROL_TOKEN": TOKEN,
        "DOXLAND_CHILD_SAFETY_FAKE_LISTEN": "127.0.0.1:21122",
        "DOXLAND_CHILD_SAFETY_FAKE_CONTROL": "127.0.0.1:21123",
    }
    env.update(changes)
    return env


def test_hash_lists_are_bounded_and_strict() -> None:
    assert parse_hashes(f"# test hashes\n\n{DIGEST}\n{DIGEST}\n".encode()) == {
        bytes.fromhex(DIGEST)
    }
    for data in (
        b"not-a-hash\n",
        DIGEST.upper().encode(),
        "é".encode(),
        b"0" * (MAX_HASH_FILE + 1),
        "\n".join(f"{n:064x}" for n in range(MAX_HASHES + 1)).encode(),
    ):
        with pytest.raises(HashFileError):
            parse_hashes(data)


def test_state_reloads_the_hash_file_when_it_changes(tmp_path: Path) -> None:
    path = tmp_path / "hashes.txt"
    state = FakeState(hashes_path=path)
    assert state.decide(IMAGE) == Answer(MatchVerdict.CLEAR)
    path.write_text(DIGEST + "\n", encoding="ascii")
    assert state.decide(IMAGE) == Answer(MatchVerdict.HIT, "qa-fake")
    path.write_text("broken\n", encoding="ascii")
    assert state.decide(IMAGE).verdict is MatchVerdict.UNAVAILABLE
    assert state.checks == 3
    assert state.hits == 1


def test_control_routes_need_the_token() -> None:
    control = ControlServer(FakeState(), TOKEN)
    good = {"authorization": f"Bearer {TOKEN}"}
    assert control.route("GET", "/state", {}, b"")[0] == 404
    assert control.route("GET", "/state", {"authorization": "Bearer " + "x" * 40}, b"")[0] == 404
    assert control.route("POST", "/mode/unavailable", good, b"") == (
        200,
        {"mode": "unavailable", "checks": 0, "hits": 0, "hit_next": 0, "hashes": 0},
    )
    assert control.state.mode is Mode.UNAVAILABLE
    assert control.route("POST", "/mode/broken", good, b"")[0] == 404
    assert control.route("POST", "/hit-next", good, b"")[1]["hit_next"] == 1
    assert control.route("POST", "/hashes", good, DIGEST.encode())[1]["hashes"] == 1
    assert control.route("POST", "/hashes", good, b"zz")[0] == 400
    assert control.route("POST", "/reset", good, b"")[1] == {
        "mode": "ok",
        "checks": 0,
        "hits": 0,
        "hit_next": 0,
        "hashes": 0,
    }
    assert control.route("DELETE", "/state", good, b"")[0] == 404
    with pytest.raises(ValueError, match="token"):
        ControlServer(FakeState(), "short")


def test_configuration_refuses_production_and_weak_settings(tmp_path: Path) -> None:
    config = load(_env())
    assert (config.adapter.port, config.control.port, config.hashes) == (21122, 21123, None)
    hashes = tmp_path / "hashes.txt"
    hashes.write_text(DIGEST + "\n", encoding="ascii")
    assert load(_env(DOXLAND_CHILD_SAFETY_FAKE_HASHES=str(hashes))).hashes == hashes
    bad = tmp_path / "bad.txt"
    bad.write_text("nope\n", encoding="ascii")
    for env, variable in (
        (_env(DOXLAND_ENV="production"), "DOXLAND_ENV"),
        (_env(DOXLAND_FAKES_CONTROL_TOKEN="short"), "DOXLAND_FAKES_CONTROL_TOKEN"),
        (_env(DOXLAND_FAKES_CONTROL_TOKEN="t" * 39 + " "), "DOXLAND_FAKES_CONTROL_TOKEN"),
        (
            _env(DOXLAND_CHILD_SAFETY_FAKE_LISTEN="0.0.0.0:21122"),
            "DOXLAND_CHILD_SAFETY_FAKE_LISTEN",
        ),
        (_env(DOXLAND_CHILD_SAFETY_FAKE_CONTROL=""), "DOXLAND_CHILD_SAFETY_FAKE_CONTROL"),
        (_env(DOXLAND_CHILD_SAFETY_FAKE_HASHES="hashes.txt"), "DOXLAND_CHILD_SAFETY_FAKE_HASHES"),
        (_env(DOXLAND_CHILD_SAFETY_FAKE_HASHES=str(bad)), "DOXLAND_CHILD_SAFETY_FAKE_HASHES"),
    ):
        with pytest.raises(ConfigError) as caught:
            load(env)
        assert caught.value.variable == variable


async def _http(port: int, raw: bytes) -> tuple[int, dict[str, object]]:
    reader, writer = await asyncio.open_connection("127.0.0.1", port)
    writer.write(raw)
    await writer.drain()
    reply = await reader.read()
    writer.close()
    head, _, body = reply.partition(b"\r\n\r\n")
    return int(head.split(b" ")[1]), json.loads(body)


@pytest.mark.asyncio
async def test_the_fake_serves_both_listeners(unused_tcp_port_factory: Callable[[], int]) -> None:
    adapter_port, control_port = unused_tcp_port_factory(), unused_tcp_port_factory()
    config = load(
        _env(
            DOXLAND_CHILD_SAFETY_FAKE_LISTEN=f"127.0.0.1:{adapter_port}",
            DOXLAND_CHILD_SAFETY_FAKE_CONTROL=f"127.0.0.1:{control_port}",
        )
    )
    stop = asyncio.Event()
    task = asyncio.create_task(run(config, stop))
    state = f"GET /state HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\n\r\n".encode()
    try:
        for _ in range(100):
            try:
                status, body = await _http(control_port, state)
                break
            except OSError:
                await asyncio.sleep(0.05)
        assert (status, body["mode"]) == (200, "ok")
        assert (await _http(control_port, b"GET /state HTTP/1.1\r\n\r\n"))[0] == 404
        oversized = b"POST /hashes HTTP/1.1\r\nContent-Length: 999999\r\n\r\n"
        assert (await _http(control_port, oversized))[0] == 413
        reader, writer = await asyncio.open_connection("127.0.0.1", adapter_port)
        writer.write(b"DXCS\x01" + len(IMAGE).to_bytes(4, "big") + IMAGE)
        await writer.drain()
        assert await reader.read() == b"DXCR\x01\x00\x00"
        writer.close()
    finally:
        stop.set()
        await asyncio.wait_for(task, 5)

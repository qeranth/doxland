import base64
import hashlib
import importlib.util
import io
import json
import socket
from pathlib import Path
from types import ModuleType

import pytest

SCRIPTS = Path(__file__).resolve().parents[2] / "prod" / "scripts"
ONION = "doxlandyji6sncuairnf7jtasotsv2w7kh77xukacmjm2oit4ac6bbad.onion"
ADDRESS = ONION.removesuffix(".onion")


def load(name: str) -> ModuleType:
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), SCRIPTS / f"{name}.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


probe = load("onion-probe")
keycheck = load("onion-key-check")
SITE = probe.Site("doxland.net", ONION)
GOOD = (
    f'<link rel="canonical" href="http://{ONION}/onion">'
    f'<meta property="og:image" content="http://{ONION}/og/default.png"><p>{ONION}</p>'
).encode()


class FakeSocket:
    def __init__(self, replies: list[bytes]) -> None:
        self.replies = b"".join(replies)
        self.sent = b""
        self.writes: list[bytes] = []
        self.timeouts: list[float | None] = []

    def settimeout(self, value: float | None) -> None:
        self.timeouts.append(value)

    def sendall(self, data: bytes) -> None:
        self.sent += data
        self.writes.append(data)

    def recv(self, size: int) -> bytes:
        chunk, self.replies = self.replies[:size], self.replies[size:]
        return chunk

    def makefile(self, mode: str) -> io.BytesIO:
        data, self.replies = self.replies, b""
        return io.BytesIO(data)

    def close(self) -> None:
        self.replies = b""


class FakeControl:
    def __init__(self, lines: list[str | None]) -> None:
        self.lines = lines
        self.sent: list[str] = []

    def send(self, command: str) -> None:
        self.sent.append(command)

    def line(self, limit: float | None = None) -> str:
        item = self.lines.pop(0)
        if item is None:
            raise TimeoutError("timed out")
        return item


def page(status: int = 200, headers: list[tuple[str, str]] | None = None, body: bytes = GOOD) -> object:
    return probe.Page(status, headers or [("Content-Type", "text/html")], body)


def test_proxy_line_matches_tor_format() -> None:
    assert probe.proxy_line() == b"PROXY TCP6 fc00:dead:beef:4dad::ffff:fffe ::1 65535 80\r\n"


def test_socks_request_frames_username_and_domain() -> None:
    greeting, auth, connect = probe.socks_request(ONION, 80, b"user", b"x")
    assert greeting == b"\x05\x01\x02"
    assert auth == b"\x01\x04user\x01x"
    assert connect == b"\x05\x01\x00\x03" + bytes([len(ONION)]) + ONION.encode() + b"\x00\x50"


def test_socks_request_refuses_oversized_fields() -> None:
    with pytest.raises(probe.ProbeError):
        probe.socks_request("a" * 256, 80, b"u", b"x")


def test_socks_handshake_reads_an_ipv6_bound_address() -> None:
    sock = FakeSocket([b"\x05\x02", b"\x01\x00", b"\x05\x00\x00\x04" + bytes(16) + b"\x00\x00"])
    probe.socks_handshake(sock, ONION, 80, probe.Deadline(5))
    assert sock.sent.startswith(b"\x05\x01\x02\x01\x10")
    assert sock.replies == b""


def test_socks_handshake_names_tor_extended_errors() -> None:
    sock = FakeSocket([b"\x05\x02", b"\x01\x00", b"\x05\xf0\x00\x01" + bytes(6)])
    with pytest.raises(probe.ProbeError, match="onion descriptor not found"):
        probe.socks_handshake(sock, ONION, 80, probe.Deadline(5))


def test_socks_handshake_refuses_a_server_without_username_auth() -> None:
    with pytest.raises(probe.ProbeError, match="username"):
        probe.socks_handshake(FakeSocket([b"\x05\x00"]), ONION, 80, probe.Deadline(5))


def test_get_parses_a_chunked_response() -> None:
    body = b"5\r\nhello\r\n0\r\n\r\n"
    sock = FakeSocket([b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nX-A: b\r\n\r\n" + body])
    result = probe.get(sock, ONION, "/", probe.Deadline(5))
    assert result.status == 200
    assert result.body == b"hello"
    assert f"Host: {ONION}\r\n".encode() in sock.sent


def test_check_page_accepts_the_onion_origin() -> None:
    probe.check_page(page(), "/onion", SITE)
    probe.check_page(page(headers=[("Set-Cookie", "doxland_theme=dark; Path=/; HttpOnly; SameSite=Lax")]), "/", SITE)


@pytest.mark.parametrize(
    ("headers", "body", "message"),
    [
        ([("Strict-Transport-Security", "max-age=1")], GOOD, "Strict-Transport-Security"),
        ([("Onion-Location", "http://x.onion/")], GOOD, "Onion-Location"),
        ([("Set-Cookie", "__Host-doxland_session=1; Path=/; Secure")], GOOD, "secure origin"),
        ([("Set-Cookie", "doxland_session=1; Path=/; Secure; HttpOnly")], GOOD, "secure origin"),
        ([], b"<p>no urls</p>", "no canonical"),
        ([], GOOD.replace(f"http://{ONION}/og".encode(), b"https://doxland.net/og"), "outside the onion origin"),
    ],
)
def test_check_page_refuses_clearnet_leaks(headers: list[tuple[str, str]], body: bytes, message: str) -> None:
    with pytest.raises(probe.ProbeError, match=message):
        probe.check_page(page(headers=headers or None, body=body), "/onion", SITE)


def test_check_page_requires_the_address_on_the_onion_page_and_no_clearnet_link_on_home() -> None:
    without = f'<meta property="og:image" content="http://{ONION}/og/default.png">'.encode()
    with pytest.raises(probe.ProbeError, match="does not show"):
        probe.check_page(page(body=without), "/onion", SITE)
    with pytest.raises(probe.ProbeError, match="clearnet origin"):
        probe.check_page(page(body=without + b'<a href="https://doxland.net/x">'), "/", SITE)
    with pytest.raises(probe.ProbeError, match="clearnet origin"):
        probe.check_page(page(body=without + b'<form action="https://doxland.net/new">'), "/", SITE)
    probe.check_page(page(body=without + b"<h3>https://doxland.net/x in a title</h3>"), "/", SITE)
    with pytest.raises(probe.ProbeError, match="answered 404"):
        probe.check_page(page(status=404), "/", SITE)


def test_read_site_needs_the_define_and_the_enabled_vhost(tmp_path: Path) -> None:
    conf = tmp_path / "doxland-domain.conf"
    site = tmp_path / "doxland-onion.conf"
    conf.write_text(f"Define DOXLAND_DOMAIN doxland.net\nDefine DOXLAND_ONION_HOST {ONION}\n", encoding="utf-8")
    assert probe.read_site(conf, site) == probe.Site("doxland.net", None)
    site.write_text("", encoding="utf-8")
    assert probe.read_site(conf, site) == SITE
    conf.write_text("Define DOXLAND_DOMAIN doxland.net\nDefine DOXLAND_ONION_HOST evil.onion\n", encoding="utf-8")
    with pytest.raises(probe.ProbeError, match="invalid"):
        probe.read_site(conf, site)


def test_descriptor_events_pass_on_received_after_one_failure() -> None:
    control = FakeControl(
        [
            "250 OK",
            f"650 HS_DESC REQUESTED {ADDRESS} NO_AUTH $A abc",
            f"650 HS_DESC FAILED {ADDRESS} NO_AUTH $A abc REASON=NOT_FOUND",
            "250 OK",
            "650 HS_DESC REQUESTED otheraddress NO_AUTH $B abc",
            f"650 HS_DESC REQUESTED {ADDRESS} NO_AUTH $B abc",
            f"650 HS_DESC RECEIVED {ADDRESS} NO_AUTH $B abc",
        ]
    )
    probe.descriptor_events(control, ADDRESS)
    assert control.sent == [f"HSFETCH {ADDRESS}", f"HSFETCH {ADDRESS}"]


def test_descriptor_events_fail_after_two_directories() -> None:
    failed = f"650 HS_DESC FAILED {ADDRESS} NO_AUTH $A abc REASON=NOT_FOUND"
    requested = f"650 HS_DESC REQUESTED {ADDRESS} NO_AUTH $A abc"
    with pytest.raises(probe.ProbeError, match="REASON=NOT_FOUND"):
        probe.descriptor_events(FakeControl([requested, failed, requested, failed]), ADDRESS)


def test_descriptor_events_ask_another_directory_when_one_hangs() -> None:
    requested = f"650 HS_DESC REQUESTED {ADDRESS} NO_AUTH $A abc"
    control = FakeControl([requested, None, requested, f"650 HS_DESC RECEIVED {ADDRESS} NO_AUTH $B abc"])
    probe.descriptor_events(control, ADDRESS)
    assert control.sent == [f"HSFETCH {ADDRESS}", f"HSFETCH {ADDRESS}"]
    with pytest.raises(probe.ProbeError, match="no directory answered"):
        probe.descriptor_events(FakeControl([requested, None, requested, None]), ADDRESS)


def test_descriptor_events_report_tor_rate_limiting() -> None:
    with pytest.raises(probe.RateLimitedError):
        probe.descriptor_events(FakeControl(["250 OK", None]), ADDRESS)


def test_descriptor_events_surface_control_errors() -> None:
    with pytest.raises(probe.ProbeError, match="552"):
        probe.descriptor_events(FakeControl(["552 Unrecognized"]), ADDRESS)


def test_previous_descriptor_and_its_cadence(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    text = tmp_path / "doxland_onion.prom"
    label = f'{{onion="{ADDRESS}"}}'
    text.write_text(
        f"doxland_onion_descriptor_ok{label} 1\ndoxland_onion_descriptor_timestamp_seconds{label} 1000\n",
        encoding="utf-8",
    )
    previous = probe.previous_descriptor(ONION, text)
    assert previous == probe.Descriptor(1, 1000.0)
    assert probe.previous_descriptor("a" * 55 + "d.onion", text) is None
    assert probe.descriptor_result(SITE, 1000.0 + 60, previous) == (previous, None)

    def limited(site: object, seconds: float) -> None:
        raise probe.RateLimitedError("busy")

    monkeypatch.setattr(probe, "check_descriptor", limited)
    assert probe.descriptor_result(SITE, 1000.0 + 3600, previous) == (previous, None)

    def broken(site: object, seconds: float) -> None:
        raise probe.ProbeError("no")

    monkeypatch.setattr(probe, "check_descriptor", broken)
    result, took = probe.descriptor_result(SITE, 5000.0, previous)
    assert result == probe.Descriptor(0, 5000.0)
    assert took is not None


def test_nft_counters_read_the_named_counters_only() -> None:
    data = {
        "nftables": [
            {"metainfo": {"version": "1.0.9"}},
            {
                "counter": {
                    "family": "inet",
                    "name": "onion_cap_rejects",
                    "table": "doxland",
                    "packets": 12,
                    "bytes": 720,
                }
            },
            {"counter": {"family": "inet", "name": "tor_egress_rejects", "table": "doxland", "packets": 0, "bytes": 0}},
            {"counter": {"family": "inet", "name": "other", "table": "doxland", "packets": 5, "bytes": 0}},
        ]
    }
    counters = probe.nft_counters(lambda cmd: json.dumps(data))
    assert counters == {"doxland_onion_cap_rejects_total": 12, "doxland_tor_egress_rejects_total": 0}

    def failing(cmd: list[str]) -> str:
        raise OSError("no nft")

    assert probe.nft_counters(failing) == {}


def test_render_writes_off_and_on_states() -> None:
    off = probe.render(probe.Site("doxland.net", None), {}, None, None, {"doxland_tor_egress_rejects_total": 0}, 99.0)
    assert "doxland_onion_enabled 0\n" in off
    assert "probe_ok" not in off and "descriptor" not in off and "tor_timestamp" not in off
    tor = probe.TorCheck(0, 3.0, 60.0)
    on = probe.render(SITE, {"local": (1, 0.1), "tor": (0, 3.0)}, probe.Descriptor(1, 50.0), tor, {}, 99.0)
    assert 'doxland_onion_probe_ok{path="local"} 1\n' in on
    assert 'doxland_onion_probe_ok{path="tor"} 0\n' in on
    assert f'doxland_onion_descriptor_ok{{onion="{ADDRESS}"}} 1\n' in on
    assert "doxland_onion_tor_timestamp_seconds 60\n" in on
    assert "doxland_onion_probe_timestamp_seconds 99\n" in on


def test_tor_checks_wait_a_random_interval_while_healthy(tmp_path: Path) -> None:
    text = tmp_path / "doxland_onion.prom"
    healthy = probe.TorCheck(1, 3.25, 1000.0)
    descriptor = probe.Descriptor(1, 1000.0)
    text.write_text(probe.render(SITE, {"tor": (1, 3.25)}, descriptor, healthy, {}, 1000.0), encoding="utf-8")
    assert probe.previous_tor(text) == healthy
    assert probe.previous_tor(tmp_path / "missing") is None
    low, high = probe.TOR_INTERVAL
    assert 14 * 60 < low < high
    assert not probe.tor_due(healthy, descriptor, 1000.0 + low - 1, low)
    assert probe.tor_due(healthy, descriptor, 1000.0 + low, low)
    assert probe.tor_due(healthy, descriptor, 999.0, low)
    assert probe.tor_due(probe.TorCheck(0, 90.0, 1000.0), descriptor, 1001.0, high)
    assert probe.tor_due(healthy, probe.Descriptor(0, 1000.0), 1001.0, high)
    assert probe.tor_due(healthy, probe.Descriptor(1, 1000.0 - high), 1001.0, high)
    assert probe.tor_due(healthy, None, 1001.0, high)
    assert probe.tor_due(None, descriptor, 1001.0, high)


def test_run_all_reuses_a_recent_healthy_tor_check(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    calls: list[str] = []
    tor_ok = [True]

    def local(site: object, seconds: float) -> None:
        calls.append("local")

    def descriptor(site: object, seconds: float) -> None:
        calls.append("descriptor")

    def http_tor(site: object, seconds: float) -> None:
        calls.append("tor")
        if not tor_ok[0]:
            raise probe.ProbeError("unreachable")

    clock = [10_000.0]
    monkeypatch.setattr(probe, "TEXTFILE", tmp_path / "doxland_onion.prom")
    monkeypatch.setattr(probe, "read_site", lambda: SITE)
    monkeypatch.setattr(probe, "check_local", local)
    monkeypatch.setattr(probe, "check_descriptor", descriptor)
    monkeypatch.setattr(probe, "check_http_tor", http_tor)
    monkeypatch.setattr(probe, "nft_counters", lambda: {})
    monkeypatch.setattr(probe.time, "time", lambda: clock[0])

    def run() -> list[str]:
        calls.clear()
        assert probe.run_all() == 0
        return list(calls)

    assert run() == ["local", "descriptor", "tor"]
    clock[0] += 5 * 60
    assert run() == ["local"]
    written = (tmp_path / "doxland_onion.prom").read_text(encoding="utf-8")
    assert 'doxland_onion_probe_ok{path="tor"} 1\n' in written
    assert "doxland_onion_tor_timestamp_seconds 10000\n" in written
    clock[0] += probe.TOR_INTERVAL[1]
    tor_ok[0] = False
    assert run() == ["local", "descriptor", "tor"]
    clock[0] += 5 * 60
    assert run() == ["local", "tor"]
    assert 'doxland_onion_probe_ok{path="tor"} 0\n' in (tmp_path / "doxland_onion.prom").read_text(encoding="utf-8")


def test_write_textfile_is_atomic_and_world_readable(tmp_path: Path) -> None:
    target = tmp_path / "doxland_onion.prom"
    probe.write_textfile("doxland_onion_enabled 0\n", target)
    assert target.read_text(encoding="utf-8") == "doxland_onion_enabled 0\n"
    assert target.stat().st_mode & 0o777 == 0o644
    assert [p.name for p in tmp_path.iterdir()] == ["doxland_onion.prom"]


def test_ed25519_matches_rfc8032() -> None:
    seed = bytes.fromhex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60")
    digest = bytearray(hashlib.sha512(seed).digest()[:32])
    digest[0] &= 248
    digest[31] &= 127
    digest[31] |= 64
    public = keycheck.base_mult(int.from_bytes(digest, "little"))
    assert public.hex() == "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"


def test_onion_host_round_trips_a_real_address() -> None:
    raw = base64.b32decode(ADDRESS.upper())
    assert keycheck.onion_host(raw[:32]) == ONION


def write_key(directory: Path, scalar: bytes, public: bytes, host: str) -> None:
    directory.mkdir()
    (directory / "hs_ed25519_secret_key").write_bytes(keycheck.SECRET_HEADER + scalar + bytes(32))
    (directory / "hs_ed25519_public_key").write_bytes(keycheck.PUBLIC_HEADER + public)
    (directory / "hostname").write_text(f"{host}\n", encoding="ascii")


def test_key_check_accepts_a_matching_key_and_refuses_mismatches(tmp_path: Path) -> None:
    scalar = bytearray(hashlib.sha256(b"doxland test scalar").digest())
    scalar[0] &= 248
    scalar[31] &= 127
    scalar[31] |= 64
    public = keycheck.base_mult(int.from_bytes(scalar, "little"))
    host = keycheck.onion_host(public)
    write_key(tmp_path / "good", bytes(scalar), public, host)
    assert keycheck.check(tmp_path / "good") == host
    other = keycheck.base_mult(int.from_bytes(scalar, "little") + 8)
    write_key(tmp_path / "mismatch", bytes(scalar), other, keycheck.onion_host(other))
    with pytest.raises(keycheck.KeyFileError, match="does not belong"):
        keycheck.check(tmp_path / "mismatch")
    write_key(tmp_path / "hostname", bytes(scalar), public, ONION)
    with pytest.raises(keycheck.KeyFileError, match="hostname"):
        keycheck.check(tmp_path / "hostname")
    unclamped = bytes([scalar[0] | 1]) + bytes(scalar[1:])
    write_key(tmp_path / "unclamped", unclamped, public, host)
    with pytest.raises(keycheck.KeyFileError, match="clamped"):
        keycheck.check(tmp_path / "unclamped")


def test_key_check_main_prints_the_host_only(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    assert keycheck.main(["onion-key-check.py", str(tmp_path / "missing")]) == 1
    captured = capsys.readouterr()
    assert captured.out == ""
    assert "missing or not a regular file" in captured.err


def test_local_check_sends_the_proxy_header_first(monkeypatch: pytest.MonkeyPatch) -> None:
    sock = FakeSocket([b"HTTP/1.1 200 OK\r\nContent-Length: " + str(len(GOOD)).encode() + b"\r\n\r\n" + GOOD])

    def connect(address: tuple[str, int], timeout: float) -> FakeSocket:
        assert address == ("127.0.0.1", 21082)
        return sock

    monkeypatch.setattr(socket, "create_connection", connect)
    result = probe.via_vhost(SITE, "/onion", probe.Deadline(5))
    assert result.status == 200
    assert sock.writes[0] == probe.proxy_line()
    assert sock.writes[1].startswith(b"GET /onion HTTP/1.1\r\n")

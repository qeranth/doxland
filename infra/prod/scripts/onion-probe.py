#!/usr/bin/python3 -I
import argparse
import http.client
import json
import os
import re
import secrets
import socket
import subprocess
import sys
import tempfile
import time
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path

DOMAIN_CONF = Path("/etc/apache2/conf-available/doxland-domain.conf")
SITE = Path("/etc/apache2/sites-enabled/doxland-onion.conf")
TEXTFILE = Path("/var/lib/prometheus/node-exporter/doxland_onion.prom")
SOCKS = "/run/tor-instances/probe/socks"
CONTROL = "/run/tor-instances/probe/control"
COOKIE = Path("/run/tor-instances/probe/control.authcookie")
VHOST = ("127.0.0.1", 21082)
CIRCUIT = "fc00:dead:beef:4dad::ffff:fffe"
NFT = "/usr/sbin/nft"
COUNTERS = {
    "onion_cap_rejects": "doxland_onion_cap_rejects_total",
    "tor_egress_rejects": "doxland_tor_egress_rejects_total",
}
HOST = re.compile(r"[a-z2-7]{55}d\.onion")
NAME = re.compile(r"([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}")
DEFINE = re.compile(r"\s*Define\s+(DOXLAND_DOMAIN|DOXLAND_ONION_HOST)\s+(\S+)\s*")
ABSOLUTE = re.compile(
    rb'<(?:link rel="canonical" href|meta property="og:(?:url|image)" content)="([^"]*)"',
)
BODY_LIMIT = 4 * 1024 * 1024
REQUEST_WAIT = 10.0
DIRECTORY_WAIT = 20.0
DESCRIPTOR_INTERVAL = 14 * 60
TOR_INTERVAL = (15 * 60.0, 30 * 60.0)
TOR_OK = 'doxland_onion_probe_ok{path="tor"}'
TOR_DURATION = 'doxland_onion_probe_duration_seconds{path="tor"}'
TOR_TIMESTAMP = "doxland_onion_tor_timestamp_seconds"
SOCKS_ERRORS = {
    0x01: "general failure",
    0x04: "host unreachable",
    0x05: "connection refused",
    0x06: "TTL expired",
    0xF0: "onion descriptor not found",
    0xF1: "onion descriptor invalid",
    0xF2: "onion introduction failed",
    0xF3: "onion rendezvous failed",
    0xF4: "onion client authorization missing",
    0xF5: "onion client authorization wrong",
    0xF6: "onion address invalid",
    0xF7: "onion introduction timed out",
}


class ProbeError(Exception):
    pass


class RateLimitedError(ProbeError):
    pass


@dataclass(frozen=True)
class Site:
    domain: str
    onion: str | None


@dataclass(frozen=True)
class Descriptor:
    ok: int
    checked: float


@dataclass(frozen=True)
class TorCheck:
    ok: int
    took: float
    checked: float


@dataclass(frozen=True)
class Page:
    status: int
    headers: list[tuple[str, str]]
    body: bytes


class Deadline:
    def __init__(self, seconds: float) -> None:
        self.end = time.monotonic() + seconds

    def left(self) -> float:
        left = self.end - time.monotonic()
        if left <= 0:
            raise ProbeError("timed out")
        return left


def read_site(conf: Path = DOMAIN_CONF, site: Path = SITE) -> Site:
    values: dict[str, str] = {}
    for line in conf.read_text(encoding="utf-8").splitlines():
        match = DEFINE.fullmatch(line)
        if match:
            values[match.group(1)] = match.group(2)
    domain = values.get("DOXLAND_DOMAIN", "")
    if not NAME.fullmatch(domain):
        raise ProbeError(f"{conf} names no valid DOXLAND_DOMAIN")
    onion = values.get("DOXLAND_ONION_HOST")
    if onion is not None and not HOST.fullmatch(onion):
        raise ProbeError(f"{conf} names an invalid DOXLAND_ONION_HOST")
    return Site(domain, onion if onion is not None and site.exists() else None)


def recv_exact(sock: socket.socket, size: int, deadline: Deadline) -> bytes:
    data = b""
    while len(data) < size:
        sock.settimeout(deadline.left())
        chunk = sock.recv(size - len(data))
        if not chunk:
            raise ProbeError("the connection closed early")
        data += chunk
    return data


def proxy_line(circuit: str = CIRCUIT) -> bytes:
    return f"PROXY TCP6 {circuit} ::1 65535 80\r\n".encode("ascii")


def socks_request(host: str, port: int, username: bytes, password: bytes) -> tuple[bytes, bytes, bytes]:
    name = host.encode("ascii")
    if not 0 < len(name) < 256 or not 0 < len(username) < 256 or not 0 < len(password) < 256:
        raise ProbeError("SOCKS field out of range")
    greeting = b"\x05\x01\x02"
    auth = b"\x01" + bytes([len(username)]) + username + bytes([len(password)]) + password
    connect = b"\x05\x01\x00\x03" + bytes([len(name)]) + name + port.to_bytes(2, "big")
    return greeting, auth, connect


def socks_handshake(sock: socket.socket, host: str, port: int, deadline: Deadline) -> None:
    username = secrets.token_hex(8).encode("ascii")
    greeting, auth, connect = socks_request(host, port, username, b"x")
    sock.sendall(greeting)
    if recv_exact(sock, 2, deadline) != b"\x05\x02":
        raise ProbeError("the SOCKS server refused username authentication")
    sock.sendall(auth)
    if recv_exact(sock, 2, deadline) != b"\x01\x00":
        raise ProbeError("the SOCKS server refused the isolation credentials")
    sock.sendall(connect)
    head = recv_exact(sock, 4, deadline)
    if head[0] != 5:
        raise ProbeError("not a SOCKS5 reply")
    if head[1] != 0:
        raise ProbeError(f"SOCKS reply {head[1]:#04x} ({SOCKS_ERRORS.get(head[1], 'unknown')})")
    if head[3] == 1:
        recv_exact(sock, 6, deadline)
    elif head[3] == 4:
        recv_exact(sock, 18, deadline)
    elif head[3] == 3:
        recv_exact(sock, recv_exact(sock, 1, deadline)[0] + 2, deadline)
    else:
        raise ProbeError("unknown SOCKS address type")


class Connected(http.client.HTTPConnection):
    def __init__(self, sock: socket.socket, timeout: float) -> None:
        super().__init__("localhost", timeout=timeout)
        self.sock = sock

    def connect(self) -> None:
        raise ProbeError("the connection is already closed")


def get(sock: socket.socket, host: str, path: str, deadline: Deadline) -> Page:
    conn = Connected(sock, deadline.left())
    try:
        sock.settimeout(deadline.left())
        conn.request(
            "GET",
            path,
            headers={"Host": host, "User-Agent": "doxland-onion-probe", "Accept": "text/html", "Connection": "close"},
        )
        response = conn.getresponse()
        body = response.read(BODY_LIMIT + 1)
        if len(body) > BODY_LIMIT:
            raise ProbeError(f"{path} answered more than {BODY_LIMIT} bytes")
        return Page(response.status, response.getheaders(), body)
    finally:
        conn.close()


def clearnet_attribute(domain: str) -> re.Pattern[bytes]:
    return re.compile(
        rb'(?:href|src|action|content|srcset|formaction|poster)="https://' + re.escape(domain.encode("ascii"))
    )


def check_page(page: Page, path: str, site: Site) -> None:
    onion = site.onion
    if onion is None:
        raise ProbeError("the onion is off")
    if page.status != 200:
        raise ProbeError(f"{path} answered {page.status}")
    names = [name.lower() for name, _ in page.headers]
    if "strict-transport-security" in names:
        raise ProbeError(f"{path} carries Strict-Transport-Security")
    if "onion-location" in names:
        raise ProbeError(f"{path} carries Onion-Location")
    for name, value in page.headers:
        if name.lower() != "set-cookie":
            continue
        attributes = [part.strip().lower() for part in value.split(";")[1:]]
        if value.lstrip().startswith(("__Host-", "__Secure-")) or "secure" in attributes:
            raise ProbeError(f"{path} sets a cookie for the secure origin")
    urls = ABSOLUTE.findall(page.body)
    if not urls:
        raise ProbeError(f"{path} carries no canonical or Open Graph URL")
    origin = f"http://{onion}/".encode("ascii")
    if any(not url.startswith(origin) for url in urls):
        raise ProbeError(f"{path} links its canonical or Open Graph URL outside the onion origin")
    if path == "/onion" and f">{onion}<".encode("ascii") not in page.body:
        raise ProbeError("/onion does not show the onion address")
    if path == "/" and clearnet_attribute(site.domain).search(page.body):
        raise ProbeError("/ links to the clearnet origin")


def via_vhost(site: Site, path: str, deadline: Deadline) -> Page:
    sock = socket.create_connection(VHOST, timeout=deadline.left())
    try:
        sock.sendall(proxy_line())
    except BaseException:
        sock.close()
        raise
    return get(sock, site.onion or "", path, deadline)


def via_tor(site: Site, path: str, deadline: Deadline) -> Page:
    onion = site.onion or ""
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        sock.settimeout(deadline.left())
        sock.connect(SOCKS)
        socks_handshake(sock, onion, 80, deadline)
    except BaseException:
        sock.close()
        raise
    return get(sock, onion, path, deadline)


def check_local(site: Site, seconds: float) -> None:
    deadline = Deadline(seconds)
    for path in ("/onion", "/"):
        check_page(via_vhost(site, path, deadline), path, site)


def check_http_tor(site: Site, seconds: float) -> None:
    deadline = Deadline(seconds)
    for path in ("/onion", "/"):
        check_page(via_tor(site, path, deadline), path, site)


class Control:
    def __init__(self, deadline: Deadline) -> None:
        self.deadline = deadline
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.buffer = b""
        try:
            self.sock.settimeout(deadline.left())
            self.sock.connect(CONTROL)
            self.command(f"AUTHENTICATE {COOKIE.read_bytes().hex()}")
        except BaseException:
            self.sock.close()
            raise

    def close(self) -> None:
        self.sock.close()

    def line(self, limit: float | None = None) -> str:
        while b"\r\n" not in self.buffer:
            if len(self.buffer) > 65536:
                raise ProbeError("control reply line too long")
            left = self.deadline.left()
            self.sock.settimeout(left if limit is None else max(0.01, min(left, limit)))
            chunk = self.sock.recv(4096)
            if not chunk:
                raise ProbeError("the control connection closed")
            self.buffer += chunk
        raw, self.buffer = self.buffer.split(b"\r\n", 1)
        return raw.decode("utf-8", "replace")

    def send(self, command: str) -> None:
        self.sock.settimeout(self.deadline.left())
        self.sock.sendall(command.encode("ascii") + b"\r\n")

    def command(self, command: str) -> list[str]:
        self.send(command)
        lines: list[str] = []
        while True:
            line = self.line()
            if line.startswith("650"):
                continue
            lines.append(line)
            if len(line) >= 4 and line[3] == " ":
                if not line.startswith("250"):
                    raise ProbeError(f"Tor refused {command.split(' ', 1)[0]}: {line[:120]}")
                return lines


def descriptor_events(control: Control, address: str) -> None:
    failures = 0
    requested = False
    wait_until = time.monotonic() + REQUEST_WAIT
    control.send(f"HSFETCH {address}")
    while True:
        try:
            line = control.line(wait_until - time.monotonic())
        except TimeoutError:
            if not requested:
                raise RateLimitedError(
                    "Tor launched no descriptor fetch: every responsible directory was asked in the last 15 minutes"
                ) from None
            failures += 1
            if failures >= 2:
                raise ProbeError(f"no directory answered within {DIRECTORY_WAIT:.0f} seconds") from None
            requested = False
            wait_until = time.monotonic() + REQUEST_WAIT
            control.send(f"HSFETCH {address}")
            continue
        fields = line.split()
        if not fields or fields[0] == "250":
            continue
        if fields[0] != "650":
            raise ProbeError(f"Tor refused HSFETCH: {line[:120]}")
        if len(fields) < 4 or fields[1] != "HS_DESC" or fields[3] != address:
            continue
        if fields[2] == "REQUESTED":
            requested = True
            wait_until = time.monotonic() + DIRECTORY_WAIT
        elif fields[2] == "RECEIVED":
            return
        elif fields[2] == "FAILED":
            failures += 1
            if failures >= 2:
                reason = next((f for f in fields if f.startswith("REASON=")), "REASON=unknown")
                raise ProbeError(f"no directory returned the descriptor ({reason})")
            requested = False
            wait_until = time.monotonic() + REQUEST_WAIT
            control.send(f"HSFETCH {address}")


def check_descriptor(site: Site, seconds: float) -> None:
    control = Control(Deadline(seconds))
    try:
        control.command("SETEVENTS HS_DESC")
        descriptor_events(control, (site.onion or "").removesuffix(".onion"))
    finally:
        control.close()


def check_tor(site: Site, seconds: float) -> None:
    check_descriptor(site, min(seconds, 60.0))
    check_http_tor(site, seconds)


def bootstrapped(seconds: float) -> None:
    deadline = Deadline(seconds)
    reason = "no answer from the control socket"
    while time.monotonic() < deadline.end:
        try:
            control = Control(deadline)
            try:
                reply = " ".join(control.command("GETINFO status/bootstrap-phase"))
            finally:
                control.close()
            if "PROGRESS=100" in reply:
                return
            reason = reply[:160]
        except (OSError, ProbeError) as exc:
            reason = str(exc)
        time.sleep(max(0.0, min(5.0, deadline.end - time.monotonic())))
    raise ProbeError(f"Tor has not finished bootstrapping ({reason})")


def nft_counters(run: Callable[[list[str]], str] | None = None) -> dict[str, int]:
    def default(cmd: list[str]) -> str:
        return subprocess.run(cmd, check=True, capture_output=True, text=True, timeout=10).stdout

    runner = run or default
    try:
        data = json.loads(runner([NFT, "-j", "list", "counters", "table", "inet", "doxland"]))
    except (OSError, subprocess.SubprocessError, ValueError) as exc:
        sys.stderr.write(f"doxland-onion-probe: firewall counters: {exc}\n")
        return {}
    found: dict[str, int] = {}
    for item in data.get("nftables", []):
        counter = item.get("counter") if isinstance(item, dict) else None
        if isinstance(counter, dict) and counter.get("name") in COUNTERS and isinstance(counter.get("packets"), int):
            found[COUNTERS[counter["name"]]] = counter["packets"]
    return found


def timed(check: Callable[[Site, float], None], site: Site, seconds: float, label: str) -> tuple[int, float]:
    start = time.monotonic()
    try:
        check(site, seconds)
    except (OSError, ProbeError, http.client.HTTPException, ValueError) as exc:
        sys.stderr.write(f"doxland-onion-probe: {label}: {exc}\n")
        return 0, time.monotonic() - start
    return 1, time.monotonic() - start


def descriptor_label(onion: str) -> str:
    return f'{{onion="{onion.removesuffix(".onion")}"}}'


def previous_descriptor(onion: str, source: Path = TEXTFILE) -> Descriptor | None:
    label = descriptor_label(onion)
    values: dict[str, float] = {}
    try:
        lines = source.read_text(encoding="utf-8").splitlines()
    except OSError:
        return None
    for line in lines:
        parts = line.split()
        if len(parts) != 2 or not parts[0].endswith(label):
            continue
        try:
            values[parts[0].removesuffix(label)] = float(parts[1])
        except ValueError:
            return None
    ok = values.get("doxland_onion_descriptor_ok")
    checked = values.get("doxland_onion_descriptor_timestamp_seconds")
    if ok not in (0.0, 1.0) or checked is None:
        return None
    return Descriptor(int(ok or 0), checked)


def previous_tor(source: Path = TEXTFILE) -> TorCheck | None:
    values: dict[str, float] = {}
    try:
        lines = source.read_text(encoding="utf-8").splitlines()
    except OSError:
        return None
    for line in lines:
        parts = line.split()
        if len(parts) != 2 or parts[0] not in (TOR_OK, TOR_DURATION, TOR_TIMESTAMP):
            continue
        try:
            values[parts[0]] = float(parts[1])
        except ValueError:
            return None
    ok = values.get(TOR_OK)
    took = values.get(TOR_DURATION)
    checked = values.get(TOR_TIMESTAMP)
    if ok not in (0.0, 1.0) or took is None or checked is None:
        return None
    return TorCheck(int(ok or 0), took, checked)


def tor_due(tor: TorCheck | None, descriptor: Descriptor | None, now: float, interval: float) -> bool:
    if tor is None or tor.ok != 1 or descriptor is None or descriptor.ok != 1:
        return True
    return not (0 <= now - tor.checked < interval and 0 <= now - descriptor.checked < interval)


def descriptor_result(site: Site, now: float, previous: Descriptor | None) -> tuple[Descriptor | None, float | None]:
    if previous is not None and previous.ok == 1 and 0 <= now - previous.checked < DESCRIPTOR_INTERVAL:
        return previous, None
    start = time.monotonic()
    try:
        check_descriptor(site, 60.0)
    except RateLimitedError as exc:
        sys.stderr.write(f"doxland-onion-probe: descriptor: {exc}; the last result stands\n")
        return previous, None
    except (OSError, ProbeError, ValueError) as exc:
        sys.stderr.write(f"doxland-onion-probe: descriptor: {exc}\n")
        return Descriptor(0, now), time.monotonic() - start
    return Descriptor(1, now), time.monotonic() - start


def render(
    site: Site,
    results: dict[str, tuple[int, float]],
    descriptor: Descriptor | None,
    tor: TorCheck | None,
    counters: dict[str, int],
    now: float,
) -> str:
    out = [
        "# HELP doxland_onion_enabled 1 when the onion vhost is enabled with an onion host, else 0.",
        "# TYPE doxland_onion_enabled gauge",
        f"doxland_onion_enabled {1 if site.onion else 0}",
    ]
    if site.onion and descriptor is not None:
        label = descriptor_label(site.onion)
        out += [
            "# HELP doxland_onion_descriptor_ok 1 when the directories returned the onion descriptor.",
            "# TYPE doxland_onion_descriptor_ok gauge",
            f"doxland_onion_descriptor_ok{label} {descriptor.ok}",
            "# HELP doxland_onion_descriptor_timestamp_seconds Time of the last concluded descriptor fetch.",
            "# TYPE doxland_onion_descriptor_timestamp_seconds gauge",
            f"doxland_onion_descriptor_timestamp_seconds{label} {descriptor.checked:.0f}",
        ]
    if site.onion and tor is not None:
        out += [
            "# HELP doxland_onion_tor_timestamp_seconds Time of the last check of the onion through the Tor network.",
            "# TYPE doxland_onion_tor_timestamp_seconds gauge",
            f"{TOR_TIMESTAMP} {tor.checked:.0f}",
        ]
    if results:
        out += [
            "# HELP doxland_onion_probe_ok Result of the last onion probe per path.",
            "# TYPE doxland_onion_probe_ok gauge",
        ]
        out += [
            f'doxland_onion_probe_ok{{path="{path}"}} {results[path][0]}'
            for path in ("local", "tor")
            if path in results
        ]
        out += [
            "# HELP doxland_onion_probe_duration_seconds Duration of the last onion probe per path.",
            "# TYPE doxland_onion_probe_duration_seconds gauge",
        ]
        out += [
            f'doxland_onion_probe_duration_seconds{{path="{path}"}} {value[1]:.3f}'
            for path, value in sorted(results.items())
        ]
    for name, value in sorted(counters.items()):
        out += [
            f"# HELP {name} Connections refused by the doxland Tor firewall rule of that name.",
            f"# TYPE {name} counter",
            f"{name} {value}",
        ]
    out += [
        "# HELP doxland_onion_probe_timestamp_seconds Time of the last onion probe run.",
        "# TYPE doxland_onion_probe_timestamp_seconds gauge",
        f"doxland_onion_probe_timestamp_seconds {now:.0f}",
    ]
    return "\n".join(out) + "\n"


def write_textfile(text: str, target: Path = TEXTFILE) -> None:
    fd, tmp = tempfile.mkstemp(prefix=".doxland_onion.", dir=target.parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            handle.write(text)
        os.chmod(tmp, 0o644)
        os.replace(tmp, target)
    except BaseException:
        Path(tmp).unlink(missing_ok=True)
        raise


def run_all() -> int:
    site = read_site()
    now = time.time()
    results: dict[str, tuple[int, float]] = {}
    descriptor: Descriptor | None = None
    tor: TorCheck | None = None
    if site.onion:
        results["local"] = timed(check_local, site, 15.0, "local")
        descriptor = previous_descriptor(site.onion, TEXTFILE)
        tor = previous_tor(TEXTFILE)
        if tor_due(tor, descriptor, now, secrets.SystemRandom().uniform(*TOR_INTERVAL)):
            descriptor, fetched = descriptor_result(site, now, descriptor)
            if descriptor is not None and fetched is not None:
                results["descriptor"] = (descriptor.ok, fetched)
            ok, took = timed(check_http_tor, site, 90.0, "tor")
            tor = TorCheck(ok, took, now)
        if tor is not None:
            results["tor"] = (tor.ok, tor.took)
    if TEXTFILE.parent.is_dir():
        write_textfile(render(site, results, descriptor, tor, nft_counters(), now), TEXTFILE)
    return 0


def run_check(check: str, timeout: float) -> None:
    if check == "bootstrap":
        bootstrapped(timeout or 300.0)
        return
    site = read_site()
    if site.onion is None:
        raise ProbeError("the onion is off (no onion host or the vhost is disabled)")
    if check == "local":
        check_local(site, timeout or 15.0)
    elif check == "descriptor":
        check_descriptor(site, timeout or 60.0)
    else:
        check_tor(site, timeout or 90.0)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="doxland-onion-probe")
    parser.add_argument("--check", choices=("local", "descriptor", "tor", "bootstrap"))
    parser.add_argument("--timeout", type=float, default=0.0)
    args = parser.parse_args(argv)
    try:
        if args.check is None:
            return run_all()
        run_check(args.check, args.timeout)
    except (OSError, ProbeError, http.client.HTTPException, ValueError) as exc:
        sys.stderr.write(f"doxland-onion-probe: {args.check or 'run'}: {exc}\n")
        return 1
    sys.stdout.write(f"doxland-onion-probe: {args.check} ok\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

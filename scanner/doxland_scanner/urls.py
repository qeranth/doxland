import ipaddress
import re
import unicodedata
from dataclasses import dataclass
from functools import lru_cache

from doxland_scanner.text import Document, LineLocator

MAX_URL = 2048
MAX_URLS = 20_000

URL_START = re.compile(r"(?i)(?<![A-Za-z0-9+.-])(?P<scheme>https?|ftps?|wss?)://", re.ASCII)
URL_STOP = re.compile(r"[\s<>\"'`\x00-\x1f\x7f]")
PATTERNS: tuple[re.Pattern[str], ...] = (URL_START, URL_STOP)

_TRAILING = ".,;:!?*'\""
_CLOSERS = {")": "(", "]": "[", "}": "{"}
_DOTS = str.maketrans({"\u3002": ".", "\uff0e": ".", "\uff61": "."})
_HOST_CHARS = frozenset("abcdefghijklmnopqrstuvwxyz0123456789-_")
_HEX = frozenset("0123456789abcdef")
_PERCENT = re.compile(r"%([0-9A-Fa-f]{2})", re.ASCII)

type IPAddress = ipaddress.IPv4Address | ipaddress.IPv6Address


@dataclass(frozen=True, slots=True)
class Url:
    line: int
    scheme: str
    userinfo: str | None
    host: str
    unicode_host: str
    port: int | None
    path: str
    ip: IPAddress | None
    obfuscated_ip: bool
    explicit_punycode: bool


def _trim(raw: str) -> str:
    text = raw
    while text:
        last = text[-1]
        closer = last in _CLOSERS and text.count(last) > text.count(_CLOSERS[last])
        if last in _TRAILING or closer:
            text = text[:-1]
        else:
            break
    return text


def _ipv4_part(part: str) -> int | None:
    if part[:2] in {"0x", "0X"}:
        digits = part[2:]
        if digits == "":
            return 0
        return int(digits, 16) if set(digits.lower()) <= _HEX else None
    if not part.isascii() or not part.isdigit():
        return None
    if len(part) > 1 and part.startswith("0"):
        return int(part, 8) if set(part) <= set("01234567") else None
    return int(part)


def _numeric_label(label: str) -> bool:
    if label.isascii() and label.isdigit():
        return True
    return label[:2] in {"0x", "0X"} and set(label[2:].lower()) <= _HEX


def _parse_ipv4(host: str) -> ipaddress.IPv4Address | None:
    parts = host.split(".")
    if parts and parts[-1] == "":
        parts.pop()
    if not 1 <= len(parts) <= 4 or any(part == "" for part in parts) or len(host) > 64:
        return None
    numbers = [_ipv4_part(part) for part in parts]
    values = [number for number in numbers if number is not None]
    if len(values) != len(parts) or any(value > 255 for value in values[:-1]):
        return None
    if values[-1] >= 256 ** (5 - len(values)):
        return None
    total = values[-1]
    for index, value in enumerate(values[:-1]):
        total += value << (8 * (3 - index))
    return ipaddress.IPv4Address(total)


def _strict_unquote(raw: str) -> str | None:
    if "%" in _PERCENT.sub("", raw):
        return None
    data = bytearray()
    position = 0
    for match in _PERCENT.finditer(raw):
        data += raw[position : match.start()].encode("utf-8")
        data.append(int(match.group(1), 16))
        position = match.end()
    data += raw[position:].encode("utf-8")
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return None


def _to_ascii_label(label: str) -> str | None:
    if label.isascii():
        return label
    try:
        encoded = label.encode("punycode").decode("ascii")
    except ValueError, OverflowError:
        return None
    return "xn--" + encoded


def _to_unicode_label(label: str) -> str:
    if not label.startswith("xn--"):
        return label
    try:
        return label[4:].encode("ascii").decode("punycode")
    except ValueError, OverflowError:
        return label


def _hostname(raw: str) -> tuple[str, str, bool] | None:
    host = unicodedata.normalize("NFKC", raw.translate(_DOTS)).translate(_DOTS).casefold()
    host = host.removesuffix(".")
    if not 1 <= len(host) <= 253:
        return None
    labels = host.split(".")
    ascii_labels = [_to_ascii_label(label) for label in labels]
    clean = [label for label in ascii_labels if label is not None]
    if len(clean) != len(labels) or not all(
        1 <= len(label) <= 63 and set(label) <= _HOST_CHARS for label in clean
    ):
        return None
    explicit = any(label.startswith("xn--") for label in labels)
    unicode_host = ".".join(_to_unicode_label(label) for label in clean)
    return ".".join(clean), unicode_host, explicit


def _ipv6(raw: str) -> ipaddress.IPv6Address | None:
    try:
        return ipaddress.IPv6Address(raw.partition("%")[0])
    except ValueError:
        return None


def _split_authority(rest: str) -> tuple[str, str]:
    cut = len(rest)
    for stop in "/?#\\":
        position = rest.find(stop)
        if 0 <= position < cut:
            cut = position
    return rest[:cut], rest[cut:]


def _split_port(hostport: str) -> tuple[str, int | None] | None:
    if hostport.startswith("["):
        close = hostport.find("]")
        if close < 0:
            return None
        host, tail = hostport[: close + 1], hostport[close + 1 :]
    else:
        host, sep, port_text = hostport.rpartition(":")
        if not sep:
            return hostport, None
        tail = ":" + port_text
    if tail in {"", ":"}:
        return host, None
    port_text = tail[1:]
    if not tail.startswith(":") or not port_text.isascii() or not port_text.isdigit():
        return None
    port = int(port_text) if len(port_text) <= 5 else 65536
    return (host, port) if port <= 65535 else None


def parse(raw: str, line: int) -> Url | None:
    scheme, sep, rest = raw.partition("://")
    if not sep:
        return None
    authority, path = _split_authority(rest)
    userinfo: str | None = None
    if "@" in authority:
        userinfo, _, authority = authority.rpartition("@")
    split = _split_port(authority)
    if split is None:
        return None
    raw_host, port = split
    if raw_host.startswith("["):
        address = _ipv6(raw_host[1:-1])
        if address is None:
            return None
        text = str(address)
        return Url(line, scheme.lower(), userinfo, text, text, port, path, address, False, False)
    decoded = _strict_unquote(raw_host) if "%" in raw_host else raw_host
    if decoded is None or decoded == "":
        return None
    labels = decoded.translate(_DOTS).removesuffix(".").split(".")
    if labels and _numeric_label(labels[-1]):
        ipv4 = _parse_ipv4(decoded.translate(_DOTS))
        if ipv4 is None:
            return None
        text = str(ipv4)
        obfuscated = decoded.translate(_DOTS).removesuffix(".") != text
        return Url(line, scheme.lower(), userinfo, text, text, port, path, ipv4, obfuscated, False)
    hostname = _hostname(decoded)
    if hostname is None:
        return None
    ascii_host, unicode_host, explicit = hostname
    return Url(
        line, scheme.lower(), userinfo, ascii_host, unicode_host, port, path, None, False, explicit
    )


@lru_cache(maxsize=1)
def extract(doc: Document) -> tuple[Url, ...]:
    found: list[Url] = []
    if "://" not in doc.content:
        return ()
    for chunk in doc.chunks:
        text = chunk.text
        starts = [match.start() for match in URL_START.finditer(text)]
        locator = LineLocator(chunk)
        for index, start in enumerate(starts):
            limit = min(
                starts[index + 1] if index + 1 < len(starts) else len(text), start + MAX_URL
            )
            stop = URL_STOP.search(text, start, limit)
            raw = _trim(text[start : stop.start() if stop else limit])
            url = parse(raw, locator.line_at(start))
            if url is not None:
                found.append(url)
                if len(found) >= MAX_URLS:
                    return tuple(found)
    return tuple(found)

import base64
import hashlib
import hmac
import re
import secrets
import time
from collections.abc import Callable
from dataclasses import dataclass

from doxland_scanner.config import Secret

ALGORITHM = "DOXLAND-HMAC-SHA256"
SCANNER_ACTOR = "service:scanner"
NO_VALUE = "-"

_UNRESERVED = frozenset(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~")
_HEX_DIGITS = frozenset(b"0123456789abcdefABCDEF")
_FORBIDDEN_PATH = ("%2f", "%5c", "%00", "//", "/./", "/../")
_PATH = re.compile(r"/[A-Za-z0-9._~%/-]{1,2047}", re.ASCII)


class CanonicalQueryError(ValueError):
    pass


class DuplicateQueryKeyError(CanonicalQueryError):
    pass


class UnsafePathError(ValueError):
    pass


def _decode_component(raw: str) -> bytes:
    if not raw.isascii():
        raise CanonicalQueryError
    data = raw.encode("ascii")
    out = bytearray()
    index = 0
    while index < len(data):
        byte = data[index]
        if byte == 0x25:
            pair = data[index + 1 : index + 3]
            if len(pair) != 2 or not all(b in _HEX_DIGITS for b in pair):
                raise CanonicalQueryError
            out.append(int(pair, 16))
            index += 3
        else:
            out.append(byte)
            index += 1
    try:
        bytes(out).decode("utf-8")
    except UnicodeDecodeError as exc:
        raise CanonicalQueryError from exc
    return bytes(out)


def _encode_component(data: bytes) -> str:
    return "".join(chr(b) if b in _UNRESERVED else f"%{b:02X}" for b in data)


def canonical_query(raw: str) -> str:
    pairs: list[tuple[str, str]] = []
    for part in raw.split("&"):
        if part == "":
            continue
        key, _, value = part.partition("=")
        pairs.append(
            (_encode_component(_decode_component(key)), _encode_component(_decode_component(value)))
        )
    if len({key for key, _ in pairs}) != len(pairs):
        raise DuplicateQueryKeyError
    pairs.sort()
    return "&".join(f"{key}={value}" for key, value in pairs)


def check_path(path: str) -> str:
    lowered = path.lower()
    if _PATH.fullmatch(path) is None or any(bad in lowered for bad in _FORBIDDEN_PATH):
        raise UnsafePathError
    if lowered.endswith(("/.", "/..")):
        raise UnsafePathError
    return path


@dataclass(frozen=True, slots=True)
class SignedRequest:
    method: str
    path: str
    canonical_query: str
    timestamp: str
    nonce: str
    key_id: str
    actor: str
    actor_name: str
    client_ip: str
    body_sha256: str

    def canonical(self) -> str:
        return "\n".join(
            (
                ALGORITHM,
                self.method,
                self.path,
                self.canonical_query,
                self.timestamp,
                self.nonce,
                self.key_id,
                self.actor,
                self.actor_name,
                self.client_ip,
                self.body_sha256,
            )
        )


def sign(key: Secret[bytes], request: SignedRequest) -> str:
    return hmac.new(key.reveal(), request.canonical().encode("utf-8"), hashlib.sha256).hexdigest()


def new_nonce() -> str:
    return base64.urlsafe_b64encode(secrets.token_bytes(16)).rstrip(b"=").decode("ascii")


def new_request_id() -> str:
    return secrets.token_hex(16)


class Signer:
    def __init__(
        self,
        key_id: str,
        key: Secret[bytes],
        clock: Callable[[], float] = time.time,
        nonce: Callable[[], str] = new_nonce,
    ) -> None:
        self._key_id = key_id
        self._key = key
        self._clock = clock
        self._nonce = nonce

    def headers(self, method: str, path: str, query: str, body: bytes) -> dict[str, str]:
        request = SignedRequest(
            method=method.upper(),
            path=check_path(path),
            canonical_query=canonical_query(query),
            timestamp=str(int(self._clock())),
            nonce=self._nonce(),
            key_id=self._key_id,
            actor=SCANNER_ACTOR,
            actor_name=NO_VALUE,
            client_ip=NO_VALUE,
            body_sha256=hashlib.sha256(body).hexdigest(),
        )
        return {
            "X-Doxland-Key-Id": request.key_id,
            "X-Doxland-Timestamp": request.timestamp,
            "X-Doxland-Nonce": request.nonce,
            "X-Doxland-Actor": request.actor,
            "X-Doxland-Actor-Name": request.actor_name,
            "X-Doxland-Client-Ip": request.client_ip,
            "X-Doxland-Signature": sign(self._key, request),
        }

    def __repr__(self) -> str:
        return f"Signer(key_id={self._key_id!r})"

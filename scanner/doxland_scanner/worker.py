import json
import resource
import signal
from multiprocessing.connection import Connection

from doxland_scanner.detectors import PASSES
from doxland_scanner.text import KINDS, MAX_CONTENT_BYTES, Document, normalized_length

MEMORY_LIMIT = 1 << 30
MAX_REQUEST = MAX_CONTENT_BYTES + 64
LOAD = b"L"
RUN = b"R"
FINGERPRINT = b"F"


def kind_code(kind: str | None) -> bytes:
    return bytes((0 if kind is None else KINDS.index(kind) + 1,))


def _load(payload: bytes) -> Document | None:
    if not payload or payload[0] > len(KINDS):
        return None
    kind = None if payload[0] == 0 else KINDS[payload[0] - 1]
    return Document(payload[1:].decode("utf-8"), kind)


def _limit_resources() -> None:
    _, hard = resource.getrlimit(resource.RLIMIT_AS)
    limit = MEMORY_LIMIT if hard == resource.RLIM_INFINITY else min(MEMORY_LIMIT, hard)
    resource.setrlimit(resource.RLIMIT_AS, (limit, limit))
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))


def handle(
    command: bytes, payload: bytes, doc: Document | None
) -> tuple[dict[str, object], Document | None]:
    if command == LOAD:
        loaded = _load(payload)
        return ({"error": "protocol"} if loaded is None else {"ok": True}), loaded
    if doc is None:
        return {"error": "protocol"}, None
    if command == RUN:
        family = PASSES.get(payload.decode("ascii"))
        if family is None:
            return {"error": "protocol"}, doc
        try:
            findings = family(doc)
        except Exception as exc:
            return {"error": type(exc).__name__}, doc
        return {"findings": [finding.to_json() for finding in findings]}, doc
    if command == FINGERPRINT:
        return {"length": normalized_length(doc.content)}, doc
    return {"error": "protocol"}, doc


def serve(conn: Connection) -> None:
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    _limit_resources()
    doc: Document | None = None
    while True:
        try:
            request = conn.recv_bytes(MAX_REQUEST)
        except EOFError, OSError:
            return
        try:
            response, doc = handle(request[:1], request[1:], doc)
        except UnicodeDecodeError, MemoryError:
            response, doc = {"error": "load"}, None
        conn.send_bytes(json.dumps(response, ensure_ascii=True).encode("ascii"))

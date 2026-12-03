import json
import re
from collections.abc import Mapping
from dataclasses import dataclass

from doxland_scanner.core import BLOB_HASH, PASTE_ID, STATUSES
from doxland_scanner.tracing import SpanContext, TraceOrigin, parse_traceparent

STREAM = "doxland:events"
GROUP = "scanner"
EVENT_TYPES = frozenset({"paste.created", "paste.updated", "paste.deleted"})
PHOTO_CREATED = "photo.created"
CREW_TEXT = "crew.text"
MAX_POSITION = 31
MAX_VERSION = 2**31 - 1
CREW_ID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", re.ASCII)
MAX_DATA = 4096
MAX_FIELD = 256
MAX_FIELDS = 16
FIELD_NAME = re.compile(r"[a-z][a-z0-9_]{0,31}", re.ASCII)
CHANGE = re.compile(r"[a-z][a-z_]{0,31}", re.ASCII)
MAX_REVISION = 100
ENTRY_ID = re.compile(r"[0-9]{1,20}-[0-9]{1,20}", re.ASCII)
OUTBOX_ID = re.compile(r"[0-9]{1,20}", re.ASCII)


class InvalidEventError(ValueError):
    pass


@dataclass(frozen=True, slots=True)
class Event:
    entry_id: str
    event_type: str
    paste_id: str
    outbox_id: str | None
    encrypted: bool | None
    blob_hash: str | None
    status: str | None
    trace: SpanContext | None = None
    trace_origin: TraceOrigin = TraceOrigin.ROOT
    change: str | None = None
    revision: int | None = None

    @property
    def scannable(self) -> bool:
        if self.event_type == "paste.created":
            return True
        if self.event_type != "paste.updated":
            return False
        if self.change == "revision":
            return self.revision is not None and self.status in {None, "active"}
        return self.restores

    @property
    def restores(self) -> bool:
        return (
            self.event_type == "paste.updated"
            and self.change in {None, "status"}
            and self.status == "active"
        )

    @property
    def target_revision(self) -> int | None:
        if self.event_type == "paste.created":
            return 1
        return self.revision if self.change == "revision" else None


@dataclass(frozen=True, slots=True)
class PhotoEvent:
    entry_id: str
    paste_id: str
    position: int
    trace: SpanContext | None = None
    trace_origin: TraceOrigin = TraceOrigin.ROOT
    event_type: str = PHOTO_CREATED


@dataclass(frozen=True, slots=True)
class CrewEvent:
    entry_id: str
    crew_id: str
    version: int
    trace: SpanContext | None = None
    trace_origin: TraceOrigin = TraceOrigin.ROOT
    event_type: str = CREW_TEXT


type AnyEvent = Event | PhotoEvent | CrewEvent


def decode_entry_id(raw: object) -> str:
    if isinstance(raw, bytes):
        try:
            text = raw.decode("ascii")
        except UnicodeDecodeError as exc:
            raise InvalidEventError from exc
    elif isinstance(raw, str):
        text = raw
    else:
        raise InvalidEventError
    if ENTRY_ID.fullmatch(text) is None:
        raise InvalidEventError
    return text


def _text(fields: Mapping[str, str], name: str, limit: int = MAX_FIELD) -> str:
    value = fields.get(name)
    if value is None or len(value) > limit:
        raise InvalidEventError
    return value


def _decode_fields(raw: object) -> dict[str, str]:
    if not isinstance(raw, Mapping) or len(raw) > MAX_FIELDS:
        raise InvalidEventError
    decoded: dict[str, str] = {}
    for key, value in raw.items():
        if not isinstance(key, bytes) or not isinstance(value, bytes) or len(value) > MAX_DATA:
            raise InvalidEventError
        try:
            name, text = key.decode("ascii"), value.decode("utf-8")
        except UnicodeDecodeError as exc:
            raise InvalidEventError from exc
        if FIELD_NAME.fullmatch(name) is None or name in decoded:
            raise InvalidEventError
        decoded[name] = text
    return decoded


def _trace(fields: Mapping[str, str]) -> tuple[SpanContext | None, TraceOrigin]:
    raw = fields.get("traceparent")
    if raw is None:
        return None, TraceOrigin.ROOT
    context = parse_traceparent(raw)
    return context, TraceOrigin.INVALID if context is None else TraceOrigin.STREAM


def _data(raw: str) -> dict[str, object]:
    try:
        parsed = json.loads(raw)
    except (ValueError, RecursionError) as exc:
        raise InvalidEventError from exc
    if not isinstance(parsed, dict):
        raise InvalidEventError
    return parsed


def _bounded(raw: object, low: int, high: int) -> int:
    if isinstance(raw, bool) or not isinstance(raw, int) or not low <= raw <= high:
        raise InvalidEventError
    return raw


def _revision(raw: object) -> int | None:
    if isinstance(raw, bool) or not isinstance(raw, int) or not 1 <= raw <= MAX_REVISION:
        return None
    return raw


def _change(raw: object) -> str | None:
    if raw is None:
        return None
    if not isinstance(raw, str) or CHANGE.fullmatch(raw) is None:
        raise InvalidEventError
    return raw


def _versioned(raw_fields: object) -> dict[str, str]:
    fields = _decode_fields(raw_fields)
    if _text(fields, "v") != "1":
        raise InvalidEventError
    return fields


def parse_event(entry_id: str, raw_fields: object) -> Event:
    return _paste_event(entry_id, _versioned(raw_fields))


def _paste_event(entry_id: str, fields: dict[str, str]) -> Event:
    paste_id = _text(fields, "paste_id")
    if PASTE_ID.fullmatch(paste_id) is None:
        raise InvalidEventError
    event_type = _text(fields, "type")
    if event_type not in EVENT_TYPES:
        event_type = "other"
    outbox_id = fields.get("outbox_id")
    if outbox_id is not None and OUTBOX_ID.fullmatch(outbox_id) is None:
        raise InvalidEventError
    data = _data(_text(fields, "data", MAX_DATA))
    if data.get("paste_id", paste_id) != paste_id:
        raise InvalidEventError
    encrypted = data.get("encrypted")
    if event_type == "paste.created" and not isinstance(encrypted, bool):
        raise InvalidEventError
    blob_hash = data.get("blob_hash")
    status = data.get("status")
    change = _change(data.get("change")) if event_type == "paste.updated" else None
    revision = _revision(data.get("revision"))
    if change == "revision" and (revision is None or not isinstance(encrypted, bool)):
        raise InvalidEventError
    trace, origin = _trace(fields)
    return Event(
        entry_id=entry_id,
        event_type=event_type,
        paste_id=paste_id,
        outbox_id=outbox_id,
        encrypted=encrypted if isinstance(encrypted, bool) else None,
        blob_hash=blob_hash
        if isinstance(blob_hash, str) and BLOB_HASH.fullmatch(blob_hash)
        else None,
        status=status if isinstance(status, str) and status in STATUSES else None,
        trace=trace,
        trace_origin=origin,
        change=change,
        revision=revision if change == "revision" else None,
    )


def _photo_event(entry_id: str, fields: dict[str, str]) -> PhotoEvent:
    paste_id = _text(fields, "paste_id")
    if PASTE_ID.fullmatch(paste_id) is None:
        raise InvalidEventError
    data = _data(_text(fields, "data", MAX_DATA))
    if set(data) != {"paste_id", "position"} or data["paste_id"] != paste_id:
        raise InvalidEventError
    trace, origin = _trace(fields)
    return PhotoEvent(
        entry_id=entry_id,
        paste_id=paste_id,
        position=_bounded(data["position"], 0, MAX_POSITION),
        trace=trace,
        trace_origin=origin,
    )


def _crew_event(entry_id: str, fields: dict[str, str]) -> CrewEvent:
    crew_id = _text(fields, "crew_id")
    if CREW_ID.fullmatch(crew_id) is None or "paste_id" in fields:
        raise InvalidEventError
    data = _data(_text(fields, "data", MAX_DATA))
    if set(data) != {"crew_id", "version"} or data["crew_id"] != crew_id:
        raise InvalidEventError
    trace, origin = _trace(fields)
    return CrewEvent(
        entry_id=entry_id,
        crew_id=crew_id,
        version=_bounded(data["version"], 1, MAX_VERSION),
        trace=trace,
        trace_origin=origin,
    )


def parse_entry(entry_id: str, raw_fields: object) -> AnyEvent:
    fields = _versioned(raw_fields)
    kind = fields.get("type")
    if kind == PHOTO_CREATED:
        return _photo_event(entry_id, fields)
    if kind == CREW_TEXT:
        return _crew_event(entry_id, fields)
    return _paste_event(entry_id, fields)

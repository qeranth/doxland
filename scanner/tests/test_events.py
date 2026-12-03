import json

import pytest

from doxland_scanner.events import (
    CrewEvent,
    Event,
    InvalidEventError,
    PhotoEvent,
    decode_entry_id,
    parse_entry,
    parse_event,
)
from doxland_scanner.tracing import TraceOrigin
from tests.helpers import BLOB

PASTE = "Ab3dE5gH9jK1"


def _fields(**changes: object) -> dict[bytes, bytes]:
    data: dict[str, object] = {
        "paste_id": PASTE,
        "blob_hash": BLOB,
        "visibility": "public",
        "encrypted": False,
        "burn_after_read": False,
        "has_password": False,
        "size_bytes": 9,
        "syntax": "python",
        "created_at": "2026-10-31T09:00:00Z",
    }
    fields: dict[str, object] = {
        "type": "paste.created",
        "v": "1",
        "paste_id": PASTE,
        "at": "2026-10-31T09:00:00Z",
        "outbox_id": "42",
        "data": data,
    }
    for key, value in changes.items():
        if key.startswith("data_"):
            data[key[5:]] = value
        else:
            fields[key] = value
    encoded = {key: json.dumps(value) if key == "data" else value for key, value in fields.items()}
    return {key.encode(): str(value).encode() for key, value in encoded.items()}


def test_created_event() -> None:
    event = parse_event("1793426600000-0", _fields())
    assert event.event_type == "paste.created"
    assert event.paste_id == PASTE
    assert event.blob_hash == BLOB
    assert event.encrypted is False
    assert event.outbox_id == "42"
    assert event.scannable


def test_updated_and_deleted_events() -> None:
    restored = parse_event(
        "1-0", _fields(type="paste.updated", data_change="status", data_status="active")
    )
    assert restored.scannable
    hidden = parse_event(
        "1-1", _fields(type="paste.updated", data_change="status", data_status="hidden")
    )
    assert not hidden.scannable
    deleted = parse_event("1-2", _fields(type="paste.deleted", data_reason="burned"))
    assert not deleted.scannable
    other = parse_event("1-3", _fields(type="paste.renamed"))
    assert other.event_type == "other"
    assert not other.scannable


def test_hint_fields_are_dropped_when_malformed() -> None:
    event = parse_event("1-0", _fields(data_blob_hash="../../etc", data_status="weird"))
    assert event.blob_hash is None
    assert event.status is None


@pytest.mark.parametrize(
    "fields",
    [
        _fields(v="2"),
        _fields(paste_id="short"),
        _fields(paste_id="Ab3dE5gH9jK1\n"),
        _fields(outbox_id="-1"),
        _fields(data_paste_id="Zz3dE5gH9jK1"),
        _fields(data_encrypted="no"),
        {k: v for k, v in _fields().items() if k != b"data"},
        {**_fields(), b"data": b"{not json"},
        {**_fields(), b"data": b"[]"},
        {**_fields(), b"data": b"[" * 4000},
        {**_fields(), b"type": b"\xff"},
        {**_fields(), b"data": b"x" * 5000},
        {b"type": "paste.created"},
        "not a mapping",
        {f"k{i}".encode(): b"v" for i in range(20)},
    ],
)
def test_invalid_entries(fields: object) -> None:
    with pytest.raises(InvalidEventError):
        parse_event("1-0", fields)


@pytest.mark.parametrize("raw", [b"1-0", "1793426600000-12"])
def test_entry_ids(raw: object) -> None:
    assert decode_entry_id(raw) in {"1-0", "1793426600000-12"}


@pytest.mark.parametrize("raw", [b"1", "a-b", b"\xff-1", 5, "1-0 ", "0" * 21 + "-0"])
def test_invalid_entry_ids(raw: object) -> None:
    with pytest.raises(InvalidEventError):
        decode_entry_id(raw)


def test_traceparent_field_continues_a_trace() -> None:
    parent = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"
    event = parse_event("1-0", {**_fields(), b"traceparent": parent.encode()})
    assert event.trace is not None
    assert event.trace.trace_id == "4bf92f3577b34da6a3ce929d0e0e4736"
    assert event.trace_origin is TraceOrigin.STREAM
    invalid = parse_event("1-0", {**_fields(), b"traceparent": b"00-zz-zz-01"})
    assert invalid.trace is None
    assert invalid.trace_origin is TraceOrigin.INVALID
    absent = parse_event("1-0", _fields())
    assert absent.trace is None
    assert absent.trace_origin is TraceOrigin.ROOT


@pytest.mark.parametrize(
    "extra",
    [{b"Type": b"x"}, {b"bad-name": b"x"}, {"İd".encode(): b"x"}, {b"a" * 40: b"x"}, {b"": b"x"}],
)
def test_field_names_are_validated(extra: dict[bytes, bytes]) -> None:
    with pytest.raises(InvalidEventError):
        parse_event("1-0", {**_fields(), **extra})


CREW = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"


def _photo_fields(**changes: object) -> dict[bytes, bytes]:
    fields: dict[str, object] = {
        "type": "photo.created",
        "v": "1",
        "paste_id": PASTE,
        "data": json.dumps({"paste_id": PASTE, "position": 3}),
    }
    fields.update(changes)
    return {key.encode(): str(value).encode() for key, value in fields.items()}


def _crew_fields(**changes: object) -> dict[bytes, bytes]:
    fields: dict[str, object] = {
        "type": "crew.text",
        "v": "1",
        "crew_id": CREW,
        "data": json.dumps({"crew_id": CREW, "version": 7}),
    }
    fields.update(changes)
    return {key.encode(): str(value).encode() for key, value in fields.items()}


def test_photo_and_crew_entries() -> None:
    photo = parse_entry("5-0", _photo_fields())
    assert isinstance(photo, PhotoEvent)
    assert (photo.paste_id, photo.position, photo.event_type) == (PASTE, 3, "photo.created")
    crew = parse_entry("5-1", _crew_fields())
    assert isinstance(crew, CrewEvent)
    assert (crew.crew_id, crew.version, crew.event_type) == (CREW, 7, "crew.text")
    paste = parse_entry("5-2", _fields())
    assert isinstance(paste, Event)
    assert paste.paste_id == PASTE


@pytest.mark.parametrize(
    "fields",
    [
        _photo_fields(data=json.dumps({"paste_id": PASTE, "position": 32})),
        _photo_fields(data=json.dumps({"paste_id": PASTE, "position": -1})),
        _photo_fields(data=json.dumps({"paste_id": PASTE, "position": True})),
        _photo_fields(data=json.dumps({"paste_id": PASTE, "position": "1"})),
        _photo_fields(data=json.dumps({"paste_id": "Zz3dE5gH9jK1", "position": 1})),
        _photo_fields(data=json.dumps({"paste_id": PASTE, "position": 1, "att": "x"})),
        _photo_fields(paste_id="short"),
        _photo_fields(v="2"),
        _crew_fields(data=json.dumps({"crew_id": CREW, "version": 0})),
        _crew_fields(data=json.dumps({"crew_id": CREW, "version": 2**31})),
        _crew_fields(data=json.dumps({"crew_id": CREW.upper(), "version": 1})),
        _crew_fields(
            crew_id=CREW.upper(), data=json.dumps({"crew_id": CREW.upper(), "version": 1})
        ),
        _crew_fields(paste_id=PASTE),
        _crew_fields(data="[]"),
    ],
)
def test_malformed_photo_and_crew_entries_are_refused(fields: dict[bytes, bytes]) -> None:
    with pytest.raises(InvalidEventError):
        parse_entry("1-0", fields)

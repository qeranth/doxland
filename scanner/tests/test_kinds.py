import io
import json

import pytest

from doxland_scanner.config import LogLevel
from doxland_scanner.core import parse_target
from doxland_scanner.detectors import FAMILIES, pii
from doxland_scanner.events import Event
from doxland_scanner.findings import Finding
from doxland_scanner.logs import Telemetry, configure
from doxland_scanner.metrics import ScannerMetrics
from doxland_scanner.pool import DetectorPool
from doxland_scanner.processor import Processor, Result
from doxland_scanner.text import KINDS, Document
from tests.helpers import BLOB, EMPTY_TITLE, TODAY, FakeCore, StoredPaste, joined, tc_identity
from tests.test_identity_context import NIKS
from tests.test_processor import MemoryStore

PASTE = "Kind00000001"
NIK_TABLE = "nik,score\n" + "\n".join(f"{nik},{index * 7}" for index, nik in enumerate(NIKS)) + "\n"
SAMPLES = (
    joined("token: ", "gh", "p_", "aB3dE5fG7hJ9kL1mN3pQ5rS7tU9vW1xY3z5A", "\n"),
    joined("key = ", "AKIA", "Q7RTZ2KD5M3XWP4N", "\nhttps://bit.ly/abc\n"),
    '<a href="javascript:alert(document.cookie)">x</a>\n',
    "BUY NOW cheap pills\n" * 55,
    "\n".join(f"kayit {tc_identity(f'{123456780 + i * 7919:09d}')}" for i in range(5)),
    "\n".join(f"NIK: {nik}" for nik in NIKS),
    "nik,nama,alamat\n"
    + "\n".join(f"{nik},Budi {i},Jl. Merdeka {i}" for i, nik in enumerate(NIKS))
    + "\n",
    NIK_TABLE,
    "def f(x):\n    return x\n" + "\n".join(f"# NIK: {nik}" for nik in NIKS),
)


def _body(kind: object) -> dict[str, object]:
    return {
        "paste_id": PASTE,
        "blob_hash": BLOB,
        "status": "active",
        "visibility": "public",
        "content": "hello",
        "blocklist": {"exact": False, "normalized": False},
        "kind": kind,
        "revision": 1,
        "title": "",
        "title_tag": EMPTY_TITLE,
        "content_tag": BLOB,
    }


def _findings(text: str, kind: str | None) -> list[str]:
    doc = Document(text, kind)
    detected: list[Finding] = []
    for name, family in FAMILIES.items():
        detected.extend(pii.scan(doc, TODAY) if name == "pii" else family(doc))
    return sorted(json.dumps(finding.to_json(), sort_keys=True) for finding in detected)


@pytest.mark.parametrize("kind", KINDS)
def test_every_kind_of_the_closed_list_is_read(kind: str) -> None:
    assert parse_target(_body(kind), PASTE).kind == kind


@pytest.mark.parametrize(
    "kind", [None, "", "TEXT", "profile", "person", "leak", " text", 1, True, ["text"], {"k": 1}]
)
def test_any_other_kind_counts_as_none(kind: object) -> None:
    target = parse_target(_body(kind), PASTE)
    assert target.kind is None
    assert target.content == "hello"


def test_a_missing_kind_counts_as_none() -> None:
    body = _body(None)
    del body["kind"]
    assert parse_target(body, PASTE).kind is None


def test_data_kind_reads_table_headers_as_column_labels() -> None:
    assert "pii.national_id" in {json.loads(f)["detector"] for f in _findings(NIK_TABLE, "data")}
    for kind in (None, "text", "code", "mixed", "log"):
        assert "pii.national_id" not in {
            json.loads(f)["detector"] for f in _findings(NIK_TABLE, kind)
        }


def test_data_kind_still_needs_a_known_header() -> None:
    plain = "kode,score\n" + "\n".join(f"{nik},{i}" for i, nik in enumerate(NIKS)) + "\n"
    assert _findings(plain, "data") == _findings(plain, None)
    assert pii.table_header("nik", data=True) is None
    assert pii.table_header("kode,score", data=True) is None
    header = pii.table_header("nik;score", data=True)
    assert header is not None
    assert header[0] == ";"
    assert header[1] == {0: "national_id"}
    assert pii.table_header("nik;score") is None


def _table_marks(text: str, kind: str | None) -> set[tuple[int, str, str]]:
    found = pii.Collected(TODAY)
    pii._collect_tables(Document(text, kind), found)
    return found.profile.marked


def test_a_data_header_cannot_swallow_a_table_found_without_the_kind() -> None:
    table = "name,birth date,city,country;x\n" + "".join(
        f"Budi Santoso,1990-01-{day:02d},Jakarta,Indonesia;y\n" for day in range(1, 13)
    )
    decoy = "name;x\n" + table
    baseline = _table_marks(decoy, None)
    assert len(baseline) == 36
    for kind in KINDS:
        assert baseline <= _table_marks(decoy, kind)


@pytest.mark.parametrize("text", SAMPLES)
@pytest.mark.parametrize("kind", KINDS)
def test_no_kind_suppresses_or_lowers_a_finding(text: str, kind: str) -> None:
    baseline = _findings(text, None)
    with_kind = _findings(text, kind)
    assert set(baseline) <= set(with_kind)
    if kind != "data":
        assert with_kind == baseline


def _processor(core: FakeCore, pool: DetectorPool) -> tuple[Processor, io.StringIO]:
    stream = io.StringIO()
    telemetry = Telemetry(ScannerMetrics(), configure(LogLevel.DEBUG, stream))
    return Processor(core.client(), MemoryStore(), pool, telemetry), stream


@pytest.mark.asyncio
@pytest.mark.parametrize(
    ("kind", "result"),
    [("data", Result.FLAGGED), ("text", Result.CLEAN), (None, Result.CLEAN), ("dox", Result.CLEAN)],
)
async def test_processor_passes_the_kind_to_the_detectors(
    pool: DetectorPool, kind: object, result: Result
) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste(NIK_TABLE, kind=kind)
    processor, stream = _processor(core, pool)
    scanned = await processor.process(Event("1-0", "paste.created", PASTE, "1", False, BLOB, None))
    expected = kind if kind in KINDS else None
    assert (scanned.result, scanned.kind) == (result, expected)
    assert ("pii.national_id" in core.detectors(PASTE)) is (result is Result.FLAGGED)
    lines = [json.loads(line) for line in stream.getvalue().splitlines()]
    scanned_lines = [line for line in lines if line.get("msg") == "paste scanned"]
    assert [line["kind"] for line in scanned_lines] == [expected or "none"]
    assert NIKS[0] not in stream.getvalue()

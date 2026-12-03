import json

from doxland_scanner.detectors import pii
from doxland_scanner.findings import Finding
from doxland_scanner.text import Document
from tests.helpers import TODAY, complete_identity

NIKS = [
    "3171074503900001",
    "3275011203880004",
    "3578062708920003",
    "1271055010850002",
    "5171031506910006",
]
CNICS = [
    "42101-4829163-5",
    "61101-9374625-8",
    "35201-5820471-3",
    "17301-8462039-4",
    "54400-2938471-2",
]
NINOS = ["JH 41 82 63 D", "KC 83 20 57 A", "PR 29 64 18 B", "TW 70 35 92 C", "ZE 15 48 36 A"]


def _kr_post_2020(head: str) -> str:
    valid = complete_identity("kr_rrn", head)
    return head + str((int(valid[-1]) + 3) % 10)


KRS = [
    _kr_post_2020(head)
    for head in ("210315482916", "220704391827", "230119573904", "211230481935", "240602372819")
]


def _national(text: str) -> Finding | None:
    return {finding.detector: finding for finding in pii.scan(Document(text), TODAY)}.get(
        "pii.national_id"
    )


def _kinds(finding: Finding) -> str:
    return json.dumps(finding.to_json(), ensure_ascii=False)


def test_identity_columns_of_a_table_vouch_their_cells() -> None:
    rows = "\n".join(f"{nik},Budi {index},Jl. Merdeka {index}" for index, nik in enumerate(NIKS))
    finding = _national(f"nik,nama,alamat\n{rows}\n")
    assert finding is not None
    assert "ID NIK" in _kinds(finding)
    assert _national(f"kode,nama,alamat\n{rows}\n") is None


def test_a_label_on_its_own_line_vouches_the_next_line() -> None:
    vertical = "\n\n".join(f"Nama\nBudi {index}\nNIK\n{nik}" for index, nik in enumerate(NIKS))
    assert _national(vertical) is not None
    distant = "\n".join(f"NIK {'x' * 90} {nik}" for nik in NIKS)
    assert _national(distant) is None
    before = "\n".join(f"{nik} is not a nik" for nik in NIKS)
    assert _national(before) is None


def test_labelled_identity_numbers_of_the_new_kinds_are_flagged() -> None:
    korean = "\n".join(f"주민등록번호: {value}" for value in KRS)
    finding = _national(korean)
    assert finding is not None
    assert "KR RRN" in _kinds(finding)
    labelled_nik = "\n".join(f"NIK: {nik}" for nik in NIKS)
    assert _national(labelled_nik) is not None


def test_distinctive_formats_count_without_a_label() -> None:
    for values, display in (
        ([f"{v[:6]}-{v[6:]}" for v in KRS], "KR RRN"),
        (CNICS, "PK CNIC"),
        (NINOS, "GB NINO"),
        ([f"{n[:2]}.{n[2:4]}.{n[4:6]}.{n[6:12]}.{n[12:]}" for n in NIKS], "ID NIK"),
    ):
        finding = _national("\n".join(values))
        assert finding is not None, display
        assert display in _kinds(finding)
        rendered = _kinds(finding)
        for value in values:
            assert value not in rendered


def test_bare_numbers_without_context_are_not_flagged() -> None:
    assert _national("\n".join(KRS)) is None
    assert _national("\n".join(value.replace("-", "") for value in CNICS)) is None
    assert _national("\n".join(value.replace(" ", "") for value in NINOS)) is None
    assert _national("\n".join(NIKS)) is None


def test_documentation_examples_never_make_a_dump() -> None:
    examples = [
        "CNIC: 35202-1234567-1",
        "CNIC: 12345-1234567-1",
        "NINO: AB 12 34 56 C",
        "NINO: QQ 12 34 56 C",
        "주민등록번호: 900101-1234567",
        "NIK: 3201010101010001",
    ]
    assert _national("\n".join(examples)) is None

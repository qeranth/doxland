import re
from typing import cast

import pytest

from doxland_scanner.findings import (
    MAX_EVIDENCE,
    CountEvidence,
    EvidenceBuilder,
    Finding,
    FlagType,
    InvalidFindingError,
    LineEvidence,
    Severity,
    finding_from_json,
)
from doxland_scanner.text import (
    OVERLAP,
    WINDOW,
    Document,
    fold_digits,
    fold_lexical,
    mask_digits,
    mask_email,
    mask_name,
    mask_secret,
    normalized_length,
    sanitize,
)

WORD = re.compile(r"needle")


def _finding(**changes: object) -> dict[str, object]:
    raw: dict[str, object] = {
        "detector": "secret.jwt",
        "flag_type": "secret_leak",
        "severity": "low",
        "summary": "JSON Web Token",
        "evidence": [{"line": 1, "excerpt": "eyJh****abcd"}],
    }
    raw.update(changes)
    return raw


def test_finding_round_trip() -> None:
    finding = finding_from_json(_finding())
    assert finding.to_json() == _finding()
    assert finding.to_flag("Ab3dE5gH9jK1", "ab" * 32)["paste_id"] == "Ab3dE5gH9jK1"


@pytest.mark.parametrize(
    "raw",
    [
        _finding(detector="Secret.JWT"),
        _finding(detector="secret..jwt"),
        _finding(detector="a" * 65),
        _finding(flag_type="doxing"),
        _finding(severity="urgent"),
        _finding(summary=""),
        _finding(summary="x" * 201),
        _finding(evidence=[]),
        _finding(evidence=[{"line": 1, "excerpt": "x"}] * (MAX_EVIDENCE + 1)),
        _finding(evidence=[{"line": 0, "excerpt": "x"}]),
        _finding(evidence=[{"line": True, "excerpt": "x"}]),
        _finding(evidence=[{"line": 1, "excerpt": "x" * 121}]),
        _finding(evidence=[{"line": 1, "excerpt": ""}]),
        _finding(evidence=[{"count": 1, "sample": "x", "line": 1}]),
        _finding(evidence=[{"count": -1, "sample": "x"}]),
        _finding(evidence="x"),
        {**_finding(), "extra": 1},
        [],
    ],
)
def test_invalid_findings_are_rejected(raw: object) -> None:
    with pytest.raises(InvalidFindingError):
        finding_from_json(raw)


def test_evidence_builder_caps_items_and_counts_the_rest() -> None:
    builder = EvidenceBuilder()
    for line in range(1, 26):
        builder.add(line, f"item {line}")
    builder.add(3, "item 3")
    evidence = builder.build()
    assert builder.total == 25
    assert len(evidence) == MAX_EVIDENCE
    assert evidence[-1] == CountEvidence(25, "item 1")
    assert all(isinstance(item, LineEvidence) for item in evidence[:-1])


def test_evidence_builder_dedupes_on_key() -> None:
    builder = EvidenceBuilder()
    builder.add(1, "same mask", key="first")
    builder.add(1, "same mask", key="second")
    builder.add(1, "same mask", key="first")
    assert builder.total == 2


def test_finding_rejects_non_enum_values() -> None:
    with pytest.raises(InvalidFindingError):
        Finding("spam.x", cast(FlagType, "spam"), Severity.LOW, "s", (CountEvidence(1, "x"),))


@pytest.mark.parametrize(
    ("value", "expected"),
    [
        ("AKIAIOSFODNN7EXAMPLE", "AKIA************MPLE"),
        ("abcdefghijklmnopqrstuvwxyz0123456789" * 3, "abcd" + "*" * 40 + "6789"),
        ("abcdefghijklmn", "abcd**********"),
        ("short", "*****"),
        ("ab", "****"),
    ],
)
def test_mask_secret(value: str, expected: str) -> None:
    masked = mask_secret(value)
    assert masked == expected
    assert value not in masked or len(value) < 4


def test_masks_hide_personal_data() -> None:
    assert mask_email("alice.smith", "Example.ORG") == "a***@example.org"
    assert mask_digits("4111222233334444") == "************4444"
    assert mask_digits("1234") == "****"
    assert mask_digits("1234567") == "*******"
    assert mask_digits("12345678") == "****5678"
    assert mask_digits("33000610051978645784132", "TR") == "TR*******************4132"
    assert mask_name("alice") == "a***"
    assert mask_name("") == "***"


@pytest.mark.parametrize(
    ("raw", "expected"),
    [
        ("plain text", "plain text"),
        ("bidi \u202egnp.exe", "bidi gnp.exe"),
        ("zero\u200bwidth", "zerowidth"),
        ("nul\x00byte", "nulbyte"),
        ("line\nbreak\r", "linebreak"),
        ("tab\tand\u00a0nbsp", "tab and nbsp"),
        ("many     spaces", "many spaces"),
        ("isolate\u2066x\u2069", "isolatex"),
    ],
)
def test_sanitize_strips_controls(raw: str, expected: str) -> None:
    assert sanitize(raw) == expected


def test_sanitize_truncates() -> None:
    text = sanitize("x" * 500)
    assert len(text) == 120
    assert text.endswith("...")


def test_document_windows_long_lines() -> None:
    line = "a" * (WINDOW * 2) + "needle" + "b" * 100
    doc = Document("first\n" + line + "\nlast needle\n")
    windows = [chunk for chunk in doc.chunks if chunk.line == 2]
    assert len(windows) >= 2
    assert all(len(chunk.text) <= WINDOW for chunk in doc.chunks)
    assert windows[1].text.startswith(line[WINDOW - OVERLAP : WINDOW - OVERLAP + 10])
    lines = sorted({line_no for line_no, _ in doc.matches(WORD)})
    assert lines == [2, 3]


def test_document_line_numbers_across_blocks() -> None:
    body = "\n".join(f"line {i} needle" if i % 1000 == 0 else f"line {i}" for i in range(1, 20001))
    doc = Document(body)
    assert len(doc.chunks) > 1
    assert [line for line, _ in doc.matches(WORD)] == list(range(1000, 20001, 1000))


def test_document_handles_crlf_and_counts_nonempty_lines() -> None:
    doc = Document("a\r\n\r\n  \r\nb\r\n")
    assert doc.lines == ["a", "", "  ", "b", ""]
    assert doc.nonempty_lines == 2


def test_normalized_length_follows_core_normalization() -> None:
    assert normalized_length("hello\nworld") == 11
    variants = [
        "\n\nhello  \r\nworld\t\n\n",
        "hello\rworld",
        "hello\r\nworld   ",
    ]
    assert all(normalized_length(text) == 11 for text in variants)
    assert normalized_length("cafe\u0301") == normalized_length("caf\u00e9") == 5
    assert normalized_length(" \n\t\n") == 0
    assert normalized_length("hello\n\nworld") == 12


@pytest.mark.parametrize(
    ("raw", "expected"),
    [
        ("Doğum Tarihi", "dogum tarihi"),
        ("CANLI BAHİS", "canli bahis"),
        ("Straße", "strasse"),
        ("Ёлка Йод", "елка иод"),
        ("ＡＢＣ：１２３", "abc:123"),
        ("٠١٢٣٤٥٦٧٨٩", "0123456789"),
        ("۱۳۶۹/۰۵/۱۲", "1369/05/12"),
        ("१२३ ১২৩ ๑๒๓", "123 123 123"),
        ("شرط\u200cبندی", "شرط بندی"),
        ("كلمة يمنى", "کلمه یمنی"),
        ("أحمد إبراهيم آمنة", "احمد ابراهیم امنه"),
        ("ngày sinh", "ngay sinh"),
        ("생년월일", "생년월일"),
        ("ガイド", "ガイド"),
        ("plain ascii TEXT", "plain ascii text"),
    ],
)
def test_lexical_folding(raw: str, expected: str) -> None:
    assert fold_lexical(raw) == expected
    assert fold_lexical(fold_lexical(raw)) == fold_lexical(raw)


def test_digit_folding_keeps_length_and_case() -> None:
    raw = "Tel: ٠٥٣٢ ١٢٣ ٤٥ ٦٧ – Ünal ３.１４"
    folded = fold_digits(raw)
    assert folded == "Tel: 0532 123 45 67 – Ünal 3.14"
    assert len(folded) == len(raw)
    assert fold_digits("ascii 123") == "ascii 123"


def test_views_keep_line_numbers() -> None:
    content = "first\nİSİM: Ayşe\n\u0661\u0662\u0663\n" + "x" * (WINDOW * 2) + "\nlast ٤٥\n"
    doc = Document(content)
    for view in (doc.lexical, doc.numeric):
        assert len(view.lines) == len(doc.lines)
    assert doc.numeric.lines[2] == "123"
    assert doc.lexical.lines[1] == "isim: ayse"
    assert [line for line, _ in doc.numeric.matches(re.compile("45"))] == [5]
    ascii_doc = Document("only ascii\n")
    assert ascii_doc.numeric is ascii_doc
    assert Document("only ascii").lexical.content == "only ascii"

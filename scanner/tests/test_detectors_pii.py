import json

import pytest

from doxland_scanner.detectors import identity, pii
from doxland_scanner.findings import Finding, Severity
from doxland_scanner.text import Document
from tests.helpers import luhn_complete, make_iban, tc_identity


def _scan(text: str) -> dict[str, Finding]:
    return {finding.detector: finding for finding in pii.scan(Document(text))}


def _identities(count: int) -> list[str]:
    return [tc_identity(f"{123456780 + i * 7919:09d}") for i in range(count)]


def _cards(count: int) -> list[str]:
    return [luhn_complete(f"45320151{i:07d}") for i in range(count)]


def _rendered(finding: Finding) -> str:
    return json.dumps(finding.to_json(), ensure_ascii=False)


def test_checksum_helpers() -> None:
    assert identity.valid_tr_identity("10000000146")
    assert not identity.valid_tr_identity("10000000147")
    assert not identity.valid_tr_identity("11111111111")
    assert identity.luhn("4532015112830366")
    assert not identity.luhn("4532015112830367")
    assert pii.valid_iban("GB82 WEST 1234 5698 7654 32") == "GB82WEST12345698765432"
    assert pii.valid_iban("GB82 WEST 1234 5698 7654 33") is None
    assert pii.valid_card("4111 1111 1111 1111") is None
    assert pii.valid_card("1793426600123") is None
    assert pii.valid_card("4532 0151 1283 0366") == "4532015112830366"
    assert pii.valid_ssn("123", "45", "6780")
    assert not pii.valid_ssn("123", "45", "6789")
    assert not pii.valid_ssn("666", "45", "6789")
    assert not pii.valid_ssn("900", "45", "6789")


def test_tr_identity_dump() -> None:
    numbers = _identities(5)
    finding = _scan("\n".join(f"kayit {n}" for n in numbers))["pii.tr_identity"]
    assert finding.severity is Severity.HIGH
    assert finding.evidence[0].to_json()["count"] == 5
    text = _rendered(finding)
    assert all(n not in text for n in numbers)
    assert f"*******{numbers[0][-4:]}" in text


def test_checksums_must_dominate_random_numbers() -> None:
    noise = [f"{10000000000 + i * 7_654_321:011d}" for i in range(2000)]
    assert sum(identity.valid_tr_identity(n) for n in noise) >= 5
    assert "pii.tr_identity" not in _scan("\n".join(noise))
    cards = [f"4532{i * 104_729:012d}" for i in range(400)]
    assert sum(pii.valid_card(c) is not None for c in cards) >= 3
    assert "pii.card_numbers" not in _scan("\n".join(cards))
    mixed = "\n".join(_identities(6) + noise[:4])
    assert "pii.tr_identity" in _scan(mixed)


def test_tr_identity_thresholds_and_checksums() -> None:
    assert "pii.tr_identity" not in _scan("\n".join(_identities(4)))
    invalid = [str(int(n) + 1) for n in _identities(10)]
    assert "pii.tr_identity" not in _scan("\n".join(invalid))
    assert "pii.tr_identity" not in _scan("\n".join(f"{n}9" for n in _identities(10)))


def test_card_dump() -> None:
    cards = _cards(3)
    text = "\n".join(f"{c[:4]} {c[4:8]} {c[8:12]} {c[12:]}" for c in cards)
    finding = _scan(text)["pii.card_numbers"]
    assert finding.severity is Severity.HIGH
    assert all(card not in _rendered(finding) for card in cards)
    assert "pii.card_numbers" not in _scan("\n".join(_cards(2)))
    stamps = "\n".join(str(1793426600000 + i * 37) for i in range(200))
    assert "pii.card_numbers" not in _scan(stamps)
    tests = "4111111111111111\n4242424242424242\n5555555555554444\n"
    assert "pii.card_numbers" not in _scan(tests)


def test_iban_dump() -> None:
    ibans = [make_iban("TR", f"00061{i:017d}") for i in range(3)]
    finding = _scan("\n".join(ibans))["pii.iban"]
    assert finding.severity is Severity.HIGH
    rendered = _rendered(finding)
    assert all(iban not in rendered for iban in ibans)
    assert "TR**" in rendered
    broken = [iban[:-1] + ("0" if iban[-1] != "0" else "1") for iban in ibans]
    assert "pii.iban" not in _scan("\n".join(broken))


def test_email_dump_and_exclusions() -> None:
    emails = [f"user.{i}@mail{i % 4}.example-mail.org" for i in range(20)]
    finding = _scan(", ".join(emails))["pii.email_dump"]
    assert finding.severity is Severity.MEDIUM
    rendered = _rendered(finding)
    assert "u***@mail0.example-mail.org" in rendered
    assert "user.0@" not in rendered
    assert "pii.email_dump" not in _scan(", ".join(emails[:19]))
    noise = ", ".join(
        [f"a{i}@example.com" for i in range(30)]
        + [f"logo{i}@2x.png" for i in range(30)]
        + [f"pkg{i}@1.2.3" for i in range(30)]
    )
    assert "pii.email_dump" not in _scan(noise)


def test_phone_dump() -> None:
    phones = [f"+90 532 {100 + i:03d} {10 + i % 80:02d} {20 + i % 70:02d}" for i in range(12)]
    phones += [f"0505{1000000 + i * 37:07d}" for i in range(8)]
    finding = _scan("\n".join(phones))["pii.phone_dump"]
    assert finding.severity is Severity.MEDIUM
    assert "+90 532" not in _rendered(finding)
    assert "pii.phone_dump" not in _scan("\n".join(phones[:19]))
    stamps = "\n".join(f"ts {1793426600 + i}" for i in range(50))
    assert "pii.phone_dump" not in _scan(stamps)


def test_combo_list() -> None:
    lines = [f"user{i}@mail.example-mail.org:Passw0rd{i}!" for i in range(10)]
    lines += [f"gamer_{i}|hunter{i}x" for i in range(10)]
    finding = _scan("\n".join(lines))["pii.combo_list"]
    assert finding.severity is Severity.HIGH
    rendered = _rendered(finding)
    assert "Passw0rd" not in rendered
    assert "hunter" not in rendered
    assert "u***@mail.example-mail.org:********" in rendered
    assert "pii.combo_list" not in _scan("\n".join(lines[:19]))


def test_combo_ignores_configuration_lines() -> None:
    config = "\n".join(
        [f"key{i}: value{i}" for i in range(30)]
        + [f"setting{i}=enabled" for i in range(30)]
        + [f"http:{i}" for i in range(30)]
        + [f"port:{8000 + i}" for i in range(30)]
    )
    assert "pii.combo_list" not in _scan(config)


def test_profile_records_are_flagged_without_data() -> None:
    identity = _identities(1)[0]
    record = (
        "Ad Soyad: Example Person\n"
        f"TC: {identity}\n"
        "Do\u011fum Tarihi: 12.03.1990\n"
        "Anne Ad\u0131: Example\n"
        "Adres: Atat\u00fcrk Mahallesi G\u00fcl Sokak No: 5 Daire 3\n"
        "Tel: +90 532 123 45 67\n"
    )
    finding = _scan(record)["pii.profile"]
    assert finding.severity is Severity.HIGH
    rendered = _rendered(finding)
    for secret in (identity, "12.03.1990", "Example", "G\u00fcl", "532 123"):
        assert secret not in rendered
    assert finding.evidence[1].to_json()["sample"] == "highest combination score"
    categories = str(finding.evidence[2].to_json()["excerpt"])
    assert {"address", "birth_date", "name", "national_id", "parent_name", "phone"} <= set(
        categories.split(", ")
    )


def test_three_english_records_are_high() -> None:
    records = "\n\n".join(
        f"Full name: Person {i}\nDOB: 1985-0{i + 1}-1{i}\nAddress: {10 + i} Oak Street\n"
        f"email: person{i}@mail.example-mail.org\nSSN: 123-45-67{80 + i}"
        for i in range(3)
    )
    finding = _scan(records)["pii.profile"]
    assert finding.severity is Severity.HIGH
    assert finding.evidence[0].to_json()["count"] == 3


def test_one_record_per_line_dumps_count_every_line() -> None:
    identities = _identities(12)
    lines = "\n".join(
        f"Ad Soyad: Person {i} | TC: {identity} | Tel: +90 532 123 45 {10 + i}"
        f" | Adres: Mahallesi Sokak No: {i + 1}"
        for i, identity in enumerate(identities)
    )
    finding = _scan(lines)["pii.profile"]
    assert finding.severity is Severity.HIGH
    assert finding.evidence[0].to_json()["count"] == 12
    assert finding.summary.startswith("12 records combining")
    rendered = _rendered(finding)
    for number in identities:
        assert number not in rendered


def test_a_single_record_summary_is_singular() -> None:
    identity = _identities(1)[0]
    record = (
        f"Ad Soyad: Person\nTC: {identity}\nTel: +90 532 123 45 67\nAdres: Mahallesi Sokak No: 5\n"
    )
    finding = _scan(record)["pii.profile"]
    assert finding.summary.startswith("1 record combining")


@pytest.mark.parametrize(
    "text",
    [
        "Jane Doe\n221 Baker Street\njane@mail.example-mail.org\n+44 20 7946 0958\n",
        "name: build\nversion: 1.2.3\naddress: 0.0.0.0\n",
        "Released 2021-05-04, born on time.\nContact: team@mail.example-mail.org\n",
    ],
)
def test_ordinary_contact_details_are_not_profiles(text: str) -> None:
    assert "pii.profile" not in _scan(text)


def test_dense_personal_data_without_records() -> None:
    cards = _cards(2)
    lines = [f"{cards[i % 2]} ref {i}" for i in range(6)] + [
        f"user{i}@mail.example-mail.org" for i in range(6)
    ]
    finding = _scan("\n".join(lines))["pii.profile"]
    assert finding.severity is Severity.MEDIUM
    assert finding.summary.startswith("Dense personal data")

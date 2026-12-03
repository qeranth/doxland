import re

import pytest

from doxland_scanner.detectors import phones
from doxland_scanner.detectors.phones import Phone


@pytest.mark.parametrize(
    ("raw", "expected"),
    [
        ("+90 532 123 45 67", Phone("90", "5321234567")),
        ("0090 (532) 123-45-67", Phone("90", "5321234567")),
        ("+90 0532 123 45 67", Phone("90", "5321234567")),
        ("+44 (0)20 7123 4567", Phone("44", "2071234567")),
        ("+1 212 555 1234", Phone("1", "2125551234")),
        ("+7 912 345-67-89", Phone("7", "9123456789")),
        ("+86 138 1234 5678", Phone("86", "13812345678")),
        ("+91 98765 43210", Phone("91", "9876543210")),
        ("+55 11 91234-5678", Phone("55", "11912345678")),
        ("+62 812-3456-7890", Phone("62", "81234567890")),
        ("+966 50 123 4567", Phone("966", "501234567")),
        ("+880 1712-345678", Phone("880", "1712345678")),
        ("+81 90-1234-5678", Phone("81", "9012345678")),
        ("+82 10-1234-5678", Phone("82", "1012345678")),
        ("+84 912 345 678", Phone("84", "912345678")),
        ("+66 81 234 5678", Phone("66", "812345678")),
        ("+254 712 345678", Phone("254", "712345678")),
        ("+380 67 123 4567", Phone("380", "671234567")),
        ("+237 6 71 23 45 67", Phone("237", "671234567")),
        ("+90 532 123 45 67 12.03.1990", Phone("90", "5321234567")),
    ],
)
def test_international_numbers(raw: str, expected: Phone) -> None:
    assert phones.parse_international(raw) == expected


@pytest.mark.parametrize(
    "raw",
    [
        "+28 1234 5678",
        "+0 123 456 789",
        "+90 123 456 78 90",
        "+1 055 123 4567",
        "+86 238 1234",
        "+44 20 7946 0958",
        "+44 7700 900123",
        "+1 (212) 555-0123",
        "+33 1 99 00 12 34",
        "+90 555 555 55 55",
        "+90 500 000 00 00",
        "+90 532--123 45 67",
        "+90 (532 123 45 67",
        "+1234567890123456",
    ],
)
def test_impossible_or_fictional_numbers(raw: str) -> None:
    assert phones.parse_international(raw) is None


@pytest.mark.parametrize(
    ("text", "region", "number"),
    [
        ("0532 123 45 67", "tr", "5321234567"),
        ("05321234567", "tr", "5321234567"),
        ("138 1234 5678", "cn", "13812345678"),
        ("090-1234-5678", "jp", "9012345678"),
        ("010-1234-5678", "kr", "1012345678"),
        ("98765 43210", "in", "9876543210"),
        ("(11) 91234-5678", "br", "11912345678"),
        ("8 (912) 345-67-89", "ru", "9123456789"),
        ("(212) 555-1234", "us", "2125551234"),
        ("0151 23456789", "de", "15123456789"),
        ("06 12 34 56 78", "fr", "612345678"),
        ("07700 123456", "gb", "7700123456"),
        ("612 345 678", "es", "612345678"),
        ("347 123 4567", "it", "3471234567"),
        ("06-12345678", "nl", "612345678"),
        ("0812-3456-7890", "id", "81234567890"),
        ("012-345 6789", "my", "123456789"),
        ("0917 123 4567", "ph", "9171234567"),
        ("091 234 5678", "vn", "912345678"),
        ("081-234-5678", "th", "812345678"),
        ("01712-345678", "bd", "1712345678"),
        ("0300-1234567", "pk", "3001234567"),
        ("010 1234 5678", "eg", "1012345678"),
        ("050 123 4567", "sa", "501234567"),
        ("0712 345 678", "ke", "712345678"),
        ("0721 234 567", "ro", "721234567"),
        ("067 123-45-67", "ua", "671234567"),
    ],
)
def test_national_formats(text: str, region: str, number: str) -> None:
    match = phones.NATIONAL.search(f"call {text} today")
    assert match is not None
    assert match.group() == text
    detected = match.lastgroup
    assert detected is not None
    parsed = phones.parse_national(match.group(), detected)
    assert parsed is not None
    assert parsed.number == number
    assert detected == region or (detected, region) in {("vn", "sa"), ("ke", "ro")}


@pytest.mark.parametrize(
    "text",
    [
        "version 2021-05-04",
        "id 1793426600",
        "192.168.1.1",
        "price 500 000 000",
        "07700 900123",
        "order 12345678901234",
        "isbn 978-3-16-148410-0",
        "(555) 555-0123",
    ],
)
def test_national_formats_ignore_other_numbers(text: str) -> None:
    parsed = [
        phones.parse_national(match.group(), match.lastgroup or "")
        for match in phones.NATIONAL.finditer(text)
        if match.lastgroup is not None
    ]
    assert all(number is None for number in parsed)


@pytest.mark.parametrize(
    ("raw", "number"),
    [
        ("0532 123 45 67", "5321234567"),
        ("(0212) 555 12 34", "2125551234"),
        ("0532 123 45 67 12.03.1990", "5321234567"),
        ("+90 532 123 45 67", "5321234567"),
        ("030 1234567", "301234567"),
    ],
)
def test_labelled_values(raw: str, number: str) -> None:
    parsed = phones.parse_labelled(raw)
    assert parsed is not None
    assert parsed.number == number


@pytest.mark.parametrize("raw", ["01310-100", "00-950", "123456", "000 000 00 00", "1111111"])
def test_labelled_values_refuse_postcodes_and_noise(raw: str) -> None:
    assert phones.parse_labelled(raw) is None


def test_whatsapp_links() -> None:
    match = phones.WHATSAPP.search("yaz: https://wa.me/905321234567?text=hi")
    assert match is not None
    assert phones.split_international(match.group("p")) == Phone("90", "5321234567")
    api = phones.WHATSAPP.search("api.whatsapp.com/send?phone=+79123456789")
    assert api is not None
    assert phones.WHATSAPP.search("notwa.me/905321234567") is None


def test_plausibility_rules() -> None:
    assert phones.plausible_number("5321234567")
    assert not phones.plausible_number("5555555555")
    assert not phones.plausible_number("5000000012")
    assert phones.plausible_number("5000000123")


def test_tables_are_consistent() -> None:
    phones.check_tables()
    for code, plan in phones.PLANS.items():
        assert re.fullmatch(r"[1-9][0-9]{0,2}", code)
        assert plan.flags & re.ASCII

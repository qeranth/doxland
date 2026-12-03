import datetime
import re
from collections.abc import Iterator
from enum import StrEnum

from doxland_scanner.detectors.lexicon import MONTHS, SOLAR_HIJRI_MONTHS
from doxland_scanner.text import fold_lexical

MAX_AGE = 120
BUDDHIST_OFFSET = 543
SOLAR_HIJRI_OFFSET = 621
LUNAR_HIJRI_EPOCH = 622
MAX_ATTEMPTS = 8
ERA_OFFSETS = {"明治": 1867, "大正": 1911, "昭和": 1925, "平成": 1988, "令和": 2018}


class Calendar(StrEnum):
    GREGORIAN = "gregorian"
    SOLAR_HIJRI = "solar_hijri"


class MonthTableError(ValueError):
    pass


def _month_table() -> dict[str, tuple[int, Calendar]]:
    table: dict[str, tuple[int, Calendar]] = {}
    sources: list[tuple[str, int, Calendar]] = [
        (name, index, Calendar.GREGORIAN)
        for months in MONTHS.values()
        for index, names in enumerate(months, start=1)
        for name in names
    ]
    sources += [
        (name, index, Calendar.SOLAR_HIJRI)
        for index, name in enumerate(SOLAR_HIJRI_MONTHS, start=1)
    ]
    for name, index, calendar in sources:
        folded = fold_lexical(name)
        known = table.get(folded)
        if known is not None and known != (index, calendar):
            raise MonthTableError(name)
        table[folded] = (index, calendar)
    return table


MONTH_NAMES = _month_table()
_NAME = r"[^\s\d.,:;/()\[\]\"'<>-]{2,16}"

NUMERIC = re.compile(
    r"(?<![0-9])(?P<a>[0-9]{1,4})(?P<s>[./-])(?P<b>[0-9]{1,2})(?P=s)(?P<c>[0-9]{2,4})(?![0-9])"
)
COMPACT = re.compile(
    r"(?<![0-9])(?P<y>(?:19|20)[0-9]{2})(?P<m>[01][0-9])(?P<d>[0-3][0-9])(?![0-9])"
)
CJK = re.compile(
    r"(?P<y>[0-9]{4})[^\S\n]?[年년][^\S\n]?(?P<m>[0-9]{1,2})[^\S\n]?[月월][^\S\n]?(?P<d>[0-9]{1,2})"
)
ERA = re.compile(
    r"(?P<era>明治|大正|昭和|平成|令和)[^\S\n]?(?P<y>[0-9]{1,2}|元)[^\S\n]?年[^\S\n]?"
    r"(?P<m>[0-9]{1,2})[^\S\n]?月[^\S\n]?(?P<d>[0-9]{1,2})"
)
NAMED_DAY_FIRST = re.compile(
    r"(?<![0-9])(?P<d>[0-9]{1,2})(?:\.|er|st|nd|rd|th)?[^\S\n]{0,2}(?:(?:de|of)[^\S\n]{1,2})?"
    rf"(?P<mon>{_NAME})\.?,?[^\S\n]{{1,2}}(?:del?[^\S\n]{{1,2}})?(?P<y>[0-9]{{4}})(?![0-9])"
)
NAMED_MONTH_FIRST = re.compile(
    rf"(?P<mon>{_NAME})\.?[^\S\n]{{1,2}}(?P<d>[0-9]{{1,2}})(?:st|nd|rd|th)?,?[^\S\n]{{1,2}}"
    r"(?P<y>[0-9]{4})(?![0-9])"
)
VIETNAMESE = re.compile(
    r"ngay[^\S\n]{1,2}(?P<d>[0-9]{1,2})[^\S\n]{1,2}thang[^\S\n]{1,2}(?P<m>[0-9]{1,2})"
    r"[^\S\n]{1,2}nam[^\S\n]{1,2}(?P<y>[0-9]{4})"
)
PATTERNS: tuple[re.Pattern[str], ...] = (
    NUMERIC,
    COMPACT,
    CJK,
    ERA,
    NAMED_DAY_FIRST,
    NAMED_MONTH_FIRST,
    VIETNAMESE,
)


def plausible_birth(year: int, month: int, day: int, today: datetime.date) -> bool:
    if not today.year - MAX_AGE <= year <= today.year:
        return False
    try:
        born = datetime.date(year, month, day)
    except ValueError:
        return False
    return born <= today


def _plausible_solar_hijri(year: int, month: int, day: int, today: datetime.date) -> bool:
    current = today.year - SOLAR_HIJRI_OFFSET
    limit = 31 if month <= 6 else 30
    return current - MAX_AGE <= year <= current and 1 <= month <= 12 and 1 <= day <= limit


def _plausible_lunar_hijri(year: int, month: int, day: int, today: datetime.date) -> bool:
    current = (today.year - LUNAR_HIJRI_EPOCH) * 33 // 32 + 1
    return current - MAX_AGE - 4 <= year <= current and 1 <= month <= 12 and 1 <= day <= 30


def plausible_any(year: int, month: int, day: int, today: datetime.date) -> bool:
    if plausible_birth(year, month, day, today):
        return True
    if today.year < year <= today.year + BUDDHIST_OFFSET:
        return plausible_birth(year - BUDDHIST_OFFSET, month, day, today)
    return _plausible_solar_hijri(year, month, day, today) or _plausible_lunar_hijri(
        year, month, day, today
    )


def _two_digit_year(value: int, today: datetime.date) -> int:
    return 2000 + value if value <= today.year % 100 else 1900 + value


def _numeric(match: re.Match[str], today: datetime.date) -> bool:
    a, b, c = match.group("a"), match.group("b"), match.group("c")
    month = int(b)
    if len(a) == 4:
        return plausible_any(int(a), month, int(c), today) if len(c) <= 2 else False
    if len(a) > 2 or len(c) == 3:
        return False
    year = int(c) if len(c) == 4 else _two_digit_year(int(c), today)
    first = int(a)
    return plausible_any(year, month, first, today) or plausible_any(year, first, month, today)


def _named(match: re.Match[str], today: datetime.date) -> bool:
    entry = MONTH_NAMES.get(match.group("mon"))
    if entry is None:
        return False
    month, calendar = entry
    year, day = int(match.group("y")), int(match.group("d"))
    if calendar is Calendar.SOLAR_HIJRI:
        return _plausible_solar_hijri(year, month, day, today)
    return plausible_any(year, month, day, today)


def _era(match: re.Match[str], today: datetime.date) -> bool:
    raw = match.group("y")
    year = ERA_OFFSETS[match.group("era")] + (1 if raw == "元" else int(raw))
    return plausible_birth(year, int(match.group("m")), int(match.group("d")), today)


def _ymd(match: re.Match[str], today: datetime.date) -> bool:
    return plausible_any(int(match.group("y")), int(match.group("m")), int(match.group("d")), today)


def _matches(pattern: re.Pattern[str], text: str, start: int, end: int) -> Iterator[re.Match[str]]:
    position = start
    for _ in range(MAX_ATTEMPTS):
        match = pattern.search(text, position, end)
        if match is None:
            return
        yield match
        position = match.start() + 1


def contains_birth_date(text: str, start: int, end: int, today: datetime.date) -> bool:
    checks = (
        (NUMERIC, _numeric),
        (CJK, _ymd),
        (ERA, _era),
        (VIETNAMESE, _ymd),
        (NAMED_DAY_FIRST, _named),
        (NAMED_MONTH_FIRST, _named),
        (COMPACT, _ymd),
    )
    for pattern, check in checks:
        if any(check(match, today) for match in _matches(pattern, text, start, end)):
            return True
    return False

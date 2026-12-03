import csv
import datetime
import ipaddress
import re
from collections.abc import Callable, Iterable, Iterator
from dataclasses import dataclass, field

from doxland_scanner.detectors import dates, identity, lexicon, phones, vocabulary
from doxland_scanner.detectors.identity import luhn
from doxland_scanner.detectors.phones import Phone
from doxland_scanner.findings import (
    MAX_TRACKED,
    CountEvidence,
    Evidence,
    Finding,
    FlagType,
    LineEvidence,
    Severity,
)
from doxland_scanner.text import (
    Document,
    fold_lexical,
    mask_digits,
    mask_email,
    mask_name,
    sanitize,
)

EMAIL_DUMP_MIN = 20
COMBO_MIN = 20
CARD_MIN = 3
IBAN_MIN = 3
TR_IDENTITY_MIN = 5
NATIONAL_ID_MIN = 5
PHONE_MIN = 20
RECORD_LINES = 12
DENSITY_MIN_DATUMS = 10
DENSITY_RATIO = 0.5
LINE_SAMPLES = 10
KIND_SAMPLES = 6
CHECKSUM_RATIO = 0.5
VALUE_WINDOW = 64
NEAR_BEFORE = 32
NEAR_AFTER = 40
HIGH_SCORE = 8
MAX_TABLE_ROWS = 100_000
MAX_HEADER_LENGTH = 1024
MAX_ROW_LENGTH = 8192
MAX_COLUMNS = 64
MIN_HEADER_COLUMNS = 3
DATA_MIN_HEADER_COLUMNS = 2
TABLE_DELIMITERS = (",", ";", "\t", "|")
MAX_LABEL_MATCHES = 50_000
MAX_MARKER_MATCHES = 50_000

WEIGHTS = {
    "national_id": 4,
    "ssn": 4,
    "card": 3,
    "iban": 3,
    "parent_name": 3,
    "birth_date": 2,
    "address": 2,
    "phone": 1,
    "email": 1,
    "name": 1,
    "ip_address": 1,
    "location": 1,
}
IDENTITY_GRADE = frozenset({"national_id", "card", "iban", "birth_date", "parent_name", "ssn"})

_A = re.ASCII


def _words(*groups: lexicon.Words) -> tuple[str, ...]:
    words = [word for group in groups for entries in group.values() for word in entries]
    joined = [word.replace(" ", "_") for word in words if " " in word and word.isascii()]
    return tuple(dict.fromkeys([*words, *joined]))


LABELS = vocabulary.build(
    {
        "name": _words(lexicon.NAME_LABELS),
        "parent_name": _words(lexicon.PARENT_LABELS),
        "address": _words(lexicon.ADDRESS_LABELS),
        "birth_date": _words(lexicon.BIRTH_LABELS),
        "phone": _words(lexicon.PHONE_LABELS),
        "national_id": _words(lexicon.ID_LABELS),
        "ssn": _words(lexicon.SSN_LABELS),
        "ip_address": _words(lexicon.IP_LABELS),
        "location": _words(lexicon.LOCATION_LABELS),
        "postal": _words(lexicon.POSTAL_LABELS),
        "email": _words(lexicon.EMAIL_COMPOUNDS),
        "ignore": _words(lexicon.IGNORED_COMPOUNDS),
    }
)
MARKERS = vocabulary.build(
    {
        "street": _words(lexicon.STREET_WORDS),
        "area": _words(lexicon.AREA_WORDS),
        "door": _words(lexicon.DOOR_WORDS),
    }
)


def _header_table() -> dict[str, str]:
    table: dict[str, str] = {}
    sources = [
        (word, category)
        for word, category in LABELS.categories.items()
        if category not in {"ignore", "postal", "location"}
    ]
    sources += [
        (fold_lexical(word), category)
        for category, words in lexicon.HEADER_WORDS.items()
        for word in words
    ]
    for word, category in sources:
        table.setdefault(word, category)
        table.setdefault(" ".join(re.split(r"[ _.\-]+", word)).strip(), category)
    return table


HEADERS = _header_table()

EMAIL = re.compile(
    r"(?<![A-Za-z0-9._%+-])(?P<local>[A-Za-z0-9._%+-]{1,64})"
    "@(?P<domain>[A-Za-z0-9.\\-\u00c0-\u024f\u0400-\u04ff]{1,253})"
)
HOST_LABEL = re.compile(r"[a-z0-9-]{1,63}", _A)
CARD = re.compile(r"(?<![0-9])(?P<c>[0-9](?:[ -]?[0-9]){12,18})(?![0-9])", _A)
IBAN = re.compile(
    r"(?<![A-Za-z0-9])(?P<i>[A-Z]{2}[0-9]{2}(?: ?[A-Z0-9]){10,30})(?![A-Za-z0-9])", _A
)
TAIL = re.compile(
    r"[\"'\])]?\.?[^\S\n]{0,3}(?:(?:no|nr|n°|nº|№|num|number|#)\.?[^\S\n]{0,3})?"
    r"(?P<sep>=>|[:=#]|-(?=[^\S\n]))?[^\S\n]{0,4}[\"'(\[]?"
)
SSN_VALUE = re.compile(r"(?P<a>[0-9]{3})[ -]?(?P<g>[0-9]{2})[ -]?(?P<s>[0-9]{4})(?![0-9])", _A)
IPV4 = re.compile(r"[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}(?![0-9.])", _A)
COORDS = re.compile(
    r"(?P<lat>[-+]?[0-9]{1,2}\.[0-9]{3,8})[^\S\n]{0,2}[,;/ ][^\S\n]{0,2}"
    r"(?P<lon>[-+]?[0-9]{1,3}\.[0-9]{3,8})(?![0-9])",
    _A,
)
MAPS = re.compile(
    r"(?:google\.[a-z.]{2,10}/maps|maps\.google\.[a-z.]{2,10}|yandex\.[a-z]{2,4}/maps"
    r"|openstreetmap\.org|2gis\.[a-z]{2,4})[^\s\"'<>]{0,256}?[@=/,]"
    r"(?P<lat>[-+]?[0-9]{1,2}\.[0-9]{4,8}),[^\S\n]?(?P<lon>[-+]?[0-9]{1,3}\.[0-9]{4,8})",
    _A,
)
VALUE_LETTER = re.compile(r"[^\W\d_]")
HAS_DIGIT = re.compile(r"[0-9]", _A)
HAS_HANGUL = re.compile("[\uac00-\ud7af]")
HAS_CJK = re.compile("[\u3040-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uac00-\ud7af]")
VALUE_ALNUM = re.compile(r"[^\W_]")
STREET_EN = re.compile(
    r"(?<![A-Za-z0-9])[0-9]{1,5}[A-Za-z]?[^\S\n]{1,3}[A-Z][A-Za-z .'-]{1,60}?[^\S\n]"
    r"(?:Street|St|Avenue|Ave|Road|Rd|Boulevard|Blvd|Lane|Ln|Drive|Dr|Court|Ct|Way|Place|Pl"
    r"|Terrace|Circle|Highway|Hwy)\.?(?![A-Za-z])",
    _A,
)
FUSED_SUFFIXES = (
    "strasse",
    "str.",
    "gasse",
    "allee",
    "platz",
    "weg",
    "damm",
    "ufer",
    "straat",
    "laan",
    "plein",
    "gracht",
    "kade",
    "singel",
    "dijk",
    "steeg",
)
FUSED_STREET = re.compile(
    r"(?<!\w)[^\W\d_]{2,30}(?:strasse|gasse|allee|platz|weg|damm|ufer|straat|laan|plein"
    r"|gracht|kade|singel|dijk|steeg)(?!\w)|(?<!\w)[^\W\d_]{2,30}str\."
)
STRUCTURED = re.compile(
    r"[0-9]{1,2}丁目|[0-9]{1,4}番地|[0-9]{1,4}番[0-9]{1,4}号"
    r"|(?:都|道|府|県)[^\s\d]{1,10}?(?:市|区|町|村|郡)"
    r"|(?:路|街|大道|巷|弄|胡同)[0-9]{1,5}(?:号|號)"
    r"|[0-9]{1,4}(?:号楼|栋|幢|单元|單元)"
    r"|(?:省|自治区)[^\s\d]{1,8}?(?:市|州|盟)"
    r"|市[^\s\d]{1,6}?(?:区|县)"
    r"|[0-9]{1,4}동[^\S\n]?[0-9]{1,4}호"
)
KO_ROAD = re.compile(r"(?<=[가-힣])(?:로|길)[^\S\n]?[0-9]{1,4}(?:-[0-9]{1,4})?(?![0-9])")
KO_AREA = re.compile(r"(?<=[가-힣])(?:특별시|광역시|특별자치시|특별자치도|구|군)(?![가-힣])")
POSTCODE = re.compile(
    r"(?<![0-9a-z])(?:[a-z]{1,2}[0-9][a-z0-9]? [0-9][a-z]{2}|[0-9]{2}-[0-9]{3}"
    r"|[0-9]{5}-[0-9]{3}|〒[0-9]{3}-?[0-9]{4}|[a-z][0-9][a-z] [0-9][a-z][0-9]"
    r"|[0-9]{5}-[0-9]{4})(?![0-9a-z])"
)
NUMBER_TOKEN = re.compile(r"(?<![0-9])[0-9]{1,5}(?![0-9])", _A)
DOOR_NUMBER = re.compile(r"[^\S\n]{0,3}[:.#]?[^\S\n]{0,3}[0-9]{1,5}", _A)
RECORD_SEPARATOR = re.compile(r"[^\S\n]{0,8}[-=_*#~.+|<>]{3,200}[^\S\n]{0,8}", _A)
COMBO = re.compile(
    r"(?m)^[^\S\n]{0,4}(?P<user>[A-Za-z0-9._%+-]{1,64}@[A-Za-z0-9.-]{1,253}|[A-Za-z0-9._-]{3,64})"
    r"[:;|](?P<pw>[^\s:;|]{4,128})[^\S\n]{0,4}$",
    _A,
)

PATTERNS: tuple[re.Pattern[str], ...] = (
    *LABELS.patterns,
    *MARKERS.patterns,
    EMAIL,
    HOST_LABEL,
    CARD,
    IBAN,
    TAIL,
    SSN_VALUE,
    IPV4,
    COORDS,
    MAPS,
    VALUE_LETTER,
    VALUE_ALNUM,
    STREET_EN,
    FUSED_STREET,
    STRUCTURED,
    HAS_DIGIT,
    HAS_HANGUL,
    HAS_CJK,
    KO_ROAD,
    KO_AREA,
    POSTCODE,
    NUMBER_TOKEN,
    DOOR_NUMBER,
    RECORD_SEPARATOR,
    COMBO,
    *identity.PATTERNS,
    *phones.PATTERNS,
    *dates.PATTERNS,
)

IBAN_LENGTHS = {
    "AD": 24,
    "AE": 23,
    "AL": 28,
    "AT": 20,
    "AZ": 28,
    "BA": 20,
    "BE": 16,
    "BG": 22,
    "BH": 22,
    "BI": 27,
    "BR": 29,
    "BY": 28,
    "CH": 21,
    "CR": 22,
    "CY": 28,
    "CZ": 24,
    "DE": 22,
    "DJ": 27,
    "DK": 18,
    "DO": 28,
    "EE": 20,
    "EG": 29,
    "ES": 24,
    "FI": 18,
    "FK": 18,
    "FO": 18,
    "FR": 27,
    "GB": 22,
    "GE": 22,
    "GI": 23,
    "GL": 18,
    "GR": 27,
    "GT": 28,
    "HR": 21,
    "HU": 28,
    "IE": 22,
    "IL": 23,
    "IQ": 23,
    "IS": 26,
    "IT": 27,
    "JO": 30,
    "KW": 30,
    "KZ": 20,
    "LB": 28,
    "LC": 32,
    "LI": 21,
    "LT": 20,
    "LU": 20,
    "LV": 21,
    "LY": 25,
    "MC": 27,
    "MD": 24,
    "ME": 22,
    "MK": 19,
    "MN": 20,
    "MR": 27,
    "MT": 31,
    "MU": 30,
    "NI": 28,
    "NL": 18,
    "NO": 15,
    "OM": 23,
    "PK": 24,
    "PL": 28,
    "PS": 29,
    "PT": 25,
    "QA": 29,
    "RO": 24,
    "RS": 22,
    "RU": 33,
    "SA": 24,
    "SC": 31,
    "SD": 18,
    "SE": 24,
    "SI": 19,
    "SK": 24,
    "SM": 27,
    "SO": 23,
    "ST": 25,
    "SV": 28,
    "TL": 23,
    "TN": 24,
    "TR": 26,
    "UA": 29,
    "VA": 22,
    "VG": 24,
    "XK": 20,
    "YE": 30,
}
TEST_CARDS = frozenset(
    {
        "4111111111111111",
        "4242424242424242",
        "4012888888881881",
        "4000056655665556",
        "5555555555554444",
        "5105105105105100",
        "2223003122003222",
        "378282246310005",
        "371449635398431",
        "6011111111111117",
        "6011000990139424",
        "3530111333300000",
        "30569309025904",
        "38520000023237",
        "6200000000000005",
        "2200000000000004",
    }
)
INVALID_SSNS = frozenset({("078", "05", "1120"), ("219", "09", "9999"), ("123", "45", "6789")})
EXAMPLE_DOMAINS = frozenset({"example.com", "example.org", "example.net", "localhost"})
EXAMPLE_SUFFIXES = (
    ".example",
    ".test",
    ".invalid",
    ".localhost",
    ".local",
    ".localdomain",
    ".internal",
    ".lan",
    ".home.arpa",
)
FILE_TLDS = frozenset(
    {"png", "jpg", "jpeg", "gif", "svg", "webp", "ico", "css", "js", "json", "map", "txt", "md"}
)
COMBO_EXCLUDED_USERS = frozenset({"http", "https", "ftp", "localhost", "mailto", "file", "data"})


@dataclass(slots=True)
class Profile:
    categories: dict[int, set[str]] = field(default_factory=dict)
    datums: int = 0
    marked: set[tuple[int, str, str]] = field(default_factory=set)

    def mark(self, line: int, category: str, key: str | None = None) -> None:
        if key is not None:
            marker = (line, category, key)
            if marker in self.marked:
                return
            if len(self.marked) < MAX_TRACKED:
                self.marked.add(marker)
        self.categories.setdefault(line, set()).add(category)
        self.datums += 1


@dataclass(slots=True)
class Collected:
    today: datetime.date
    emails: dict[str, tuple[int, str]] = field(default_factory=dict)
    phones: dict[str, int] = field(default_factory=dict)
    cards: dict[str, int] = field(default_factory=dict)
    ibans: dict[str, int] = field(default_factory=dict)
    combos: list[tuple[int, str]] = field(default_factory=list)
    profile: Profile = field(default_factory=Profile)
    candidates: dict[str, int] = field(default_factory=dict)
    passed: dict[str, int] = field(default_factory=dict)
    id_context: identity.Context = field(default_factory=identity.Context)
    address_classes: dict[int, set[str]] = field(default_factory=dict)
    identities: identity.Assessment = field(default_factory=identity.Assessment)

    def tally(self, kind: str, valid: bool) -> None:
        self.candidates[kind] = self.candidates.get(kind, 0) + 1
        if valid:
            self.passed[kind] = self.passed.get(kind, 0) + 1

    def plausible(self, kind: str) -> bool:
        return self.passed.get(kind, 0) >= CHECKSUM_RATIO * self.candidates.get(kind, 0)

    def classify(self, line: int, kind: str) -> None:
        self.address_classes.setdefault(line, set()).add(kind)

    def phone(self, line: int, number: Phone) -> None:
        self.phones.setdefault(number.key, line)
        self.profile.mark(line, "phone", number.key)


def _card_brand(digits: str) -> bool:
    size = len(digits)
    two, three, four = int(digits[:2]), int(digits[:3]), int(digits[:4])
    six = int(digits[:6])
    return (
        (digits[0] == "4" and size in {13, 16, 19})
        or (51 <= two <= 55 and size == 16)
        or (2221 <= four <= 2720 and size == 16)
        or (2200 <= four <= 2204 and 16 <= size <= 19)
        or (two in {34, 37} and size == 15)
        or ((two in {36, 38, 39} or 300 <= three <= 305) and size == 14)
        or ((digits.startswith(("6011", "65")) or 644 <= three <= 649) and size >= 16)
        or (3528 <= four <= 3589 and size >= 16)
        or (two == 62 and size >= 16)
        or (two in {60, 81, 82} and size == 16)
        or (three == 508 and size == 16)
        or (506000 <= six <= 507999 and 16 <= size <= 19)
        or (six == 606282 and size in {16, 19})
        or (four in {5018, 5020, 5038, 5893, 6304, 6759, 6761, 6762, 6763} and size >= 13)
        or (four in {9792, 8600, 9860} and size == 16)
    )


def card_candidate(raw: str) -> str | None:
    digits = "".join(ch for ch in raw if "0" <= ch <= "9")
    if not 13 <= len(digits) <= 19 or len(set(digits)) <= 2 or digits in TEST_CARDS:
        return None
    return digits if _card_brand(digits) else None


def valid_card(raw: str) -> str | None:
    digits = card_candidate(raw)
    return digits if digits is not None and luhn(digits) else None


def iban_candidate(raw: str) -> str | None:
    compact = raw.replace(" ", "")
    length = IBAN_LENGTHS.get(compact[:2])
    if length is None or len(compact) < length:
        return None
    candidate = compact[:length]
    if not candidate.isascii() or not candidate[2:4].isdigit() or not candidate.isalnum():
        return None
    return candidate


def valid_iban(raw: str) -> str | None:
    candidate = iban_candidate(raw)
    if candidate is None or candidate[2:4] in {"00", "01", "99"}:
        return None
    rearranged = candidate[4:] + candidate[:4]
    numeric = "".join(str(int(ch, 36)) for ch in rearranged)
    return candidate if int(numeric) % 97 == 1 else None


def valid_ssn(area: str, group: str, serial: str) -> bool:
    if not all(part.isascii() and part.isdigit() for part in (area, group, serial)):
        return False
    return (
        len(area) == 3
        and len(group) == 2
        and len(serial) == 4
        and area not in {"000", "666"}
        and not area.startswith("9")
        and group != "00"
        and serial != "0000"
        and (area, group, serial) not in INVALID_SSNS
    )


def valid_public_ip(raw: str) -> bool:
    try:
        address = ipaddress.ip_address(raw)
    except ValueError:
        return False
    return address.is_global and not address.is_multicast


def valid_coordinates(latitude: str, longitude: str) -> bool:
    try:
        lat, lon = float(latitude), float(longitude)
    except ValueError:
        return False
    return (
        -90.0 <= lat <= 90.0 and -180.0 <= lon <= 180.0 and (abs(lat) >= 0.01 or abs(lon) >= 0.01)
    )


def email_host(local: str, domain: str) -> str | None:
    host = domain.casefold().rstrip(".-")
    labels = host.split(".")
    if (
        len(labels) < 2
        or len(host) > 253
        or local.startswith(".")
        or local.endswith(".")
        or ".." in local
        or host in EXAMPLE_DOMAINS
        or host.endswith(EXAMPLE_SUFFIXES)
    ):
        return None
    for label in labels:
        if not 1 <= len(label) <= 63 or label.startswith("-") or label.endswith("-"):
            return None
        try:
            ascii_label = label if label.isascii() else label.encode("idna").decode("ascii")
        except UnicodeError:
            return None
        if HOST_LABEL.fullmatch(ascii_label) is None:
            return None
    tld = labels[-1]
    if tld in FILE_TLDS or not (tld.isalpha() or tld.startswith("xn--")) or len(tld) < 2:
        return None
    return host


def _line_bounds(text: str, start: int, end: int) -> tuple[int, int]:
    first = text.rfind("\n", 0, start) + 1
    last = text.find("\n", end)
    return first, len(text) if last < 0 else last


def _collect_emails(doc: Document, found: Collected) -> None:
    if "@" not in doc.content:
        return
    for line, match in doc.matches(EMAIL):
        local, domain = match.group("local"), match.group("domain")
        host = email_host(local, domain)
        if host is None:
            continue
        key = f"{local.casefold()}@{host}"
        found.emails.setdefault(key, (line, mask_email(local, host)))
        found.profile.mark(line, "email", key)


@dataclass(frozen=True, slots=True)
class LabelValue:
    line: int
    category: str
    text: str
    start: int
    end: int
    separated: bool


def label_value(text: str, start: int, line: int, category: str) -> LabelValue:
    tail = TAIL.match(text, start)
    position = start if tail is None else tail.end()
    separated = tail is not None and tail.group("sep") is not None
    _, stop = _line_bounds(text, position, position)
    return LabelValue(line, category, text, position, min(stop, position + VALUE_WINDOW), separated)


def _label_text(found: Collected, value: LabelValue) -> None:
    probe = VALUE_ALNUM if value.category == "address" else VALUE_LETTER
    if value.separated and probe.search(value.text, value.start, value.end) is not None:
        found.profile.mark(value.line, value.category)


def _label_birth(found: Collected, value: LabelValue) -> None:
    if dates.contains_birth_date(value.text, value.start, value.end, found.today):
        found.profile.mark(value.line, value.category)


def _label_phone(found: Collected, value: LabelValue) -> None:
    raw = phones.VALUE.match(value.text, value.start, value.end)
    number = None if raw is None else phones.parse_labelled(raw.group("p"))
    if number is not None:
        found.phone(value.line, number)


def _label_ssn(found: Collected, value: LabelValue) -> None:
    ssn = SSN_VALUE.match(value.text, value.start, value.end)
    if ssn is not None and valid_ssn(ssn.group("a"), ssn.group("g"), ssn.group("s")):
        found.profile.mark(value.line, "ssn")


def _label_ip(found: Collected, value: LabelValue) -> None:
    address = IPV4.match(value.text, value.start, value.end) if value.separated else None
    if address is not None and valid_public_ip(address.group()):
        found.profile.mark(value.line, value.category)


def _label_location(found: Collected, value: LabelValue) -> None:
    point = COORDS.match(value.text, value.start, value.end) if value.separated else None
    if point is not None and valid_coordinates(point.group("lat"), point.group("lon")):
        found.profile.mark(value.line, value.category)


def _label_postal(found: Collected, value: LabelValue) -> None:
    if NUMBER_TOKEN.search(value.text, value.start, value.end) is not None:
        found.classify(value.line, "postal")


LABEL_HANDLERS: dict[str, Callable[[Collected, LabelValue], None]] = {
    "name": _label_text,
    "parent_name": _label_text,
    "address": _label_text,
    "birth_date": _label_birth,
    "phone": _label_phone,
    "ssn": _label_ssn,
    "ip_address": _label_ip,
    "location": _label_location,
    "postal": _label_postal,
}


def _identity_label(doc: Document, found: Collected, value: LabelValue) -> None:
    window = value.text[value.start : value.end]
    found.id_context.label(value.line, window)
    if VALUE_ALNUM.search(window) is not None or value.line >= len(doc.lines):
        return
    following = doc.lines[value.line]
    found.id_context.label(value.line + 1, following[: VALUE_WINDOW * 2])


def _collect_labels(doc: Document, found: Collected) -> None:
    for seen, (line, match) in enumerate(LABELS.matches(doc)):
        if seen >= MAX_LABEL_MATCHES:
            return
        category = LABELS.category(match.group())
        if category == "national_id":
            _identity_label(doc, found, label_value(match.string, match.end(), line, category))
            continue
        handler = None if category is None else LABEL_HANDLERS.get(category)
        if handler is not None and category is not None:
            handler(found, label_value(match.string, match.end(), line, category))


def _collect_phones(doc: Document, found: Collected) -> None:
    for line, match in doc.gated(identity.NUMBER_SPAN, phones.INTERNATIONAL):
        number = phones.parse_international(match.group("p"))
        if number is not None:
            found.phone(line, number)
    if "wa.me" in doc.folded or "whatsapp" in doc.folded:
        for line, match in doc.matches(phones.WHATSAPP):
            number = phones.split_international(match.group("p"))
            if number is not None:
                found.phone(line, number)
    for line, match in doc.gated(identity.NUMBER_SPAN, phones.NATIONAL):
        region = match.lastgroup
        number = None if region is None else phones.parse_national(match.group(), region)
        if number is not None:
            found.phone(line, number)


def _collect_financial(doc: Document, found: Collected) -> None:
    for line, match in doc.gated(identity.NUMBER_SPAN, CARD):
        if card_candidate(match.group("c")) is None:
            continue
        card = valid_card(match.group("c"))
        found.tally("card", card is not None)
        if card is not None:
            found.cards.setdefault(card, line)
            found.profile.mark(line, "card", card)
    for line, match in doc.matches(IBAN):
        if iban_candidate(match.group("i")) is None:
            continue
        iban = valid_iban(match.group("i"))
        found.tally("iban", iban is not None)
        if iban is not None:
            found.ibans.setdefault(iban, line)
            found.profile.mark(line, "iban", iban)


def _collect_identities(doc: Document, found: Collected) -> None:
    found.identities = identity.assess(identity.candidates(doc), found.id_context, found.today)
    for tally in found.identities.tallies.values():
        for value, line in tally.accepted.items():
            found.profile.mark(line, "national_id", value)


def _number_near(text: str, start: int, end: int) -> bool:
    first, last = _line_bounds(text, start, end)
    before = NUMBER_TOKEN.search(text, max(first, start - NEAR_BEFORE), start)
    return (
        before is not None
        or NUMBER_TOKEN.search(text, end, min(last, end + NEAR_AFTER)) is not None
    )


def _is_address(classes: set[str]) -> bool:
    return (
        "structured" in classes
        or "street_number" in classes
        or ("street" in classes and bool(classes & {"area", "door", "postal"}))
        or ("area" in classes and bool(classes & {"door", "postal"}))
        or ("ko_road" in classes and "area" in classes)
    )


def _classify_markers(lexical: Document, found: Collected) -> None:
    for seen, (line, match) in enumerate(MARKERS.matches(lexical)):
        if seen >= MAX_MARKER_MATCHES:
            break
        marker = MARKERS.category(match.group())
        text, start, end = match.string, match.start(), match.end()
        if marker == "door":
            if DOOR_NUMBER.match(text, end) is not None:
                found.classify(line, "door")
        elif marker == "street":
            found.classify(line, "street")
            if _number_near(text, start, end):
                found.classify(line, "street_number")
        elif marker == "area":
            found.classify(line, "area")
    if not any(suffix in lexical.content for suffix in FUSED_SUFFIXES):
        return
    for line, match in lexical.matches(FUSED_STREET):
        found.classify(line, "street")
        if _number_near(match.string, match.start(), match.end()):
            found.classify(line, "street_number")


def _collect_addresses(doc: Document, lexical: Document, found: Collected) -> None:
    _classify_markers(lexical, found)
    digits = HAS_DIGIT.search(lexical.content) is not None
    cjk = HAS_CJK.search(lexical.content) is not None
    hangul = cjk and HAS_HANGUL.search(lexical.content) is not None
    for pattern, kind, wanted in (
        (POSTCODE, "postal", digits),
        (STRUCTURED, "structured", cjk),
        (KO_ROAD, "ko_road", hangul and digits),
        (KO_AREA, "area", hangul),
    ):
        if wanted:
            for line, _ in lexical.matches(pattern):
                found.classify(line, kind)
    if digits:
        for line, _ in doc.matches(STREET_EN):
            found.classify(line, "structured")
    for line, classes in found.address_classes.items():
        if _is_address(classes):
            found.profile.mark(line, "address")


def _collect_locations(doc: Document, found: Collected) -> None:
    if (
        "maps" not in doc.content
        and "openstreetmap" not in doc.content
        and "2gis" not in doc.content
    ):
        return
    for line, match in doc.matches(MAPS):
        if valid_coordinates(match.group("lat"), match.group("lon")):
            found.profile.mark(line, "location", f"{match.group('lat')},{match.group('lon')}")


def _header_cell(cell: str) -> str | None:
    folded = cell.strip().strip("\"'").strip()
    category = HEADERS.get(folded)
    if category is None:
        category = HEADERS.get(" ".join(re.split(r"[ _.\-]+", folded)).strip())
    return category


def _split_row(line: str, delimiter: str) -> list[str] | None:
    if len(line) > MAX_ROW_LENGTH or "\x00" in line:
        return None
    try:
        rows = list(csv.reader([line], delimiter=delimiter, strict=True))
    except csv.Error:
        return None
    if len(rows) != 1 or len(rows[0]) > MAX_COLUMNS:
        return None
    return [cell.strip() for cell in rows[0]]


def table_header(line: str, data: bool = False) -> tuple[str, dict[int, str], int] | None:
    if len(line) > MAX_HEADER_LENGTH:
        return None
    delimiter = max(TABLE_DELIMITERS, key=line.count)
    if line.count(delimiter) < (DATA_MIN_HEADER_COLUMNS if data else MIN_HEADER_COLUMNS) - 1:
        return None
    cells = _split_row(line, delimiter)
    if cells is None:
        return None
    columns = {
        index: category
        for index, category in ((index, _header_cell(cell)) for index, cell in enumerate(cells))
        if category is not None
    }
    if data:
        return (delimiter, columns, len(cells)) if columns else None
    if len(columns) < MIN_HEADER_COLUMNS or len(set(columns.values())) < 2:
        return None
    return delimiter, columns, len(cells)


def _cell_name(value: str, today: datetime.date) -> bool:
    digits = sum(ch.isdigit() for ch in value)
    return 2 <= len(value) <= 80 and VALUE_LETTER.search(value) is not None and digits <= 2


def _cell_address(value: str, today: datetime.date) -> bool:
    return 4 <= len(value) <= 200 and VALUE_LETTER.search(value) is not None


def _cell_birth(value: str, today: datetime.date) -> bool:
    return dates.contains_birth_date(value, 0, len(value), today)


def _cell_phone(value: str, today: datetime.date) -> bool:
    return phones.parse_labelled(value) is not None


def _cell_email(value: str, today: datetime.date) -> bool:
    match = EMAIL.search(value)
    return match is not None and email_host(match.group("local"), match.group("domain")) is not None


def _cell_identity(value: str, today: datetime.date) -> bool:
    return identity.identify(value.upper(), today, vouched=True) is not None


def _cell_ssn(value: str, today: datetime.date) -> bool:
    ssn = SSN_VALUE.fullmatch(value)
    return ssn is not None and valid_ssn(ssn.group("a"), ssn.group("g"), ssn.group("s"))


def _cell_ip(value: str, today: datetime.date) -> bool:
    return valid_public_ip(value)


CELL_CHECKS: dict[str, Callable[[str, datetime.date], bool]] = {
    "name": _cell_name,
    "parent_name": _cell_name,
    "address": _cell_address,
    "birth_date": _cell_birth,
    "phone": _cell_phone,
    "email": _cell_email,
    "national_id": _cell_identity,
    "ssn": _cell_ssn,
    "ip_address": _cell_ip,
}


def cell_matches(category: str, value: str, today: datetime.date) -> bool:
    check = CELL_CHECKS.get(category)
    return check is not None and 0 < len(value) <= MAX_HEADER_LENGTH and check(value, today)


def _collect_tables(doc: Document, found: Collected) -> None:
    _collect_table_rows(doc.lines, found, data=False)
    if doc.kind == "data":
        _collect_table_rows(doc.lines, found, data=True)


def _collect_table_rows(lines: list[str], found: Collected, *, data: bool) -> None:
    index = 0
    while index < len(lines):
        line = lines[index]
        delimited = line and any(d in line for d in TABLE_DELIMITERS)
        header = table_header(line, data) if delimited else None
        if header is None:
            index += 1
            continue
        delimiter, columns, width = header
        row = index + 1
        while row < len(lines) and row - index <= MAX_TABLE_ROWS:
            cells = _split_row(lines[row], delimiter)
            if cells is None or len(cells) != width:
                break
            for column, category in columns.items():
                if category == "national_id":
                    found.id_context.label(row + 1, cells[column][:MAX_HEADER_LENGTH])
                if cell_matches(category, cells[column], found.today):
                    found.profile.mark(row + 1, category, f"table:{column}")
            row += 1
        index = max(row, index + 1)


def _collect_combos(doc: Document, found: Collected) -> None:
    for line, match in doc.matches(COMBO):
        user, password = match.group("user"), match.group("pw")
        if "@" in user:
            local, _, domain = user.partition("@")
            if email_host(local, domain) is None:
                continue
            sample = f"{mask_email(local, domain)}:********"
        else:
            if user.casefold() in COMBO_EXCLUDED_USERS or password.isdigit():
                continue
            if not any(not ch.isalpha() for ch in password) or not any(
                ch.isalpha() for ch in password
            ):
                continue
            sample = f"{mask_name(user)}:********"
        found.combos.append((line, sample[:120]))


def _dump(
    detector: str,
    severity: Severity,
    head: CountEvidence,
    lines: Iterable[tuple[int, str]],
    extra: Iterable[Evidence] = (),
) -> Finding:
    evidence: list[Evidence] = [head, *extra]
    evidence.extend(
        LineEvidence(line, sanitize(excerpt) or "[redacted]") for line, excerpt in lines
    )
    return Finding(detector, FlagType.PERSONAL_DATA, severity, head.sample, tuple(evidence))


def _samples(
    items: dict[str, int], prefix_of: dict[str, str] | None = None
) -> Iterator[tuple[int, str]]:
    for index, (value, line) in enumerate(items.items()):
        if index >= LINE_SAMPLES:
            return
        prefix = "" if prefix_of is None else prefix_of.get(value, "")
        yield line, mask_digits(value[len(prefix) :], prefix)


def _national_id_dump(found: Collected) -> Finding | None:
    per_kind = {
        code: tally.accepted
        for code, tally in found.identities.tallies.items()
        if code != "tr_tckn" and tally.accepted
    }
    total = sum(len(values) for values in per_kind.values())
    if total < NATIONAL_ID_MIN:
        return None
    ranked = sorted(per_kind.items(), key=lambda item: (-len(item[1]), item[0]))
    counts = [CountEvidence(len(values), identity.BY_CODE[code].display) for code, values in ranked]
    samples = [
        (line, f"{identity.BY_CODE[code].display} {mask_digits(value)}")
        for code, values in ranked
        for value, line in values.items()
    ]
    head = CountEvidence(total, f"{total} distinct national identity numbers")
    return _dump(
        "pii.national_id", Severity.HIGH, head, samples[:LINE_SAMPLES], counts[:KIND_SAMPLES]
    )


def _dumps(found: Collected) -> list[Finding]:
    findings: list[Finding] = []
    if len(found.emails) >= EMAIL_DUMP_MIN:
        head = CountEvidence(len(found.emails), f"{len(found.emails)} distinct email addresses")
        samples = list(found.emails.values())[:LINE_SAMPLES]
        findings.append(_dump("pii.email_dump", Severity.MEDIUM, head, samples))
    if len(found.combos) >= COMBO_MIN:
        head = CountEvidence(
            len(found.combos), f"{len(found.combos)} lines of login and password pairs"
        )
        findings.append(_dump("pii.combo_list", Severity.HIGH, head, found.combos[:LINE_SAMPLES]))
    if len(found.cards) >= CARD_MIN and found.plausible("card"):
        head = CountEvidence(len(found.cards), f"{len(found.cards)} distinct payment card numbers")
        findings.append(_dump("pii.card_numbers", Severity.HIGH, head, _samples(found.cards)))
    if len(found.ibans) >= IBAN_MIN and found.plausible("iban"):
        head = CountEvidence(len(found.ibans), f"{len(found.ibans)} distinct IBANs")
        prefixes = {iban: iban[:2] for iban in found.ibans}
        findings.append(_dump("pii.iban", Severity.HIGH, head, _samples(found.ibans, prefixes)))
    turkish = found.identities.accepted("tr_tckn")
    if len(turkish) >= TR_IDENTITY_MIN:
        head = CountEvidence(len(turkish), f"{len(turkish)} distinct Turkish identity numbers")
        findings.append(_dump("pii.tr_identity", Severity.HIGH, head, _samples(turkish)))
    national = _national_id_dump(found)
    if national is not None:
        findings.append(national)
    if len(found.phones) >= PHONE_MIN:
        head = CountEvidence(len(found.phones), f"{len(found.phones)} distinct phone numbers")
        findings.append(_dump("pii.phone_dump", Severity.MEDIUM, head, _samples(found.phones)))
    return findings


def _separator(line: str) -> bool:
    return RECORD_SEPARATOR.fullmatch(line) is not None


def _records(doc: Document, profile: Profile) -> list[tuple[int, set[str]]]:
    records: list[tuple[int, set[str]]] = []
    current: set[str] = set()
    start = 0
    size = 0
    for index, line in enumerate(doc.lines, start=1):
        boundary = not line.strip() or _separator(line)
        if boundary or size >= RECORD_LINES:
            if current:
                records.append((start, current))
            current, size, start = set(), 0, 0
            if boundary:
                continue
        if size == 0:
            start = index
        size += 1
        current |= profile.categories.get(index, set())
    if current:
        records.append((start, current))
    return records


def score(categories: Iterable[str]) -> int:
    return sum(WEIGHTS.get(category, 1) for category in set(categories))


def _qualifies(categories: set[str]) -> bool:
    return (len(categories) >= 3 and bool(categories & IDENTITY_GRADE)) or len(categories) >= 4


def _ranked(categories: set[str]) -> str:
    ordered = sorted(categories, key=lambda category: (-WEIGHTS.get(category, 1), category))
    return ", ".join(ordered)[:120]


def _profile(doc: Document, profile: Profile) -> Finding | None:
    if not profile.categories:
        return None
    blocks = [(line, cats) for line, cats in _records(doc, profile) if _qualifies(cats)]
    rows = [(line, cats) for line, cats in sorted(profile.categories.items()) if _qualifies(cats)]
    qualifying = rows if len(rows) > len(blocks) else blocks
    all_categories = set().union(*profile.categories.values())
    if qualifying:
        best = max(score(cats) for _, cats in qualifying)
        strong = (
            len(qualifying) >= 3
            or best >= HIGH_SCORE
            or any(len(cats) >= 5 or "parent_name" in cats for _, cats in qualifying)
        )
        severity = Severity.HIGH if strong else Severity.MEDIUM
        noun = "record" if len(qualifying) == 1 else "records"
        summary = f"{len(qualifying)} {noun} combining several kinds of personal data"
        evidence: list[Evidence] = [
            CountEvidence(len(qualifying), summary),
            CountEvidence(best, "highest combination score"),
        ]
        evidence.extend(LineEvidence(line, _ranked(cats)) for line, cats in qualifying[:18])
        return Finding("pii.profile", FlagType.PERSONAL_DATA, severity, summary, tuple(evidence))
    nonempty = max(doc.nonempty_lines, 1)
    if (
        profile.datums >= DENSITY_MIN_DATUMS
        and len(all_categories) >= 2
        and profile.datums / nonempty >= DENSITY_RATIO
        and all_categories & IDENTITY_GRADE
    ):
        summary = f"Dense personal data: {profile.datums} items on {nonempty} lines"
        return Finding(
            "pii.profile",
            FlagType.PERSONAL_DATA,
            Severity.MEDIUM,
            summary,
            (CountEvidence(profile.datums, _ranked(all_categories)),),
        )
    return None


def _collect_items(doc: Document, found: Collected, *, tables: bool) -> None:
    numeric, lexical = doc.numeric, doc.lexical
    _collect_emails(doc, found)
    _collect_labels(lexical, found)
    if tables:
        _collect_tables(lexical, found)
    if HAS_DIGIT.search(numeric.content) is not None:
        _collect_phones(numeric, found)
        _collect_financial(numeric, found)
        _collect_identities(numeric, found)


def collect_items(doc: Document, today: datetime.date) -> Collected:
    found = Collected(today)
    _collect_items(doc, found, tables=False)
    return found


def scan(doc: Document, today: datetime.date | None = None) -> list[Finding]:
    found = Collected(today or datetime.datetime.now(tz=datetime.UTC).date())
    _collect_items(doc, found, tables=True)
    _collect_addresses(doc, doc.lexical, found)
    _collect_locations(doc.lexical, found)
    _collect_combos(doc, found)
    findings = _dumps(found)
    profile = _profile(doc, found.profile)
    if profile is not None:
        findings.append(profile)
    return findings

import datetime
import itertools
import re
from collections.abc import Callable, Iterable, Iterator, Mapping
from dataclasses import dataclass, field
from enum import StrEnum

from doxland_scanner.detectors.dates import plausible_birth
from doxland_scanner.text import Document

STRONG_RATIO = 0.5
WEAK_RATIO = 0.9
WEAK_MIN_VALID = 5
MAX_WINDOWS_PER_LINE = 16

_DIGITS = re.compile(r"[0-9]{1,64}", re.ASCII)
_ALNUM = re.compile(r"[0-9A-Z]{1,64}", re.ASCII)

_VERHOEFF_D = (
    (0, 1, 2, 3, 4, 5, 6, 7, 8, 9),
    (1, 2, 3, 4, 0, 6, 7, 8, 9, 5),
    (2, 3, 4, 0, 1, 7, 8, 9, 5, 6),
    (3, 4, 0, 1, 2, 8, 9, 5, 6, 7),
    (4, 0, 1, 2, 3, 9, 5, 6, 7, 8),
    (5, 9, 8, 7, 6, 0, 4, 3, 2, 1),
    (6, 5, 9, 8, 7, 1, 0, 4, 3, 2),
    (7, 6, 5, 9, 8, 2, 1, 0, 4, 3),
    (8, 7, 6, 5, 9, 3, 2, 1, 0, 4),
    (9, 8, 7, 6, 5, 4, 3, 2, 1, 0),
)
_VERHOEFF_P = (
    (0, 1, 2, 3, 4, 5, 6, 7, 8, 9),
    (1, 5, 7, 6, 2, 8, 3, 0, 9, 4),
    (5, 8, 0, 3, 7, 9, 6, 1, 4, 2),
    (8, 9, 1, 6, 0, 4, 3, 5, 2, 7),
    (9, 4, 5, 3, 1, 2, 6, 8, 7, 0),
    (4, 2, 8, 6, 5, 7, 3, 9, 0, 1),
    (2, 7, 9, 3, 8, 0, 6, 4, 1, 5),
    (7, 0, 4, 6, 9, 1, 3, 2, 5, 8),
)
_CN_WEIGHTS = (7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2)
_CN_CHECK = "10X98765432"
_CN_PROVINCES = frozenset(
    {11, 12, 13, 14, 15, 21, 22, 23, 31, 32, 33, 34, 35, 36, 37, 41, 42, 43, 44, 45, 46}
    | {50, 51, 52, 53, 54, 61, 62, 63, 64, 65, 71, 81, 82, 83}
)
_ES_LETTERS = "TRWAGMYFPDXBNJZSQVHLCKE"
_IT_ODD = dict(
    zip(
        "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        (
            *(1, 0, 5, 7, 9, 13, 15, 17, 19, 21),
            *(1, 0, 5, 7, 9, 13, 15, 17, 19, 21),
            *(2, 4, 18, 20, 11, 3, 6, 8, 12, 14, 16, 10, 22, 25, 24, 23),
        ),
        strict=True,
    )
)
_IT_MONTHS = {letter: index for index, letter in enumerate("ABCDEHLMPRST", start=1)}
_IT_OMOCODE = {letter: str(index) for index, letter in enumerate("LMNPQRSTUV")}
_IT_NUMERIC = (6, 7, 9, 10, 12, 13, 14)
_MX_ALPHABET = "0123456789ABCDEFGHIJKLMNÑOPQRSTUVWXYZ"
_MX_STATES = frozenset(
    {
        "AS",
        "BC",
        "BS",
        "CC",
        "CL",
        "CM",
        "CS",
        "CH",
        "DF",
        "DG",
        "GT",
        "GR",
        "HG",
        "JC",
        "MC",
        "MN",
        "MS",
        "NT",
        "NL",
        "OC",
        "PL",
        "QT",
        "QR",
        "SP",
        "SL",
        "SR",
        "TC",
        "TS",
        "TL",
        "VZ",
        "YN",
        "ZS",
        "NE",
    }
)
_GB_BAD_PREFIXES = frozenset({"BG", "GB", "KN", "NK", "NT", "TN", "ZZ"})
_MY_PLACES = frozenset(
    set(range(1, 17))
    | set(range(21, 60))
    | set(range(60, 69))
    | {71, 72}
    | set(range(74, 80))
    | set(range(82, 94))
    | {98, 99}
)
_VN_PROVINCES = frozenset(
    {1, 2, 4, 6, 8, 10, 11, 12, 14, 15, 17, 19, 20, 22, 24, 25, 26, 27, 30, 31, 33, 34, 35}
    | {36, 37, 38, 40, 42, 44, 45, 46, 48, 49, 51, 52, 54, 56, 58, 60, 62, 64, 66, 67, 68}
    | {70, 72, 74, 75, 77, 79, 80, 82, 83, 84, 86, 87, 89, 91, 92, 93, 94, 95, 96}
)
_EG_GOVERNORATES = frozenset(
    {1, 2, 3, 4, 11, 12, 13, 14, 15, 16, 17, 18, 19, 21, 22, 23, 24, 25, 26, 27, 28, 29}
    | {31, 32, 33, 34, 35, 88}
)
_ID_PROVINCES = frozenset(
    set(range(11, 20))
    | {21}
    | set(range(31, 37))
    | set(range(51, 54))
    | set(range(61, 66))
    | set(range(71, 77))
    | {81, 82}
    | set(range(91, 97))
)
_CNIC_PROVINCES = frozenset("1234567")
_UA_EPOCH = datetime.date(1899, 12, 31)
_KR_WEIGHTS = (2, 3, 4, 5, 6, 7, 8, 9, 2, 3, 4, 5)
_RO_WEIGHTS = (2, 7, 9, 1, 4, 6, 3, 5, 8, 2, 7, 9)
_PL_WEIGHTS = (1, 3, 7, 9, 1, 3, 7, 9, 1, 3)
_AR_WEIGHTS = (5, 4, 3, 2, 7, 6, 5, 4, 3, 2)
_UA_WEIGHTS = (-1, 5, 7, 9, 4, 6, 10, 5, 7)
_INN_FIRST = (7, 2, 4, 10, 3, 5, 9, 4, 6, 8)
_INN_SECOND = (3, 7, 2, 4, 10, 3, 5, 9, 4, 6, 8)
_RO_CENTURIES = {
    "1": (1900,),
    "2": (1900,),
    "3": (1800,),
    "4": (1800,),
    "5": (2000,),
    "6": (2000,),
    "7": (1900, 2000),
    "8": (1900, 2000),
    "9": (1900, 2000),
}
_KR_CENTURIES = {
    "1": 1900,
    "2": 1900,
    "5": 1900,
    "6": 1900,
    "3": 2000,
    "4": 2000,
    "7": 2000,
    "8": 2000,
}

EXAMPLE_VALUES = frozenset(
    {
        "AB123456C",
        "QQ123456C",
        "10000000146",
        "11144477735",
        "52998224725",
        "12345678909",
        "11010519491231002X",
        "44051401359",
        "12345678Z",
        "RSSMRA85T10A562S",
        "HEGG560427MVZRRL04",
        "784196865703050",
        "500100732259",
        "11223344595",
        "111222333",
        "123456782",
        "20123456786",
        "123456785",
    }
)


def _is_digits(value: str, size: int) -> bool:
    return len(value) == size and _DIGITS.fullmatch(value) is not None


def _monotone(value: str) -> bool:
    return len(set(value)) == 1


def _placeholder(digits: str) -> bool:
    if len(digits) < 4 or _DIGITS.fullmatch(digits) is None:
        return False
    steps = {(ord(b) - ord(a)) % 10 for a, b in itertools.pairwise(digits)}
    periodic = digits == (digits[:2] * len(digits))[: len(digits)]
    return steps in ({0}, {1}, {9}) or periodic


def luhn(digits: str) -> bool:
    if _DIGITS.fullmatch(digits) is None:
        return False
    total = 0
    for index, ch in enumerate(reversed(digits)):
        value = ord(ch) - 48
        if index % 2 == 1:
            value = value * 2 - 9 if value > 4 else value * 2
        total += value
    return total % 10 == 0


def verhoeff(digits: str) -> bool:
    if _DIGITS.fullmatch(digits) is None:
        return False
    check = 0
    for index, ch in enumerate(reversed(digits)):
        check = _VERHOEFF_D[check][_VERHOEFF_P[index % 8][ord(ch) - 48]]
    return check == 0


def _weighted(digits: str, weights: Iterable[int]) -> int:
    return sum((ord(ch) - 48) * weight for ch, weight in zip(digits, weights, strict=False))


def _century_birth(yy: int, month: int, day: int, today: datetime.date) -> bool:
    return any(plausible_birth(century + yy, month, day, today) for century in (1900, 2000))


def valid_tr_identity(value: str, today: datetime.date | None = None) -> bool:
    if not _is_digits(value, 11) or value[0] == "0" or _monotone(value):
        return False
    d = [ord(ch) - 48 for ch in value]
    odd = d[0] + d[2] + d[4] + d[6] + d[8]
    even = d[1] + d[3] + d[5] + d[7]
    return (odd * 7 - even) % 10 == d[9] and sum(d[:10]) % 10 == d[10]


def valid_br_cpf(value: str, today: datetime.date | None = None) -> bool:
    if not _is_digits(value, 11) or _monotone(value):
        return False
    first = _weighted(value[:9], range(10, 1, -1)) * 10 % 11 % 10
    second = _weighted(value[:10], range(11, 1, -1)) * 10 % 11 % 10
    return value[9:] == f"{first}{second}"


def valid_pl_pesel(value: str, today: datetime.date) -> bool:
    if not _is_digits(value, 11) or _monotone(value):
        return False
    if (10 - _weighted(value, _PL_WEIGHTS) % 10) % 10 != ord(value[10]) - 48:
        return False
    yy, mm, dd = int(value[0:2]), int(value[2:4]), int(value[4:6])
    for offset, century in ((0, 1900), (20, 2000), (80, 1800), (40, 2100), (60, 2200)):
        if offset < mm <= offset + 12:
            return plausible_birth(century + yy, mm - offset, dd, today)
    return False


def valid_ru_snils(value: str, today: datetime.date | None = None) -> bool:
    if not _is_digits(value, 11) or int(value[:9]) <= 1001998:
        return False
    total = _weighted(value[:9], range(9, 0, -1))
    check = total if total < 100 else 0 if total in {100, 101} else total % 101 % 100
    return int(value[9:]) == check


def valid_be_nn(value: str, today: datetime.date) -> bool:
    if not _is_digits(value, 11) or _monotone(value):
        return False
    base, check = int(value[:9]), int(value[9:])
    serial = int(value[6:9])
    if not 1 <= serial <= 997:
        return False
    yy, mm, dd = int(value[0:2]), int(value[2:4]) % 20, int(value[4:6])
    for century, number in ((1900, base), (2000, 2_000_000_000 + base)):
        if 97 - number % 97 != check:
            continue
        if mm == 0 or dd == 0 or plausible_birth(century + yy, mm, dd, today):
            return True
    return False


def valid_de_steuerid(value: str, today: datetime.date | None = None) -> bool:
    if not _is_digits(value, 11) or value[0] == "0":
        return False
    head = value[:10]
    counts = sorted((head.count(digit) for digit in set(head)), reverse=True)
    if counts[0] not in {2, 3} or (len(counts) > 1 and counts[1] > 1):
        return False
    if counts[0] == 3 and any(head[i] == head[i + 1] == head[i + 2] for i in range(8)):
        return False
    product = 10
    for ch in head:
        total = (ord(ch) - 48 + product) % 10 or 10
        product = total * 2 % 11
    check = (11 - product) % 10
    return ord(value[10]) - 48 == check


def valid_ar_cuil(value: str, today: datetime.date | None = None) -> bool:
    if not _is_digits(value, 11) or value[:2] not in {"20", "23", "24", "27"}:
        return False
    remainder = 11 - _weighted(value[:10], _AR_WEIGHTS) % 11
    check = 0 if remainder == 11 else remainder
    return check != 10 and ord(value[10]) - 48 == check


def valid_in_aadhaar(value: str, today: datetime.date | None = None) -> bool:
    return (
        _is_digits(value, 12) and value[0] not in "01" and not _monotone(value) and verhoeff(value)
    )


def valid_jp_mynumber(value: str, today: datetime.date | None = None) -> bool:
    if not _is_digits(value, 12) or _monotone(value):
        return False
    body = [ord(ch) - 48 for ch in value[:11]]
    total = sum(body[11 - n] * (n + 1 if n <= 6 else n - 5) for n in range(1, 12))
    remainder = total % 11
    check = 0 if remainder <= 1 else 11 - remainder
    return ord(value[11]) - 48 == check


def valid_ru_inn(value: str, today: datetime.date | None = None) -> bool:
    if not _is_digits(value, 12) or value[:2] == "00" or _monotone(value):
        return False
    first = _weighted(value[:10], _INN_FIRST) % 11 % 10
    second = _weighted(value[:11], _INN_SECOND) % 11 % 10
    return value[10:] == f"{first}{second}"


def valid_my_nric(value: str, today: datetime.date) -> bool:
    if not _is_digits(value, 12) or int(value[6:8]) not in _MY_PLACES:
        return False
    return _century_birth(int(value[0:2]), int(value[2:4]), int(value[4:6]), today)


def valid_vn_cccd(value: str, today: datetime.date) -> bool:
    if not _is_digits(value, 12) or int(value[:3]) not in _VN_PROVINCES:
        return False
    marker = ord(value[3]) - 48
    if marker > 3:
        return False
    year = (1900 if marker < 2 else 2000) + int(value[4:6])
    return today.year - 120 <= year <= today.year and value[6:] != "000000"


def valid_ro_cnp(value: str, today: datetime.date) -> bool:
    if not _is_digits(value, 13) or value[0] == "0":
        return False
    county, serial = int(value[7:9]), int(value[9:12])
    if not (1 <= county <= 52 or county == 70) or serial == 0:
        return False
    remainder = _weighted(value[:12], _RO_WEIGHTS) % 11
    if (1 if remainder == 10 else remainder) != ord(value[12]) - 48:
        return False
    yy, mm, dd = int(value[1:3]), int(value[3:5]), int(value[5:7])
    return any(plausible_birth(c + yy, mm, dd, today) for c in _RO_CENTURIES[value[0]])


def valid_th_nid(value: str, today: datetime.date | None = None) -> bool:
    if not _is_digits(value, 13) or value[0] not in "12345678" or _monotone(value[1:]):
        return False
    check = (11 - _weighted(value[:12], range(13, 1, -1)) % 11) % 10
    return ord(value[12]) - 48 == check


def valid_kr_rrn_structure(value: str, today: datetime.date) -> bool:
    if not _is_digits(value, 13) or _placeholder(value[7:]):
        return False
    century = _KR_CENTURIES.get(value[6])
    if century is None:
        return False
    return plausible_birth(century + int(value[0:2]), int(value[2:4]), int(value[4:6]), today)


def valid_kr_rrn(value: str, today: datetime.date) -> bool:
    if not valid_kr_rrn_structure(value, today):
        return False
    check = (11 - _weighted(value[:12], _KR_WEIGHTS) % 11) % 10
    return ord(value[12]) - 48 == check


def valid_pk_cnic(value: str, today: datetime.date | None = None) -> bool:
    return (
        _is_digits(value, 13)
        and value[0] in _CNIC_PROVINCES
        and value[1:5] != "0000"
        and value[5:12] != "0000000"
        and not _monotone(value[1:])
    )


def valid_eg_nid(value: str, today: datetime.date) -> bool:
    if not _is_digits(value, 14) or value[0] not in "23":
        return False
    if int(value[7:9]) not in _EG_GOVERNORATES or value[9:13] == "0000":
        return False
    century = 1900 if value[0] == "2" else 2000
    return plausible_birth(century + int(value[1:3]), int(value[3:5]), int(value[5:7]), today)


def valid_ae_eid(value: str, today: datetime.date) -> bool:
    if not _is_digits(value, 15) or not value.startswith("784"):
        return False
    return today.year - 120 <= int(value[3:7]) <= today.year and luhn(value)


def valid_fr_nir(value: str, today: datetime.date) -> bool:
    if len(value) != 15 or _ALNUM.fullmatch(value) is None or value[0] not in "1278":
        return False
    department = value[5:7]
    numeric = value[:5] + {"2A": "19", "2B": "18"}.get(department, department) + value[7:13]
    if not numeric.isdigit() or not value[13:].isdigit() or int(value[7:13]) == 0:
        return False
    month = int(value[3:5])
    if not (1 <= month <= 12 or month == 20 or 30 <= month <= 42 or 50 <= month <= 99):
        return False
    return 97 - int(numeric) % 97 == int(value[13:])


def valid_id_nik(value: str, today: datetime.date) -> bool:
    if not _is_digits(value, 16) or int(value[:2]) not in _ID_PROVINCES:
        return False
    if value[2:4] == "00" or value[4:6] == "00" or value[12:] == "0000":
        return False
    day = int(value[6:8])
    if not 1 <= day <= 31 and not 41 <= day <= 71:
        return False
    return _century_birth(int(value[10:12]), int(value[8:10]), day - 40 if day > 40 else day, today)


def valid_cn_ric(value: str, today: datetime.date) -> bool:
    if len(value) != 18 or not value[:17].isdigit() or value[17] not in "0123456789X":
        return False
    if not value.isascii() or int(value[:2]) not in _CN_PROVINCES:
        return False
    if not plausible_birth(int(value[6:10]), int(value[10:12]), int(value[12:14]), today):
        return False
    return _CN_CHECK[_weighted(value[:17], _CN_WEIGHTS) % 11] == value[17]


def valid_tz_nida(value: str, today: datetime.date) -> bool:
    if not _is_digits(value, 20):
        return False
    return plausible_birth(int(value[0:4]), int(value[4:6]), int(value[6:8]), today)


def valid_cz_rc(value: str, today: datetime.date) -> bool:
    if len(value) not in {9, 10} or _DIGITS.fullmatch(value) is None:
        return False
    yy, mm, dd = int(value[0:2]), int(value[2:4]), int(value[4:6])
    for offset in (0, 50, 20, 70):
        if offset < mm <= offset + 12:
            month = mm - offset
            break
    else:
        return False
    if len(value) == 9:
        return yy < 54 and plausible_birth(1900 + yy, month, dd, today)
    year = 1900 + yy if yy >= 54 else 2000 + yy
    number = int(value)
    checksum = number % 11 == 0 or (int(value[:9]) % 11 == 10 and value[9] == "0")
    return checksum and plausible_birth(year, month, dd, today)


def valid_nl_bsn(value: str, today: datetime.date | None = None) -> bool:
    if not _is_digits(value, 9) or _monotone(value):
        return False
    return (_weighted(value[:8], range(9, 1, -1)) - (ord(value[8]) - 48)) % 11 == 0


def valid_ir_melli(value: str, today: datetime.date | None = None) -> bool:
    if not _is_digits(value, 10) or _monotone(value):
        return False
    remainder = _weighted(value[:9], range(10, 1, -1)) % 11
    check = ord(value[9]) - 48
    return check == remainder if remainder < 2 else check == 11 - remainder


def valid_sa_nid(value: str, today: datetime.date | None = None) -> bool:
    return _is_digits(value, 10) and value[0] in "12" and not _monotone(value[1:]) and luhn(value)


def valid_ua_rnokpp(value: str, today: datetime.date) -> bool:
    if not _is_digits(value, 10) or _monotone(value):
        return False
    if _weighted(value[:9], _UA_WEIGHTS) % 11 % 10 != ord(value[9]) - 48:
        return False
    born = _UA_EPOCH + datetime.timedelta(days=int(value[:5]))
    return plausible_birth(born.year, born.month, born.day, today)


def valid_es_dni(value: str, today: datetime.date | None = None) -> bool:
    if len(value) != 9 or _ALNUM.fullmatch(value) is None:
        return False
    head = value[:8]
    if head[0] in "XYZ":
        head = str("XYZ".index(head[0])) + head[1:]
    if not head.isdigit() or _monotone(head[1:]):
        return False
    return _ES_LETTERS[int(head) % 23] == value[8]


def valid_it_cf(value: str, today: datetime.date) -> bool:
    if len(value) != 16 or _ALNUM.fullmatch(value) is None:
        return False
    numeric = list(value)
    for index in _IT_NUMERIC:
        numeric[index] = _IT_OMOCODE.get(value[index], value[index])
    digits = "".join(numeric[index] for index in _IT_NUMERIC)
    month = _IT_MONTHS.get(value[8])
    if not digits.isdigit() or month is None or not value[:6].isalpha() or not value[11].isalpha():
        return False
    day = int(digits[2:4])
    if not _century_birth(int(digits[0:2]), month, day - 40 if day > 40 else day, today):
        return False
    total = sum(
        _IT_ODD[ch] if index % 2 == 0 else (int(ch) if ch.isdigit() else ord(ch) - 65)
        for index, ch in enumerate(value[:15])
    )
    return chr(65 + total % 26) == value[15]


def valid_mx_curp(value: str, today: datetime.date) -> bool:
    if len(value) != 18 or _ALNUM.fullmatch(value) is None or value[11:13] not in _MX_STATES:
        return False
    if not value[4:10].isdigit() or value[10] not in "HMX" or not value[17].isdigit():
        return False
    century = 1900 if value[16].isdigit() else 2000
    if not plausible_birth(century + int(value[4:6]), int(value[6:8]), int(value[8:10]), today):
        return False
    total = sum(_MX_ALPHABET.index(ch) * (18 - index) for index, ch in enumerate(value[:17]))
    return (10 - total % 10) % 10 == int(value[17])


def valid_cl_rut(value: str, today: datetime.date | None = None) -> bool:
    if not 8 <= len(value) <= 9 or not value[:-1].isdigit() or value[-1] not in "0123456789K":
        return False
    body = value[:-1]
    if int(body) < 1_000_000:
        return False
    total = sum((ord(ch) - 48) * (2 + index % 6) for index, ch in enumerate(reversed(body)))
    remainder = 11 - total % 11
    expected = "0" if remainder == 11 else "K" if remainder == 10 else str(remainder)
    return value[-1] == expected


def valid_gb_nino(value: str, today: datetime.date | None = None) -> bool:
    return (
        len(value) == 9
        and value[:2].isalpha()
        and value[:2] not in _GB_BAD_PREFIXES
        and value[0] not in "DFIQUV"
        and value[1] not in "DFIOQUV"
        and _is_digits(value[2:8], 6)
        and value[8] in "ABCD"
    )


class Strength(StrEnum):
    STRONG = "strong"
    WEAK = "weak"
    LABEL = "label"


type Validator = Callable[[str, datetime.date], bool]


@dataclass(frozen=True, slots=True)
class Kind:
    code: str
    display: str
    validate: Validator
    strength: Strength
    lengths: frozenset[int] = frozenset()
    shape: re.Pattern[str] | None = None
    structural: Validator | None = None


def _shape(pattern: str) -> re.Pattern[str]:
    return re.compile(pattern, re.ASCII)


S, W, L = Strength.STRONG, Strength.WEAK, Strength.LABEL
KINDS: tuple[Kind, ...] = (
    Kind(
        "tr_tckn", "TR TC kimlik", valid_tr_identity, S, frozenset({11}), _shape(r"[1-9][0-9]{10}")
    ),
    Kind("br_cpf", "BR CPF", valid_br_cpf, S, frozenset({11}), _shape(r"[0-9]{11}")),
    Kind("pl_pesel", "PL PESEL", valid_pl_pesel, S, frozenset({11}), _shape(r"[0-9]{11}")),
    Kind("ru_snils", "RU SNILS", valid_ru_snils, S, frozenset({11}), _shape(r"[0-9]{11}")),
    Kind("be_nn", "BE national number", valid_be_nn, S, frozenset({11}), _shape(r"[0-9]{11}")),
    Kind(
        "de_steuerid",
        "DE Steuer-ID",
        valid_de_steuerid,
        S,
        frozenset({11}),
        _shape(r"[1-9][0-9]{10}"),
    ),
    Kind("ar_cuil", "AR CUIL", valid_ar_cuil, S, frozenset({11}), _shape(r"2[0347][0-9]{9}")),
    Kind(
        "in_aadhaar", "IN Aadhaar", valid_in_aadhaar, W, frozenset({12}), _shape(r"[2-9][0-9]{11}")
    ),
    Kind(
        "jp_mynumber", "JP My Number", valid_jp_mynumber, W, frozenset({12}), _shape(r"[0-9]{12}")
    ),
    Kind("ru_inn", "RU INN", valid_ru_inn, S, frozenset({12}), _shape(r"[0-9]{12}")),
    Kind("my_nric", "MY MyKad", valid_my_nric, W, frozenset({12}), _shape(r"[0-9]{12}")),
    Kind("vn_cccd", "VN CCCD", valid_vn_cccd, W, frozenset({12}), _shape(r"0[0-9]{11}")),
    Kind("ro_cnp", "RO CNP", valid_ro_cnp, S, frozenset({13}), _shape(r"[1-9][0-9]{12}")),
    Kind("th_nid", "TH national ID", valid_th_nid, W, frozenset({13}), _shape(r"[1-8][0-9]{12}")),
    Kind(
        "kr_rrn",
        "KR RRN",
        valid_kr_rrn,
        S,
        frozenset({13}),
        _shape(r"[0-9]{13}"),
        valid_kr_rrn_structure,
    ),
    Kind("pk_cnic", "PK CNIC", valid_pk_cnic, L, frozenset({13}), _shape(r"[1-7][0-9]{12}")),
    Kind("eg_nid", "EG national ID", valid_eg_nid, S, frozenset({14}), _shape(r"[23][0-9]{13}")),
    Kind("ae_eid", "AE Emirates ID", valid_ae_eid, S, frozenset({15}), _shape(r"784[0-9]{12}")),
    Kind("fr_nir", "FR NIR", valid_fr_nir, S, frozenset({15}), _shape(r"[1278][0-9]{14}")),
    Kind("id_nik", "ID NIK", valid_id_nik, L, frozenset({16}), _shape(r"[1-9][0-9]{15}")),
    Kind(
        "cn_ric",
        "CN resident ID",
        valid_cn_ric,
        S,
        frozenset({18}),
        _shape(r"[1-8][0-9]{16}[0-9X]"),
    ),
    Kind("tz_nida", "TZ NIDA", valid_tz_nida, W, frozenset({20}), _shape(r"(?:19|20)[0-9]{18}")),
    Kind("cz_rc", "CZ/SK birth number", valid_cz_rc, S, frozenset({10}), _shape(r"[0-9]{10}")),
    Kind("nl_bsn", "NL BSN", valid_nl_bsn, W, frozenset({9}), _shape(r"[0-9]{9}")),
    Kind("ir_melli", "IR national code", valid_ir_melli, W, frozenset({10}), _shape(r"[0-9]{10}")),
    Kind("sa_nid", "SA national ID", valid_sa_nid, W, frozenset({10}), _shape(r"[12][0-9]{9}")),
    Kind("ua_rnokpp", "UA RNOKPP", valid_ua_rnokpp, W, frozenset({10}), _shape(r"[0-9]{10}")),
    Kind("es_dni", "ES DNI/NIE", valid_es_dni, S),
    Kind("it_cf", "IT codice fiscale", valid_it_cf, S),
    Kind("mx_curp", "MX CURP", valid_mx_curp, S),
    Kind("cl_rut", "CL RUT", valid_cl_rut, S),
    Kind("gb_nino", "GB NINO", valid_gb_nino, L),
)
BY_CODE: Mapping[str, Kind] = {kind.code: kind for kind in KINDS}
BY_LENGTH: Mapping[int, tuple[Kind, ...]] = {
    size: tuple(kind for kind in KINDS if size in kind.lengths)
    for size in sorted({size for kind in KINDS for size in kind.lengths})
}

NUMBER_SPAN = re.compile(r"[0-9(+][0-9 ()./+ABKk-]*+", re.ASCII)
DIGIT_RUN = re.compile(r"(?<![0-9])(?P<v>[0-9]{9,20})(?![0-9])", re.ASCII)
_FORMATS: tuple[tuple[str, str, tuple[str, ...]], ...] = (
    ("f_cpf", r"[0-9]{3}\.[0-9]{3}\.[0-9]{3}-[0-9]{2}", ("br_cpf",)),
    ("f_rut", r"[0-9]{1,2}\.[0-9]{3}\.[0-9]{3}-[0-9Kk]", ("cl_rut",)),
    ("f_cuil", r"2[0347]-[0-9]{8}-[0-9]", ("ar_cuil",)),
    ("f_rc", r"[0-9]{6}/[0-9]{3,4}", ("cz_rc",)),
    ("f_rrn", r"[0-9]{6}-[0-9]{7}", ("kr_rrn",)),
    ("f_cnic", r"[1-7][0-9]{4}-[0-9]{7}-[0-9]", ("pk_cnic",)),
    ("f_eid", r"784-[0-9]{4}-[0-9]{7}-[0-9]", ("ae_eid",)),
    ("f_nric", r"[0-9]{6}-[0-9]{2}-[0-9]{4}", ("my_nric",)),
    ("f_g444", r"[0-9]{4}(?P<g>[ -])[0-9]{4}(?P=g)[0-9]{4}", ("in_aadhaar", "jp_mynumber")),
    ("f_snils", r"[0-9]{3}-[0-9]{3}-[0-9]{3}[ -][0-9]{2}", ("ru_snils",)),
    ("f_nn", r"[0-9]{2}\.[0-9]{2}\.[0-9]{2}-[0-9]{3}\.[0-9]{2}", ("be_nn",)),
    ("f_thid", r"[1-8]-[0-9]{4}-[0-9]{5}-[0-9]{2}-[0-9]", ("th_nid",)),
    ("f_melli", r"[0-9]{3}-[0-9]{6}-[0-9]", ("ir_melli",)),
    ("f_nida", r"(?:19|20)[0-9]{6}-[0-9]{5}-[0-9]{5}-[0-9]{2}", ("tz_nida",)),
    (
        "f_nir",
        r"[1278] [0-9]{2} [0-9]{2} (?:[0-9]{2}|2[AB]) [0-9]{3} [0-9]{3} [0-9]{2}",
        ("fr_nir",),
    ),
    ("f_stid", r"[1-9][0-9] [0-9]{3} [0-9]{3} [0-9]{3}", ("de_steuerid",)),
    ("f_bsn", r"[0-9]{4}\.[0-9]{2}\.[0-9]{3}", ("nl_bsn",)),
    (
        "f_nik",
        r"[1-9][0-9](?P<n>[ .])[0-9]{2}(?P=n)[0-9]{2}(?P=n)[0-9]{6}(?P=n)[0-9]{4}",
        ("id_nik",),
    ),
)
FORMATTED = re.compile(
    r"(?<![0-9A-Za-z.\-/])(?<![0-9][ ])(?:"
    + "|".join(f"(?P<{name}>{body})" for name, body, _ in _FORMATS)
    + r")(?![0-9A-Za-z/]|[ .-][0-9])",
    re.ASCII,
)
FORMAT_KINDS: Mapping[str, tuple[Kind, ...]] = {
    name: tuple(BY_CODE[code] for code in codes) for name, _, codes in _FORMATS
}
ALNUM = re.compile(
    r"(?<![0-9A-Za-z])(?:"
    r"(?P<es_dni>[0-9]{8}[ -]?[A-HJ-NP-TV-Z]|[XYZ][ -]?[0-9]{7}[ -]?[A-HJ-NP-TV-Z])"
    r"|(?P<it_cf>[A-Z]{6}[0-9LMNPQRSTUV]{2}[A-EHLMPR-T][0-9LMNPQRSTUV]{2}[A-Z]"
    r"[0-9LMNPQRSTUV]{3}[A-Z])"
    r"|(?P<mx_curp>[A-Z][AEIOUX][A-Z]{2}[0-9]{6}[HMX][A-Z]{2}[B-DF-HJ-NP-TV-Z]{3}[A-Z0-9][0-9])"
    r"|(?P<gb_nino>[A-CEGHJ-PR-TW-Z][A-CEGHJ-NPR-TW-Z][0-9]{6}[A-D])"
    r"|(?P<fr_nir>[1278][0-9]{4}2[AB][0-9]{8})"
    r"|(?P<cn_ric>[1-8][0-9]{16}[Xx])"
    r")(?![0-9A-Za-z])",
    re.ASCII,
)
CNIC_PARTIAL = re.compile(
    r"(?<![0-9A-Za-z.\-/])[1-7][0-9]{4}(?:-[0-9]{8}|[0-9]{7}-[0-9])(?![0-9A-Za-z/]|[ .-][0-9])",
    re.ASCII,
)
NINO_SPACED = re.compile(
    r"(?<![0-9A-Za-z])[A-CEGHJ-PR-TW-Z][A-CEGHJ-NPR-TW-Z] [0-9]{2} [0-9]{2} [0-9]{2} [A-D]"
    r"(?![0-9A-Za-z])",
    re.ASCII,
)
PATTERNS: tuple[re.Pattern[str], ...] = (
    NUMBER_SPAN,
    DIGIT_RUN,
    FORMATTED,
    ALNUM,
    CNIC_PARTIAL,
    NINO_SPACED,
    *(kind.shape for kind in KINDS if kind.shape is not None),
)
_SEPARATORS = str.maketrans("", "", " .-/")


@dataclass(frozen=True, slots=True)
class Candidate:
    kind: Kind
    value: str
    line: int
    formatted: bool


def candidates(doc: Document) -> Iterator[Candidate]:
    for line, match in doc.gated(NUMBER_SPAN, DIGIT_RUN):
        value = match.group("v")
        for kind in BY_LENGTH.get(len(value), ()):
            if kind.shape is not None and kind.shape.fullmatch(value) is not None:
                yield Candidate(kind, value, line, False)
    for line, match in doc.gated(NUMBER_SPAN, FORMATTED):
        name = match.lastgroup
        if name is None:
            continue
        value = match.group(name).translate(_SEPARATORS).upper()
        for kind in FORMAT_KINDS.get(name, ()):
            yield Candidate(kind, value, line, True)
    for line, match in doc.matches(ALNUM):
        name = match.lastgroup
        if name is not None:
            value = match.group(name).translate(_SEPARATORS).upper()
            yield Candidate(BY_CODE[name], value, line, False)
    for line, match in doc.gated(NUMBER_SPAN, CNIC_PARTIAL):
        yield Candidate(BY_CODE["pk_cnic"], match.group().translate(_SEPARATORS), line, False)
    for line, match in doc.matches(NINO_SPACED):
        yield Candidate(BY_CODE["gb_nino"], match.group().translate(_SEPARATORS), line, True)


_EXAMPLE_PARTS: Mapping[str, slice] = {
    "kr_rrn": slice(7, 13),
    "pk_cnic": slice(5, 12),
    "id_nik": slice(2, 12),
    "gb_nino": slice(2, 8),
}


def is_example(kind: Kind, value: str) -> bool:
    if value in EXAMPLE_VALUES:
        return True
    part = _EXAMPLE_PARTS.get(kind.code)
    return part is not None and _placeholder(value[part])


def accepts(kind: Kind, value: str, today: datetime.date, vouched: bool) -> bool:
    if is_example(kind, value):
        return False
    if kind.validate(value, today):
        return True
    return vouched and kind.structural is not None and kind.structural(value, today)


def identify(value: str, today: datetime.date, vouched: bool = False) -> Kind | None:
    compact = value.translate(_SEPARATORS)
    if not 8 <= len(compact) <= 20:
        return None
    return next(
        (
            kind
            for kind in KINDS
            if (vouched or kind.strength is not Strength.LABEL)
            and accepts(kind, compact, today, vouched)
        ),
        None,
    )


def compact(text: str) -> str:
    return text.translate(_SEPARATORS).upper()


@dataclass(slots=True)
class Context:
    lines: set[int] = field(default_factory=set)
    windows: dict[int, list[str]] = field(default_factory=dict)

    def label(self, line: int, window: str) -> None:
        self.lines.add(line)
        if window and len(self.windows.get(line, ())) < MAX_WINDOWS_PER_LINE:
            self.windows.setdefault(line, []).append(compact(window))

    def labelled(self, line: int) -> bool:
        return line in self.lines

    def near(self, line: int, value: str) -> bool:
        return any(value in window for window in self.windows.get(line, ()))


@dataclass(slots=True)
class KindTally:
    seen: int = 0
    valid: int = 0
    accepted: dict[str, int] = field(default_factory=dict)
    pending: dict[str, int] = field(default_factory=dict)

    @property
    def ratio(self) -> float:
        return self.valid / self.seen if self.seen else 0.0

    def plausible(self, strength: Strength) -> bool:
        if strength is Strength.STRONG:
            return self.ratio >= STRONG_RATIO
        if strength is Strength.WEAK:
            return self.ratio >= WEAK_RATIO and self.valid >= WEAK_MIN_VALID
        return False


@dataclass(slots=True)
class Assessment:
    tallies: dict[str, KindTally] = field(default_factory=dict)

    def accepted(self, code: str) -> dict[str, int]:
        tally = self.tallies.get(code)
        return {} if tally is None else tally.accepted


def assess(found: Iterable[Candidate], context: Context, today: datetime.date) -> Assessment:
    assessment = Assessment()
    for candidate in found:
        kind, value = candidate.kind, candidate.value
        tally = assessment.tallies.setdefault(kind.code, KindTally())
        tally.seen += 1
        close = candidate.formatted or context.near(candidate.line, value)
        if not accepts(kind, value, today, close):
            continue
        tally.valid += 1
        if kind.strength is Strength.LABEL or not kind.validate(value, today):
            vouched = close
        else:
            vouched = candidate.formatted or context.labelled(candidate.line)
        target = tally.accepted if vouched else tally.pending
        target.setdefault(value, candidate.line)
    for code, tally in assessment.tallies.items():
        if tally.plausible(BY_CODE[code].strength):
            for value, line in tally.pending.items():
                tally.accepted.setdefault(value, line)
        tally.pending.clear()
    return assessment

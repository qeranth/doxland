import itertools
import re
from dataclasses import dataclass

MIN_DIGITS = 7
MAX_DIGITS = 15
MAX_NATIONAL_DIGITS = 12
MIN_DISTINCT = 3
MAX_REPEAT = 6

_TWO_DIGIT = frozenset(
    {
        "20",
        "27",
        "30",
        "31",
        "32",
        "33",
        "34",
        "36",
        "39",
        "40",
        "41",
        "43",
        "44",
        "45",
        "46",
        "47",
        "48",
        "49",
        "51",
        "52",
        "53",
        "54",
        "55",
        "56",
        "57",
        "58",
        "60",
        "61",
        "62",
        "63",
        "64",
        "65",
        "66",
        "81",
        "82",
        "84",
        "86",
        "90",
        "91",
        "92",
        "93",
        "94",
        "95",
        "98",
    }
)
_THREE_DIGIT = frozenset(
    {
        "211",
        "212",
        "213",
        "216",
        "218",
        "220",
        "221",
        "222",
        "223",
        "224",
        "225",
        "226",
        "227",
        "228",
        "229",
        "230",
        "231",
        "232",
        "233",
        "234",
        "235",
        "236",
        "237",
        "238",
        "239",
        "240",
        "241",
        "242",
        "243",
        "244",
        "245",
        "246",
        "247",
        "248",
        "249",
        "250",
        "251",
        "252",
        "253",
        "254",
        "255",
        "256",
        "257",
        "258",
        "260",
        "261",
        "262",
        "263",
        "264",
        "265",
        "266",
        "267",
        "268",
        "269",
        "290",
        "291",
        "297",
        "298",
        "299",
        "350",
        "351",
        "352",
        "353",
        "354",
        "355",
        "356",
        "357",
        "358",
        "359",
        "370",
        "371",
        "372",
        "373",
        "374",
        "375",
        "376",
        "377",
        "378",
        "380",
        "381",
        "382",
        "383",
        "385",
        "386",
        "387",
        "389",
        "420",
        "421",
        "423",
        "500",
        "501",
        "502",
        "503",
        "504",
        "505",
        "506",
        "507",
        "508",
        "509",
        "590",
        "591",
        "592",
        "593",
        "594",
        "595",
        "596",
        "597",
        "598",
        "599",
        "670",
        "672",
        "673",
        "674",
        "675",
        "676",
        "677",
        "678",
        "679",
        "680",
        "681",
        "682",
        "683",
        "685",
        "686",
        "687",
        "688",
        "689",
        "690",
        "691",
        "692",
        "850",
        "852",
        "853",
        "855",
        "856",
        "870",
        "880",
        "881",
        "882",
        "886",
        "960",
        "961",
        "962",
        "963",
        "964",
        "965",
        "966",
        "967",
        "968",
        "970",
        "971",
        "972",
        "973",
        "974",
        "975",
        "976",
        "977",
        "992",
        "993",
        "994",
        "995",
        "996",
        "998",
    }
)
_PLANS = {
    "1": r"[2-9][0-9]{2}[2-9][0-9]{6}",
    "7": r"[3-9][0-9]{9}",
    "20": r"1[0-25][0-9]{8}|[2-9][0-9]{7,8}",
    "27": r"[1-9][0-9]{8}",
    "30": r"[2-9][0-9]{9}",
    "31": r"[1-9][0-9]{8}",
    "32": r"4[5-9][0-9]{7}|[1-9][0-9]{7}",
    "33": r"[1-9][0-9]{8}",
    "34": r"[5-9][0-9]{8}",
    "36": r"[1-9][0-9]{7,8}",
    "39": r"3[0-9]{8,9}|0[0-9]{5,10}",
    "40": r"[237][0-9]{8}",
    "41": r"[1-9][0-9]{8}",
    "43": r"[1-9][0-9]{3,12}",
    "44": r"7[1-9][0-9]{8}|[1-35-9][0-9]{8,9}",
    "45": r"[2-9][0-9]{7}",
    "46": r"[1-9][0-9]{6,9}",
    "47": r"[2-9][0-9]{7}",
    "48": r"[1-9][0-9]{8}",
    "49": r"1[5-7][0-9]{8,9}|[2-9][0-9]{5,10}",
    "51": r"9[0-9]{8}|[1-8][0-9]{7}",
    "52": r"1?[1-9][0-9]{9}",
    "53": r"[2-9][0-9]{7}",
    "54": r"9?[1-9][0-9]{9}",
    "55": r"[1-9]{2}(?:9[0-9]{8}|[2-5][0-9]{7})",
    "56": r"[2-9][0-9]{8}",
    "57": r"3[0-9]{9}|60[1-8][0-9]{7}",
    "58": r"[2-9][0-9]{9}",
    "60": r"1[0-9]{8,9}|[3-9][0-9]{7,8}",
    "61": r"[2-478][0-9]{8}",
    "62": r"8[1-9][0-9]{7,10}|[2-7][0-9]{6,10}",
    "63": r"9[0-9]{9}|[2-8][0-9]{7,8}",
    "64": r"[2-9][0-9]{7,9}",
    "65": r"[3689][0-9]{7}",
    "66": r"[689][0-9]{8}|[2-7][0-9]{7}",
    "81": r"[789]0[0-9]{8}|[1-9][0-9]{8}",
    "82": r"1[016789][0-9]{7,8}|2[0-9]{7,8}|[3-6][0-9]{8,9}",
    "84": r"[35789][0-9]{8}|2[0-9]{9}",
    "86": r"1[3-9][0-9]{9}|[2-9][0-9]{9,10}",
    "90": r"[2-58][0-9]{9}",
    "91": r"[1-9][0-9]{9}",
    "92": r"3[0-9]{9}|[2-9][0-9]{8,9}",
    "93": r"[2-7][0-9]{8}",
    "94": r"[1-9][0-9]{8}",
    "95": r"[1-9][0-9]{6,9}",
    "98": r"9[0-9]{9}|[1-8][0-9]{9}",
    "212": r"[5-8][0-9]{8}",
    "213": r"[5-7][0-9]{8}|[2-4][0-9]{7}",
    "216": r"[2-9][0-9]{7}",
    "218": r"[2-9][0-9]{7,8}",
    "233": r"[235][0-9]{8}",
    "234": r"[1-9][0-9]{7,9}",
    "243": r"[1-9][0-9]{8}",
    "249": r"[1-9][0-9]{8}",
    "250": r"[27][0-9]{8}",
    "251": r"[1-9][0-9]{8}",
    "254": r"[17][0-9]{8}|[2-6][0-9]{6,8}",
    "255": r"[2-7][0-9]{8}",
    "256": r"[2-7][0-9]{8}",
    "351": r"[29][0-9]{8}",
    "352": r"[2-9][0-9]{4,10}",
    "353": r"[1-9][0-9]{6,8}",
    "358": r"[1-9][0-9]{4,11}",
    "359": r"[2-9][0-9]{6,8}",
    "370": r"[3-9][0-9]{7}",
    "371": r"[2-9][0-9]{7}",
    "372": r"[3-9][0-9]{6,7}",
    "373": r"[2-9][0-9]{7}",
    "374": r"[1-9][0-9]{7}",
    "375": r"[1-4][0-9]{8}",
    "380": r"[3-9][0-9]{8}",
    "381": r"[1-9][0-9]{6,9}",
    "385": r"[1-9][0-9]{7,8}",
    "386": r"[1-7][0-9]{7}",
    "420": r"[2-9][0-9]{8}",
    "421": r"[2-9][0-9]{8}",
    "852": r"[2-9][0-9]{7}",
    "853": r"[2-8][0-9]{7}",
    "855": r"[1-9][0-9]{7,8}",
    "856": r"[2-9][0-9]{7,9}",
    "880": r"1[3-9][0-9]{8}|[2-9][0-9]{6,9}",
    "886": r"[2-9][0-9]{7,8}",
    "960": r"[3-9][0-9]{6}",
    "961": r"[1-9][0-9]{6,7}",
    "962": r"[2-9][0-9]{7,8}",
    "963": r"[1-9][0-9]{7,8}",
    "964": r"[1-9][0-9]{7,9}",
    "965": r"[124-69][0-9]{7}",
    "966": r"5[0-9]{8}|[1-4][0-9]{7}",
    "967": r"[1-7][0-9]{6,8}",
    "968": r"[279][0-9]{7}",
    "970": r"[2-9][0-9]{7,8}",
    "971": r"5[024568][0-9]{7}|[2-79][0-9]{7}",
    "972": r"[2-9][0-9]{7,8}",
    "973": r"[136-9][0-9]{7}",
    "974": r"[3-7][0-9]{7}",
    "977": r"[1-9][0-9]{7,9}",
    "992": r"[3-9][0-9]{8}",
    "993": r"[1-6][0-9]{7}",
    "994": r"[1-9][0-9]{8}",
    "995": r"[3-7][0-9]{8}",
    "996": r"[3-9][0-9]{8}",
    "998": r"[3-9][0-9]{8}",
}
PLANS: dict[str, re.Pattern[str]] = {
    code: re.compile(pattern, re.ASCII) for code, pattern in _PLANS.items()
}
FICTIONAL: dict[str, re.Pattern[str]] = {
    "1": re.compile(r"[2-9][0-9]{2}55501[0-9]{2}", re.ASCII),
    "44": re.compile(
        r"7700900[0-9]{3}|20794600[0-9]{2}|2079460[0-9]{3}|11[3-8]4960[0-9]{3}"
        r"|1[2-6]14960[0-9]{3}|1632960[0-9]{3}|2896496[0-9]{3}|2920180[0-9]{3}"
        r"|8081570[0-9]{3}|9098790[0-9]{3}|3069990[0-9]{3}",
        re.ASCII,
    ),
    "33": re.compile(r"[1-5]99[0-9]{6}|63998[0-9]{4}", re.ASCII),
    "61": re.compile(r"49157[01][0-9]{3}|255501[0-9]{2}|370100[0-9]{2}", re.ASCII),
}
INTERNATIONAL = re.compile(
    r"(?<![0-9A-Za-z+])(?P<p>(?:\+|00)[1-9][0-9 ().-]{6,22}[0-9])(?![0-9])", re.ASCII
)
WHATSAPP = re.compile(
    r"(?i)(?:(?<![a-z0-9.-])wa\.me/|(?<![a-z0-9-])whatsapp\.com/send/?\?phone=)"
    r"\+?(?P<p>[1-9][0-9]{7,14})(?![0-9])",
    re.ASCII,
)
VALUE = re.compile(r"(?P<p>\+?\(?[0-9][0-9 ().-]{5,22}[0-9])(?![0-9])", re.ASCII)
_NATIONAL_FORMATS = (
    ("tr", r"0?5(?:0[1-7]|[345][0-9]|61)[ .-]?[0-9]{3}[ .-]?[0-9]{2}[ .-]?[0-9]{2}"),
    ("cn", r"1[3-9][0-9][ -][0-9]{4}[ -][0-9]{4}"),
    ("jp", r"0[789]0-[0-9]{4}-[0-9]{4}"),
    ("kr", r"01[016789]-[0-9]{3,4}-[0-9]{4}"),
    ("in", r"[6-9][0-9]{4} [0-9]{5}"),
    ("br", r"\([1-9]{2}\) ?9[0-9]{4}-[0-9]{4}"),
    ("ru", r"8 ?\(9[0-9]{2}\) ?[0-9]{3}-[0-9]{2}-[0-9]{2}"),
    ("us", r"\([2-9][0-9]{2}\) ?[2-9][0-9]{2}-[0-9]{4}|[2-9][0-9]{2}-[2-9][0-9]{2}-[0-9]{4}"),
    ("de", r"01[5-7][0-9][ /-][0-9]{7,8}"),
    ("fr", r"0[67][ .][0-9]{2}[ .][0-9]{2}[ .][0-9]{2}[ .][0-9]{2}"),
    ("gb", r"07[1-9][0-9]{2} ?[0-9]{6}"),
    ("es", r"[67][0-9]{2} [0-9]{3} [0-9]{3}"),
    ("it", r"3[0-9]{2} [0-9]{3} [0-9]{4}"),
    ("nl", r"06[ -]?[0-9]{8}"),
    ("id", r"08[1-9][0-9]-[0-9]{3,4}-[0-9]{3,4}"),
    ("my", r"01[0-9]-[0-9]{3,4} ?[0-9]{4}"),
    ("ph", r"09[0-9]{2}[ -][0-9]{3}[ -][0-9]{4}"),
    ("vn", r"0[35789][0-9][ .][0-9]{3}[ .][0-9]{4}"),
    ("th", r"0[689][0-9]-[0-9]{3}-[0-9]{4}"),
    ("bd", r"01[3-9][0-9]{2}-[0-9]{6}"),
    ("pk", r"03[0-4][0-9]-[0-9]{7}"),
    ("eg", r"01[0125] [0-9]{4} [0-9]{4}"),
    ("sa", r"05[0-9] [0-9]{3} [0-9]{4}"),
    ("ke", r"07[0-9]{2} [0-9]{3} [0-9]{3}"),
    ("ro", r"07[2-9][0-9] [0-9]{3} [0-9]{3}"),
    ("ua", r"0[3-9][0-9] [0-9]{3}-[0-9]{2}-[0-9]{2}"),
)
NATIONAL = re.compile(
    r"(?<![0-9A-Za-z+(])(?:"
    + "|".join(f"(?P<{name}>{body})" for name, body in _NATIONAL_FORMATS)
    + r")(?![0-9])",
    re.ASCII,
)
_POSTAL_SHAPE = re.compile(r"[0-9]{5}-[0-9]{3}|[0-9]{2}-[0-9]{3}|[0-9]{3}-[0-9]{4}", re.ASCII)
_GROUP = re.compile(r"[0-9]{1,15}", re.ASCII)
_BAD_SEPARATORS = ("  ", "--", "..", "-.", ".-", "((", "))", "()", ")(", "-)", "(-")
_REGIONS = {
    "tr": "90",
    "cn": "86",
    "jp": "81",
    "kr": "82",
    "in": "91",
    "br": "55",
    "ru": "7",
    "us": "1",
    "de": "49",
    "fr": "33",
    "gb": "44",
    "es": "34",
    "it": "39",
    "nl": "31",
    "id": "62",
    "my": "60",
    "ph": "63",
    "vn": "84",
    "th": "66",
    "bd": "880",
    "pk": "92",
    "eg": "20",
    "sa": "966",
    "ke": "254",
    "ro": "40",
    "ua": "380",
}
_TRUNK_EIGHT = frozenset({"ru"})
_NO_TRUNK = frozenset({"cn", "in", "br", "us", "es", "it"})


class NumberingPlanError(ValueError):
    pass


def check_tables() -> None:
    codes = {"1", "7"} | _TWO_DIGIT | _THREE_DIGIT
    for code in (*PLANS, *FICTIONAL, *_REGIONS.values()):
        if code not in codes:
            raise NumberingPlanError(code)
    if set(_REGIONS) != {name for name, _ in _NATIONAL_FORMATS}:
        raise NumberingPlanError("regions")


check_tables()
PATTERNS: tuple[re.Pattern[str], ...] = (
    INTERNATIONAL,
    WHATSAPP,
    VALUE,
    NATIONAL,
    *PLANS.values(),
    *FICTIONAL.values(),
)


@dataclass(frozen=True, slots=True)
class Phone:
    country: str
    number: str

    @property
    def key(self) -> str:
        return self.number


def _well_formed(raw: str) -> bool:
    if raw.count("(") != raw.count(")") or raw.count("(") > 2:
        return False
    return not any(bad in raw for bad in _BAD_SEPARATORS)


def plausible_number(digits: str) -> bool:
    if len(set(digits)) < MIN_DISTINCT:
        return False
    run = 1
    for previous, current in itertools.pairwise(digits):
        run = run + 1 if previous == current else 1
        if run > MAX_REPEAT:
            return False
    return True


def _calling_code(digits: str) -> str | None:
    if digits[:1] in {"1", "7"}:
        return digits[:1]
    if digits[:2] in _TWO_DIGIT:
        return digits[:2]
    if digits[:3] in _THREE_DIGIT:
        return digits[:3]
    return None


def split_international(digits: str) -> Phone | None:
    if not MIN_DIGITS + 1 <= len(digits) <= MAX_DIGITS:
        return None
    code = _calling_code(digits)
    if code is None:
        return None
    number = digits[len(code) :]
    plan = PLANS.get(code)
    if plan is None:
        if len(number) < 4:
            return None
    elif plan.fullmatch(number) is None:
        if number.startswith("0") and plan.fullmatch(number[1:]) is not None:
            number = number[1:]
        else:
            return None
    fictional = FICTIONAL.get(code)
    if fictional is not None and fictional.fullmatch(number) is not None:
        return None
    return Phone(code, number) if plausible_number(number) else None


def parse_international(raw: str) -> Phone | None:
    if not _well_formed(raw):
        return None
    body = raw[1:] if raw.startswith("+") else raw[2:] if raw.startswith("00") else raw
    groups = _GROUP.findall(body.replace("(0)", ""))
    for size in range(len(groups), 0, -1):
        digits = "".join(groups[:size])
        if len(digits) < MIN_DIGITS + 1:
            return None
        phone = split_international(digits)
        if phone is not None:
            return phone
    return None


def national_key(digits: str, region: str | None) -> str:
    if region in _TRUNK_EIGHT and digits.startswith("8") and len(digits) == 11:
        return digits[1:]
    if region not in _NO_TRUNK and digits.startswith("0"):
        return digits[1:]
    return digits


def parse_national(raw: str, region: str) -> Phone | None:
    if not _well_formed(raw):
        return None
    code = _REGIONS[region]
    phone = split_international(code + national_key("".join(_GROUP.findall(raw)), region))
    return phone if phone is not None and phone.country == code else None


def parse_labelled(raw: str) -> Phone | None:
    stripped = raw.strip()
    if stripped.startswith(("+", "00")):
        return parse_international(stripped)
    if not _well_formed(stripped) or _POSTAL_SHAPE.fullmatch(stripped) is not None:
        return None
    groups = _GROUP.findall(stripped)
    for size in range(len(groups), 0, -1):
        digits = "".join(groups[:size])
        if len(digits) < MIN_DIGITS:
            return None
        if len(digits) <= MAX_NATIONAL_DIGITS and plausible_number(digits):
            return Phone("", national_key(digits, None))
    return None

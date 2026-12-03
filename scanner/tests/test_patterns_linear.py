import importlib
import itertools
import pkgutil
import re
import time
from types import ModuleType

import pytest

import doxland_scanner.detectors
from doxland_scanner.detectors import FAMILIES, all_patterns, links
from doxland_scanner.text import Document
from doxland_scanner.urls import URL_STOP

PARSER = importlib.import_module("re._parser")
CONSTANTS = importlib.import_module("re._constants")
REPEATS = {"MAX_REPEAT", "MIN_REPEAT", "POSSESSIVE_REPEAT"}
NEWLINE_TERMINATORS = {URL_STOP.pattern, links.BENIGN_SCRIPT.pattern}
MAX_BOUND = 4096
CONTENT_MODULES = ("doxland_scanner.text", "doxland_scanner.urls")


def _module_patterns(value: object, depth: int = 0) -> list[re.Pattern[str]]:
    if isinstance(value, re.Pattern):
        return [value]
    if depth >= 3:
        return []
    if isinstance(value, list | tuple | set | frozenset):
        return [found for item in value for found in _module_patterns(item, depth + 1)]
    if isinstance(value, dict):
        return [found for item in value.values() for found in _module_patterns(item, depth + 1)]
    patterns = getattr(value, "patterns", None)
    if isinstance(patterns, tuple) and not isinstance(value, type | ModuleType):
        return _module_patterns(patterns, depth + 1)
    return []


def content_patterns() -> tuple[re.Pattern[str], ...]:
    names = [*CONTENT_MODULES]
    names += [
        info.name
        for info in pkgutil.iter_modules(
            doxland_scanner.detectors.__path__, "doxland_scanner.detectors."
        )
    ]
    found: dict[int, re.Pattern[str]] = {id(pattern): pattern for pattern in all_patterns()}
    for name in names:
        module = importlib.import_module(name)
        for value in vars(module).values():
            for pattern in _module_patterns(value):
                found.setdefault(id(pattern), pattern)
    return tuple(found.values())


PATTERNS = content_patterns()
IDS = [f"{index}:{pattern.pattern[:40]}" for index, pattern in enumerate(PATTERNS)]

ALPHABET = [
    "a",
    "A",
    "0",
    "9",
    "-",
    "_",
    " ",
    ".",
    "@",
    ":",
    "/",
    "%",
    "=",
    "+",
    "|",
    "x",
    "\u0131",
    "\u0436",
    "\u0627",
    "\u4e2d",
    "\u0e01",
    "\uac00",
    "\u0663",
    "\u0301",
    "/",
    ",",
    "(",
]
PREFIXES = [
    "eyJ",
    "eyJa.",
    "eyJ-",
    "AKIA",
    "ghp_",
    "sk-",
    "sk-ant-api03-",
    "xoxb-",
    "glpat-",
    "http://",
    "https://a",
    "xn--",
    "javascript:",
    "data:text/html",
    "-----BEGIN ",
    "0x",
    "+90",
    "05",
    "1 ",
    "1-",
    "TR00 ",
    "a@",
    "a@a.",
    "aa.",
    "a:",
    "a=",
    "pwd=",
    "secret: ",
    "postgres://a:",
    "123456789:",
    "AccountKey=",
    "mah. ",
    "no: 1 ",
    "dob ",
    "12 Oak ",
    "ul. ",
    "\u0443\u043b. 5 ",
    "\u8eab\u4efd\u8bc1",
    "+7 ",
    "+90 532 ",
    "784-",
    "1990\u5e74",
    "\u5e73\u6210",
    "tel: +",
    "\u0430\u0434\u0440\u0435\u0441: ",
    "\u59d3\u540d\uff1a",
    "12 de ",
    "12 March ",
    "ngay 1 thang ",
    "wa.me/",
    "maps/@41.",
    "konum: 41.",
    "no. 5 ",
    "Hauptstra",
    "\uac15\ub0a8\uad6c ",
    "101\ub3d9 ",
    "1\u4e01\u76ee",
    "123.456.789-",
    "AB 12 34 ",
    "RSSMRA",
    "name,dob,",
    "(11) 9",
    "8 (9",
    "-----",
]


def _walk(node: object) -> list[tuple[str, object]]:
    found: list[tuple[str, object]] = []
    for op, av in getattr(node, "data", []):
        name = str(op)
        found.append((name, av))
        if name in REPEATS:
            found.extend(_walk(av[2]))
        elif name == "SUBPATTERN":
            found.extend(_walk(av[3]))
        elif name == "BRANCH":
            for branch in av[1]:
                found.extend(_walk(branch))
        elif name in {"ASSERT", "ASSERT_NOT"}:
            found.extend(_walk(av[1]))
        elif name == "ATOMIC_GROUP":
            found.extend(_walk(av))
    return found


def _repeats(node: object) -> list[tuple[str, int, int, object]]:
    return [
        (name, av[0], av[1], av[2])
        for name, av in _walk(node)
        if name in REPEATS and isinstance(av, tuple)
    ]


NEWLINE_CATEGORIES = frozenset(
    {
        "CATEGORY_SPACE",
        "CATEGORY_NOT_DIGIT",
        "CATEGORY_NOT_WORD",
        "CATEGORY_UNI_SPACE",
        "CATEGORY_UNI_NOT_DIGIT",
        "CATEGORY_UNI_NOT_WORD",
    }
)


def _item_matches_newline(name: str, av: object) -> bool:
    if name == "LITERAL":
        return av == 10
    if name == "RANGE" and isinstance(av, tuple):
        return bool(av[0] <= 10 <= av[1])
    return name == "CATEGORY" and str(av) in NEWLINE_CATEGORIES


def _class_matches_newline(items: object) -> bool:
    pairs = [(str(op), av) for op, av in (items if isinstance(items, list) else [])]
    negated = any(name == "NEGATE" for name, _ in pairs)
    newline = any(_item_matches_newline(name, av) for name, av in pairs)
    return newline != negated


def test_there_are_many_patterns() -> None:
    assert len(PATTERNS) > 60


def test_helper_patterns_outside_the_registry_are_checked_too() -> None:
    registered = {id(pattern) for pattern in all_patterns()}
    checked = {id(pattern) for pattern in PATTERNS}
    assert registered < checked
    sources = {pattern.pattern for pattern in PATTERNS}
    assert r"[0-9]{1,64}" in sources
    assert r"(?![0-9])\d" in sources


def quantifier_problems(pattern: re.Pattern[str]) -> list[str]:
    problems: list[str] = []
    tree = PARSER.parse(pattern.pattern, pattern.flags)
    for name, low, high, body in _repeats(tree):
        unbounded = high == CONSTANTS.MAXREPEAT
        if low > high:
            problems.append("range")
        if unbounded and name != "POSSESSIVE_REPEAT":
            problems.append("unbounded")
        if not unbounded and high > MAX_BOUND:
            problems.append("bound")
        if high > 1 and any(inner[2] > 1 for inner in _repeats(body)):
            problems.append("nested")
    return problems


def newline_problems(pattern: re.Pattern[str]) -> list[str]:
    problems: list[str] = []
    tree = PARSER.parse(pattern.pattern, pattern.flags)
    for name, av in _walk(tree):
        if name == "IN" and _class_matches_newline(av):
            problems.append("class")
        if name == "ANY" and pattern.flags & re.DOTALL:
            problems.append("dotall")
        if name == "LITERAL" and av == 10:
            problems.append("literal")
        if name == "NOT_LITERAL" and av != 10:
            problems.append("class")
    return problems


@pytest.mark.parametrize("pattern", PATTERNS, ids=IDS)
def test_no_unbounded_or_nested_quantifiers(pattern: re.Pattern[str]) -> None:
    assert quantifier_problems(pattern) == [], pattern.pattern


@pytest.mark.parametrize("pattern", [p for p in PATTERNS if p.pattern not in NEWLINE_TERMINATORS])
def test_patterns_never_match_across_lines(pattern: re.Pattern[str]) -> None:
    assert newline_problems(pattern) == [], pattern.pattern


@pytest.mark.parametrize(
    ("raw", "problem"),
    [
        (r"(a+)+$", "unbounded"),
        (r"(?:a{1,5}){1,5}", "nested"),
        (r"(?:\.[a-z]{1,3}){3}", "nested"),
        (r"[a-z]{1,5000}", "bound"),
        (r"x*y", "unbounded"),
        (r"x+?y", "unbounded"),
    ],
)
def test_quantifier_check_catches_dangerous_shapes(raw: str, problem: str) -> None:
    assert problem in quantifier_problems(re.compile(raw))


@pytest.mark.parametrize(
    ("raw", "problem"),
    [
        (r"a\sb", "class"),
        (r"a[^x]b", "class"),
        (r"a\Wb", "class"),
        (r"a\nb", "literal"),
        (r"(?s)a.b", "dotall"),
        (r"a[\x00-\x20]b", "class"),
    ],
)
def test_newline_check_catches_spanning_shapes(raw: str, problem: str) -> None:
    assert problem in newline_problems(re.compile(raw))


def _adversarial(size: int) -> list[str]:
    inputs = [ch * size for ch in ALPHABET]
    inputs += [(prefix * (size // len(prefix) + 1))[:size] for prefix in PREFIXES]
    inputs += [(prefix + "a" * 200 + " ") * (size // 205) for prefix in PREFIXES]
    return inputs


ADVERSARIAL = _adversarial(32 * 1024)


@pytest.mark.parametrize("pattern", PATTERNS, ids=IDS)
def test_patterns_run_in_linear_time(pattern: re.Pattern[str]) -> None:
    worst = 0.0
    for text in ADVERSARIAL:
        doc = Document(text)
        started = time.perf_counter()
        for _ in doc.matches(pattern):
            pass
        worst = max(worst, time.perf_counter() - started)
    assert worst < 0.25, (pattern.pattern, worst)


@pytest.mark.parametrize("family", sorted(FAMILIES))
def test_families_stay_within_budget_on_large_adversarial_input(family: str) -> None:
    size = 2 * 1024 * 1024
    for text in (
        ("eyJa." * (size // 5))[:size],
        ("a@a." * (size // 4))[:size],
        ("http://a" * (size // 8))[:size],
        ("1 " * (size // 2))[:size],
        ("\n" * size),
        ("x" * 70 + "\n") * (size // 71),
        ("\u0443\u043b. 5 \u0434. " * (size // 10))[:size],
        ("\u4e2d\u6587\u5e02\u533a\u8def" * (size // 5))[:size],
        ("\u0663" * size)[: size // 2],
        ("Tel: +90 532 " * (size // 13))[:size],
        ("name,dob,phone,address\n" + "a,1990-01-01,+90 532 123 45 67,x\n" * (size // 34))[:size],
        ("1990\u5e74" * (size // 5))[:size],
        ("\u0627\u0644\u0627\u0633\u0645: " * (size // 8))[:size],
        ("12 March " * (size // 9))[:size],
    ):
        doc = Document(text)
        started = time.perf_counter()
        FAMILIES[family](doc)
        assert time.perf_counter() - started < 5.0


FRAGMENTS = [
    "http://",
    "https://xn--",
    "%",
    "%zz",
    "[",
    "]",
    ":",
    "@",
    "0x",
    "\u0430",
    "\u200b",
    "\u202e",
    "\U0001f600",
    "AKIA",
    "eyJ",
    "-----BEGIN PRIVATE KEY-----",
    "\\n",
    "\r\n",
    "\t",
    "TR33 ",
    "+90 ",
    "05",
    "..",
    "=",
    "'",
    "`",
    "javascript:",
    "data:text/html,",
    "Mah. ",
    "No: 5",
    "1" * 19,
    "a" * 300,
    "password=",
    "postgres://u:",
    "\u0443\u043b. ",
    "\u8eab\u4efd\u8bc1\uff1a",
    "+7 9",
    "1990\u5e74",
    "Tel: ",
    "\u0663",
    "\u200c",
    "name,dob,phone\n",
    "Ad Soyad: ",
    "2A",
    "wa.me/9",
]


def test_detectors_never_raise_on_odd_input() -> None:
    for index, parts in enumerate(itertools.product(FRAGMENTS, repeat=3)):
        if index % 23:
            continue
        doc = Document("".join(parts) + "\n" + "".join(reversed(parts)))
        for family in FAMILIES.values():
            for finding in family(doc):
                assert all(
                    len(str(item.to_json().get("excerpt", ""))) <= 120 for item in finding.evidence
                )

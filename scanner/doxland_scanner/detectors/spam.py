import re
from collections import Counter, deque
from collections.abc import Mapping
from dataclasses import dataclass

from doxland_scanner.detectors.vocabulary import unspaced
from doxland_scanner.findings import (
    CountEvidence,
    Evidence,
    Finding,
    FlagType,
    LineEvidence,
    Severity,
)
from doxland_scanner.lists import DataFileError, load_locale_phrases
from doxland_scanner.text import Document, fold_lexical
from doxland_scanner.urls import extract

REPETITION_MIN_LINES = 50
REPETITION_RATIO = 0.8
LINK_FARM_MIN_URLS = 20
LINK_FARM_RATIO = 0.3
KEYWORD_MIN_HITS = 5
MAX_PHRASE_TOKENS = 8
MAX_EVIDENCE_PHRASES = 18

TOKEN = re.compile(r"[\w\u0900-\u0dff]++")
UNSPACED_TEXT = re.compile(
    "[\u0e00-\u0eff\u1000-\u109f\u1100-\u11ff\u1780-\u17ff\u3040-\u30ff\u3130-\u318f\u3400-\u4dbf\u4e00-\u9fff\uac00-\ud7af\uf900-\ufaff]"
)
PATTERNS: tuple[re.Pattern[str], ...] = (TOKEN, UNSPACED_TEXT)


@dataclass(frozen=True, slots=True)
class Phrase:
    text: str
    display: str
    tokens: tuple[str, ...]
    locales: frozenset[str]


@dataclass(frozen=True, slots=True)
class KeywordIndex:
    by_last: Mapping[str, tuple[Phrase, ...]]
    unspaced: tuple[Phrase, ...]
    locales: frozenset[str]


def build_index(sources: Mapping[str, tuple[str, ...]]) -> KeywordIndex:
    folded: dict[str, set[str]] = {}
    displays: dict[str, str] = {}
    for locale, entries in sorted(sources.items()):
        seen: set[str] = set()
        for entry in entries:
            phrase = fold_lexical(entry)
            if not phrase or phrase in seen:
                raise DataFileError(f"spam/{locale}.txt")
            seen.add(phrase)
            folded.setdefault(phrase, set()).add(locale)
            displays.setdefault(phrase, entry)
    by_last: dict[str, list[Phrase]] = {}
    scriptless: list[Phrase] = []
    for text, locales in sorted(folded.items()):
        if any(unspaced(ch) for ch in text):
            scriptless.append(Phrase(text, displays[text], (), frozenset(locales)))
            continue
        tokens = tuple(TOKEN.findall(text))
        if not tokens or len(tokens) > MAX_PHRASE_TOKENS:
            raise DataFileError(f"spam:{text}")
        indexed = Phrase(text, displays[text], tokens, frozenset(locales))
        by_last.setdefault(tokens[-1], []).append(indexed)
    return KeywordIndex(
        {token: tuple(phrases) for token, phrases in by_last.items()},
        tuple(scriptless),
        frozenset(sources),
    )


INDEX = build_index(load_locale_phrases("spam"))


def keyword_hits(folded: str, index: KeywordIndex = INDEX) -> Counter[Phrase]:
    hits: Counter[Phrase] = Counter()
    window: deque[str] = deque(maxlen=MAX_PHRASE_TOKENS)
    for match in TOKEN.finditer(folded):
        token = match.group()
        window.append(token)
        for phrase in index.by_last.get(token, ()):
            size = len(phrase.tokens)
            if size <= len(window) and all(
                window[len(window) - size + offset] == part
                for offset, part in enumerate(phrase.tokens)
            ):
                hits[phrase] += 1
    if index.unspaced and UNSPACED_TEXT.search(folded) is not None:
        for phrase in index.unspaced:
            count = folded.count(phrase.text)
            if count:
                hits[phrase] += count
    return hits


def _repetition(doc: Document) -> Finding | None:
    normalized = [" ".join(line.split()).casefold() for line in doc.lines]
    nonempty = [line for line in normalized if line]
    if len(nonempty) < REPETITION_MIN_LINES:
        return None
    text, count = Counter(nonempty).most_common(1)[0]
    if count / len(nonempty) <= REPETITION_RATIO:
        return None
    first = normalized.index(text) + 1
    evidence: tuple[Evidence, ...] = (
        CountEvidence(count, f"{count} of {len(nonempty)} non-empty lines are identical"),
        LineEvidence(first, "first occurrence of the repeated line"),
    )
    return Finding(
        "spam.repetition", FlagType.SPAM, Severity.MEDIUM, "Highly repetitive content", evidence
    )


def _link_farm(doc: Document) -> Finding | None:
    urls = extract(doc)
    if len(urls) < LINK_FARM_MIN_URLS:
        return None
    lines = len({url.line for url in urls})
    nonempty = max(doc.nonempty_lines, 1)
    if lines / nonempty <= LINK_FARM_RATIO:
        return None
    hosts = Counter(url.host for url in urls)
    evidence: list[Evidence] = [
        CountEvidence(len(urls), f"{len(urls)} URLs on {lines} of {nonempty} non-empty lines"),
        CountEvidence(len(hosts), f"{len(hosts)} distinct hosts"),
    ]
    evidence.extend(CountEvidence(n, host[:120]) for host, n in hosts.most_common(10))
    return Finding(
        "spam.link_farm", FlagType.SPAM, Severity.MEDIUM, "Dense list of links", tuple(evidence)
    )


def _keywords(doc: Document) -> Finding | None:
    hits = keyword_hits(doc.lexical.content)
    total = sum(hits.values())
    if total < KEYWORD_MIN_HITS:
        return None
    locales = sorted(set().union(*(phrase.locales for phrase in hits)))
    ranked = sorted(hits.items(), key=lambda item: (-item[1], item[0].text))
    evidence: list[Evidence] = [
        CountEvidence(len(locales), ("locales: " + ", ".join(locales))[:120])
    ]
    evidence.extend(
        CountEvidence(count, phrase.display[:120])
        for phrase, count in ranked[:MAX_EVIDENCE_PHRASES]
    )
    return Finding(
        "spam.keywords",
        FlagType.SPAM,
        Severity.LOW,
        f"Spam phrases ({total} hits)",
        tuple(evidence),
    )


def scan(doc: Document) -> list[Finding]:
    return [f for f in (_repetition(doc), _link_farm(doc), _keywords(doc)) if f is not None]

import datetime
from collections.abc import Callable, Iterable

from doxland_scanner.detectors import identity, links, pii, secrets, spam
from doxland_scanner.findings import (
    MAX_SUMMARY,
    CountEvidence,
    Finding,
    FlagType,
    LineEvidence,
    Severity,
)
from doxland_scanner.text import Document, mask_digits, sanitize

SUFFIX = ".title"
SPAM_MIN_HITS = 2
MAX_TITLE_CHARS = 120
TR_IDENTITY = "tr_tckn"


class InvalidTitleError(ValueError):
    pass


def _one(detector: str, flag_type: FlagType, summary: str, sample: str) -> Finding:
    return Finding(
        detector,
        flag_type,
        Severity.MEDIUM,
        sanitize(summary, MAX_SUMMARY) or "Title finding",
        (CountEvidence(1, sanitize(sample) or "[redacted]"),),
    )


def _sample(finding: Finding) -> str:
    first = finding.evidence[0]
    return first.excerpt if isinstance(first, LineEvidence) else first.sample


def _content_rules(
    doc: Document, scan: Callable[[Document], list[Finding]], flag_type: FlagType
) -> list[Finding]:
    return [
        _one(found.detector + SUFFIX, flag_type, f"Title: {found.summary}", _sample(found))
        for found in scan(doc)
    ]


def _spam(doc: Document) -> list[Finding]:
    hits = spam.keyword_hits(doc.lexical.content)
    total = sum(hits.values())
    if total < SPAM_MIN_HITS:
        return []
    phrase = min(hits.items(), key=lambda item: (-item[1], item[0].text))[0]
    summary = f"Spam phrases in the title ({total} hits)"
    return [_one("spam.keywords.title", FlagType.SPAM, summary, phrase.display)]


def _first(items: Iterable[str]) -> str | None:
    return next(iter(items), None)


def _masked(value: str | None, prefix: int = 0) -> str | None:
    return None if value is None else mask_digits(value[prefix:], value[:prefix])


def _pii(doc: Document, today: datetime.date) -> list[Finding]:
    found = pii.collect_items(doc, today)
    national = next(
        (
            f"{identity.BY_CODE[code].display} {mask_digits(value)}"
            for code, tally in sorted(found.identities.tallies.items())
            if code != TR_IDENTITY
            for value in tally.accepted
        ),
        None,
    )
    items = (
        ("pii.email.title", "Email address", next((m for _, m in found.emails.values()), None)),
        ("pii.phone.title", "Phone number", _masked(_first(found.phones))),
        ("pii.card.title", "Payment card number", _masked(_first(found.cards))),
        ("pii.iban.title", "IBAN", _masked(_first(found.ibans), 2)),
        (
            "pii.tr_identity.title",
            "Turkish identity number",
            _masked(_first(found.identities.accepted(TR_IDENTITY))),
        ),
        ("pii.national_id.title", "National identity number", national),
    )
    return [
        _one(detector, FlagType.PERSONAL_DATA, f"{what} in the title", sample)
        for detector, what, sample in items
        if sample is not None
    ]


def scan(doc: Document, today: datetime.date | None = None) -> list[Finding]:
    if len(doc.content) > MAX_TITLE_CHARS or len(doc.lines) != 1:
        raise InvalidTitleError
    return [
        *_content_rules(doc, secrets.scan, FlagType.SECRET_LEAK),
        *_content_rules(doc, links.scan, FlagType.MALICIOUS_LINK),
        *_spam(doc),
        *_pii(doc, today or datetime.datetime.now(tz=datetime.UTC).date()),
    ]

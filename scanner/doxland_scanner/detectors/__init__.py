import re
from collections.abc import Callable

from doxland_scanner import urls
from doxland_scanner.detectors import links, pii, secrets, spam, title
from doxland_scanner.findings import Finding
from doxland_scanner.text import Document

type Family = Callable[[Document], list[Finding]]

TITLE = "title"

FAMILIES: dict[str, Family] = {
    "secret": secrets.scan,
    "link": links.scan,
    "spam": spam.scan,
    "pii": pii.scan,
}

PASSES: dict[str, Family] = FAMILIES | {TITLE: title.scan}

VERDICT_FAMILIES = (*FAMILIES, TITLE)


def family_of(detector: str) -> str | None:
    if detector.endswith(title.SUFFIX):
        return TITLE
    family = detector.partition(".")[0]
    return family if family in FAMILIES else None


def all_patterns() -> tuple[re.Pattern[str], ...]:
    return (*secrets.PATTERNS, *urls.PATTERNS, *links.PATTERNS, *spam.PATTERNS, *pii.PATTERNS)

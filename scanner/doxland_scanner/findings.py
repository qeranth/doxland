import re
from dataclasses import dataclass
from enum import StrEnum

from doxland_scanner.text import sanitize

MAX_EVIDENCE = 20
MAX_EXCERPT = 120
MAX_SUMMARY = 200
MAX_DETECTOR = 64
MAX_LINE = 2**31 - 1

_DETECTOR = re.compile(r"[a-z0-9_]+(?:\.[a-z0-9_]+){0,7}", re.ASCII)


class FlagType(StrEnum):
    SECRET_LEAK = "secret_leak"
    MALICIOUS_LINK = "malicious_link"
    SPAM = "spam"
    PERSONAL_DATA = "personal_data"
    BLOCKED_HASH_MATCH = "blocked_hash_match"


class Severity(StrEnum):
    LOW = "low"
    MEDIUM = "medium"
    HIGH = "high"
    CRITICAL = "critical"


class InvalidFindingError(ValueError):
    pass


def _check_text(value: object, limit: int) -> str:
    if not isinstance(value, str) or not 1 <= len(value) <= limit:
        raise InvalidFindingError
    return value


def _check_positive(value: object) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or not 1 <= value <= MAX_LINE:
        raise InvalidFindingError
    return value


@dataclass(frozen=True, slots=True)
class LineEvidence:
    line: int
    excerpt: str

    def __post_init__(self) -> None:
        _check_positive(self.line)
        _check_text(self.excerpt, MAX_EXCERPT)

    def to_json(self) -> dict[str, object]:
        return {"line": self.line, "excerpt": self.excerpt}


@dataclass(frozen=True, slots=True)
class CountEvidence:
    count: int
    sample: str

    def __post_init__(self) -> None:
        _check_positive(self.count)
        _check_text(self.sample, MAX_EXCERPT)

    def to_json(self) -> dict[str, object]:
        return {"count": self.count, "sample": self.sample}


type Evidence = LineEvidence | CountEvidence


@dataclass(frozen=True, slots=True)
class Finding:
    detector: str
    flag_type: FlagType
    severity: Severity
    summary: str
    evidence: tuple[Evidence, ...]

    def __post_init__(self) -> None:
        if len(self.detector) > MAX_DETECTOR or _DETECTOR.fullmatch(self.detector) is None:
            raise InvalidFindingError
        if not isinstance(self.flag_type, FlagType) or not isinstance(self.severity, Severity):
            raise InvalidFindingError
        _check_text(self.summary, MAX_SUMMARY)
        if not 1 <= len(self.evidence) <= MAX_EVIDENCE:
            raise InvalidFindingError
        if not all(isinstance(item, LineEvidence | CountEvidence) for item in self.evidence):
            raise InvalidFindingError

    def to_json(self) -> dict[str, object]:
        return {
            "detector": self.detector,
            "flag_type": self.flag_type.value,
            "severity": self.severity.value,
            "summary": self.summary,
            "evidence": [item.to_json() for item in self.evidence],
        }

    def to_flag(self, paste_id: str, blob_hash: str) -> dict[str, object]:
        return {"paste_id": paste_id, "blob_hash": blob_hash, **self.to_json()}


def _evidence_from_json(raw: object) -> Evidence:
    if not isinstance(raw, dict):
        raise InvalidFindingError
    keys = set(raw)
    if keys == {"line", "excerpt"}:
        return LineEvidence(line=_check_positive(raw["line"]), excerpt=raw["excerpt"])
    if keys == {"count", "sample"}:
        return CountEvidence(count=_check_positive(raw["count"]), sample=raw["sample"])
    raise InvalidFindingError


def finding_from_json(raw: object) -> Finding:
    if not isinstance(raw, dict) or set(raw) != {
        "detector",
        "flag_type",
        "severity",
        "summary",
        "evidence",
    }:
        raise InvalidFindingError
    evidence = raw["evidence"]
    if not isinstance(evidence, list) or len(evidence) > MAX_EVIDENCE:
        raise InvalidFindingError
    try:
        flag_type = FlagType(raw["flag_type"])
        severity = Severity(raw["severity"])
    except ValueError as exc:
        raise InvalidFindingError from exc
    return Finding(
        detector=_check_text(raw["detector"], MAX_DETECTOR),
        flag_type=flag_type,
        severity=severity,
        summary=raw["summary"],
        evidence=tuple(_evidence_from_json(item) for item in evidence),
    )


MAX_TRACKED = 50_000


class EvidenceBuilder:
    def __init__(self, limit: int = MAX_EVIDENCE) -> None:
        self._limit = limit
        self._items: list[LineEvidence] = []
        self._seen: set[tuple[int, str]] = set()
        self.total = 0

    def add(self, line: int, excerpt: str, key: str | None = None) -> None:
        marker = (line, excerpt if key is None else key)
        if marker in self._seen:
            return
        if len(self._seen) < MAX_TRACKED:
            self._seen.add(marker)
        self.total += 1
        if len(self._items) < self._limit:
            clean = sanitize(excerpt, MAX_EXCERPT) or "[redacted]"
            self._items.append(LineEvidence(line=min(max(line, 1), MAX_LINE), excerpt=clean))

    def build(self) -> tuple[Evidence, ...]:
        if self.total <= self._limit:
            return tuple(self._items)
        head: list[Evidence] = list(self._items[: self._limit - 1])
        head.append(CountEvidence(count=self.total, sample=self._items[0].excerpt))
        return tuple(head)

    def __bool__(self) -> bool:
        return self.total > 0

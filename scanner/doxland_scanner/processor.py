import asyncio
import logging
import time
from collections.abc import AsyncIterator
from contextlib import asynccontextmanager
from dataclasses import dataclass
from enum import StrEnum

from doxland_scanner import tracing
from doxland_scanner.core import (
    MAX_VERDICT_FINDINGS,
    CoreClient,
    FetchOutcome,
    Judgement,
    ScanTarget,
    SubmitOutcome,
    Verdict,
    VerdictOutcome,
)
from doxland_scanner.detectors import TITLE, VERDICT_FAMILIES, family_of
from doxland_scanner.events import Event
from doxland_scanner.findings import CountEvidence, Evidence, Finding, FlagType, Severity
from doxland_scanner.logs import Telemetry
from doxland_scanner.pool import DetectorPool, FamilyResult, Outcome, ScanOutput
from doxland_scanner.store import DUPLICATE_CAP, ScanStore

DUPLICATE_MIN_PASTES = 5
DUPLICATE_MIN_BYTES = 64


class Result(StrEnum):
    FLAGGED = "flagged"
    CLEAN = "clean"
    ENCRYPTED = "encrypted"
    DUPLICATE = "duplicate"
    GONE = "gone"
    NOT_SCANNABLE = "not_scannable"
    INACTIVE = "inactive"
    IGNORED = "ignored"
    STALE = "stale"


@dataclass(frozen=True, slots=True)
class Scanned:
    result: Result
    kind: str | None = None
    revision: int | None = None


@dataclass(frozen=True, slots=True)
class Detected:
    findings: list[Finding]
    completed: set[str]


ACCEPTED = frozenset({SubmitOutcome.CREATED, SubmitOutcome.EXISTING})


def judge(accepted: int, completed: set[str]) -> tuple[Judgement, tuple[str, ...]]:
    families = tuple(family for family in VERDICT_FAMILIES if family in completed)
    if accepted > 0:
        return Judgement.FLAGGED, families
    if len(families) < len(VERDICT_FAMILIES):
        return Judgement.INCOMPLETE, families
    return Judgement.CLEAN, families


def blocklist_finding(target: ScanTarget) -> Finding | None:
    evidence: list[Evidence] = []
    if target.blocklist_exact:
        evidence.append(CountEvidence(1, "exact content hash is blocked"))
    if target.blocklist_normalized:
        evidence.append(CountEvidence(1, "normalized content hash is blocked"))
    if not evidence:
        return None
    return Finding(
        "blocklist.normalized",
        FlagType.BLOCKED_HASH_MATCH,
        Severity.CRITICAL,
        "Content matches a blocked hash",
        tuple(evidence),
    )


def duplicate_finding(count: int) -> Finding:
    amount = f"at least {count}" if count >= DUPLICATE_CAP else str(count)
    return Finding(
        "spam.duplicate",
        FlagType.SPAM,
        Severity.LOW,
        f"Same content posted in {amount} pastes within 24 hours",
        (CountEvidence(count, "pastes with identical normalized content"),),
    )


def count_outcomes(telemetry: Telemetry, results: tuple[FamilyResult, ...]) -> None:
    for result in results:
        if result.outcome is Outcome.TIMEOUT:
            telemetry.metrics.detector_timeouts.inc(result.family)
            telemetry.log(logging.WARNING, "detector pass timed out", family=result.family)
        elif result.outcome is Outcome.ERROR:
            telemetry.metrics.errors.inc("detector")
            telemetry.log(logging.ERROR, "detector pass failed", family=result.family)


class KeyedLock:
    def __init__(self) -> None:
        self._locks: dict[str, tuple[asyncio.Lock, int]] = {}

    @asynccontextmanager
    async def hold(self, key: str) -> AsyncIterator[None]:
        lock, users = self._locks.get(key, (asyncio.Lock(), 0))
        self._locks[key] = (lock, users + 1)
        try:
            async with lock:
                yield
        finally:
            lock, users = self._locks[key]
            if users == 1:
                del self._locks[key]
            else:
                self._locks[key] = (lock, users - 1)

    def __len__(self) -> int:
        return len(self._locks)


class Processor:
    def __init__(
        self,
        core: CoreClient,
        store: ScanStore,
        pool: DetectorPool,
        telemetry: Telemetry,
    ) -> None:
        self._core = core
        self._store = store
        self._pool = pool
        self._metrics = telemetry.metrics
        self._telemetry = telemetry
        self.locks = KeyedLock()

    async def process(self, event: Event) -> Scanned:
        async with self.locks.hold(event.paste_id):
            return await self._process(event)

    async def _process(self, event: Event) -> Scanned:
        if not event.scannable:
            return Scanned(Result.IGNORED)
        if event.encrypted is True:
            return Scanned(Result.ENCRYPTED)
        scanned = await self._scan(event, event.target_revision)
        if event.restores and scanned.revision is not None and scanned.revision > 1:
            await self._history(event, scanned.revision)
        return scanned

    async def _scan(self, event: Event, revision: int | None) -> Scanned:
        target = await self._core.fetch(event.paste_id, revision)
        if target is FetchOutcome.GONE:
            return Scanned(Result.GONE)
        if target is FetchOutcome.NOT_SCANNABLE:
            return Scanned(Result.NOT_SCANNABLE)
        if target is FetchOutcome.ENCRYPTED:
            self._metrics.errors.inc("encrypted_content")
            self._telemetry.log(
                logging.WARNING,
                "core offered encrypted content for scanning",
            )
            return Scanned(Result.NOT_SCANNABLE)
        if target.status != "active":
            return Scanned(Result.INACTIVE, target.kind)
        if await self._store.is_done(target.paste_id, target.blob_hash, target.title_tag):
            return Scanned(Result.DUPLICATE, target.kind, target.revision)
        detected = await self._findings(target)
        accepted = 0
        completed = set(detected.completed)
        for finding in detected.findings:
            outcome = await self._core.submit(finding, target.paste_id, target.blob_hash)
            if outcome in {SubmitOutcome.STALE, SubmitOutcome.GONE}:
                result = Result.STALE if outcome is SubmitOutcome.STALE else Result.GONE
                return Scanned(result, target.kind)
            self._record(finding, outcome)
            if outcome in ACCEPTED:
                accepted += 1
                continue
            family = family_of(finding.detector)
            if family is None:
                completed.clear()
            else:
                completed.discard(family)
        judgement, families = judge(accepted, completed)
        verdict = Verdict(
            paste_id=target.paste_id,
            revision=target.revision,
            blob_hash=target.blob_hash,
            title_tag=target.title_tag,
            ruleset=self._store.ruleset,
            outcome=judgement,
            findings=min(accepted, MAX_VERDICT_FINDINGS),
            families=families,
        )
        stored = await self._core.verdict(verdict)
        if stored is not VerdictOutcome.STORED:
            result = Result.STALE if stored is VerdictOutcome.STALE else Result.GONE
            return Scanned(result, target.kind)
        self._metrics.verdicts.inc(judgement.value)
        await self._store.mark_done(target.paste_id, target.blob_hash, target.title_tag)
        result = Result.FLAGGED if detected.findings else Result.CLEAN
        return Scanned(result, target.kind, target.revision)

    async def _history(self, event: Event, current: int) -> None:
        for revision in range(current - 1, 0, -1):
            result = (await self._scan(event, revision)).result
            self._metrics.history.inc(result.value)
            if result in {Result.NOT_SCANNABLE, Result.INACTIVE}:
                return

    async def _findings(self, target: ScanTarget) -> Detected:
        started = time.monotonic()
        parent = tracing.current()
        span = None if parent is None else parent.child("scanner.detect", tracing.SpanKind.INTERNAL)
        if span is not None:
            span.set("doxland.job", "detect")
        output: ScanOutput | None = None
        title: FamilyResult | None = None
        try:
            output = await self._pool.scan(target.content, target.kind)
            title = await self._pool.scan_title(target.title)
        finally:
            if span is not None and title is None:
                span.finish("detect_failed")
        elapsed = time.monotonic() - started
        self._metrics.scan_seconds.observe(elapsed)
        self._metrics.scanned_bytes.inc(amount=len(target.content.encode("utf-8")))
        results = (*output.results, title)
        failed = any(result.outcome is not Outcome.OK for result in results)
        if span is not None:
            span.finish("detector_incomplete" if failed else None)
        count_outcomes(self._telemetry, results)
        self._telemetry.log(
            logging.DEBUG,
            "paste scanned",
            revision=target.revision,
            kind=target.kind or "none",
            duration_ms=round(elapsed * 1000),
            flags=len(output.findings) + len(title.findings),
        )
        findings = [*output.findings, *title.findings]
        completed = {result.family for result in results if result.outcome is Outcome.OK}
        blocked = blocklist_finding(target)
        if blocked is not None:
            findings.insert(0, blocked)
        if output.normalized_length is None:
            completed.discard("spam")
        elif output.normalized_length >= DUPLICATE_MIN_BYTES:
            count = await self._store.duplicates(target.content_tag, target.paste_id)
            if count >= DUPLICATE_MIN_PASTES:
                findings.append(duplicate_finding(count))
        return Detected(findings, completed)

    def _record(self, finding: Finding, outcome: SubmitOutcome) -> None:
        if outcome is SubmitOutcome.CREATED:
            self._metrics.flags.inc(finding.flag_type.value, finding.severity.value)
            if family_of(finding.detector) == TITLE:
                self._metrics.title_findings.inc(finding.flag_type.value)
        elif outcome is SubmitOutcome.REJECTED:
            self._metrics.errors.inc("submit_rejected")
            self._telemetry.log(
                logging.ERROR,
                "core rejected a flag",
                detector=finding.detector,
            )

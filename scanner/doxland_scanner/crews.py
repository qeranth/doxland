from enum import StrEnum

from doxland_scanner.core import (
    MAX_CREW_FINDINGS,
    CoreClient,
    CrewOutcome,
    CrewVerdict,
    Judgement,
    VerdictOutcome,
)
from doxland_scanner.events import CrewEvent
from doxland_scanner.findings import Finding
from doxland_scanner.logs import Telemetry
from doxland_scanner.pool import DetectorPool, FamilyResult, Outcome
from doxland_scanner.processor import KeyedLock, count_outcomes
from doxland_scanner.store import ScanStore

DESCRIPTION_KIND = "text"


class CrewHandled(StrEnum):
    CLEAN = "clean"
    FLAGGED = "flagged"
    INCOMPLETE = "incomplete"
    DUPLICATE = "duplicate"
    STALE = "stale"
    GONE = "gone"


class CrewScanner:
    def __init__(
        self, core: CoreClient, store: ScanStore, pool: DetectorPool, telemetry: Telemetry
    ) -> None:
        self._core = core
        self._store = store
        self._pool = pool
        self._metrics = telemetry.metrics
        self._telemetry = telemetry
        self.locks = KeyedLock()

    async def scan(self, event: CrewEvent) -> CrewHandled:
        async with self.locks.hold(event.crew_id):
            return self._done(await self._scan(event))

    async def _scan(self, event: CrewEvent) -> CrewHandled:
        text = await self._core.crew(event.crew_id)
        if text is CrewOutcome.GONE:
            return CrewHandled.GONE
        if await self._store.is_crew_done(text.crew_id, text.version):
            return CrewHandled.DUPLICATE
        results: list[FamilyResult] = [await self._pool.scan_title(text.name)]
        if text.description:
            output = await self._pool.scan(text.description, DESCRIPTION_KIND)
            results.extend(output.results)
        findings: list[Finding] = [finding for result in results for finding in result.findings]
        failed = any(result.outcome is not Outcome.OK for result in results)
        count_outcomes(self._telemetry, tuple(results))
        outcome = (
            Judgement.FLAGGED if findings else (Judgement.INCOMPLETE if failed else Judgement.CLEAN)
        )
        verdict = CrewVerdict(
            crew_id=text.crew_id,
            version=text.version,
            ruleset=self._store.ruleset,
            outcome=outcome,
            findings=tuple(findings[:MAX_CREW_FINDINGS]),
        )
        stored = await self._core.crew_verdict(verdict)
        if stored is VerdictOutcome.STALE:
            return CrewHandled.STALE
        if stored is VerdictOutcome.GONE:
            return CrewHandled.GONE
        if outcome is not Judgement.INCOMPLETE:
            await self._store.mark_crew_done(text.crew_id, text.version)
        return CrewHandled(outcome.value)

    def _done(self, handled: CrewHandled) -> CrewHandled:
        self._metrics.crew_scans.inc(handled.value)
        return handled

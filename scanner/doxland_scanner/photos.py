import logging
from enum import StrEnum

from doxland_scanner.childsafety import ChildSafety, MatchVerdict
from doxland_scanner.core import CoreClient, PhotoOutcome, PhotoResult, VerdictOutcome
from doxland_scanner.events import PhotoEvent
from doxland_scanner.logs import Telemetry


class ProviderUnavailableError(Exception):
    stage = "child_safety"


class PhotoHandled(StrEnum):
    CLEAR = "clear"
    MATCH = "match"
    ERROR = "error"
    GONE = "gone"
    DECIDED = "decided"
    STALE = "stale"


class PhotoChecker:
    def __init__(self, core: CoreClient, safety: ChildSafety, telemetry: Telemetry) -> None:
        self._core = core
        self._safety = safety
        self._metrics = telemetry.metrics
        self._telemetry = telemetry

    async def check(self, event: PhotoEvent, final: bool) -> PhotoHandled:
        fetched = await self._core.photo(event.paste_id, event.position)
        if fetched is PhotoOutcome.GONE:
            return self._done(PhotoHandled.GONE)
        if fetched is PhotoOutcome.DECIDED:
            return self._done(PhotoHandled.DECIDED)
        try:
            answer = await self._safety.check(fetched.data)
        finally:
            fetched.wipe()
        if answer.verdict is MatchVerdict.UNAVAILABLE and not final:
            self._metrics.photo_events.inc("retry")
            raise ProviderUnavailableError
        result = {
            MatchVerdict.CLEAR: PhotoResult.CLEAR,
            MatchVerdict.HIT: PhotoResult.MATCH,
            MatchVerdict.UNAVAILABLE: PhotoResult.ERROR,
        }[answer.verdict]
        reference = answer.reference if result is PhotoResult.MATCH else None
        stored = await self._core.photo_verdict(event.paste_id, event.position, result, reference)
        if stored is VerdictOutcome.STALE:
            return self._done(PhotoHandled.STALE)
        if stored is VerdictOutcome.GONE:
            return self._done(PhotoHandled.GONE)
        self._metrics.child_safety.inc(result.value)
        if result is PhotoResult.MATCH:
            self._telemetry.log(logging.WARNING, "child-safety match recorded", stage="photo")
        elif result is PhotoResult.ERROR:
            self._telemetry.log(logging.WARNING, "child-safety check unavailable", stage="photo")
        return self._done(PhotoHandled(result.value))

    def _done(self, handled: PhotoHandled) -> PhotoHandled:
        self._metrics.photo_events.inc(handled.value)
        return handled

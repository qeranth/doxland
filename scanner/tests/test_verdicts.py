import io

import pytest

from doxland_scanner.config import LogLevel
from doxland_scanner.core import CoreError
from doxland_scanner.events import Event
from doxland_scanner.findings import Finding, FlagType, LineEvidence, Severity
from doxland_scanner.logs import Telemetry, configure
from doxland_scanner.metrics import ScannerMetrics
from doxland_scanner.pool import DetectorPool, FamilyResult, Outcome, ScanOutput
from doxland_scanner.processor import Processor, Result, judge
from doxland_scanner.text import KINDS
from tests.helpers import BLOB, EMPTY_TITLE, VERDICT_FAMILIES, FakeCore, StoredPaste, joined
from tests.helpers import title_tag as hashed
from tests.test_processor import MemoryStore

PASTE = "Ab3dE5gH9jK1"
TOKEN = joined("gh", "p_", "aB3dE5fG7hJ9kL1mN3pQ5rS7tU9vW1xY3z5A")
SECRET = f"token: {TOKEN}\n"
BLOB_2 = "cd" * 32


def _event(revision: int | None = None, blob: str | None = BLOB) -> Event:
    if revision is None:
        return Event("1-0", "paste.created", PASTE, "1", False, blob, None)
    return Event(
        "1-0",
        "paste.updated",
        PASTE,
        "2",
        False,
        blob,
        "active",
        None,
        change="revision",
        revision=revision,
    )


def _setup(core: FakeCore, pool: DetectorPool) -> tuple[Processor, MemoryStore, ScannerMetrics]:
    store = MemoryStore()
    metrics = ScannerMetrics()
    telemetry = Telemetry(metrics, configure(LogLevel.DEBUG, io.StringIO()))
    return Processor(core.client(), store, pool, telemetry), store, metrics


class ScriptedPool(DetectorPool):
    def __init__(
        self, failed: dict[str, Outcome], findings: tuple[Finding, ...] = (), digest: bool = True
    ) -> None:
        self.failed = failed
        self.findings = findings
        self.digest = digest

    async def scan(self, content: str, kind: str | None = None) -> ScanOutput:
        results = tuple(
            FamilyResult(
                family,
                self.failed.get(family, Outcome.OK),
                tuple(f for f in self.findings if f.detector.startswith(family + ".")),
            )
            for family in VERDICT_FAMILIES[:4]
        )
        return ScanOutput(results, len(content) if self.digest else None)

    async def scan_title(self, title: str) -> FamilyResult:
        return FamilyResult("title", self.failed.get("title", Outcome.OK), ())


SPAM = Finding(
    "spam.keywords", FlagType.SPAM, Severity.LOW, "Spam phrases", (LineEvidence(1, "free robux"),)
)


@pytest.mark.asyncio
async def test_a_clean_scan_posts_a_clean_verdict_after_its_flags(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("meeting notes for monday\n", title="monday notes")
    processor, store, metrics = _setup(core, pool)
    assert (await processor.process(_event())).result is Result.CLEAN
    assert core.verdicts == [
        {
            "paste_id": PASTE,
            "revision": 1,
            "blob_hash": BLOB,
            "title_tag": hashed("monday notes"),
            "ruleset": "2026.11.3",
            "outcome": "clean",
            "findings": 0,
            "families": list(VERDICT_FAMILIES),
        }
    ]
    assert store.done_key(PASTE, BLOB, hashed("monday notes")) in store.done
    assert metrics.verdicts.value("clean") == 1
    assert core.failures == []


@pytest.mark.asyncio
async def test_a_verdict_follows_every_flag_of_the_scan(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste(SECRET, title=f"backup {TOKEN}")
    processor, _, metrics = _setup(core, pool)
    assert (await processor.process(_event())).result is Result.FLAGGED
    paths = [
        request.url.path.rsplit("/", 1)[1] for request in core.requests if request.method == "POST"
    ]
    assert paths == ["flags", "flags", "verdicts"]
    assert core.detectors(PASTE) == {"secret.github_token", "secret.github_token.title"}
    assert core.verdicts[0]["outcome"] == "flagged"
    assert core.verdicts[0]["findings"] == 2
    assert metrics.title_findings.value("secret_leak") == 1
    assert metrics.verdicts.value("flagged") == 1


@pytest.mark.asyncio
async def test_a_title_finding_alone_flags_clean_content(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("nothing to see\n", title="mail person@mail.example-mail.org")
    processor, _, _ = _setup(core, pool)
    assert (await processor.process(_event())).result is Result.FLAGGED
    assert core.detectors(PASTE) == {"pii.email.title"}
    flag = core.created[0]
    assert flag["flag_type"] == "personal_data"
    assert flag["severity"] == "medium"
    assert flag["evidence"] == [{"count": 1, "sample": "p***@mail.example-mail.org"}]
    assert core.outcomes(PASTE) == ["flagged"]


@pytest.mark.asyncio
async def test_a_title_only_edit_is_scanned_again(pool: DetectorPool) -> None:
    core = FakeCore()
    paste = StoredPaste("same content\n", title="first title")
    core.pastes[PASTE] = paste
    processor, store, _ = _setup(core, pool)
    assert (await processor.process(_event())).result is Result.CLEAN
    assert (await processor.process(_event())).result is Result.DUPLICATE
    paste.history = {1: ("same content\n", BLOB)}
    paste.titles = {1: "first title"}
    paste.revision = 2
    paste.title = f"now with {TOKEN}"
    assert (await processor.process(_event(2))).result is Result.FLAGGED
    assert core.outcomes(PASTE) == ["clean", "flagged"]
    assert core.verdicts[1]["revision"] == 2
    assert core.verdicts[1]["title_tag"] == hashed(paste.title)
    assert store.done_key(PASTE, BLOB, hashed("first title")) in store.done
    assert store.done_key(PASTE, BLOB, hashed(paste.title)) in store.done


@pytest.mark.asyncio
async def test_a_stale_verdict_ends_without_a_done_key(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("clean text\n")
    core.verdict_status = 409
    processor, store, metrics = _setup(core, pool)
    assert (await processor.process(_event())).result is Result.STALE
    assert store.done == set()
    assert metrics.verdicts.values == {}


@pytest.mark.asyncio
async def test_a_vanished_paste_ends_the_verdict(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("clean text\n")
    core.verdict_status = 404
    processor, store, _ = _setup(core, pool)
    assert (await processor.process(_event())).result is Result.GONE
    assert store.done == set()


@pytest.mark.asyncio
@pytest.mark.parametrize("status", [401, 403, 422, 429, 500, 503])
async def test_verdict_failures_leave_the_entry_pending(pool: DetectorPool, status: int) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("clean text\n")
    core.verdict_status = status
    processor, store, _ = _setup(core, pool)
    with pytest.raises(CoreError):
        await processor.process(_event())
    assert store.done == set()


@pytest.mark.asyncio
@pytest.mark.parametrize("family", VERDICT_FAMILIES)
@pytest.mark.parametrize("outcome", [Outcome.TIMEOUT, Outcome.ERROR])
async def test_a_family_that_did_not_complete_makes_the_verdict_incomplete(
    family: str, outcome: Outcome
) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("clean text\n", title="a title")
    processor, store, _ = _setup(core, ScriptedPool({family: outcome}))
    assert (await processor.process(_event())).result is Result.CLEAN
    verdict = core.verdicts[0]
    assert verdict["outcome"] == "incomplete"
    assert verdict["findings"] == 0
    assert verdict["families"] == [name for name in VERDICT_FAMILIES if name != family]
    assert store.done_key(PASTE, BLOB, hashed("a title")) in store.done


@pytest.mark.asyncio
async def test_a_failed_duplicate_fingerprint_leaves_spam_incomplete() -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("clean text\n")
    processor, _, _ = _setup(core, ScriptedPool({}, digest=False))
    await processor.process(_event())
    assert core.verdicts[0]["outcome"] == "incomplete"
    assert core.verdicts[0]["families"] == ["secret", "link", "pii", "title"]


@pytest.mark.asyncio
async def test_findings_win_over_an_incomplete_family() -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("clean text\n")
    processor, _, _ = _setup(core, ScriptedPool({"pii": Outcome.TIMEOUT}, (SPAM,)))
    assert (await processor.process(_event())).result is Result.FLAGGED
    assert core.verdicts[0]["outcome"] == "flagged"
    assert core.verdicts[0]["families"] == ["secret", "link", "spam", "title"]


@pytest.mark.asyncio
async def test_a_finding_core_refuses_never_yields_a_clean_verdict() -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("clean text\n")
    core.refused.add("spam.keywords")
    processor, _, _ = _setup(core, ScriptedPool({}, (SPAM,)))
    await processor.process(_event())
    assert core.verdicts[0]["outcome"] == "incomplete"
    assert core.verdicts[0]["families"] == ["secret", "link", "pii", "title"]


@pytest.mark.asyncio
async def test_a_refused_blocklist_finding_drops_every_family() -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("clean text\n", exact=True)
    core.refused.add("blocklist.normalized")
    processor, _, _ = _setup(core, ScriptedPool({}))
    await processor.process(_event())
    assert core.verdicts[0] == core.verdicts[0] | {"outcome": "incomplete", "families": []}


@pytest.mark.asyncio
async def test_no_kind_suppresses_a_title_finding(pool: DetectorPool) -> None:
    for index, kind in enumerate(KINDS):
        paste_id = f"Kind{index:08d}"
        core = FakeCore()
        core.pastes[paste_id] = StoredPaste("plain body\n", kind=kind, title=f"key {TOKEN}")
        processor, _, _ = _setup(core, pool)
        event = Event("1-0", "paste.created", paste_id, "1", False, BLOB, None)
        assert (await processor.process(event)).result is Result.FLAGGED, kind
        assert "secret.github_token.title" in core.detectors(paste_id), kind


@pytest.mark.asyncio
async def test_bios_and_untitled_pastes_send_the_empty_title_tag(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("an elite bio\n")
    processor, _, _ = _setup(core, pool)
    await processor.process(_event())
    assert core.verdicts[0]["title_tag"] == EMPTY_TITLE
    assert core.verdicts[0]["outcome"] == "clean"


@pytest.mark.asyncio
async def test_restores_post_a_verdict_per_live_revision(pool: DetectorPool) -> None:
    core = FakeCore()
    core.pastes[PASTE] = StoredPaste("clean\n", BLOB_2, revision=2, history={1: (SECRET, BLOB)})
    processor, _, _ = _setup(core, pool)
    restore = Event("1-0", "paste.updated", PASTE, "3", None, None, "active", change="status")
    await processor.process(restore)
    assert [(v["revision"], v["outcome"]) for v in core.verdicts] == [(2, "clean"), (1, "flagged")]


def test_judge_is_the_verdict_table() -> None:
    every = set(VERDICT_FAMILIES)
    assert judge(0, every) == (judge(0, every)[0], VERDICT_FAMILIES)
    assert judge(0, every)[0].value == "clean"
    assert judge(2, set())[0].value == "flagged"
    assert judge(0, every - {"title"})[0].value == "incomplete"
    assert judge(0, every - {"title"})[1] == ("secret", "link", "spam", "pii")

import json
import time

import pytest

from doxland_scanner import RULESET, bench
from doxland_scanner.bench import synthetic_corpus
from doxland_scanner.detectors import FAMILIES
from doxland_scanner.text import MAX_CONTENT_BYTES, Document

BUDGET_SHARE = 2.5


CORPUS = synthetic_corpus(MAX_CONTENT_BYTES - 64 * 1024)


@pytest.mark.parametrize("family", sorted(FAMILIES))
def test_families_scan_a_large_corpus_well_within_budget(family: str) -> None:
    doc = Document(CORPUS)
    started = time.perf_counter()
    FAMILIES[family](doc)
    assert time.perf_counter() - started < BUDGET_SHARE


def test_the_corpus_still_yields_findings() -> None:
    doc = Document(CORPUS)
    detectors = {finding.detector for family in FAMILIES.values() for finding in family(doc)}
    assert {"pii.profile", "pii.phone_dump", "pii.email_dump", "link.shortener"} <= detectors
    assert len(CORPUS.encode("utf-8")) <= MAX_CONTENT_BYTES


def test_the_corpus_is_deterministic_and_sized() -> None:
    small = synthetic_corpus(8192)
    assert small == synthetic_corpus(8192)
    assert small != synthetic_corpus(8192, seed=8)
    assert 8192 <= len(small.encode("utf-8")) < 8192 + 512


def test_bench_reports_family_and_pool_throughput() -> None:
    report = bench.run(["--size", "16384", "--rounds", "2", "--scans", "3", "--slots", "1"])
    assert report["ruleset"] == RULESET
    families = report["families"]
    assert isinstance(families, dict)
    assert set(families) == set(FAMILIES)
    for measured in families.values():
        assert measured["bytes_per_second"] > 0
        assert measured["p95_seconds"] >= measured["median_seconds"] > 0
    pool = report["pool"]
    assert isinstance(pool, dict)
    assert pool["scans"] == 3
    assert pool["incomplete"] == 0
    assert pool["scans_per_second"] > 0
    json.dumps(report)


@pytest.mark.parametrize(
    "argv",
    [
        ["--size", "10"],
        ["--size", "99999999"],
        ["--rounds", "0"],
        ["--scans", "-1"],
        ["--slots", "x"],
    ],
)
def test_bench_refuses_out_of_range_arguments(argv: list[str]) -> None:
    with pytest.raises(SystemExit):
        bench.parse_args(argv)

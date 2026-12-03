import copy
import hashlib
import json
from pathlib import Path
from typing import Any

import pytest
from messages_gate import GateError, check, main

VODOZEMAC = "1" * 64
HPKE = "2" * 64
LOCK = f"""version = 4

[[package]]
name = "hpke"
version = "0.14.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{HPKE}"

[[package]]
name = "vodozemac"
version = "0.11.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{VODOZEMAC}"
"""
VECTORS = b'{"v":1,"cases":[]}'


def crate(version: str, digest: str) -> dict[str, Any]:
    return {
        "version": version,
        "sha256": digest,
        "baseline": "0.1.0",
        "baseline_rule": "oldest_published",
        "verdict": "accepted",
        "date": "2026-11-09",
        "reviewer": "messaging crypto builder",
    }


def record() -> dict[str, Any]:
    return {
        "v": 1,
        "crates": {"vodozemac": crate("0.11.2", VODOZEMAC), "hpke": crate("0.14.1", HPKE)},
        "vectors": {"sha256": hashlib.sha256(VECTORS).hexdigest(), "rederived": "pass"},
        "olm_interop": {"result": "not_run", "reason": "interpreter_unsupported"},
    }


def files(tmp_path: Path, rec: dict[str, Any], lock: str = LOCK) -> tuple[Path, Path, Path]:
    paths = (tmp_path / "gate.json", tmp_path / "Cargo.lock", tmp_path / "vectors.json")
    paths[0].write_text(json.dumps(rec))
    paths[1].write_text(lock)
    paths[2].write_bytes(VECTORS)
    return paths


def test_a_complete_record_opens_the_gate(tmp_path: Path) -> None:
    line = check(*files(tmp_path, record()))
    assert line.startswith("messages gate open: vodozemac 0.11.2, hpke 0.14.1, vectors ")
    passed = record()
    passed["olm_interop"] = {"result": "pass", "reason": None}
    assert "libolm interop pass" in check(*files(tmp_path, passed))


def mutated(path: list[str], value: Any) -> dict[str, Any]:
    rec = copy.deepcopy(record())
    target: Any = rec
    for key in path[:-1]:
        target = target[key]
    if value is KeyError:
        del target[path[-1]]
    else:
        target[path[-1]] = value
    return rec


@pytest.mark.parametrize(
    ("path", "value"),
    [
        (["v"], 2),
        (["v"], True),
        (["extra"], 1),
        (["crates", "vodozemac", "sha256"], "3" * 64),
        (["crates", "vodozemac", "sha256"], "A" * 64),
        (["crates", "vodozemac", "version"], "0.11.3"),
        (["crates", "hpke", "verdict"], "open items"),
        (["crates", "hpke", "baseline_rule"], "guess"),
        (["crates", "hpke", "date"], "yesterday"),
        (["crates", "hpke", "reviewer"], ""),
        (["crates", "hpke", "reviewer"], "x" * 81),
        (["crates", "hpke", "baseline"], "latest"),
        (["crates", "hpke"], KeyError),
        (["crates", "vodozemac", "notes"], "x"),
        (["vectors", "sha256"], "0" * 64),
        (["vectors", "rederived"], "fail"),
        (["olm_interop", "result"], "fail"),
        (["olm_interop", "reason"], "skipped"),
        (["olm_interop", "reason"], None),
    ],
)
def test_every_gap_closes_the_gate(tmp_path: Path, path: list[str], value: Any) -> None:
    rec = mutated(path, value)
    if path == ["olm_interop", "reason"] and value is None:
        rec["olm_interop"]["result"] = "not_run"
    with pytest.raises(GateError):
        check(*files(tmp_path, rec))


@pytest.mark.parametrize(
    "lock",
    [
        LOCK.replace('name = "hpke"', 'name = "hpke-x"'),
        LOCK.replace("registry+https://github.com/rust-lang/crates.io-index", "git+https://example.invalid/x", 1),
        LOCK + LOCK.split("version = 4", 1)[1],
        "[[package]\nname=",
    ],
)
def test_the_lock_file_must_hold_one_reviewed_registry_release(tmp_path: Path, lock: str) -> None:
    with pytest.raises(GateError):
        check(*files(tmp_path, record(), lock))


def test_changed_vectors_close_the_gate(tmp_path: Path) -> None:
    rec_path, lock_path, vectors_path = files(tmp_path, record())
    vectors_path.write_bytes(VECTORS + b"\n")
    with pytest.raises(GateError, match="changed since"):
        check(rec_path, lock_path, vectors_path)


def test_oversized_and_malformed_records(tmp_path: Path) -> None:
    rec_path, lock_path, vectors_path = files(tmp_path, record())
    rec_path.write_text(" " * 65537)
    with pytest.raises(GateError, match="limit"):
        check(rec_path, lock_path, vectors_path)
    rec_path.write_text("{")
    with pytest.raises(GateError, match="JSON"):
        check(rec_path, lock_path, vectors_path)
    with pytest.raises(GateError, match="cannot be read"):
        check(tmp_path / "missing.json", lock_path, vectors_path)


def test_main_reports_the_state(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    paths = [str(p) for p in files(tmp_path, record())]
    assert main(["gate", *paths]) == 0
    assert "messages gate open" in capsys.readouterr().out
    assert main(["gate", str(tmp_path / "missing.json"), paths[1], paths[2]]) == 1
    assert "messages gate closed" in capsys.readouterr().err
    assert main(["gate"]) == 2

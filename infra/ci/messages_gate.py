import datetime
import hashlib
import json
import re
import sys
import tomllib
from pathlib import Path
from typing import Any

MAX_RECORD = 65536
MAX_LOCK = 4 * 1024 * 1024
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
CRATES = ("vodozemac", "hpke")
SHA256 = re.compile(r"^[0-9a-f]{64}$")
VERSION = re.compile(r"^[0-9]{1,4}\.[0-9]{1,4}\.[0-9]{1,4}$")
REVIEWER = re.compile(r"^[\x20-\x7e]{1,80}$")
RULES = {"audit_report", "oldest_published"}
INTEROP_REASONS = {"build_unavailable", "interpreter_unsupported"}
TOP = {"v", "crates", "vectors", "olm_interop"}
CRATE = {"version", "sha256", "baseline", "baseline_rule", "verdict", "date", "reviewer"}
VECTORS = {"sha256", "rederived"}
INTEROP = {"result", "reason"}


class GateError(Exception):
    pass


def read_limited(path: Path, limit: int) -> bytes:
    try:
        with path.open("rb") as f:
            data = f.read(limit + 1)
    except OSError as error:
        raise GateError(f"{path}: cannot be read ({error.strerror})") from error
    if len(data) > limit:
        raise GateError(f"{path}: over the {limit} byte limit")
    return data


def exact(obj: object, keys: set[str], where: str) -> dict[str, Any]:
    if not isinstance(obj, dict) or set(obj) != keys:
        raise GateError(f"{where}: must be an object with exactly {sorted(keys)}")
    return obj


def text(obj: dict[str, Any], key: str, where: str) -> str:
    value = obj[key]
    if not isinstance(value, str):
        raise GateError(f"{where}.{key}: must be a string")
    return value


def locked_packages(lock: bytes) -> dict[str, tuple[str, str]]:
    try:
        doc = tomllib.loads(lock.decode("utf-8"))
    except (UnicodeDecodeError, tomllib.TOMLDecodeError) as error:
        raise GateError("Cargo.lock: not valid TOML") from error
    found: dict[str, list[tuple[str, str]]] = {}
    for package in doc.get("package", []):
        name = package.get("name")
        if name in CRATES:
            if package.get("source") != REGISTRY:
                raise GateError(f"Cargo.lock: {name} does not come from crates.io")
            found.setdefault(name, []).append((str(package.get("version", "")), str(package.get("checksum", ""))))
    out: dict[str, tuple[str, str]] = {}
    for name in CRATES:
        entries = found.get(name, [])
        if len(entries) != 1:
            raise GateError(f"Cargo.lock: {len(entries)} {name} entries, exactly one is reviewed")
        out[name] = entries[0]
    return out


def check_crate(name: str, raw: object, locked: tuple[str, str]) -> str:
    where = f"crates.{name}"
    obj = exact(raw, CRATE, where)
    version, digest = text(obj, "version", where), text(obj, "sha256", where)
    if not VERSION.match(version) or not VERSION.match(text(obj, "baseline", where)):
        raise GateError(f"{where}: versions must be plain release numbers")
    if not SHA256.match(digest):
        raise GateError(f"{where}.sha256: must be 64 lowercase hex characters")
    if (version, digest) != locked:
        raise GateError(f"{where}: the reviewed release is not the locked one ({locked[0]})")
    if text(obj, "baseline_rule", where) not in RULES:
        raise GateError(f"{where}.baseline_rule: must be one of {sorted(RULES)}")
    if text(obj, "verdict", where) != "accepted":
        raise GateError(f"{where}.verdict: the review is not accepted")
    try:
        datetime.date.fromisoformat(text(obj, "date", where))
    except ValueError as error:
        raise GateError(f"{where}.date: must be an ISO date") from error
    if not REVIEWER.match(text(obj, "reviewer", where)):
        raise GateError(f"{where}.reviewer: 1 to 80 printable characters")
    return f"{name} {version}"


def check(record_path: Path, lock_path: Path, vectors_path: Path) -> str:
    try:
        record = json.loads(read_limited(record_path, MAX_RECORD))
    except json.JSONDecodeError as error:
        raise GateError(f"{record_path}: not valid JSON") from error
    top = exact(record, TOP, "record")
    if top["v"] != 1 or isinstance(top["v"], bool):
        raise GateError("record.v: must be 1")
    locked = locked_packages(read_limited(lock_path, MAX_LOCK))
    crates = exact(top["crates"], set(CRATES), "crates")
    reviewed = [check_crate(name, crates[name], locked[name]) for name in CRATES]
    vectors = exact(top["vectors"], VECTORS, "vectors")
    digest = hashlib.sha256(read_limited(vectors_path, 64 * 1024 * 1024)).hexdigest()
    if text(vectors, "sha256", "vectors") != digest:
        raise GateError(f"vectors.sha256: {vectors_path} changed since it was re-derived")
    if text(vectors, "rederived", "vectors") != "pass":
        raise GateError("vectors.rederived: the independent re-derivation did not pass")
    interop = exact(top["olm_interop"], INTEROP, "olm_interop")
    result, reason = interop["result"], interop["reason"]
    if not ((result == "pass" and reason is None) or (result == "not_run" and reason in INTEROP_REASONS)):
        raise GateError("olm_interop: pass without a reason, or not_run with a reason from the closed list")
    return f"messages gate open: {', '.join(reviewed)}, vectors {digest[:12]}, libolm interop {result}"


def main(argv: list[str]) -> int:
    if len(argv) != 4:
        sys.stderr.write("usage: messages_gate.py RECORD CARGO_LOCK VECTORS\n")
        return 2
    try:
        line = check(Path(argv[1]), Path(argv[2]), Path(argv[3]))
    except GateError as error:
        sys.stderr.write(f"messages gate closed: {error}\n")
        return 1
    sys.stdout.write(line + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))

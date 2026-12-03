import json
import re
import sys
from pathlib import Path

METRIC = re.compile(r"\bdoxland_[a-z0-9_]+\b")
RECORDED = re.compile(r"\bdoxland:[a-z0-9_:]+\b")
EXPORTER = re.compile(r"\b(?:pg|redis|node|tor)_[a-zA-Z0-9_]+\b")
EXPR = re.compile(r"^\s*(?:-\s+)?expr:\s*(.+?)\s*$")
RECORD = re.compile(r"^\s*-\s+record:\s*(\S+)\s*$")
SUFFIXES = ("_bucket", "_sum", "_count")
SEVERITIES = {"page", "ticket", "info"}
EXPORTER_METRICS = {
    "pg_up",
    "pg_stat_activity_count",
    "pg_settings_max_connections",
    "pg_stat_database_deadlocks",
    "pg_stat_database_xact_commit",
    "pg_stat_database_xact_rollback",
    "pg_stat_database_blks_hit",
    "pg_stat_database_blks_read",
    "pg_database_size_bytes",
    "redis_up",
    "redis_memory_used_bytes",
    "redis_memory_max_bytes",
    "redis_connected_clients",
    "redis_commands_processed_total",
    "redis_rejected_connections_total",
    "redis_keyspace_hits_total",
    "redis_keyspace_misses_total",
    "redis_stream_length",
    "redis_latency_spike_last",
    "redis_latency_spike_duration_seconds",
    "pg_stat_statements_calls_total",
    "pg_stat_statements_seconds_total",
    "pg_stat_statements_rows_total",
    "node_filesystem_avail_bytes",
    "node_filesystem_size_bytes",
    "node_memory_MemAvailable_bytes",
    "node_memory_MemTotal_bytes",
    "node_load1",
    "node_load5",
    "node_timex_sync_status",
    "node_textfile_mtime_seconds",
    "tor_hs_pow_suggested_effort",
    "tor_hs_intro_established_count",
    "tor_hs_intro_rejected_intro_req_count",
    "tor_hs_rdv_pow_pqueue_count",
    "tor_hs_rdv_num_total",
    "tor_hs_rdv_error_count",
    "tor_hs_app_read_bytes_total",
    "tor_hs_app_write_bytes_total",
}
SCRAPE_PORTS = {
    "doxland-edge": {"21083"},
    "doxland-core": {"21092", "21192"},
    "doxland-web": {"21081"},
    "doxland-scanner": {"21095"},
    "doxland-pay": {"21101"},
    "doxland-tgbot": {"21112"},
    "doxland-cards": {"21121"},
    "postgres": {"9187"},
    "valkey": {"9121"},
    "node": {"9100"},
    "prometheus": {"9090"},
    "tor": {"21084"},
}
SOURCES = (
    ("edge", "*.go"),
    ("core/crates", "*.rs"),
    ("web/app", "*.php"),
    ("scanner/doxland_scanner", "*.py"),
    ("pay", "*.go"),
    ("tgbot", "*.go"),
    ("cards", "*.go"),
    ("infra/prod/backup", "*.sh"),
    ("infra/prod/scripts", "*.sh"),
    ("infra/prod/scripts", "*.py"),
)


def known_metrics(root: Path) -> set[str]:
    names = set()
    for doc in ("SPEC.md", "crypto/STORAGE.md"):
        path = root / "docs" / doc
        if path.is_file():
            names.update(METRIC.findall(path.read_text(encoding="utf-8")))
    for base, pattern in SOURCES:
        for path in (root / base).rglob(pattern):
            if path.name.endswith("_test.go") or "/tests/" in path.as_posix():
                continue
            names.update(METRIC.findall(path.read_text(encoding="utf-8", errors="replace")))
    return names


def base_name(name: str, known: set[str]) -> str:
    if name in known:
        return name
    for suffix in SUFFIXES:
        if name.endswith(suffix) and name[: -len(suffix)] in known:
            return name[: -len(suffix)]
    return name


def check_exprs(where: str, exprs: list[str], known: set[str], recorded: set[str], errors: list[str]) -> None:
    for raw in exprs:
        expr = re.sub(r'"[^"]*"', '""', raw)
        for name in METRIC.findall(expr):
            if base_name(name, known) not in known:
                errors.append(f"{where}: unknown metric {name}")
        for name in RECORDED.findall(expr):
            if name not in recorded:
                errors.append(f"{where}: recording rule {name} is not defined")
        for name in EXPORTER.findall(expr):
            if name not in EXPORTER_METRICS:
                errors.append(f"{where}: unexpected exporter metric {name}")


def rule_exprs(path: Path) -> list[str]:
    return [m.group(1) for line in path.read_text(encoding="utf-8").splitlines() if (m := EXPR.match(line))]


def check_alerts(path: Path, errors: list[str]) -> None:
    text = path.read_text(encoding="utf-8")
    blocks = re.split(r"^\s*-\s+alert:\s*", text, flags=re.MULTILINE)[1:]
    if not blocks:
        errors.append(f"{path.name}: no alerts")
    names: set[str] = set()
    for block in blocks:
        name = block.split("\n", 1)[0].strip()
        if not re.fullmatch(r"Doxland[A-Z][A-Za-z0-9]+", name):
            errors.append(f"{path.name}: alert name {name!r} does not follow DoxlandPascalCase")
        if name in names:
            errors.append(f"{path.name}: alert {name} defined twice")
        names.add(name)
        severity = re.search(r"^\s*severity:\s*(\S+)\s*$", block, flags=re.MULTILINE)
        if severity is None or severity.group(1) not in SEVERITIES:
            errors.append(f"{path.name}: alert {name} needs severity page, ticket or info")
        if not re.search(r"^\s*summary:\s*\S", block, flags=re.MULTILINE):
            errors.append(f"{path.name}: alert {name} has no summary")
        if not re.search(r"^\s*description:\s*\S", block, flags=re.MULTILINE):
            errors.append(f"{path.name}: alert {name} has no description")


def check_scrape(path: Path, errors: list[str]) -> None:
    jobs: dict[str, set[str]] = {}
    current = ""
    for line in path.read_text(encoding="utf-8").splitlines():
        job = re.match(r"^\s*-\s+job_name:\s*(\S+)\s*$", line)
        if job:
            current = job.group(1)
            jobs[current] = set()
            continue
        for target in re.findall(r'"([^"]+)"', line) if "targets:" in line else []:
            host, _, port = target.rpartition(":")
            if host != "127.0.0.1":
                errors.append(f"{path.name}: job {current} scrapes {target}, not a loopback address")
            jobs.setdefault(current, set()).add(port)
    if jobs != SCRAPE_PORTS:
        errors.append(f"{path.name}: scrape jobs {sorted(jobs.items())} differ from {sorted(SCRAPE_PORTS.items())}")


def overlaps(a: dict[str, int], b: dict[str, int]) -> bool:
    return (
        a["x"] < b["x"] + b["w"] and b["x"] < a["x"] + a["w"] and a["y"] < b["y"] + b["h"] and b["y"] < a["y"] + a["h"]
    )


def check_dashboard(path: Path, known: set[str], recorded: set[str], errors: list[str]) -> None:
    try:
        dash = json.loads(path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as exc:
        errors.append(f"{path.name}: invalid JSON at line {exc.lineno}")
        return
    schema = dash.get("schemaVersion")
    if dash.get("uid") != "doxland-overview" or not isinstance(schema, int) or schema < 36:
        errors.append(f"{path.name}: uid or schemaVersion wrong")
    variables = [v for v in dash.get("templating", {}).get("list", []) if v.get("type") == "datasource"]
    if [v.get("name") for v in variables] != ["datasource"] or variables[0].get("query") != "prometheus":
        errors.append(f"{path.name}: needs exactly one prometheus datasource variable named datasource")
    seen: set[int] = set()
    placed: list[tuple[str, dict[str, int]]] = []
    for panel in dash.get("panels", []):
        title = str(panel.get("title", ""))
        pid = panel.get("id")
        if not isinstance(pid, int) or pid in seen:
            errors.append(f"{path.name}: panel {title!r} has a missing or duplicate id")
        else:
            seen.add(pid)
        pos = panel.get("gridPos", {})
        complete = all(isinstance(pos.get(k), int) for k in ("x", "y", "w", "h"))
        if not complete or pos["x"] < 0 or pos["x"] + pos["w"] > 24:
            errors.append(f"{path.name}: panel {title!r} lies outside the 24-column grid")
            continue
        for other_title, other in placed:
            if overlaps(pos, other):
                errors.append(f"{path.name}: panels {title!r} and {other_title!r} overlap")
        placed.append((title, pos))
        if panel.get("type") == "row":
            continue
        if not title or panel.get("datasource") != {"type": "prometheus", "uid": "${datasource}"}:
            errors.append(f"{path.name}: panel {title!r} needs a title and the ${{datasource}} variable")
        targets = panel.get("targets", [])
        refs = [t.get("refId") for t in targets]
        empty = any(not str(t.get("expr", "")).strip() for t in targets)
        if not targets or len(set(refs)) != len(refs) or empty:
            errors.append(f"{path.name}: panel {title!r} needs targets with unique refIds and expressions")
        check_exprs(f"{path.name} {title!r}", [str(t.get("expr", "")) for t in targets], known, recorded, errors)


def main() -> int:
    root = Path(sys.argv[1]).resolve()
    obs = root / "infra" / "prod" / "observability"
    known = known_metrics(root)
    errors: list[str] = []
    recording = obs / "prometheus" / "rules" / "doxland-recording.yml"
    recorded = {m.group(1) for line in recording.read_text(encoding="utf-8").splitlines() if (m := RECORD.match(line))}
    for name in recorded:
        if not re.fullmatch(r"doxland:[a-z0-9_]+:[a-z0-9_]+", name):
            errors.append(f"{recording.name}: recording rule {name} does not follow level:metric:operations")
    for rules in sorted((obs / "prometheus" / "rules").glob("*.yml")):
        check_exprs(rules.name, rule_exprs(rules), known, recorded, errors)
    for rules in sorted((obs / "prometheus" / "rules").glob("*.yml")):
        if rules != recording:
            check_alerts(rules, errors)
    check_scrape(obs / "prometheus" / "prometheus.yml", errors)
    for dashboard in sorted((obs / "grafana").glob("*.json")):
        check_dashboard(dashboard, known, recorded, errors)
    for error in errors:
        sys.stderr.write(f"check-observability: {error}\n")
    if errors:
        return 1
    sys.stdout.write(f"check-observability: rules and dashboards reference {len(known)} known doxland metrics only\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())

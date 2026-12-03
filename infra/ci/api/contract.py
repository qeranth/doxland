import json
import re
from collections.abc import Iterator
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from apidoc import (
    ApiError,
    Operation,
    json_schema,
    operations,
    param_name,
    path_patterns,
    read_json,
    resolve,
    response_headers,
    template_segments,
)
from jsonschema import Draft202012Validator, FormatChecker
from jsonschema.exceptions import ValidationError

MAX_LINE = 4 * 1024 * 1024
MAX_EXCHANGES = 200_000
MAX_PROBLEMS = 400
DATE_TIME = re.compile(r"^[0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]Z$")
UUID = re.compile(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$")
REQUEST_ID = re.compile(r"^[A-Za-z0-9-]{8,64}$")
EXCHANGE_KEYS = {"v", "source", "method", "path", "status", "headers", "body"}
OPTIONAL_KEYS = {"query", "request_headers", "request_body", "test"}
NO_BODY = {204, 304}


def format_checker() -> FormatChecker:
    checker = FormatChecker(formats=())

    @checker.checks("date-time")
    def date_time(value: object) -> bool:
        return not isinstance(value, str) or DATE_TIME.match(value) is not None

    @checker.checks("uuid")
    def uuid(value: object) -> bool:
        return not isinstance(value, str) or UUID.match(value) is not None

    return checker


@dataclass(frozen=True)
class Exchange:
    origin: str
    source: str
    method: str
    path: str
    status: int
    headers: dict[str, str]
    body: object
    request_body: object


@dataclass
class Report:
    problems: list[str] = field(default_factory=list)
    seen: dict[str, set[str]] = field(default_factory=dict)
    count: int = 0

    def add(self, message: str) -> None:
        if len(self.problems) < MAX_PROBLEMS:
            self.problems.append(message)


class Contract:
    def __init__(self, doc: dict[str, Any]) -> None:
        self.doc = doc
        self.checker = format_checker()
        self.routes: list[tuple[Operation, list[str], dict[str, re.Pattern[str]]]] = []
        for operation in operations(doc):
            patterns = {k: re.compile(v) for k, v in path_patterns(doc, operation).items()}
            self.routes.append((operation, template_segments(operation.path), patterns))

    def errors(self, schema: object, instance: object) -> list[str]:
        root: dict[str, Any] = dict(schema) if isinstance(schema, dict) else {}
        root["components"] = self.doc.get("components", {})
        validator = Draft202012Validator(root, format_checker=self.checker)
        found = sorted(validator.iter_errors(instance), key=lambda e: [str(p) for p in e.absolute_path])
        return [describe(e) for e in found[:5]]

    def match(self, method: str, path: str) -> Operation | None:
        parts = path[1:].split("/") if path.startswith("/") else []
        best: tuple[int, ...] | None = None
        chosen: Operation | None = None
        wanted = {method.lower()} | ({"get"} if method == "HEAD" else set())
        for operation, segments, patterns in self.routes:
            if operation.method not in wanted or len(segments) != len(parts):
                continue
            score: list[int] = []
            for segment, part in zip(segments, parts, strict=True):
                name = param_name(segment)
                if name is None:
                    if segment != part:
                        break
                    score.append(1)
                elif not part or patterns[name].fullmatch(part) is None:
                    break
                else:
                    score.append(0)
            else:
                key = (*score, 1 if operation.method == method.lower() else 0)
                if best is None or key > best:
                    best, chosen = key, operation
        return chosen

    def response(self, operation: Operation, status: int) -> object | None:
        responses = operation.op.get("responses", {})
        for key in (str(status), f"{str(status)[0]}XX", "default"):
            if key in responses:
                found: object = responses[key]
                return found
        return None

    def check(self, ex: Exchange, report: Report) -> None:
        where = f"{ex.origin}: {ex.method} {ex.path} {ex.status}"
        operation = self.match(ex.method, ex.path)
        if operation is None:
            report.add(f"{where}: no documented operation matches")
            return
        bucket = "ok" if 200 <= ex.status < 300 else "error" if ex.status >= 400 else "other"
        report.seen.setdefault(operation.operation_id, set()).add(bucket)
        response = self.response(operation, ex.status)
        if response is None:
            report.add(f"{where}: status {ex.status} is not documented for {operation.operation_id}")
            return
        self.headers(where, response, ex, report)
        schema = json_schema(self.doc, response)
        if ex.method != "HEAD" and ex.status not in NO_BODY and schema is not None:
            if ex.body is None:
                report.add(f"{where}: the documented JSON body is missing")
            else:
                for message in self.errors(schema, ex.body):
                    report.add(f"{where}: body {message}")
        if bucket == "error" and isinstance(ex.body, dict):
            error = ex.body.get("error")
            rid = ex.headers.get("x-request-id")
            if isinstance(error, dict) and rid is not None and "request_id" not in error:
                report.add(f"{where}: error.request_id is missing")
            elif isinstance(error, dict) and rid is not None and error.get("request_id") != rid:
                report.add(f"{where}: error.request_id differs from X-Request-Id")
        if bucket == "ok" and ex.request_body is not None:
            body = resolve(self.doc, operation.op.get("requestBody", {}))
            request_schema = json_schema(self.doc, body) if isinstance(body, dict) else None
            if request_schema is not None:
                for message in self.errors(request_schema, ex.request_body):
                    report.add(f"{where}: request body {message}")

    def headers(self, where: str, response: object, ex: Exchange, report: Report) -> None:
        if ex.path.startswith("/api/v1/") and not REQUEST_ID.match(ex.headers.get("x-request-id", "")):
            report.add(f"{where}: X-Request-Id is missing or malformed")
        for name, header in response_headers(self.doc, response).items():
            if not isinstance(header, dict):
                continue
            value = ex.headers.get(name)
            if value is None:
                if header.get("required") is True:
                    report.add(f"{where}: the required header {name} is missing")
                continue
            schema = resolve(self.doc, header.get("schema", {}))
            instance: object = value
            if isinstance(schema, dict) and schema.get("type") == "integer":
                instance = int(value) if value.isdigit() else value
            for message in self.errors(header.get("schema", {}), instance):
                report.add(f"{where}: header {name} {message}")

    def coverage(self, report: Report) -> None:
        for operation in operations(self.doc):
            seen = report.seen.get(operation.operation_id, set())
            missing = [what for what in ("ok", "error") if what not in seen]
            if missing:
                labels = {"ok": "2xx", "error": "error"}
                report.add(
                    f"{operation.operation_id} ({operation.label}): no recorded "
                    + " or ".join(labels[m] for m in missing)
                    + " exchange"
                )

    def examples(self, report: Report) -> int:
        count = 0
        for where, schema, sample in example_pairs(self.doc):
            count += 1
            for message in self.errors(schema, sample):
                report.add(f"{where}: example {message}")
        return count


def describe(error: ValidationError) -> str:
    location = "/".join(str(p) for p in error.absolute_path) or "(root)"
    return f"at {location}: {error.message[:300]}"


SCHEMA_HINTS = {"type", "$ref", "properties", "enum", "const", "pattern", "items", "allOf", "anyOf", "oneOf", "format"}


def example_pairs(doc: object, where: str = "#") -> Iterator[tuple[str, object, object]]:
    if isinstance(doc, list):
        for i, value in enumerate(doc):
            yield from example_pairs(value, f"{where}/{i}")
        return
    if not isinstance(doc, dict):
        return
    if "schema" in doc:
        if "example" in doc:
            yield where, doc["schema"], doc["example"]
        examples = doc.get("examples")
        if isinstance(examples, dict):
            for key, example in examples.items():
                if isinstance(example, dict) and "value" in example:
                    yield f"{where}/examples/{key}", doc["schema"], example["value"]
    samples = doc.get("examples")
    if isinstance(samples, list) and SCHEMA_HINTS & set(doc):
        bare = {k: v for k, v in doc.items() if k != "examples"}
        for i, sample in enumerate(samples):
            yield f"{where}/examples/{i}", bare, sample
    for key, value in doc.items():
        if key not in {"example", "examples"}:
            yield from example_pairs(value, f"{where}/{key.replace('~', '~0').replace('/', '~1')}")


def read_exchanges(folder: Path) -> Iterator[Exchange]:
    files = sorted(folder.rglob("*.jsonl"))
    if not files:
        raise ApiError(f"{folder}: no recorded exchanges (*.jsonl); run make api-record first")
    total = 0
    for path in files:
        with path.open("rb") as f:
            for number, raw in enumerate(f, 1):
                total += 1
                if total > MAX_EXCHANGES:
                    raise ApiError(f"{folder}: more than {MAX_EXCHANGES} exchanges")
                if len(raw) > MAX_LINE:
                    raise ApiError(f"{path}:{number}: line over {MAX_LINE} bytes")
                if raw.strip():
                    yield parse_exchange(f"{path.name}:{number}", raw)


def parse_exchange(origin: str, raw: bytes) -> Exchange:
    try:
        data = json.loads(raw)
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        raise ApiError(f"{origin}: not a JSON line") from error
    if not isinstance(data, dict) or not set(data) >= EXCHANGE_KEYS or set(data) - EXCHANGE_KEYS - OPTIONAL_KEYS:
        raise ApiError(
            f"{origin}: an exchange has exactly {sorted(EXCHANGE_KEYS)} plus optional {sorted(OPTIONAL_KEYS)}"
        )
    if data["v"] != 1 or data["source"] not in {"core", "web", "edge"}:
        raise ApiError(f"{origin}: v must be 1 and source core, web or edge")
    status = data["status"]
    if not isinstance(status, int) or isinstance(status, bool) or not 100 <= status <= 599:
        raise ApiError(f"{origin}: status must be an HTTP status")
    headers = data["headers"]
    if not isinstance(headers, dict) or not all(isinstance(k, str) and isinstance(v, str) for k, v in headers.items()):
        raise ApiError(f"{origin}: headers must map names to strings")
    method, path = data["method"], data["path"]
    if not isinstance(method, str) or not isinstance(path, str) or not path.startswith("/") or "?" in path:
        raise ApiError(f"{origin}: method and a path without query are required")
    return Exchange(
        origin=origin,
        source=data["source"],
        method=method.upper(),
        path=path,
        status=status,
        headers={k.lower(): v for k, v in headers.items()},
        body=data["body"],
        request_body=data.get("request_body"),
    )


def run(doc_path: Path, folders: list[Path], coverage: bool) -> tuple[str, list[str]]:
    doc = read_json(doc_path)
    if not isinstance(doc, dict):
        raise ApiError(f"{doc_path}: not an OpenAPI document")
    contract = Contract(doc)
    report = Report()
    samples = contract.examples(report)
    for folder in folders:
        for exchange in read_exchanges(folder):
            report.count += 1
            contract.check(exchange, report)
    if coverage and folders:
        contract.coverage(report)
    summary = f"{report.count} exchanges and {samples} examples against {len(contract.routes)} operations"
    return summary, report.problems

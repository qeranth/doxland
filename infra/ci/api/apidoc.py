import json
import re
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path
from typing import Any

MAX_FILE = 8 * 1024 * 1024
METHODS = ("get", "put", "post", "delete", "patch", "head", "options", "trace")
SEMVER = re.compile(r"^(0|[1-9][0-9]{0,3})\.(0|[1-9][0-9]{0,3})\.(0|[1-9][0-9]{0,3})$")
TEMPLATE_SEGMENT = re.compile(r"^(\{[a-z][a-z0-9_]{0,31}\}|[A-Za-z0-9._~-]{1,64})$")
PARAM = re.compile(r"^\{([a-z][a-z0-9_]{0,31})\}$")
MAX_REF_DEPTH = 32


class ApiError(Exception):
    pass


@dataclass(frozen=True)
class Operation:
    path: str
    method: str
    op: dict[str, Any]
    item: dict[str, Any]

    @property
    def operation_id(self) -> str:
        value = self.op.get("operationId")
        return value if isinstance(value, str) else ""

    @property
    def label(self) -> str:
        return f"{self.method.upper()} {self.path}"

    def ext(self, name: str, default: object = None) -> object:
        return self.op.get(f"x-doxland-{name}", default)


def read_json(path: Path, limit: int = MAX_FILE) -> Any:
    try:
        with path.open("rb") as f:
            data = f.read(limit + 1)
    except OSError as error:
        raise ApiError(f"{path}: cannot be read ({error.strerror})") from error
    if len(data) > limit:
        raise ApiError(f"{path}: over the {limit} byte limit")
    try:
        return json.loads(data.decode("utf-8"), object_pairs_hook=_no_duplicates)
    except UnicodeDecodeError as error:
        raise ApiError(f"{path}: not UTF-8") from error
    except json.JSONDecodeError as error:
        raise ApiError(f"{path}: not valid JSON ({error.msg}, line {error.lineno})") from error
    except ValueError as error:
        raise ApiError(f"{path}: {error}") from error


def _no_duplicates(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    out: dict[str, Any] = {}
    for key, value in pairs:
        if key in out:
            raise ValueError(f"duplicate member {key!r}")
        out[key] = value
    return out


def dump(doc: object) -> str:
    return json.dumps(doc, indent=2, sort_keys=True, ensure_ascii=False) + "\n"


def semver(value: object, where: str) -> tuple[int, int, int]:
    if not isinstance(value, str):
        raise ApiError(f"{where}: must be a version string")
    m = SEMVER.match(value)
    if m is None:
        raise ApiError(f"{where}: {value!r} is not a MAJOR.MINOR.PATCH version")
    return int(m.group(1)), int(m.group(2)), int(m.group(3))


def operations(doc: dict[str, Any]) -> Iterator[Operation]:
    paths = doc.get("paths", {})
    if not isinstance(paths, dict):
        raise ApiError("paths: must be an object")
    for path in sorted(paths):
        item = paths[path]
        if not isinstance(item, dict):
            raise ApiError(f"paths.{path}: must be an object")
        for method in METHODS:
            op = item.get(method)
            if op is None:
                continue
            if not isinstance(op, dict):
                raise ApiError(f"{method.upper()} {path}: must be an object")
            yield Operation(path, method, op, item)


def pointer(doc: object, ref: str) -> Any:
    if not ref.startswith("#/"):
        raise ApiError(f"{ref}: only local references are supported")
    node = doc
    for raw in ref[2:].split("/"):
        part = raw.replace("~1", "/").replace("~0", "~")
        if isinstance(node, dict) and part in node:
            node = node[part]
        elif isinstance(node, list) and part.isdigit() and int(part) < len(node):
            node = node[int(part)]
        else:
            raise ApiError(f"{ref}: does not resolve")
    return node


def resolve(doc: object, node: object) -> Any:
    seen = 0
    while isinstance(node, dict) and isinstance(node.get("$ref"), str):
        seen += 1
        if seen > MAX_REF_DEPTH:
            raise ApiError(f"{node['$ref']}: reference chain too long or circular")
        node = pointer(doc, node["$ref"])
    return node


def parameters(doc: dict[str, Any], operation: Operation) -> list[dict[str, Any]]:
    merged: dict[tuple[str, str], dict[str, Any]] = {}
    for source in (operation.item.get("parameters", []), operation.op.get("parameters", [])):
        if not isinstance(source, list):
            raise ApiError(f"{operation.label}: parameters must be a list")
        for raw in source:
            param = resolve(doc, raw)
            if not isinstance(param, dict) or not isinstance(param.get("name"), str):
                raise ApiError(f"{operation.label}: a parameter lacks a name")
            merged[(str(param.get("in")), param["name"])] = param
    return list(merged.values())


def template_segments(path: str) -> list[str]:
    if not path.startswith("/") or path.endswith("/") or "//" in path:
        raise ApiError(f"{path}: a template starts with / and has no empty segment")
    segments = path[1:].split("/")
    for segment in segments:
        if not TEMPLATE_SEGMENT.match(segment):
            raise ApiError(f"{path}: segment {segment!r} is neither a literal nor a {{name}} parameter")
    return segments


def param_name(segment: str) -> str | None:
    m = PARAM.match(segment)
    return m.group(1) if m else None


def path_patterns(doc: dict[str, Any], operation: Operation) -> dict[str, str]:
    names = [n for n in (param_name(s) for s in template_segments(operation.path)) if n]
    declared = {p["name"]: p for p in parameters(doc, operation) if p.get("in") == "path"}
    out: dict[str, str] = {}
    for name in names:
        param = declared.get(name)
        if param is None:
            raise ApiError(f"{operation.label}: path parameter {name} is not declared")
        schema = resolve(doc, param.get("schema", {}))
        pattern = schema.get("pattern") if isinstance(schema, dict) else None
        if not isinstance(pattern, str) or not pattern.startswith("^") or not pattern.endswith("$"):
            raise ApiError(f"{operation.label}: path parameter {name} needs an anchored pattern")
        try:
            re.compile(pattern)
        except re.error as error:
            raise ApiError(f"{operation.label}: path parameter {name} pattern does not compile") from error
        out[name] = pattern
    extra = set(declared) - set(names)
    if extra:
        raise ApiError(f"{operation.label}: declared path parameters not in the template: {sorted(extra)}")
    return out


def json_schema(doc: dict[str, Any], response: object) -> object | None:
    resolved = resolve(doc, response)
    if not isinstance(resolved, dict):
        return None
    content = resolved.get("content")
    if not isinstance(content, dict):
        return None
    for media, entry in content.items():
        if media.split(";")[0].strip() == "application/json" and isinstance(entry, dict):
            schema: object | None = entry.get("schema")
            return schema
    return None


def response_headers(doc: dict[str, Any], response: object) -> dict[str, Any]:
    resolved = resolve(doc, response)
    if not isinstance(resolved, dict):
        return {}
    headers = resolved.get("headers", {})
    if not isinstance(headers, dict):
        return {}
    return {name.lower(): resolve(doc, value) for name, value in headers.items()}

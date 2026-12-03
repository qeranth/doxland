import json
import re
from pathlib import Path
from typing import Any

from apidoc import (
    ApiError,
    Operation,
    operations,
    param_name,
    path_patterns,
    read_json,
    resolve,
    template_segments,
)

EDGE_TABLE = Path("edge/internal/gateway/apiroutes_gen.go")
PHP_TABLE = Path("web/app/Api/Operations.php")
TS_TABLE = Path("clients/typescript/src/operations.ts")
API_PREFIX = "/api/v1/"
OWNERS = ("core", "web")
STEP_UP = ("none", "reauth", "two_factor")
MAX_BODY = 64 * 1024 * 1024
EVENT_STREAM = "text/event-stream"


def meta(doc: dict[str, Any], operation: Operation) -> dict[str, Any]:
    where = operation.label
    owner = operation.ext("owner")
    if owner not in OWNERS:
        raise ApiError(f"{where}: x-doxland-owner must be core or web")
    auth = operation.ext("auth")
    if not isinstance(auth, list) or not auth or not all(a in {"anon", "key", "session"} for a in auth):
        raise ApiError(f"{where}: x-doxland-auth must list anon, key or session")
    step_up = operation.ext("step-up", "none")
    if step_up not in STEP_UP:
        raise ApiError(f"{where}: x-doxland-step-up must be one of {STEP_UP}")
    body_max = operation.ext("body-max")
    if body_max is not None and (
        not isinstance(body_max, int) or isinstance(body_max, bool) or not 0 < body_max <= MAX_BODY
    ):
        raise ApiError(f"{where}: x-doxland-body-max must be a byte count up to {MAX_BODY}")
    role = operation.ext("role")
    events = operation.ext("events", [])
    sunset = operation.ext("sunset")
    return {
        "id": operation.operation_id,
        "method": operation.method.upper(),
        "path": operation.path,
        "params": path_patterns(doc, operation),
        "owner": owner,
        "auth": sorted(auth),
        "role": role if isinstance(role, str) else None,
        "step_up": step_up,
        "rate_class": str(operation.ext("rate-class", "")),
        "idempotent": operation.ext("idempotent") is True,
        "cache": "etag" if operation.ext("cache") == "etag" else "none",
        "secret": operation.ext("secret") is True,
        "events": sorted(e for e in events if isinstance(e, str)) if isinstance(events, list) else [],
        "deprecated": operation.op.get("deprecated") is True,
        "sunset": sunset if isinstance(sunset, str) else None,
        "since": str(operation.ext("since", "")),
        "body": "requestBody" in operation.op,
        "body_max": body_max,
        "stream": streams(doc, operation),
    }


def streams(doc: dict[str, Any], operation: Operation) -> bool:
    ok = resolve(doc, operation.op.get("responses", {}).get("200", {}))
    content = ok.get("content", {}) if isinstance(ok, dict) else {}
    return isinstance(content, dict) and any(m.split(";")[0].strip() == EVENT_STREAM for m in content)


def all_meta(doc: dict[str, Any]) -> list[dict[str, Any]]:
    out = [meta(doc, o) for o in operations(doc)]
    ids = [m["id"] for m in out]
    if len(ids) != len(set(ids)) or not all(ids):
        raise ApiError("every operation needs a unique operationId")
    return sorted(out, key=lambda m: (m["path"], m["method"]))


def regex(path: str, params: dict[str, str]) -> str:
    parts = []
    for segment in template_segments(path):
        name = param_name(segment)
        if name is None:
            parts.append(re.escape(segment))
        else:
            inner = params[name][1:-1].replace("#", "\\#")
            parts.append(f"(?<{name}>{inner})")
    return "#^/" + "/".join(parts) + "$#D"


def php_string(value: str) -> str:
    return "'" + value.replace("\\", "\\\\").replace("'", "\\'") + "'"


def php_value(value: object, indent: int) -> str:
    scalars = {None: "null", True: "true", False: "false"}
    if value is None or isinstance(value, bool):
        return scalars[value]
    if isinstance(value, int):
        return str(value)
    if isinstance(value, str):
        return php_string(value)
    if isinstance(value, list):
        return "[" + ", ".join(php_value(v, indent) for v in value) + "]"
    if not isinstance(value, dict):
        raise ApiError(f"cannot write {type(value).__name__} as PHP")
    if not value:
        return "[]"
    inner = "    " * (indent + 1)
    rows = [f"{inner}{php_string(str(k))} => {php_value(v, indent + 1)}," for k, v in value.items()]
    return "[\n" + "\n".join(rows) + f"\n{'    ' * indent}]"


def php_operations(doc: dict[str, Any]) -> str:
    table: dict[str, Any] = {}
    for m in sorted(all_meta(doc), key=lambda m: m["id"]):
        table[m["id"]] = {
            "method": m["method"],
            "path": m["path"],
            "regex": regex(m["path"], m["params"]),
            "params": m["params"],
            "owner": m["owner"],
            "auth": m["auth"],
            "role": m["role"],
            "step_up": m["step_up"],
            "rate_class": m["rate_class"],
            "idempotent": m["idempotent"],
            "cache": m["cache"],
            "secret": m["secret"],
            "events": m["events"],
            "deprecated": m["deprecated"],
            "sunset": m["sunset"],
            "since": m["since"],
            "body": m["body"],
            "body_max": m["body_max"],
        }
    version = doc["info"]["version"]
    return (
        "<?php\n\n"
        "declare(strict_types=1);\n\n"
        "namespace App\\Api;\n\n"
        "final class Operations\n"
        "{\n"
        f"    public const VERSION = {php_string(version)};\n\n"
        f"    public const ALL = {php_value(table, 1)};\n"
        "}\n"
    )


def go_string(value: str) -> str:
    return json.dumps(value)


def edge_table(doc: dict[str, Any]) -> str:
    routes: dict[str, list[dict[str, Any]]] = {}
    for m in all_meta(doc):
        if m["path"].startswith(API_PREFIX):
            routes.setdefault(m["path"], []).append(m)
    lines = [
        "package gateway",
        "",
        f"const apiDocumentVersion = {go_string(doc['info']['version'])}",
        "",
        "var apiRouteTable = []apiRoute{",
    ]
    for path in sorted(routes):
        ops = routes[path]
        owners = {m["owner"] for m in ops}
        if len(owners) != 1:
            raise ApiError(f"{path}: every operation of a template has the same owner")
        segments = ", ".join(go_string("" if param_name(s) else s) for s in template_segments(path)[2:])
        owner = "apiOwnerWeb" if owners == {"web"} else "apiOwnerCore"
        entries = []
        for m in sorted(ops, key=lambda m: m["method"]):
            fields = [f"method: {go_string(m['method'])}", f"id: {go_string(m['id'])}"]
            if m["body_max"] is not None:
                fields.append(f"body: {m['body_max']}")
            if m["stream"]:
                fields.append("stream: true")
            entries.append("{" + ", ".join(fields) + "}")
        lines.append(
            f"\t{{template: {go_string(path)}, segments: []string{{{segments}}}, owner: {owner}, "
            f"ops: []apiOperation{{{', '.join(entries)}}}}},"
        )
    lines.append("}")
    return "\n".join(lines) + "\n"


def ts_value(value: object) -> str:
    return json.dumps(value, ensure_ascii=False)


def ts_operations(doc: dict[str, Any]) -> str:
    lines = [
        f"export const apiVersion = {ts_value(doc['info']['version'])};",
        "",
        'export type Auth = "anon" | "key" | "session";',
        'export type StepUp = "none" | "reauth" | "two_factor";',
        'export type HttpMethod = "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE";',
        "",
        "export interface OperationMeta {",
        "  readonly method: HttpMethod;",
        "  readonly path: string;",
        "  readonly params: readonly string[];",
        "  readonly auth: readonly Auth[];",
        "  readonly stepUp: StepUp;",
        "  readonly idempotent: boolean;",
        '  readonly cache: "none" | "etag";',
        "  readonly secret: boolean;",
        "  readonly events: readonly string[];",
        "  readonly deprecated: boolean;",
        "  readonly stream: boolean;",
        "}",
        "",
        "export const operations = {",
    ]
    for m in sorted(all_meta(doc), key=lambda m: m["id"]):
        fields = {
            "method": m["method"],
            "path": m["path"],
            "params": list(m["params"]),
            "auth": m["auth"],
            "stepUp": m["step_up"],
            "idempotent": m["idempotent"],
            "cache": m["cache"],
            "secret": m["secret"],
            "events": m["events"],
            "deprecated": m["deprecated"],
            "stream": m["stream"],
        }
        body = ", ".join(f"{k}: {ts_value(v)}" for k, v in fields.items())
        lines.append(f"  {m['id']}: {{ {body} }},")
    lines += [
        "} as const satisfies Record<string, OperationMeta>;",
        "",
        "export type OperationId = keyof typeof operations;",
    ]
    return "\n".join(lines) + "\n"


def outputs(doc: dict[str, Any]) -> dict[Path, str]:
    return {EDGE_TABLE: edge_table(doc), PHP_TABLE: php_operations(doc), TS_TABLE: ts_operations(doc)}


TARGETS = {"edge": EDGE_TABLE, "php": PHP_TABLE, "ts": TS_TABLE}


def run(root: Path, check: bool, only: list[str] | None = None) -> str:
    doc = read_json(root / "docs" / "openapi.yaml")
    if not isinstance(doc, dict) or not isinstance(doc.get("info"), dict):
        raise ApiError("docs/openapi.yaml: not an OpenAPI document")
    wanted = {TARGETS[name] for name in only} if only else set(TARGETS.values())
    files = {rel: text for rel, text in outputs(doc).items() if rel in wanted}
    stale = []
    for rel, text in files.items():
        target = root / rel
        try:
            current = target.read_text(encoding="utf-8")
        except FileNotFoundError:
            current = None
        if current == text:
            continue
        if check:
            stale.append(str(rel))
            continue
        target.parent.mkdir(parents=True, exist_ok=True)
        tmp = target.with_name(f".{target.name}.tmp")
        tmp.write_text(text, encoding="utf-8")
        tmp.replace(target)
    if stale:
        raise ApiError(f"{', '.join(stale)} differ from the generated code (make api-codegen)")
    return f"{'checked' if check else 'generated'} {len(files)} tables for {len(all_meta(doc))} operations"

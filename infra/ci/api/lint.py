import re
from email.utils import parsedate_to_datetime
from typing import Any

from apidoc import (
    ApiError,
    Operation,
    json_schema,
    operations,
    parameters,
    path_patterns,
    resolve,
    response_headers,
    semver,
)

OPERATION_ID = re.compile(r"^[a-z][a-zA-Z0-9]{1,79}$")
RATE_CLASS = re.compile(r"^[a-z][a-z0-9_]{1,31}$")
EVENT = re.compile(r"^[a-z]{2,16}(\.[a-z_]{2,24})?$")
CODE = re.compile(r"^[a-z][a-z0-9_]{1,63}$")
ROOTS = ("/api/v1/", "/raw/", "/up/", "/i/", "/e/")
EXACT_ROOTS = ("/up",)
AUTH = {"anon", "key", "session"}
ROLES = {"moderator", "admin"}
STEP_UP = {"none", "reauth", "two_factor"}
CACHE = {"none", "etag"}
OWNERS = {"core", "web"}
INLINE_MEMBERS = 12
HEADER_NAMES = {"ratelimit": "RateLimit", "ratelimit-policy": "RateLimit-Policy"}
ERROR_REF = "#/components/schemas/Error"
REQUIRED_EXTENSIONS = (
    "owner",
    "auth",
    "step-up",
    "rate-class",
    "idempotent",
    "cache",
    "secret",
    "events",
    "since",
)
SCHEMA_CHILDREN = ("items", "additionalProperties", "not", "contains", "propertyNames", "unevaluatedItems")
SCHEMA_LISTS = ("allOf", "anyOf", "oneOf", "prefixItems")


class Lint:
    def __init__(self, doc: dict[str, Any]) -> None:
        self.doc = doc
        self.problems: list[str] = []
        self.codes = self.error_codes()
        self.declared_tags = {t.get("name") for t in doc.get("tags", []) if isinstance(t, dict)}
        self.version = semver(doc.get("info", {}).get("version"), "info.version")

    def add(self, where: str, message: str) -> None:
        self.problems.append(f"{where}: {message}")

    def error_codes(self) -> set[str]:
        schema = self.doc.get("components", {}).get("schemas", {}).get("ErrorCode")
        if not isinstance(schema, dict):
            self.add("components.schemas.ErrorCode", "the error code catalogue is missing")
            return set()
        codes: set[str] = set()
        for node in [schema, *schema.get("anyOf", []), *schema.get("oneOf", [])]:
            if isinstance(node, dict):
                codes.update(v for v in node.get("enum", []) if isinstance(v, str))
                if isinstance(node.get("const"), str):
                    codes.add(node["const"])
        if not codes:
            self.add("components.schemas.ErrorCode", "lists no code")
        for code in sorted(codes):
            if not CODE.match(code):
                self.add("components.schemas.ErrorCode", f"{code!r} is not a lower_snake_case code")
        return codes

    def run(self) -> list[str]:
        ids: dict[str, str] = {}
        for template in self.doc.get("paths", {}):
            if not (template.startswith(ROOTS) or template in EXACT_ROOTS):
                self.add(template, f"operations live only under {', '.join(ROOTS)}")
        for operation in operations(self.doc):
            op_id = operation.operation_id
            if not OPERATION_ID.match(op_id):
                self.add(operation.label, f"operationId {op_id!r} is not lowerCamelCase")
            elif op_id in ids:
                self.add(operation.label, f"operationId {op_id} is also used by {ids[op_id]}")
            ids[op_id] = operation.label
            try:
                self.operation(operation)
            except ApiError as error:
                self.add(operation.label, str(error))
        self.inline_schemas()
        return self.problems

    def operation(self, operation: Operation) -> None:
        where = operation.label
        tags = operation.op.get("tags")
        if not isinstance(tags, list) or not tags or not all(isinstance(t, str) for t in tags):
            self.add(where, "needs at least one tag")
        else:
            for tag in tags:
                if tag not in self.declared_tags:
                    self.add(where, f"tag {tag} is not declared in the document's tags")
        if not isinstance(operation.op.get("summary"), str) or not operation.op["summary"].strip():
            self.add(where, "needs a summary")
        self.extensions(operation)
        path_patterns(self.doc, operation)
        responses = operation.op.get("responses")
        if not isinstance(responses, dict) or not responses:
            self.add(where, "declares no responses")
            return
        for status, response in responses.items():
            self.response(operation, str(status), response)
        self.lists(operation)
        self.idempotency(operation, responses)
        self.caching(operation, responses)
        self.secrecy(operation, responses)
        if operation.op.get("deprecated") is True:
            self.sunset(where, operation.op.get("x-doxland-sunset"))

    def extensions(self, operation: Operation) -> None:
        where = operation.label
        for name in REQUIRED_EXTENSIONS:
            if f"x-doxland-{name}" not in operation.op:
                self.add(where, f"x-doxland-{name} is missing")
        if operation.op.get("x-doxland-owner", "core") not in OWNERS:
            self.add(where, "x-doxland-owner is core or web")
        auth = operation.op.get("x-doxland-auth", ["anon"])
        if not isinstance(auth, list) or not auth or not set(auth) <= AUTH or len(set(auth)) != len(auth):
            self.add(where, f"x-doxland-auth is a non-empty list of distinct {sorted(AUTH)}")
            auth = []
        role = operation.op.get("x-doxland-role")
        if role is not None and (role not in ROLES or auth != ["session"]):
            self.add(where, "x-doxland-role is moderator or admin and only on session-only operations")
        if operation.op.get("x-doxland-step-up", "none") not in STEP_UP:
            self.add(where, f"x-doxland-step-up is one of {sorted(STEP_UP)}")
        if operation.op.get("x-doxland-step-up", "none") != "none" and "session" not in auth:
            self.add(where, "a step-up applies only to session callers")
        rate = operation.op.get("x-doxland-rate-class", "read")
        if not isinstance(rate, str) or not RATE_CLASS.match(rate):
            self.add(where, "x-doxland-rate-class is a lower_snake_case class name")
        for flag in ("idempotent", "secret"):
            if not isinstance(operation.op.get(f"x-doxland-{flag}", False), bool):
                self.add(where, f"x-doxland-{flag} is true or false")
        if operation.op.get("x-doxland-cache", "none") not in CACHE:
            self.add(where, "x-doxland-cache is none or etag")
        events = operation.op.get("x-doxland-events", [])
        if not isinstance(events, list) or not all(isinstance(e, str) and EVENT.match(e) for e in events):
            self.add(where, "x-doxland-events is a list of event names")
        if "x-doxland-since" in operation.op:
            try:
                if semver(operation.op["x-doxland-since"], "x-doxland-since") > self.version:
                    self.add(where, "x-doxland-since is newer than info.version")
            except ApiError as error:
                self.add(where, str(error))
        extensible = operation.op.get("x-doxland-extensible")
        if extensible is not None:
            self.add(where, "x-doxland-extensible belongs on enum schemas, not operations")

    def response(self, operation: Operation, status: str, response: object) -> None:
        where = f"{operation.label} {status}"
        resolved = resolve(self.doc, response)
        if not isinstance(resolved, dict):
            self.add(where, "the response is not an object")
            return
        headers = response_headers(self.doc, response)
        for header in ("ratelimit", "ratelimit-policy"):
            if header not in headers:
                self.add(where, f"declares no {HEADER_NAMES[header]} header")
        error_status = status[:1] in {"4", "5"}
        if error_status and operation.method != "head":
            schema = json_schema(self.doc, response)
            if not (isinstance(schema, dict) and schema.get("$ref") == ERROR_REF):
                self.add(where, f"an error answer uses the {ERROR_REF} envelope")
        if error_status:
            for code in self.codes_of(resolved):
                if code not in self.codes:
                    self.add(where, f"error code {code} is not in ErrorCode")

    def codes_of(self, response: dict[str, Any]) -> list[str]:
        found: list[str] = []
        listed = response.get("x-doxland-codes", [])
        if isinstance(listed, list):
            found.extend(c for c in listed if isinstance(c, str))
        content = response.get("content", {})
        for entry in content.values() if isinstance(content, dict) else []:
            if not isinstance(entry, dict):
                continue
            samples = [entry.get("example")]
            examples = entry.get("examples", {})
            if isinstance(examples, dict):
                samples += [resolve(self.doc, e).get("value") for e in examples.values() if isinstance(e, dict)]
            for sample in samples:
                if isinstance(sample, dict) and isinstance(sample.get("error"), dict):
                    code = sample["error"].get("code")
                    if isinstance(code, str):
                        found.append(code)
        return found

    def object_schema(self, schema: object) -> dict[str, Any]:
        merged: dict[str, Any] = {}
        resolved = resolve(self.doc, schema)
        if not isinstance(resolved, dict):
            return merged
        for part in resolved.get("allOf", []):
            merged.update(self.object_schema(part))
        props = resolved.get("properties", {})
        if isinstance(props, dict):
            merged.update(props)
        return merged

    def lists(self, operation: Operation) -> None:
        where = operation.label
        params = {(p.get("in"), p.get("name")) for p in parameters(self.doc, operation)}
        takes_after = ("query", "after") in params
        ok = operation.op.get("responses", {}).get("200")
        props = self.object_schema(json_schema(self.doc, ok)) if ok is not None else {}
        if "next" in props or takes_after:
            if not takes_after or ("query", "limit") not in params:
                self.add(where, "a paginated list takes the after and limit query parameters")
            if "items" not in props or "next" not in props:
                self.add(where, "a paginated list answers the Page shape {items, next}")
            else:
                items = resolve(self.doc, props["items"])
                nxt = resolve(self.doc, props["next"])
                if not (isinstance(items, dict) and items.get("type") == "array"):
                    self.add(where, "Page.items is an array")
                if not (isinstance(nxt, dict) and set(as_list(nxt.get("type"))) == {"string", "null"}):
                    self.add(where, "Page.next is a string or null")

    def idempotency(self, operation: Operation, responses: dict[str, Any]) -> None:
        where = operation.label
        idempotent = operation.op.get("x-doxland-idempotent") is True
        if operation.method == "post" and "201" in responses and not idempotent:
            self.add(where, "every create (POST answering 201) is x-doxland-idempotent")
        if not idempotent:
            return
        params = {(p.get("in"), str(p.get("name")).lower()) for p in parameters(self.doc, operation)}
        if ("header", "idempotency-key") not in params:
            self.add(where, "an idempotent create declares the Idempotency-Key header")
        for status in ("409", "422"):
            if status not in responses:
                self.add(where, f"an idempotent create declares {status}")
        for status, response in responses.items():
            if str(status).startswith("2") and "idempotency-replayed" not in response_headers(self.doc, response):
                self.add(f"{where} {status}", "declares no Idempotency-Replayed header")

    def caching(self, operation: Operation, responses: dict[str, Any]) -> None:
        where = operation.label
        if operation.op.get("x-doxland-cache") != "etag":
            return
        if operation.method not in {"get", "head"}:
            self.add(where, "only reads carry x-doxland-cache: etag")
        if operation.op.get("x-doxland-secret") is True:
            self.add(where, "a secret answer never carries a validator")
        params = {(p.get("in"), str(p.get("name")).lower()) for p in parameters(self.doc, operation)}
        if ("header", "if-none-match") not in params:
            self.add(where, "an etag read declares the If-None-Match header")
        if "304" not in responses:
            self.add(where, "an etag read declares 304")
        ok = responses.get("200")
        if ok is None or "etag" not in response_headers(self.doc, ok):
            self.add(where, "an etag read declares the ETag header on 200")

    def secrecy(self, operation: Operation, responses: dict[str, Any]) -> None:
        if operation.op.get("x-doxland-secret") is not True:
            return
        for status, response in responses.items():
            if not str(status).startswith("2"):
                continue
            header = response_headers(self.doc, response).get("cache-control")
            schema = resolve(self.doc, header.get("schema")) if isinstance(header, dict) else None
            values: list[object] = []
            if isinstance(schema, dict):
                values = [schema.get("const"), *schema.get("enum", [])]
            values = [v for v in values if v is not None]
            if not values or not all(isinstance(v, str) and "no-store" in v for v in values):
                self.add(f"{operation.label} {status}", "a secret answer declares Cache-Control with no-store")

    def sunset(self, where: str, value: object) -> None:
        if not isinstance(value, str):
            self.add(where, "a deprecated operation names x-doxland-sunset")
            return
        try:
            parsed = parsedate_to_datetime(value)
        except TypeError, ValueError:
            parsed = None
        if parsed is None or not value.endswith(" GMT"):
            self.add(where, "x-doxland-sunset is an HTTP date (IMF-fixdate)")

    def inline_schemas(self) -> None:
        for operation in operations(self.doc):
            self.walk_inline(operation.op, operation.label)
        for name, schema in self.doc.get("components", {}).get("schemas", {}).items():
            if isinstance(schema, dict):
                for child in children(schema):
                    self.walk_schema(child, f"components.schemas.{name}")

    def walk_inline(self, node: object, where: str) -> None:
        if isinstance(node, dict):
            for key, value in node.items():
                if key == "schema":
                    self.walk_schema(value, where)
                else:
                    self.walk_inline(value, where)
        elif isinstance(node, list):
            for value in node:
                self.walk_inline(value, where)

    def walk_schema(self, schema: object, where: str) -> None:
        if not isinstance(schema, dict) or "$ref" in schema:
            return
        props = schema.get("properties")
        if isinstance(props, dict) and len(props) > INLINE_MEMBERS:
            self.add(where, f"an inline schema has {len(props)} members; name it under components.schemas")
        enum = schema.get("x-doxland-extensible")
        if enum is not None and ("enum" not in schema or not isinstance(enum, bool)):
            self.add(where, "x-doxland-extensible is true or false on an enum")
        for child in children(schema):
            self.walk_schema(child, where)


def children(schema: dict[str, Any]) -> list[object]:
    out: list[object] = []
    props = schema.get("properties")
    if isinstance(props, dict):
        out.extend(props.values())
    for key in SCHEMA_CHILDREN:
        if isinstance(schema.get(key), dict):
            out.append(schema[key])
    for key in SCHEMA_LISTS:
        if isinstance(schema.get(key), list):
            out.extend(schema[key])
    return out


def as_list(value: object) -> list[object]:
    return value if isinstance(value, list) else [value]


def lint(doc: object) -> list[str]:
    if not isinstance(doc, dict):
        return ["the document is not an object"]
    return Lint(doc).run()

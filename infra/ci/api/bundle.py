from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from apidoc import ApiError, Operation, dump, operations, read_json, resolve, semver

HEAD_KEYS = {"openapi", "info", "servers", "security", "externalDocs", "jsonSchemaDialect"}
FRAGMENT_KEYS = {"paths", "components", "tags"}
COMPONENT_SECTIONS = {
    "schemas",
    "responses",
    "parameters",
    "examples",
    "requestBodies",
    "headers",
    "securitySchemes",
    "links",
    "callbacks",
    "pathItems",
}
OWNER_DIRS = ("core", "web")
MAX_FRAGMENTS = 256


@dataclass
class Bundle:
    head: dict[str, Any]
    paths: dict[str, Any] = field(default_factory=dict)
    components: dict[str, dict[str, Any]] = field(default_factory=dict)
    tags: dict[str, Any] = field(default_factory=dict)
    origin: dict[str, str] = field(default_factory=dict)
    operation_ids: dict[str, str] = field(default_factory=dict)


def fragment_files(api: Path) -> list[tuple[Path, str | None]]:
    files: list[tuple[Path, str | None]] = []
    common = api / "common.json"
    if common.is_file():
        files.append((common, None))
    for owner in OWNER_DIRS:
        folder = api / owner
        if folder.is_dir():
            files.extend((p, owner) for p in sorted(folder.glob("*.json")))
    if len(files) > MAX_FRAGMENTS:
        raise ApiError(f"{api}: more than {MAX_FRAGMENTS} fragments")
    stray = sorted(
        str(p.relative_to(api))
        for p in api.rglob("*")
        if p.is_file()
        and p.name != "CHANGES.md"
        and p != api / "version.json"
        and (p, None) not in files
        and (p, p.parent.name) not in files
    )
    if stray:
        raise ApiError(f"{api}: files outside the fragment layout: {', '.join(stray)}")
    return files


def load_head(api: Path) -> dict[str, Any]:
    head = read_json(api / "version.json")
    if not isinstance(head, dict):
        raise ApiError("version.json: must be an object")
    unknown = set(head) - HEAD_KEYS
    if unknown:
        raise ApiError(f"version.json: members not allowed in the document head: {sorted(unknown)}")
    if head.get("openapi") != "3.1.0":
        raise ApiError('version.json: openapi must be "3.1.0"')
    info = head.get("info")
    if not isinstance(info, dict) or not isinstance(info.get("title"), str):
        raise ApiError("version.json: info with a title is required")
    semver(info.get("version"), "version.json: info.version")
    return head


def merge_fragment(bundle: Bundle, path: Path, owner: str | None, rel: str) -> None:
    fragment = read_json(path)
    if not isinstance(fragment, dict):
        raise ApiError(f"{rel}: must be an object")
    unknown = set(fragment) - FRAGMENT_KEYS
    if unknown:
        raise ApiError(f"{rel}: a fragment holds only paths, components and tags, not {sorted(unknown)}")
    paths = fragment.get("paths", {})
    if not isinstance(paths, dict):
        raise ApiError(f"{rel}: paths must be an object")
    for template, item in paths.items():
        if template in bundle.paths:
            raise ApiError(f"{rel}: path {template} is already defined in {bundle.origin['path ' + template]}")
        bundle.paths[template] = item
        bundle.origin["path " + template] = rel
    components = fragment.get("components", {})
    if not isinstance(components, dict):
        raise ApiError(f"{rel}: components must be an object")
    for section, entries in components.items():
        if section not in COMPONENT_SECTIONS or not isinstance(entries, dict):
            raise ApiError(f"{rel}: components.{section} is not a component section object")
        target = bundle.components.setdefault(section, {})
        for name, value in entries.items():
            key = f"component {section}.{name}"
            if name in target:
                raise ApiError(f"{rel}: components.{section}.{name} is already defined in {bundle.origin[key]}")
            target[name] = value
            bundle.origin[key] = rel
    tags = fragment.get("tags", [])
    if not isinstance(tags, list):
        raise ApiError(f"{rel}: tags must be a list")
    for tag in tags:
        if not isinstance(tag, dict) or not isinstance(tag.get("name"), str):
            raise ApiError(f"{rel}: every tag is an object with a name")
        known = bundle.tags.get(tag["name"])
        if known is not None and known != tag:
            raise ApiError(f"{rel}: tag {tag['name']} is declared differently in {bundle.origin['tag ' + tag['name']]}")
        bundle.tags[tag["name"]] = tag
        bundle.origin.setdefault("tag " + tag["name"], rel)
    check_owners(bundle, {"paths": paths}, owner, rel)


def check_owners(bundle: Bundle, doc: dict[str, Any], owner: str | None, rel: str) -> None:
    for operation in operations(doc):
        declared = operation.ext("owner")
        if declared not in OWNER_DIRS:
            raise ApiError(f"{rel}: {operation.label} needs x-doxland-owner core or web")
        if owner is not None and declared != owner:
            raise ApiError(f"{rel}: {operation.label} is owned by {declared} but sits in docs/api/{owner}")
        op_id = operation.operation_id
        if not op_id:
            raise ApiError(f"{rel}: {operation.label} has no operationId")
        if op_id in bundle.operation_ids:
            raise ApiError(f"{rel}: operationId {op_id} is already used by {bundle.operation_ids[op_id]}")
        bundle.operation_ids[op_id] = operation.label


def build(root: Path) -> tuple[dict[str, Any], str]:
    api = root / "docs" / "api"
    if not api.is_dir():
        raise ApiError(f"{api}: missing; the document is bundled from docs/api/** (SPEC 27.32.1)")
    bundle = Bundle(head=load_head(api))
    for path, owner in fragment_files(api):
        merge_fragment(bundle, path, owner, str(path.relative_to(root)))
    doc: dict[str, Any] = dict(bundle.head)
    doc["paths"] = bundle.paths
    if bundle.components:
        doc["components"] = bundle.components
    if bundle.tags:
        doc["tags"] = [bundle.tags[name] for name in sorted(bundle.tags)]
    return doc, changes(doc)


def since_of(node: object, where: str, current: tuple[int, int, int]) -> tuple[int, int, int] | None:
    if not isinstance(node, dict) or "x-doxland-since" not in node:
        return None
    version = semver(node["x-doxland-since"], f"{where}: x-doxland-since")
    if version > current:
        raise ApiError(f"{where}: x-doxland-since {node['x-doxland-since']} is newer than info.version")
    return version


def changes(doc: dict[str, Any]) -> str:
    current = semver(doc["info"]["version"], "info.version")
    added: dict[tuple[int, int, int], list[str]] = {}
    members: dict[tuple[int, int, int], list[str]] = {}
    deprecated: list[str] = []
    for operation in operations(doc):
        since = since_of(operation.op, operation.label, current)
        if since is not None:
            added.setdefault(since, []).append(op_line(operation))
        for param in operation.op.get("parameters", []):
            resolved = resolve(doc, param)
            psince = since_of(resolved, f"{operation.label} parameter", current)
            if psince is not None and since != psince:
                members.setdefault(psince, []).append(
                    f"- parameter `{resolved.get('name')}` of `{operation.operation_id}`"
                )
        if operation.op.get("deprecated") is True:
            deprecated.append(f"| {op_line(operation)[2:]} | {sunset(operation.op, operation.label)} |")
    schemas = doc.get("components", {}).get("schemas", {})
    for name in sorted(schemas):
        props = schemas[name].get("properties", {}) if isinstance(schemas[name], dict) else {}
        for member in sorted(props):
            msince = since_of(props[member], f"schemas.{name}.{member}", current)
            if msince is not None and msince != since_of(schemas[name], f"schemas.{name}", current):
                members.setdefault(msince, []).append(f"- `{name}.{member}`")
            if isinstance(props[member], dict) and props[member].get("deprecated") is True:
                deprecated.append(f"| `{name}.{member}` | {sunset(props[member], f'{name}.{member}')} |")
    lines = [
        "# API changes",
        "",
        "Generated by `make api-bundle` from the `x-doxland-since`, `deprecated` and `x-doxland-sunset`",
        "marks of `docs/api/**`; never edited by hand. Versioning and deprecation rules: SPEC 27.22.",
        "",
        f"Current version: {doc['info']['version']}.",
        "",
        "## Deprecated",
        "",
    ]
    if deprecated:
        lines += ["| what | sunset |", "|---|---|", *deprecated]
    else:
        lines.append("Nothing is deprecated.")
    for version in sorted(set(added) | set(members), reverse=True):
        lines += ["", f"## {'.'.join(str(n) for n in version)}"]
        if version in added:
            lines += ["", "Operations added:", "", *added[version]]
        if version in members:
            lines += ["", "Members added:", "", *members[version]]
    return "\n".join(lines) + "\n"


def op_line(operation: Operation) -> str:
    summary = operation.op.get("summary")
    tail = f": {summary}" if isinstance(summary, str) and summary else ""
    return f"- `{operation.label}` (`{operation.operation_id}`){tail}"


def sunset(node: dict[str, Any], where: str) -> str:
    value = node.get("x-doxland-sunset")
    if not isinstance(value, str) or not value:
        raise ApiError(f"{where}: deprecated without x-doxland-sunset")
    return value


def run(root: Path, check: bool) -> str:
    doc, log = build(root)
    targets = {root / "docs" / "openapi.yaml": dump(doc), root / "docs" / "api" / "CHANGES.md": log}
    if check:
        stale = [str(p.relative_to(root)) for p, text in targets.items() if not same(p, text)]
        if stale:
            raise ApiError(f"{', '.join(stale)} differ from a fresh bundle of docs/api/** (make api-bundle)")
        return f"bundle current: {len(doc['paths'])} paths, version {doc['info']['version']}"
    for target, text in targets.items():
        if not same(target, text):
            tmp = target.with_name(f".{target.name}.tmp")
            tmp.write_text(text, encoding="utf-8")
            tmp.replace(target)
    return f"bundled {len(doc['paths'])} paths into docs/openapi.yaml, version {doc['info']['version']}"


def same(path: Path, text: str) -> bool:
    try:
        return path.read_text(encoding="utf-8") == text
    except FileNotFoundError:
        return False

import copy
import json
from pathlib import Path
from typing import Any

import bundle
import codegen
import contract
import pytest
from apidoc import ApiError
from lint import lint

RL = {
    "RateLimit": {"$ref": "#/components/headers/RateLimit"},
    "RateLimit-Policy": {"$ref": "#/components/headers/RateLimit-Policy"},
}
ERR = {
    "description": "error",
    "headers": RL,
    "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Error"}}},
}


def ext(owner: str = "core", **extra: object) -> dict[str, object]:
    base: dict[str, object] = {
        "x-doxland-owner": owner,
        "x-doxland-auth": ["anon", "key", "session"],
        "x-doxland-step-up": "none",
        "x-doxland-rate-class": "read",
        "x-doxland-idempotent": False,
        "x-doxland-cache": "none",
        "x-doxland-secret": False,
        "x-doxland-events": [],
        "x-doxland-since": "1.1.0",
    }
    base.update({f"x-doxland-{k.replace('_', '-')}": v for k, v in extra.items()})
    return base


def common() -> dict[str, Any]:
    return {
        "tags": [{"name": "pastes"}, {"name": "meta"}],
        "components": {
            "headers": {
                "RateLimit": {"schema": {"type": "string"}},
                "RateLimit-Policy": {"schema": {"type": "string"}},
                "ETag": {"schema": {"type": "string", "pattern": '^"[A-Za-z0-9_-]{22}"$'}},
                "Idempotency-Replayed": {"schema": {"type": "string", "const": "true"}},
                "X-Request-Id": {"required": True, "schema": {"type": "string"}},
            },
            "parameters": {
                "PasteId": {
                    "name": "id",
                    "in": "path",
                    "required": True,
                    "schema": {"type": "string", "pattern": "^[0-9A-Za-z]{12}$"},
                },
                "After": {"name": "after", "in": "query", "schema": {"type": "string"}},
                "Limit": {"name": "limit", "in": "query", "schema": {"type": "integer"}},
                "IdempotencyKey": {"name": "Idempotency-Key", "in": "header", "schema": {"type": "string"}},
                "IfNoneMatch": {"name": "If-None-Match", "in": "header", "schema": {"type": "string"}},
            },
            "schemas": {
                "ErrorCode": {
                    "type": "string",
                    "enum": ["not_found", "rate_limited", "bad_request"],
                    "x-doxland-extensible": True,
                },
                "Error": {
                    "type": "object",
                    "required": ["error"],
                    "properties": {
                        "error": {
                            "type": "object",
                            "required": ["code", "message", "request_id"],
                            "properties": {
                                "code": {"$ref": "#/components/schemas/ErrorCode"},
                                "message": {"type": "string"},
                                "request_id": {"type": "string"},
                            },
                        }
                    },
                },
                "Paste": {
                    "type": "object",
                    "required": ["id", "created_at"],
                    "additionalProperties": False,
                    "properties": {
                        "id": {"type": "string"},
                        "created_at": {"type": "string", "format": "date-time"},
                        "title": {"type": ["string", "null"], "x-doxland-since": "1.1.0"},
                    },
                },
            },
        },
    }


def core_pastes() -> dict[str, Any]:
    ok_headers = {**RL, "X-Request-Id": {"$ref": "#/components/headers/X-Request-Id"}}
    page = {
        "type": "object",
        "properties": {
            "items": {"type": "array", "items": {"$ref": "#/components/schemas/Paste"}},
            "next": {"type": ["string", "null"]},
        },
    }
    return {
        "paths": {
            "/api/v1/pastes": {
                "get": {
                    "operationId": "listPastes",
                    "summary": "List pastes",
                    "tags": ["pastes"],
                    "parameters": [
                        {"$ref": "#/components/parameters/After"},
                        {"$ref": "#/components/parameters/Limit"},
                    ],
                    "responses": {
                        "200": {
                            "description": "ok",
                            "headers": ok_headers,
                            "content": {"application/json": {"schema": page}},
                        },
                        "400": ERR,
                    },
                    **ext(),
                },
                "post": {
                    "operationId": "createPaste",
                    "summary": "Create a paste",
                    "tags": ["pastes"],
                    "parameters": [{"$ref": "#/components/parameters/IdempotencyKey"}],
                    "requestBody": {
                        "content": {
                            "application/json": {
                                "schema": {"type": "object", "properties": {"content": {"type": "string"}}}
                            }
                        }
                    },
                    "responses": {
                        "201": {
                            "description": "created",
                            "headers": {
                                **ok_headers,
                                "Idempotency-Replayed": {"$ref": "#/components/headers/Idempotency-Replayed"},
                            },
                            "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Paste"}}},
                        },
                        "409": ERR,
                        "422": ERR,
                    },
                    **ext(idempotent=True, rate_class="paste_create", body_max=13631488),
                },
            },
            "/api/v1/pastes/{id}": {
                "parameters": [{"$ref": "#/components/parameters/PasteId"}],
                "get": {
                    "operationId": "getPaste",
                    "summary": "Read a paste",
                    "tags": ["pastes"],
                    "parameters": [{"$ref": "#/components/parameters/IfNoneMatch"}],
                    "responses": {
                        "200": {
                            "description": "ok",
                            "headers": {**ok_headers, "ETag": {"$ref": "#/components/headers/ETag"}},
                            "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Paste"}}},
                        },
                        "304": {"description": "not modified", "headers": RL},
                        "404": {**ERR, "x-doxland-codes": ["not_found"]},
                    },
                    **ext(cache="etag"),
                },
            },
            "/api/v1/pastes/random": {
                "get": {
                    "operationId": "randomPaste",
                    "summary": "A random paste",
                    "tags": ["pastes"],
                    "responses": {
                        "200": {
                            "description": "ok",
                            "headers": ok_headers,
                            "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Paste"}}},
                        },
                        "404": ERR,
                    },
                    **ext(),
                },
            },
        }
    }


def web_config() -> dict[str, Any]:
    return {
        "paths": {
            "/api/v1/config": {
                "get": {
                    "operationId": "getConfig",
                    "summary": "Site configuration",
                    "tags": ["meta"],
                    "responses": {
                        "200": {
                            "description": "ok",
                            "headers": RL,
                            "content": {"application/json": {"schema": {"type": "object"}}},
                        },
                        "429": ERR,
                    },
                    **ext("web", events=["inbox.count"]),
                },
            },
        }
    }


def write_tree(root: Path, fragments: dict[str, object]) -> Path:
    api = root / "docs" / "api"
    (api / "core").mkdir(parents=True)
    (api / "web").mkdir()
    head = {"openapi": "3.1.0", "info": {"title": "doxland", "version": "1.1.0"}, "servers": [{"url": "/"}]}
    (api / "version.json").write_text(json.dumps(head))
    for rel, content in fragments.items():
        (api / rel).write_text(json.dumps(content))
    return root


@pytest.fixture
def tree(tmp_path: Path) -> Path:
    return write_tree(
        tmp_path, {"common.json": common(), "core/pastes.json": core_pastes(), "web/meta.json": web_config()}
    )


def built(tree: Path) -> dict[str, Any]:
    bundle.run(tree, check=False)
    doc: dict[str, Any] = json.loads((tree / "docs" / "openapi.yaml").read_text())
    return doc


def test_bundle_is_deterministic_and_checks_staleness(tree: Path) -> None:
    doc = built(tree)
    first = (tree / "docs" / "openapi.yaml").read_bytes()
    assert sorted(doc["paths"]) == ["/api/v1/config", "/api/v1/pastes", "/api/v1/pastes/random", "/api/v1/pastes/{id}"]
    assert [t["name"] for t in doc["tags"]] == ["meta", "pastes"]
    assert bundle.run(tree, check=True).startswith("bundle current")
    assert (tree / "docs" / "openapi.yaml").read_bytes() == first
    (tree / "docs" / "openapi.yaml").write_text("{}\n")
    with pytest.raises(ApiError, match="make api-bundle"):
        bundle.run(tree, check=True)


def test_bundle_writes_the_change_log(tree: Path) -> None:
    built(tree)
    log = (tree / "docs" / "api" / "CHANGES.md").read_text()
    assert "## 1.1.0" in log
    assert "`GET /api/v1/pastes/{id}` (`getPaste`): Read a paste" in log
    assert "Nothing is deprecated." in log


@pytest.mark.parametrize(
    ("rel", "content", "message"),
    [
        ("core/again.json", {"paths": {"/api/v1/pastes": {}}}, "already defined"),
        ("core/schema.json", {"components": {"schemas": {"Paste": {}}}}, "already defined"),
        ("core/info.json", {"info": {}}, "only paths, components and tags"),
        ("core/tag.json", {"tags": [{"name": "pastes", "description": "other"}]}, "declared differently"),
        ("notes.txt", "x", "outside the fragment layout"),
    ],
)
def test_bundle_refuses_conflicts(tree: Path, rel: str, content: object, message: str) -> None:
    (tree / "docs" / "api" / rel).write_text(json.dumps(content))
    with pytest.raises(ApiError, match=message):
        bundle.run(tree, check=False)


def test_bundle_refuses_an_operation_in_the_wrong_owner_folder(tmp_path: Path) -> None:
    root = write_tree(tmp_path, {"common.json": common(), "core/meta.json": web_config()})
    with pytest.raises(ApiError, match="owned by web but sits in docs/api/core"):
        bundle.run(root, check=False)


def test_bundle_refuses_a_duplicate_operation_id(tmp_path: Path) -> None:
    other = copy.deepcopy(web_config())
    other["paths"]["/api/v1/config"]["get"]["operationId"] = "getPaste"
    root = write_tree(tmp_path, {"common.json": common(), "core/pastes.json": core_pastes(), "web/meta.json": other})
    with pytest.raises(ApiError, match="operationId getPaste is already used"):
        bundle.run(root, check=False)


def test_lint_accepts_a_conforming_document(tree: Path) -> None:
    assert lint(built(tree)) == []


def test_lint_names_each_broken_rule(tree: Path) -> None:
    doc = built(tree)
    create = doc["paths"]["/api/v1/pastes"]["post"]
    create["x-doxland-idempotent"] = False
    del doc["paths"]["/api/v1/pastes/{id}"]["get"]["responses"]["304"]
    doc["paths"]["/api/v1/pastes/{id}"]["get"]["responses"]["404"]["x-doxland-codes"] = ["no_such_code"]
    del doc["paths"]["/api/v1/config"]["get"]["x-doxland-since"]
    doc["paths"]["/api/v1/pastes"]["get"]["parameters"] = []
    doc["paths"]["/other"] = {}
    problems = "\n".join(lint(doc))
    assert "every create (POST answering 201) is x-doxland-idempotent" in problems
    assert "an etag read declares 304" in problems
    assert "error code no_such_code is not in ErrorCode" in problems
    assert "x-doxland-since is missing" in problems
    assert "a paginated list takes the after and limit query parameters" in problems
    assert "/other: operations live only under" in problems


def test_lint_requires_rate_limit_headers_and_the_error_envelope(tree: Path) -> None:
    doc = built(tree)
    doc["paths"]["/api/v1/config"]["get"]["responses"]["429"] = {
        "description": "x",
        "content": {"application/json": {"schema": {"type": "object"}}},
    }
    problems = "\n".join(lint(doc))
    assert "429: declares no RateLimit header" in problems
    assert "429: an error answer uses the #/components/schemas/Error envelope" in problems


def test_codegen_writes_three_tables(tree: Path) -> None:
    built(tree)
    assert codegen.run(tree, check=False).startswith("generated 3 tables for 5 operations")
    go = (tree / codegen.EDGE_TABLE).read_text()
    assert '{template: "/api/v1/config", segments: []string{"config"}, owner: apiOwnerWeb' in go
    assert '{method: "POST", id: "createPaste", body: 13631488}' in go
    php = (tree / codegen.PHP_TABLE).read_text()
    assert "'regex' => '#^/api/v1/pastes/(?<id>[0-9A-Za-z]{12})$#D'" in php
    assert "'body_max' => 13631488," in php
    ts = (tree / codegen.TS_TABLE).read_text()
    assert 'getConfig: { method: "GET", path: "/api/v1/config", params: [], auth: ["anon", "key", "session"]' in ts
    assert codegen.run(tree, check=True).startswith("checked")
    (tree / codegen.TS_TABLE).write_text("")
    with pytest.raises(ApiError, match="make api-codegen"):
        codegen.run(tree, check=True)


def test_codegen_refuses_a_template_with_two_owners(tree: Path) -> None:
    doc = built(tree)
    doc["paths"]["/api/v1/pastes"]["get"]["x-doxland-owner"] = "web"
    with pytest.raises(ApiError, match="same owner"):
        codegen.edge_table(doc)


def exchange(**fields: object) -> str:
    base: dict[str, object] = {
        "v": 1,
        "source": "core",
        "method": "GET",
        "path": "/api/v1/pastes/AbCdEf123456",
        "status": 200,
        "headers": {"x-request-id": "req-0123456789", "etag": '"AAAAAAAAAAAAAAAAAAAAAA"', "ratelimit": "x"},
        "body": {"id": "AbCdEf123456", "created_at": "2026-11-11T08:00:00Z"},
    }
    base.update(fields)
    return json.dumps(base)


def test_contract_validates_bodies_headers_and_coverage(tree: Path, tmp_path: Path) -> None:
    doc_path = tree / "docs" / "openapi.yaml"
    built(tree)
    records = tmp_path / "records"
    records.mkdir()
    lines = [
        exchange(),
        exchange(path="/api/v1/pastes/random", body={"id": "x", "created_at": "2026-11-11T08:00:00+00:00"}),
        exchange(status=404, body={"error": {"code": "not_found", "message": "x", "request_id": "other-req-id"}}),
        exchange(path="/api/v1/pastes/short", status=200),
        exchange(headers={"etag": "weak"}),
    ]
    (records / "a.jsonl").write_text("\n".join(lines) + "\n")
    summary, problems = contract.run(doc_path, [records], coverage=True)
    text = "\n".join(problems)
    assert summary.startswith("5 exchanges")
    assert "GET /api/v1/pastes/random 200: body at created_at" in text
    assert "error.request_id differs from X-Request-Id" in text
    assert "GET /api/v1/pastes/short 200: no documented operation matches" in text
    assert "X-Request-Id is missing or malformed" in text
    assert "header etag" in text
    assert "createPaste (POST /api/v1/pastes): no recorded 2xx or error exchange" in text
    assert "getPaste" not in text.split("no recorded")[0].split("\n")[-1]


def test_contract_prefers_literal_segments(tree: Path) -> None:
    doc = built(tree)
    checker = contract.Contract(doc)
    chosen = checker.match("GET", "/api/v1/pastes/random")
    assert chosen is not None
    assert chosen.operation_id == "randomPaste"
    head = checker.match("HEAD", "/api/v1/pastes/AbCdEf123456")
    assert head is not None
    assert head.operation_id == "getPaste"


def test_contract_checks_examples(tree: Path) -> None:
    doc = built(tree)
    doc["components"]["schemas"]["Paste"]["examples"] = [{"id": "x"}]
    report = contract.Report()
    assert contract.Contract(doc).examples(report) == 1
    assert "'created_at' is a required property" in "\n".join(report.problems)


def test_contract_refuses_malformed_lines(tmp_path: Path) -> None:
    with pytest.raises(ApiError, match="exactly"):
        contract.parse_exchange("x", b'{"v":1}')
    with pytest.raises(ApiError, match="without query"):
        contract.parse_exchange("x", exchange(path="/api/v1/x?y=1").encode())

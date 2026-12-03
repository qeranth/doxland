use std::collections::{BTreeMap, BTreeSet};

use doxland_core::api::catalogue::OPS;
use doxland_core::api::op::{ANON, Body, KEY, Op, Paging, SESSION};
use doxland_core::http::public::OPENAPI_DOCUMENT;
use http::Method;
use serde_json::Value;
use sqlx::PgPool;

use crate::common::Harness;

const METHODS: [&str; 6] = ["get", "head", "post", "delete", "put", "patch"];

fn document() -> Value {
    serde_json::from_str(OPENAPI_DOCUMENT).expect("docs/openapi.yaml is JSON-compatible YAML")
}

fn collect_refs(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                if key == "$ref" {
                    out.push(inner.as_str().unwrap().to_owned());
                } else {
                    collect_refs(inner, out);
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| collect_refs(item, out)),
        _ => {}
    }
}

fn fragments_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/api")
}

fn core_fragments() -> Vec<(String, Value)> {
    let mut out = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(fragments_dir().join("core"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        let text = std::fs::read_to_string(&path).unwrap();
        out.push((
            path.file_name().unwrap().to_string_lossy().into_owned(),
            serde_json::from_str(&text).unwrap(),
        ));
    }
    out
}

fn documented_core() -> BTreeMap<(String, String), Value> {
    let mut out = BTreeMap::new();
    for (file, fragment) in core_fragments() {
        for (path, item) in fragment["paths"].as_object().unwrap() {
            for (method, operation) in item.as_object().unwrap() {
                if !["get", "head", "post", "put", "patch", "delete"].contains(&method.as_str()) {
                    continue;
                }
                assert_eq!(
                    operation["x-doxland-owner"], "core",
                    "{file} {method} {path}"
                );
                let previous = out.insert((method.clone(), path.clone()), operation.clone());
                assert!(previous.is_none(), "{method} {path} twice");
            }
        }
    }
    out
}

fn auth_names(op: &Op) -> Vec<&'static str> {
    let mut names = Vec::new();
    if op.allows(ANON) {
        names.push("anon");
    }
    if op.allows(KEY) {
        names.push("key");
    }
    if op.allows(SESSION) {
        names.push("session");
    }
    names
}

#[test]
fn every_core_operation_is_documented_and_every_documented_operation_is_routed() {
    let documented = documented_core();
    let routed: BTreeSet<(String, String)> = OPS
        .iter()
        .map(|op| (op.verb.as_str().to_owned(), op.path.to_owned()))
        .collect();
    let written: BTreeSet<(String, String)> = documented.keys().cloned().collect();
    assert_eq!(
        routed.difference(&written).collect::<Vec<_>>(),
        Vec::<&(String, String)>::new(),
        "routed but not documented"
    );
    assert_eq!(
        written.difference(&routed).collect::<Vec<_>>(),
        Vec::<&(String, String)>::new(),
        "documented but not routed"
    );
    assert!(doxland_core::api::missing_natives().is_empty());
}

#[test]
fn every_operation_declares_what_its_handler_enforces() {
    let documented = documented_core();
    for op in OPS {
        let doc = &documented[&(op.verb.as_str().to_owned(), op.path.to_owned())];
        let label = op.id;
        assert_eq!(doc["operationId"], op.id, "{label}");
        let auth: Vec<&str> = doc["x-doxland-auth"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(auth, auth_names(op), "{label} auth");
        assert_eq!(
            doc.get("x-doxland-role").and_then(Value::as_str),
            op.role.map(doxland_store::Role::as_str),
            "{label} role"
        );
        assert_eq!(doc["x-doxland-rate-class"], op.rate.name(), "{label} rate");
        assert_eq!(
            doc["x-doxland-idempotent"], op.idempotent,
            "{label} idempotent"
        );
        assert_eq!(
            doc["x-doxland-cache"],
            if op.etag { "etag" } else { "none" },
            "{label} cache"
        );
        assert_eq!(
            doc["x-doxland-secret"],
            op.secret_answer(),
            "{label} secret"
        );
        assert_eq!(doc["x-doxland-since"], op.since, "{label} since");
        let events: Vec<&str> = doc["x-doxland-events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(events, op.events, "{label} events");
        let body_max = doc.get("x-doxland-body-max").and_then(Value::as_u64);
        let expected = match op.body {
            Body::Paste | Body::Transport => Some(u64::try_from(op.body.cap()).unwrap()),
            Body::None | Body::Json => None,
        };
        assert_eq!(body_max, expected, "{label} body max");
        let params: Vec<String> = doc["parameters"]
            .as_array()
            .map(|list| list.iter().map(Value::to_string).collect())
            .unwrap_or_default();
        if op.idempotent {
            assert!(
                params.iter().any(|p| p.contains("IdempotencyKey")),
                "{label}"
            );
        }
        if op.paging == Paging::Cursor {
            assert!(params.iter().any(|p| p.contains("/After")), "{label}");
        }
    }
}

#[test]
fn the_document_version_matches_the_router() {
    let doc = document();
    assert_eq!(doc["info"]["version"], doxland_core::api::op::VERSION);
    let version: Value = serde_json::from_str(
        &std::fs::read_to_string(fragments_dir().join("version.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(version["info"]["version"], doxland_core::api::op::VERSION);
}

#[test]
fn every_core_error_code_is_in_the_catalogue_of_the_document() {
    let doc = document();
    let codes: BTreeSet<&str> = doc["components"]["schemas"]["ErrorCode"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|code| code.as_str().unwrap())
        .collect();
    for (code, _) in doxland_core::error::CATALOGUE {
        assert!(codes.contains(code), "{code}");
    }
    assert_eq!(
        doc["components"]["schemas"]["ErrorCode"]["x-doxland-extensible"],
        true
    );
}

#[test]
fn document_is_well_formed() {
    let doc = document();
    assert_eq!(doc["openapi"], "3.1.0");
    let mut refs = Vec::new();
    collect_refs(&doc, &mut refs);
    assert!(!refs.is_empty());
    for reference in refs {
        let pointer = reference.strip_prefix('#').unwrap();
        assert!(doc.pointer(pointer).is_some(), "dangling {reference}");
    }
    let mut operation_ids = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        for method in METHODS {
            let Some(operation) = item.get(method) else {
                continue;
            };
            let id = operation["operationId"].as_str().unwrap();
            assert!(
                operation_ids.insert(id.to_owned()),
                "duplicate operationId {id}"
            );
            let responses = operation["responses"].as_object().unwrap();
            assert!(
                responses.keys().any(|code| code.starts_with('2')),
                "{method} {path}"
            );
            assert!(operation.get("security").is_some(), "{method} {path}");
        }
    }
}

#[test]
fn round_two_reads_and_creates_are_documented() {
    let doc = document();
    let codes: BTreeSet<&str> = doc["components"]["schemas"]["ErrorCode"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|code| code.as_str().unwrap())
        .collect();
    for code in [
        "invalid_idempotency_key",
        "idempotency_in_progress",
        "idempotency_key_mismatch",
        "range_not_satisfiable",
        "timeout",
    ] {
        assert!(codes.contains(code), "{code}");
    }
    let raw = &doc["paths"]["/raw/{id}"];
    for status in ["200", "206", "304", "416"] {
        assert!(raw["get"]["responses"].get(status).is_some(), "{status}");
        assert!(raw["head"]["responses"].get(status).is_some(), "{status}");
    }
    assert!(raw["head"]["responses"]["200"].get("content").is_none());
    let read = &doc["paths"]["/api/v1/pastes/{id}"]["get"];
    assert!(read["responses"].get("304").is_some());
    let create = &doc["paths"]["/api/v1/pastes"]["post"];
    assert!(
        create["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["$ref"] == "#/components/parameters/IdempotencyKey")
    );
    assert!(
        create["responses"]["201"]["headers"]
            .get("Idempotency-Replayed")
            .is_some()
    );
}

fn members(value: &Value) -> BTreeSet<String> {
    value.as_object().unwrap().keys().cloned().collect()
}

fn schema_members(doc: &Value, name: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let schema = &doc["components"]["schemas"][name];
    let required = schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member.as_str().unwrap().to_owned())
        .collect();
    (members(&schema["properties"]), required)
}

#[sqlx::test(migrations = false)]
async fn round_four_answers_carry_exactly_the_documented_members(pool: PgPool) {
    let doc = document();
    let h = Harness::new(pool).await;
    let created = h
        .create_ok(
            &crate::common::Actor::user("documented", "user"),
            &serde_json::json!({"syntax": "auto", "display": "auto", "content": "garden notes\n"}),
        )
        .await;
    let id = created["paste"]["id"].as_str().unwrap();
    let read = h
        .public(
            Method::GET,
            &format!("/api/v1/pastes/{id}"),
            "198.51.100.251",
            None,
            None,
        )
        .await
        .json();
    for (name, value) in [
        ("PasteWithContent", &read),
        ("PublicPaste", &read["paste"]),
        ("Stats", &read["stats"]),
    ] {
        let (properties, required) = schema_members(&doc, name);
        assert_eq!(members(value), properties, "{name}");
        assert_eq!(required, properties, "{name}");
    }
    let stats = h
        .public(Method::GET, "/api/v1/stats", "198.51.100.251", None, None)
        .await
        .json();
    let (properties, required) = schema_members(&doc, "PublicStats");
    assert_eq!(members(&stats), properties);
    assert_eq!(required, properties);
    let history = h
        .public(
            Method::GET,
            &format!("/api/v1/pastes/{id}/revisions"),
            "198.51.100.251",
            None,
            None,
        )
        .await
        .json();
    let (properties, _) = schema_members(&doc, "Revision");
    assert_eq!(members(&history["items"][0]), properties);
    let pattern = doc["components"]["schemas"]["Error"]["properties"]["error"]["properties"]["fields"]
        ["additionalProperties"]["items"]["pattern"]
        .as_str()
        .unwrap();
    assert_eq!(pattern, "^[a-z][a-z0-9_]{0,47}$");
    let kinds = &doc["components"]["parameters"]["Kind"]["schema"]["enum"];
    assert_eq!(kinds.as_array().unwrap().len(), 8);
}

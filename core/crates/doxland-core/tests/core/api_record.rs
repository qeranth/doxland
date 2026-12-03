use std::io::Write;
use std::sync::Mutex;

use doxland_core::api::catalogue::OPS;
use doxland_core::api::op::{Op, PREFIX, SESSION_PREFIX};
use http::Method;
use serde_json::{Map, Value, json};

use crate::common::Reply;

const ENV: &str = "DOXLAND_API_RECORD";
const SECRET_MARKER: &str = "<secret>";
const KEPT_HEADERS: [&str; 15] = [
    "content-type",
    "cache-control",
    "etag",
    "link",
    "location",
    "ratelimit",
    "ratelimit-policy",
    "retry-after",
    "idempotency-replayed",
    "x-request-id",
    "deprecation",
    "sunset",
    "vary",
    "content-encoding",
    "allow",
];

static WRITER: Mutex<()> = Mutex::new(());

fn matches(template: &str, path: &str) -> bool {
    let left: Vec<&str> = template.split('/').collect();
    let right: Vec<&str> = path.split('/').collect();
    left.len() == right.len()
        && left.iter().zip(&right).all(|(t, p)| {
            match t.strip_prefix('{').and_then(|rest| rest.strip_suffix('}')) {
                Some(name) => doxland_core::api::catalogue::param_kind(name)
                    .is_some_and(|kind| kind.accepts(p)),
                None => t == p,
            }
        })
}

pub fn operation(method: &Method, path: &str) -> Option<&'static Op> {
    let verb = doxland_core::api::op::Verb::of(method)?;
    let mut found: Vec<&'static Op> = OPS
        .iter()
        .filter(|op| op.verb == verb && matches(op.path, path))
        .collect();
    found.sort_by_key(|op| op.path.matches('{').count());
    found.first().copied()
}

fn withhold(value: &mut Value, path: &str) {
    let mut node = value;
    let segments: Vec<&str> = path.split('.').collect();
    for (index, segment) in segments.iter().enumerate() {
        let Some(map) = node.as_object_mut() else {
            return;
        };
        if index + 1 == segments.len() {
            if let Some(slot) = map.get_mut(*segment)
                && slot.is_string()
            {
                *slot = Value::String(SECRET_MARKER.to_owned());
            }
            return;
        }
        let Some(next) = map.get_mut(*segment) else {
            return;
        };
        node = next;
    }
}

fn write(line: &Value) {
    let Ok(dir) = std::env::var(ENV) else {
        return;
    };
    let path = std::path::Path::new(&dir).join("core.jsonl");
    let Ok(_guard) = WRITER.lock() else {
        return;
    };
    let mut text = line.to_string();
    text.push('\n');
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        file.write_all(text.as_bytes()).unwrap_or(());
    }
}

fn exchange(method: &Method, path: &str, query: Option<&str>, reply: &Reply) -> Option<Value> {
    std::env::var(ENV).ok()?;
    let v1_path = match path.strip_prefix(SESSION_PREFIX) {
        Some(rest) => format!("{PREFIX}{rest}"),
        None => path.to_owned(),
    };
    let op = operation(method, &v1_path)?;
    let mut headers = Map::new();
    for name in KEPT_HEADERS {
        let values: Vec<&str> = reply
            .headers
            .get_all(name)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect();
        if !values.is_empty() {
            headers.insert(name.to_owned(), Value::String(values.join(", ")));
        }
    }
    let json = reply
        .headers
        .get("content-type")
        .is_some_and(|value| value.as_bytes().starts_with(b"application/json"));
    let mut body = if json && !reply.bytes.is_empty() {
        serde_json::from_slice(&reply.bytes).unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    for secret in op.secret {
        withhold(&mut body, secret);
    }
    let mut line = json!({
        "v": 1,
        "source": "core",
        "method": method.as_str(),
        "path": v1_path,
        "status": reply.status.as_u16(),
        "headers": headers,
        "body": body,
    });
    if let Some(query) = query
        && let Some(map) = line.as_object_mut()
    {
        map.insert("query".to_owned(), Value::String(query.to_owned()));
    }
    Some(line)
}

pub fn record(method: &Method, target: &str, reply: &Reply) {
    let (path, query) = target
        .split_once('?')
        .map_or((target, None), |(path, query)| (path, Some(query)));
    if let Some(line) = exchange(method, path, query, reply) {
        write(&line);
    }
}

#[test]
fn concrete_paths_find_their_operation() {
    assert_eq!(
        operation(&Method::GET, "/api/v1/pastes/Ab3dE5gH9jK1/comments")
            .unwrap()
            .id,
        "listComments"
    );
    assert_eq!(
        operation(&Method::GET, "/api/v1/contests/current")
            .unwrap()
            .id,
        "getCurrentContest"
    );
    assert_eq!(
        operation(&Method::GET, "/api/v1/contests/2026-w45")
            .unwrap()
            .id,
        "getContest"
    );
    assert!(operation(&Method::GET, "/api/v1/unknown").is_none());
    let mut body = json!({"key": "doxland_abc", "api_key": {"id": "x"}});
    withhold(&mut body, "key");
    assert_eq!(body["key"], SECRET_MARKER);
}

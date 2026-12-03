use doxland_store::{
    BlobHash, FlagInsert, FlagType, HashKind, NewScanFlag, PasteId, ScanTarget, Severity,
    normalized_content_hash,
};
use serde_json::{Map, Value};

use crate::error::ApiError;
use crate::json::{Obj, Problems};
use crate::service::traced;
use crate::state::AppState;
use crate::validate;

const EVIDENCE_MAX_ITEMS: usize = 20;
const EVIDENCE_TEXT_MAX_CHARS: usize = 120;
const SUMMARY_MAX_CHARS: usize = 200;

#[derive(Debug)]
pub struct Target {
    pub target: ScanTarget,
    pub exact_blocked: bool,
    pub normalized_blocked: bool,
}

pub fn revision_param(query: &mut crate::service::QueryParams) -> Result<Option<i32>, ApiError> {
    match query.take("revision") {
        None => Ok(None),
        Some(raw) => crate::service::revisions::revision_number(&raw)
            .map(Some)
            .ok_or_else(ApiError::bad_request),
    }
}

pub async fn target(
    st: &AppState,
    id: &PasteId,
    revision: Option<i32>,
) -> Result<Target, ApiError> {
    let target = traced(st)
        .scan_target(id, revision, doxland_intel::ENGINE)
        .await?;
    let (target, exact, normalized) = tokio::task::spawn_blocking(move || {
        let exact = BlobHash::of(target.content.as_bytes());
        let normalized = normalized_content_hash(&target.content);
        (target, exact, normalized)
    })
    .await
    .map_err(|_| ApiError::internal())?;
    let exact_blocked = traced(st).is_blocked(HashKind::Exact, &exact).await?;
    let normalized_blocked = traced(st)
        .is_blocked(HashKind::Normalized, &normalized)
        .await?;
    Ok(Target {
        target,
        exact_blocked,
        normalized_blocked,
    })
}

fn evidence_text(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_str)
        .is_some_and(|text| text.chars().count() <= EVIDENCE_TEXT_MAX_CHARS && !text.contains('\0'))
}

fn evidence_number(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_i64)
        .is_some_and(|n| (1..=i64::from(i32::MAX)).contains(&n))
}

fn evidence_item(item: &Value) -> bool {
    let Some(map) = item.as_object() else {
        return false;
    };
    let keys: Vec<&str> = map.keys().map(String::as_str).collect();
    match keys.as_slice() {
        ["excerpt", "line"] => {
            evidence_number(map.get("line")) && evidence_text(map.get("excerpt"))
        }
        ["count", "sample"] => {
            evidence_number(map.get("count")) && evidence_text(map.get("sample"))
        }
        _ => false,
    }
}

fn parse_evidence(items: Vec<Value>, problems: &mut Problems) -> Option<Value> {
    if items.len() > EVIDENCE_MAX_ITEMS || !items.iter().all(evidence_item) {
        problems.add("evidence", "invalid");
        return None;
    }
    Some(Value::Array(items))
}

fn parse_flag(mut obj: Obj) -> Result<NewScanFlag, ApiError> {
    let paste_id = obj.string("paste_id");
    let blob_hash = obj.string("blob_hash");
    let flag_type = obj.string("flag_type");
    let severity = obj.string("severity");
    let detector = obj.string("detector");
    let summary = obj.string("summary");
    let evidence = obj.array("evidence");
    let mut problems = obj.finish();
    let paste_id = problems.parse(paste_id, "paste_id", "invalid", |s| PasteId::parse(s).ok());
    let blob_hash = problems.parse(blob_hash, "blob_hash", "invalid", |s| {
        BlobHash::from_hex(s).ok()
    });
    let flag_type = problems.parse(flag_type, "flag_type", "invalid", |s| {
        FlagType::parse(s).ok()
    });
    let severity = problems.parse(severity, "severity", "invalid", |s| Severity::parse(s).ok());
    let detector = problems.parse(detector, "detector", "invalid", |s| {
        validate::detector(s).then(|| s.to_owned())
    });
    let summary = problems.clean(summary, "summary", |raw| {
        validate::text(raw, 1, SUMMARY_MAX_CHARS, false)
    });
    let evidence = evidence.and_then(|items| parse_evidence(items, &mut problems));
    problems.check()?;
    match (
        paste_id, blob_hash, flag_type, severity, detector, summary, evidence,
    ) {
        (
            Some(paste_id),
            Some(blob_hash),
            Some(flag_type),
            Some(severity),
            Some(detector),
            Some(summary),
            Some(evidence),
        ) => Ok(NewScanFlag {
            paste_id,
            blob_hash,
            flag_type,
            severity,
            detector,
            summary,
            evidence,
        }),
        _ => Err(ApiError::validation(crate::error::FieldErrors::new())),
    }
}

pub async fn add_flag(st: &AppState, body: &[u8]) -> Result<FlagInsert, ApiError> {
    let flag = parse_flag(Obj::parse(body)?)?;
    Ok(traced(st).add_scan_flag(&flag).await?)
}

pub fn blocklist_object(target: &Target) -> Value {
    let mut map = Map::new();
    map.insert("exact".to_owned(), Value::Bool(target.exact_blocked));
    map.insert(
        "normalized".to_owned(),
        Value::Bool(target.normalized_blocked),
    );
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn evidence_items_follow_one_of_two_shapes() {
        assert!(evidence_item(
            &json!({"line": 3, "excerpt": "AKIA************MPLE"})
        ));
        assert!(evidence_item(
            &json!({"count": 25, "sample": "a***@example.com"})
        ));
        assert!(!evidence_item(&json!({"line": 0, "excerpt": "x"})));
        assert!(!evidence_item(
            &json!({"line": 1, "excerpt": "x".repeat(121)})
        ));
        assert!(!evidence_item(
            &json!({"line": 1, "excerpt": "x", "extra": 1})
        ));
        assert!(!evidence_item(&json!({"line": 1, "sample": "x"})));
        assert!(!evidence_item(&json!({"line": "1", "excerpt": "x"})));
        assert!(!evidence_item(&json!({"line": 1, "excerpt": "a\u{0}b"})));
        assert!(!evidence_item(&json!(["line", 1])));
    }

    #[test]
    fn flags_are_parsed_strictly() {
        let body = br#"{"paste_id":"Ab3dE5gH9jK1","blob_hash":"abababababababababababababababababababababababababababababababab","flag_type":"secret_leak","severity":"high","detector":"secret.aws_access_key","summary":"AWS access key id","evidence":[{"line":3,"excerpt":"AKIA************MPLE"}]}"#;
        let flag = parse_flag(Obj::parse(body).unwrap()).unwrap();
        assert_eq!(flag.detector, "secret.aws_access_key");
        let too_many = json!({
            "paste_id": "Ab3dE5gH9jK1",
            "blob_hash": "ab".repeat(32),
            "flag_type": "spam",
            "severity": "low",
            "detector": "spam.keywords",
            "summary": "s",
            "evidence": vec![json!({"count": 1, "sample": "x"}); 21],
        });
        let error = parse_flag(Obj::parse(too_many.to_string().as_bytes()).unwrap()).unwrap_err();
        assert_eq!(error.code(), "validation_failed");
        let bad_type = String::from_utf8_lossy(body).replace("secret_leak", "doxx");
        assert!(parse_flag(Obj::parse(bad_type.as_bytes()).unwrap()).is_err());
    }
}

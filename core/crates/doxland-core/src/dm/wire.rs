use doxland_seal::PurposeKeyId;
use doxland_seal::tags::Subkey;
use doxland_store::dm::{Error, Refusal};
use doxland_store::{UserId, Username};
use http::StatusCode;
use serde_json::{Map, Value, json};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::crypto::{b64url, b64url_decode};
use crate::error::ApiError;
use crate::service::traced;
use crate::state::AppState;

pub const NOT_ALLOWED: &str = "This account can't receive your message.";

pub fn api_error(error: &Error) -> ApiError {
    match error {
        Error::DevicesChanged {
            sender_roster,
            recipient_roster,
        } => ApiError::coded(
            StatusCode::CONFLICT,
            "dm_devices_changed",
            "The devices of this conversation changed.",
        )
        .with_fields_meta(json!({"rosters": {"own": sender_roster, "peer": recipient_roster}})),
        Error::StateReused { device } => ApiError::coded(
            StatusCode::CONFLICT,
            "dm_state_reused",
            "This message key was already used.",
        )
        .with_fields_meta(json!({"device": device})),
        Error::Refused(refusal) => refusal_error(*refusal),
    }
}

pub fn refusal_error(refusal: Refusal) -> ApiError {
    let (status, message) = match refusal {
        Refusal::NotAllowed => (StatusCode::FORBIDDEN, NOT_ALLOWED),
        Refusal::RequestPending => (
            StatusCode::CONFLICT,
            "Your first message is waiting for an answer.",
        ),
        Refusal::DevicesChanged => (
            StatusCode::CONFLICT,
            "The devices of this conversation changed.",
        ),
        Refusal::StateReused => (StatusCode::CONFLICT, "This message key was already used."),
        Refusal::DeviceRemoved => (
            StatusCode::GONE,
            "This device was removed from your messages.",
        ),
        Refusal::DevicesFull => (
            StatusCode::CONFLICT,
            "You already use five devices for messages.",
        ),
        Refusal::Limit => (
            StatusCode::TOO_MANY_REQUESTS,
            "You started as many conversations as allowed today.",
        ),
        Refusal::VersionConflict => (StatusCode::CONFLICT, "This changed since it was read."),
        Refusal::NoIdentity => (
            StatusCode::CONFLICT,
            "Set up messages on this device first.",
        ),
        Refusal::IdentityExists => (StatusCode::CONFLICT, "Your message keys already exist."),
        Refusal::NotFound => return ApiError::not_found(),
        Refusal::KeysFull => (StatusCode::CONFLICT, "This device already has enough keys."),
        Refusal::DuplicateReport => return ApiError::conflict("duplicate_report"),
        Refusal::DeviceConflict => (
            StatusCode::CONFLICT,
            "This device id is already registered with other keys.",
        ),
        Refusal::PrekeyServed => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "One of these keys was already used.",
        ),
    };
    ApiError::coded(status, refusal.code(), message)
}

pub fn photos_of(items: Vec<Value>) -> Result<Vec<doxland_store::media::MessagePhoto>, ApiError> {
    if !matches!(items.len(), 0 | 1 | 2 | 4) {
        return Err(ApiError::field("photos", "slot_count"));
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Value::Object(mut map) = item else {
            return Err(ApiError::field("photos", "invalid"));
        };
        let att_id = match map.remove("att_id") {
            Some(Value::String(text)) => doxland_store::media::parse_att_id(&text)
                .ok_or_else(|| ApiError::field("photos", "invalid"))?,
            _ => return Err(ApiError::field("photos", "invalid")),
        };
        let uploads = match map.remove("uploads") {
            Some(Value::Array(ids)) if (1..=4).contains(&ids.len()) => ids
                .iter()
                .map(|id| {
                    id.as_str()
                        .and_then(crate::validate::lowercase_uuid)
                        .filter(|id| !id.is_nil())
                })
                .collect::<Option<Vec<Uuid>>>()
                .ok_or_else(|| ApiError::field("photos", "invalid"))?,
            _ => return Err(ApiError::field("photos", "invalid")),
        };
        done(&map)?;
        if out
            .iter()
            .any(|seen: &doxland_store::media::MessagePhoto| seen.att_id == att_id)
        {
            return Err(ApiError::field("photos", "duplicate"));
        }
        out.push(doxland_store::media::MessagePhoto { att_id, uploads });
    }
    Ok(out)
}

pub fn crypto_error(error: doxland_messages::Error) -> ApiError {
    metrics::counter!("doxland_core_dm_checks_failed_total", "code" => error.code()).increment(1);
    ApiError::field(
        "body",
        match error {
            doxland_messages::Error::Identity => "dm_identity",
            doxland_messages::Error::Roster => "dm_roster",
            doxland_messages::Error::Prekey => "dm_prekey",
            doxland_messages::Error::Header => "dm_header",
            doxland_messages::Error::Frank => "dm_frank",
            doxland_messages::Error::CrewLog => "crew_log",
            doxland_messages::Error::CrewEpoch => "crew_epoch",
            doxland_messages::Error::CrewKey => "crew_key",
            _ => "invalid",
        },
    )
}

pub fn bytes(
    obj: &mut Map<String, Value>,
    key: &'static str,
    min: usize,
    max: usize,
) -> Result<Vec<u8>, ApiError> {
    let Some(Value::String(text)) = obj.remove(key) else {
        return Err(ApiError::field(key, "invalid"));
    };
    decode(&text, min, max).ok_or_else(|| ApiError::field(key, "invalid"))
}

pub fn decode(text: &str, min: usize, max: usize) -> Option<Vec<u8>> {
    if text.len() > max.saturating_mul(4).div_ceil(3) {
        return None;
    }
    let decoded = b64url_decode(text)?;
    (b64url(&decoded) == text && (min..=max).contains(&decoded.len())).then_some(decoded)
}

pub fn array<const N: usize>(
    obj: &mut Map<String, Value>,
    key: &'static str,
) -> Result<[u8; N], ApiError> {
    let raw = bytes(obj, key, N, N)?;
    raw.try_into().map_err(|_| ApiError::field(key, "invalid"))
}

pub fn uuid_member(obj: &mut Map<String, Value>, key: &'static str) -> Result<Uuid, ApiError> {
    match obj.remove(key) {
        Some(Value::String(text)) => crate::validate::lowercase_uuid(&text)
            .filter(|id| !id.is_nil())
            .ok_or_else(|| ApiError::field(key, "invalid")),
        _ => Err(ApiError::field(key, "invalid")),
    }
}

pub fn object(body: &[u8]) -> Result<Map<String, Value>, ApiError> {
    if body.is_empty() {
        return Ok(Map::new());
    }
    match crate::json::parse(body)? {
        Value::Object(map) => Ok(map),
        _ => Err(ApiError::field("body", "invalid")),
    }
}

pub fn done(obj: &Map<String, Value>) -> Result<(), ApiError> {
    match obj.keys().next() {
        Some(_) => Err(ApiError::field("body", "invalid")),
        None => Ok(()),
    }
}

pub fn id_bytes(user: UserId) -> doxland_messages::Id {
    *user.0.as_bytes()
}

pub async fn user_named(st: &AppState, name: &str) -> Result<Option<UserId>, ApiError> {
    let Ok(name) = Username::parse(name) else {
        return Ok(None);
    };
    Ok(traced(st)
        .directory_by_name(name.as_str())
        .await?
        .filter(|entry| entry.state == doxland_store::social::DirectoryState::Active)
        .map(|entry| entry.user_id))
}

pub async fn ids_subkey(
    st: &AppState,
    label: &str,
    version: u32,
) -> Result<Zeroizing<[u8; 32]>, ApiError> {
    let (_, key) = st
        .store
        .keys()
        .keyd()
        .purpose_key(PurposeKeyId::CoreIds, version)
        .await
        .map_err(|_| ApiError::sealed())?;
    let sub =
        Subkey::derive(&key, PurposeKeyId::CoreIds, label).map_err(|_| ApiError::internal())?;
    Ok(Zeroizing::new(*sub.expose()))
}

pub async fn frank_keys(st: &AppState) -> Result<Vec<Zeroizing<[u8; 32]>>, ApiError> {
    let versions = st.store.keys().core_ids_versions().await?;
    let mut out = Vec::with_capacity(versions.len());
    for ids in versions {
        out.push(ids_subkey(st, "frank", ids.version()).await?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_body_is_an_empty_object_and_anything_else_must_be_one() {
        assert!(object(b"").is_ok_and(|map| map.is_empty()));
        assert!(object(b"{}").is_ok_and(|map| map.is_empty()));
        assert!(done(&object(b"").unwrap_or_default()).is_ok());
        assert!(object(b"[]").is_err());
        assert!(object(b" ").is_err());
        assert!(object(b"null").is_err());
    }

    #[test]
    fn base64_must_be_canonical_and_bounded() {
        let text = b64url(&[1, 2, 3, 4]);
        assert_eq!(decode(&text, 1, 8), Some(vec![1, 2, 3, 4]));
        assert_eq!(decode(&text, 5, 8), None);
        assert_eq!(decode(&text, 1, 3), None);
        assert_eq!(decode("AQIDBA==", 1, 8), None);
        assert_eq!(decode("AQIDBB", 1, 8), None);
        assert_eq!(decode("AQ+DBA", 1, 8), None);
        assert_eq!(decode(&"A".repeat(400), 1, 8), None);
    }

    #[test]
    fn every_refusal_has_a_status() {
        for refusal in [
            Refusal::NotAllowed,
            Refusal::RequestPending,
            Refusal::DevicesChanged,
            Refusal::StateReused,
            Refusal::DeviceRemoved,
            Refusal::DevicesFull,
            Refusal::Limit,
            Refusal::VersionConflict,
            Refusal::NoIdentity,
            Refusal::IdentityExists,
            Refusal::KeysFull,
            Refusal::DeviceConflict,
            Refusal::PrekeyServed,
        ] {
            let error = refusal_error(refusal);
            assert_eq!(error.code(), refusal.code());
            assert!(
                crate::error::catalogued(error.code(), error.status()),
                "{refusal:?}"
            );
        }
        assert_eq!(
            refusal_error(Refusal::NotAllowed).status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            refusal_error(Refusal::Limit).status(),
            StatusCode::TOO_MANY_REQUESTS
        );
        assert_eq!(
            refusal_error(Refusal::DeviceRemoved).status(),
            StatusCode::GONE
        );
        let served = refusal_error(Refusal::PrekeyServed);
        assert_eq!(served.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(crate::error::catalogued(served.code(), served.status()));
        let conflict = refusal_error(Refusal::DeviceConflict);
        assert!(crate::error::catalogued(conflict.code(), conflict.status()));
    }

    #[test]
    fn message_photos_are_bounded_buckets_with_canonical_ids() {
        let one = serde_json::json!({
            "att_id": "00112233445566778899aabbccddeeff",
            "uploads": ["0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"]
        });
        assert_eq!(photos_of(vec![one.clone()]).map(|p| p.len()).ok(), Some(1));
        assert!(photos_of(vec![one.clone(); 3]).is_err());
        assert!(photos_of(vec![one.clone(); 5]).is_err());
        assert!(photos_of(vec![one.clone(); 2]).is_err());
        let mut upper = one.clone();
        upper["att_id"] = serde_json::json!("00112233445566778899AABBCCDDEEFF");
        assert!(photos_of(vec![upper]).is_err());
        let mut extra = one.clone();
        extra["alt"] = serde_json::json!("x");
        assert!(photos_of(vec![extra]).is_err());
        let mut none = one;
        none["uploads"] = serde_json::json!([]);
        assert!(photos_of(vec![none]).is_err());
        assert_eq!(photos_of(Vec::new()).map(|p| p.len()).ok(), Some(0));
    }
}

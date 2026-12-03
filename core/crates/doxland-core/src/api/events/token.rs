use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use doxland_store::{PasteStatus, Role, UserId, Visibility};
use http::{HeaderMap, HeaderValue, StatusCode, header};
use serde_json::{Value, json};

use super::topic::{self, Topic};
use crate::crypto::{b64url, b64url_decode_exact, hmac_sha256, random_bytes, sha256};
use crate::error::{ApiError, json_response, no_content};
use crate::http::read_body;
use crate::principal::{Ctx, Principal, RateSlot};
use crate::ratelimit::Class;
use crate::service::{now, pastes, traced};
use crate::state::AppState;

pub const TOKEN_SECONDS: u64 = 600;
pub const PREFIX: &str = "dxe_";
pub const FAMILY: &str = "doxland:core:events";
pub const BODY_MAX: usize = 4096;
const RECORD_MAX: usize = 2048;
const TAG_LABEL: &str = "events-token";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub account: Option<UserId>,
    pub role: Option<Role>,
    pub session: Option<[u8; 32]>,
    pub topics: Vec<Topic>,
    pub minted: i64,
    pub expires: i64,
}

impl Record {
    fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "a": self.account.map(|user| user.0.hyphenated().to_string()),
            "r": self.role.map(Role::as_str),
            "s": self.session.map(|tag| b64url(&tag)),
            "t": self.topics.iter().map(Topic::name).collect::<Vec<_>>(),
            "m": self.minted,
            "x": self.expires,
        }))
        .unwrap_or_default()
    }

    fn decode(bytes: &[u8]) -> Option<Record> {
        let value: Value = serde_json::from_slice(bytes).ok()?;
        let account = match value.get("a")? {
            Value::Null => None,
            Value::String(text) => Some(UserId(crate::validate::lowercase_uuid(text)?)),
            _ => return None,
        };
        let role = match value.get("r")? {
            Value::Null => None,
            Value::String(text) => Some(Role::parse(text).ok()?),
            _ => return None,
        };
        let session = match value.get("s")? {
            Value::Null => None,
            Value::String(text) => Some(b64url_decode_exact::<32>(text)?),
            _ => return None,
        };
        let topics = value
            .get("t")?
            .as_array()?
            .iter()
            .map(|t| t.as_str().and_then(Topic::parse))
            .collect::<Option<Vec<_>>>()?;
        Some(Record {
            account,
            role,
            session,
            topics,
            minted: value.get("m")?.as_i64()?,
            expires: value.get("x")?.as_i64()?,
        })
    }
}

pub fn parse_bearer(headers: &HeaderMap) -> Option<[u8; 32]> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    let text = value.to_str().ok()?;
    let (scheme, token) = text.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    b64url_decode_exact::<32>(token.strip_prefix(PREFIX)?)
}

pub async fn tag(st: &AppState, token: &[u8; 32]) -> Result<[u8; 16], ApiError> {
    let ids = st.store.keys().core_ids().await?;
    let key = crate::dm::wire::ids_subkey(st, TAG_LABEL, ids.version()).await?;
    let full = hmac_sha256(&key, &[b"doxland-events-token-v1\0", token]);
    let mut out = [0u8; 16];
    out.copy_from_slice(&full[..16]);
    Ok(out)
}

fn token_key(st: &AppState, tag: &[u8; 16]) -> String {
    st.valkey.key(&format!("events:token:{}", hex::encode(tag)))
}

fn revoked_key(st: &AppState, session: &[u8; 32]) -> String {
    st.valkey.key(&format!(
        "events:revoked:{}",
        hex::encode(&sha256(session)[..16])
    ))
}

pub async fn resolve(st: &AppState, token: &[u8; 32]) -> Option<([u8; 16], Record)> {
    let tag = tag(st, token).await.ok()?;
    let sealed = st
        .valkey
        .get_bytes("events_token", &token_key(st, &tag))
        .await
        .ok()??;
    let opened = crate::keys::open_cached(
        st.store.keys(),
        FAMILY,
        &hex::encode(tag),
        &sealed,
        RECORD_MAX,
    )
    .await?;
    let record = Record::decode(&opened)?;
    (record.expires > now().unix_timestamp()).then_some((tag, record))
}

pub async fn revoked(st: &AppState, record: &Record) -> bool {
    let Some(session) = record.session else {
        return false;
    };
    match st
        .valkey
        .get_bytes("events_revoked", &revoked_key(st, &session))
        .await
    {
        Ok(Some(raw)) => std::str::from_utf8(&raw)
            .ok()
            .and_then(|text| text.parse::<i64>().ok())
            .is_some_and(|at| at >= record.minted),
        Ok(None) | Err(_) => false,
    }
}

pub async fn allowed(st: &AppState, ctx: &Ctx, topic: &Topic) -> Result<bool, ApiError> {
    match topic {
        Topic::Live => Ok(true),
        Topic::Me => Ok(ctx.is_user()),
        Topic::Staff => Ok(ctx.is_staff()),
        Topic::Device(device) => {
            let Some(user) = ctx.user_id() else {
                return Ok(false);
            };
            Ok(traced(st)
                .dm()
                .devices(user)
                .await?
                .iter()
                .any(|row| row.device_id == *device))
        }
        Topic::Paste(id) => {
            let meta = match pastes::readable(st, ctx, id).await {
                Ok(meta) => meta,
                Err(error)
                    if error.status() == StatusCode::NOT_FOUND
                        || error.status() == StatusCode::GONE =>
                {
                    return Ok(false);
                }
                Err(error) => return Err(error),
            };
            let owner = ctx.is_owner(&meta);
            if owner {
                return Ok(true);
            }
            let open = meta.status == PasteStatus::Active
                && !meta.ephemeral()
                && !meta.encrypted
                && matches!(meta.visibility, Visibility::Public | Visibility::Unlisted);
            let member = meta.visibility == Visibility::Crew
                && meta.status == PasteStatus::Active
                && !meta.ephemeral()
                && crate::crews::may_read(st, ctx, &meta).await?;
            Ok(open || member)
        }
    }
}

fn body_of(bytes: &[u8]) -> Result<(Vec<Value>, Option<[u8; 32]>), ApiError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| ApiError::invalid_json())?;
    let Value::Object(map) = value else {
        return Err(ApiError::validation(crate::error::FieldErrors::new()));
    };
    for name in map.keys() {
        if name != "topics" && name != "session_tag" {
            return Err(ApiError::field(name, "unknown"));
        }
    }
    let topics = map
        .get("topics")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| ApiError::field("topics", "required"))?;
    let session = match map.get("session_tag") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(
            b64url_decode_exact::<32>(text)
                .ok_or_else(|| ApiError::field("session_tag", "invalid"))?,
        ),
        Some(_) => return Err(ApiError::field("session_tag", "invalid")),
    };
    Ok((topics, session))
}

async fn verified(
    st: &AppState,
    request: Request,
    rate: &RateSlot,
) -> Result<(Ctx, bytes::Bytes), ApiError> {
    let (parts, body) = request.into_parts();
    let bytes = read_body(&parts.headers, body, BODY_MAX).await?;
    let verified = crate::api::session::verify(st, &parts, &bytes).await?;
    if !verified.query.is_empty() {
        return Err(ApiError::bad_request());
    }
    crate::http::check_body_type(&parts.method, &parts.headers, &bytes)?;
    let mut ctx = verified.ctx;
    ctx.rate = rate.clone();
    Ok((ctx, bytes))
}

async fn mint_with(st: &AppState, request: Request, rate: &RateSlot) -> Result<Response, ApiError> {
    let (ctx, bytes) = verified(st, request, rate).await?;
    crate::api::layer::limit(st, &ctx, Class::EventsToken).await?;
    let (raw_topics, session) = body_of(&bytes)?;
    let topics = topic::parse_list(&raw_topics)?;
    for topic in &topics {
        if !allowed(st, &ctx, topic).await? {
            return Err(ApiError::topic_forbidden());
        }
    }
    let token: [u8; 32] = random_bytes();
    let tag = tag(st, &token).await?;
    let minted = now().unix_timestamp();
    let expires = minted + i64::try_from(TOKEN_SECONDS).unwrap_or(600);
    let record = Record {
        account: ctx.user_id(),
        role: match &ctx.principal {
            Principal::User(user) => Some(user.role),
            _ => None,
        },
        session,
        topics: topics.clone(),
        minted,
        expires,
    };
    let sealed =
        crate::keys::seal_cached(st.store.keys(), FAMILY, &hex::encode(tag), &record.encode())
            .await
            .ok_or_else(ApiError::sealed)?;
    st.valkey
        .set_bytes_ex("events_token", &token_key(st, &tag), &sealed, TOKEN_SECONDS)
        .await?;
    metrics::counter!("doxland_core_event_tokens_total").increment(1);
    let expires_at =
        time::OffsetDateTime::from_unix_timestamp(expires).map_err(|_| ApiError::internal())?;
    let mut response = json_response(
        StatusCode::CREATED,
        &json!({
            "token": format!("{PREFIX}{}", b64url(&token)),
            "expires_at": crate::timefmt::seconds(expires_at),
            "topics": topics.iter().map(Topic::name).collect::<Vec<_>>(),
        }),
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, no-transform, private"),
    );
    Ok(response)
}

pub async fn mint(State(st): State<AppState>, request: Request) -> Response {
    let rate = RateSlot::default();
    let mut response = mint_with(&st, request, &rate)
        .await
        .unwrap_or_else(IntoResponse::into_response);
    if let Some(state) = rate.take() {
        state.apply(response.headers_mut());
    }
    response
}

fn revoke_body(bytes: &[u8]) -> Result<[u8; 32], ApiError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| ApiError::invalid_json())?;
    let Value::Object(map) = value else {
        return Err(ApiError::validation(crate::error::FieldErrors::new()));
    };
    for name in map.keys() {
        if name != "session_tag" {
            return Err(ApiError::field(name, "unknown"));
        }
    }
    map.get("session_tag")
        .and_then(Value::as_str)
        .and_then(b64url_decode_exact::<32>)
        .ok_or_else(|| ApiError::field("session_tag", "invalid"))
}

async fn revoke_with(st: &AppState, request: Request) -> Result<Response, ApiError> {
    let (parts, body) = request.into_parts();
    let bytes = read_body(&parts.headers, body, BODY_MAX).await?;
    let query = crate::api::session::verify_service(
        st,
        &parts,
        &bytes,
        crate::api::session::SESSIONS_SERVICE,
    )
    .await?;
    if !query.is_empty() {
        return Err(ApiError::bad_request());
    }
    crate::http::check_body_type(&parts.method, &parts.headers, &bytes)?;
    let session = revoke_body(&bytes)?;
    let at = now().unix_timestamp().to_string();
    st.valkey
        .set_bytes_ex(
            "events_revoked",
            &revoked_key(st, &session),
            at.as_bytes(),
            TOKEN_SECONDS,
        )
        .await?;
    st.events.publish(
        "session",
        json!({"reason": "revoked"}),
        super::hub::Audience::Session(session),
        None,
    );
    Ok(no_content())
}

pub async fn revoke(State(st): State<AppState>, request: Request) -> Response {
    revoke_with(&st, request)
        .await
        .unwrap_or_else(IntoResponse::into_response)
}

#[cfg(test)]
mod tests {
    use http::HeaderValue;

    use super::*;

    #[test]
    fn records_round_trip_and_refuse_tampering() {
        let record = Record {
            account: Some(UserId(uuid::Uuid::nil())),
            role: Some(Role::Moderator),
            session: Some([7; 32]),
            topics: vec![Topic::Me, Topic::Live],
            minted: 10,
            expires: 610,
        };
        assert_eq!(Record::decode(&record.encode()), Some(record.clone()));
        let anonymous = Record {
            account: None,
            role: None,
            session: None,
            ..record
        };
        assert_eq!(Record::decode(&anonymous.encode()), Some(anonymous));
        assert!(Record::decode(br#"{"a":null}"#).is_none());
        assert!(Record::decode(b"[]").is_none());
    }

    #[test]
    fn bearer_tokens_carry_the_event_prefix() {
        let token = [5u8; 32];
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {PREFIX}{}", b64url(&token))).unwrap(),
        );
        assert_eq!(parse_bearer(&headers), Some(token));
        for bad in [
            format!("Bearer {}", b64url(&token)),
            format!("Basic {PREFIX}{}", b64url(&token)),
            format!("Bearer {PREFIX}short"),
            "Bearer doxland_abc".to_owned(),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(header::AUTHORIZATION, HeaderValue::from_str(&bad).unwrap());
            assert_eq!(parse_bearer(&headers), None, "{bad}");
        }
        assert_eq!(parse_bearer(&HeaderMap::new()), None);
    }

    #[test]
    fn mint_bodies_are_closed() {
        assert!(body_of(br#"{"topics":["me"]}"#).is_ok());
        assert!(body_of(br#"{"topics":["me"],"session_tag":null}"#).is_ok());
        assert_eq!(
            body_of(br#"{"topics":["me"],"extra":1}"#)
                .unwrap_err()
                .code(),
            "validation_failed"
        );
        assert!(body_of(br#"{"session_tag":"x"}"#).is_err());
        assert!(body_of(br#"{"topics":["me"],"session_tag":"short"}"#).is_err());
        assert_eq!(body_of(b"{").unwrap_err().code(), "invalid_json");
        assert!(
            revoke_body(format!(r#"{{"session_tag":"{}"}}"#, b64url(&[1; 32])).as_bytes()).is_ok()
        );
        assert!(revoke_body(br#"{"session_tag":"x"}"#).is_err());
        assert!(revoke_body(br#"{"other":1}"#).is_err());
    }
}

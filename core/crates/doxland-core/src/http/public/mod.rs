use std::net::IpAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::middleware::{from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use doxland_store::{PasteStatus, Visibility};
use http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use ipnet::IpNet;
use serde::Serialize;
use time::OffsetDateTime;
use tower_http::catch_panic::CatchPanicLayer;
use zeroize::Zeroizing;

use crate::error::{ApiError, JSON_CSP, bodiless, json_headers, json_response, no_content};
use crate::http::budget::budget;
use crate::http::coding::{self, JSON_VARY};
use crate::http::conditional::{
    self, Coding, GZIP_MIN_BYTES, RangeOutcome, http_date, quoted, raw_tag,
};
use crate::http::internal::{LanguagesBody, challenge_body, replayed};
use crate::http::{
    Listener, PastePath, database_gate, method_not_allowed, not_found, observe, panic_response,
};
use crate::ip;
use crate::model::{DetectionOut, GrantOut, PageOut, PublicPasteOut, StatsOut};
use crate::pow::Scope;
use crate::principal::Principal;
use crate::service::create::{self, Creation};
use crate::service::idempotency::IdempotencyKey;
use crate::service::pastes::{self, Raw};
use crate::service::{Call, discover, pow as pow_service, ranks_of, traced, trending};
use crate::state::AppState;

pub(crate) mod round3;

pub const CONCURRENCY: usize = 512;
pub const OPENAPI_DOCUMENT: &str = include_str!("../../../../../../docs/openapi.yaml");

type Result<T> = std::result::Result<T, ApiError>;

pub fn router(state: &AppState, listener: Listener) -> Router {
    Router::new()
        .merge(crate::api::routes(state, crate::api::Mount::Public))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(from_fn(coding::json))
        .layer(from_fn_with_state(state.clone(), budget))
        .layer(from_fn_with_state(state.clone(), database_gate))
        .layer(from_fn_with_state(listener, observe))
        .layer(CatchPanicLayer::custom(panic_response))
        .with_state(state.clone())
        .merge(crate::media::public_routes(state))
        .merge(crate::dm::public_routes(state).layer(from_fn_with_state(
            state.clone(),
            crate::http::messages_gate,
        )))
}

pub fn client_ip(trusted: &[IpNet], peer: IpAddr, headers: &HeaderMap) -> Result<IpAddr> {
    let peer = ip::canonical(peer);
    if !trusted.iter().any(|net| net.contains(&peer)) {
        return Ok(peer);
    }
    let mut values = headers.get_all("x-forwarded-for").iter();
    match (values.next(), values.next()) {
        (None, _) => Ok(peer),
        (Some(value), None) => value
            .to_str()
            .ok()
            .map(str::trim)
            .and_then(|text| text.parse::<IpAddr>().ok())
            .map(ip::canonical)
            .ok_or_else(ApiError::bad_request),
        _ => Err(ApiError::bad_request()),
    }
}

const AUTHORIZATION_MAX_BYTES: usize = 256;

pub(crate) fn bearer(headers: &HeaderMap) -> Result<Option<Zeroizing<String>>> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let Some(first) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() || first.len() > AUTHORIZATION_MAX_BYTES {
        return Err(ApiError::unauthorized_key());
    }
    let text = first.to_str().map_err(|_| ApiError::unauthorized_key())?;
    let (scheme, token) = text
        .split_once(' ')
        .ok_or_else(ApiError::unauthorized_key)?;
    if !scheme.eq_ignore_ascii_case("bearer") || token.is_empty() || token.contains(' ') {
        return Err(ApiError::unauthorized_key());
    }
    Ok(Some(Zeroizing::new(token.to_owned())))
}

#[derive(Serialize)]
struct HealthBody {
    status: &'static str,
}

pub(crate) async fn health(call: Call) -> Result<Response> {
    call.query.finish()?;
    Ok(json_response(StatusCode::OK, &HealthBody { status: "ok" }))
}

pub(crate) async fn languages(call: Call) -> Result<Response> {
    call.query.finish()?;
    Ok(json_response(
        StatusCode::OK,
        &LanguagesBody {
            languages: crate::model::languages(),
        },
    ))
}

pub(crate) async fn pow_challenge(State(st): State<AppState>, mut call: Call) -> Result<Response> {
    let scope = call.query.take("scope");
    call.query.finish()?;
    let scope = match scope.as_deref() {
        Some("paste") => Scope::Paste,
        Some("report") => Scope::Report,
        Some("register") => Scope::Register,
        Some(_) => return Err(ApiError::field("scope", "invalid")),
        None => return Err(ApiError::field("scope", "required")),
    };
    let challenge = pow_service::challenge(&st, &call.ctx, scope).await?;
    Ok(json_response(StatusCode::OK, &challenge_body(challenge)?))
}

#[derive(Serialize)]
struct CreatedBody<'a> {
    paste: PublicPasteOut<'a>,
    delete_token: Option<&'a str>,
    detection: Option<DetectionOut>,
}

#[derive(Serialize)]
struct ConsumedBody<'a> {
    paste: PublicPasteOut<'a>,
    stats: Option<StatsOut>,
    content: &'a str,
    grant: &'a GrantOut,
}

#[derive(Serialize)]
struct PasteContentBody<'a> {
    paste: PublicPasteOut<'a>,
    stats: Option<StatsOut>,
    content: &'a str,
    photos: serde_json::Value,
}

async fn stats_of(st: &AppState, raw: &Raw) -> Option<StatsOut> {
    let hash = raw.meta.blob_hash.filter(|_| !raw.meta.encrypted)?;
    let Ok(row) = traced(st).blob_intel(&hash, doxland_intel::ENGINE).await else {
        metrics::counter!("doxland_core_degraded_total", "part" => "paste_stats").increment(1);
        tracing::warn!(
            kind = "paste_stats_unavailable",
            "paste statistics unavailable, content answered without them"
        );
        return None;
    };
    row.map(|row| StatsOut::new(&row.stats))
}

pub(crate) async fn create_paste(
    State(st): State<AppState>,
    headers: HeaderMap,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let key = IdempotencyKey::from_headers(&headers)?;
    Ok(
        match create::create(&st, &call.ctx, &call.body, key).await? {
            Creation::Created(created) => json_response(
                StatusCode::CREATED,
                &CreatedBody {
                    paste: PublicPasteOut::of(
                        &created.meta,
                        st.base_url(&call.ctx),
                        &call.ctx,
                        &ranks_of(&st, [&created.meta]).await,
                    ),
                    delete_token: created.delete_token.as_deref(),
                    detection: created.detection.as_ref().map(DetectionOut::new),
                },
            ),
            Creation::Replayed {
                response,
                delete_token,
            } => replayed(response, delete_token),
        },
    )
}

pub(crate) async fn me(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let name = match &call.ctx.principal {
        Principal::Key(key) => key.owner.name.as_str().to_owned(),
        Principal::User(user) => user.name.as_str().to_owned(),
        _ => return Err(ApiError::unauthorized_key()),
    };
    let limits = crate::service::ranks::account_limits(&st, &call.ctx).await?;
    let mut value = serde_json::to_value(&limits).map_err(|_| ApiError::internal())?;
    if let Some(map) = value.as_object_mut() {
        map.insert("username".to_owned(), serde_json::Value::String(name));
    }
    Ok(json_response(StatusCode::OK, &value))
}

pub(crate) async fn rank_tiers(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    Ok(json_response(
        StatusCode::OK,
        &crate::service::ranks::tiers(&st, &call.ctx).await?,
    ))
}

pub(crate) async fn list_pastes(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = pastes::archive(&st, &call.ctx, call.query).await?;
    let ranks = ranks_of(&st, &page.items).await;
    Ok(json_response(
        StatusCode::OK,
        &PageOut {
            items: page
                .items
                .iter()
                .map(|meta| PublicPasteOut::of(meta, st.base_url(&call.ctx), &call.ctx, &ranks))
                .collect(),
            next,
        },
    ))
}

pub(crate) async fn my_pastes(State(st): State<AppState>, call: Call) -> Result<Response> {
    let owner = match &call.ctx.principal {
        Principal::Key(_) | Principal::User(_) => {
            call.ctx.user_id().ok_or_else(ApiError::unauthorized_key)?
        }
        _ => return Err(ApiError::unauthorized_key()),
    };
    let (page, next) = pastes::user_pastes(&st, &call.ctx, owner, call.query, 50).await?;
    let ranks = ranks_of(&st, &page.items).await;
    Ok(json_response(
        StatusCode::OK,
        &PageOut {
            items: page
                .items
                .iter()
                .map(|meta| PublicPasteOut::of(meta, st.base_url(&call.ctx), &call.ctx, &ranks))
                .collect(),
            next,
        },
    ))
}

fn insert(headers: &mut HeaderMap, name: HeaderName, value: &str) -> Result<()> {
    headers.insert(
        name,
        HeaderValue::from_str(value).map_err(|_| ApiError::internal())?,
    );
    Ok(())
}

fn api_not_modified(tag: &str) -> Result<Response> {
    let mut response = Response::new(bodiless());
    *response.status_mut() = StatusCode::NOT_MODIFIED;
    let headers = response.headers_mut();
    json_headers(headers);
    headers.remove(header::CONTENT_TYPE);
    insert(headers, header::ETAG, &quoted(tag))?;
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(header::VARY, HeaderValue::from_static(JSON_VARY));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("none"));
    Ok(response)
}

pub(crate) async fn get_paste(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    headers: HeaderMap,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let raw = pastes::content(&st, &call.ctx, &id).await?;
    let ranks = ranks_of(&st, [&raw.meta]).await;
    let counts = discover::public_counts(&st, &raw.meta).await?;
    let mut paste = PublicPasteOut::of(&raw.meta, st.base_url(&call.ctx), &call.ctx, &ranks);
    if let Some(counts) = counts.as_ref() {
        paste = paste.with_reactions(counts);
    }
    let photos = if raw.meta.photo_count > 0 {
        crate::media::view(&st, &call.ctx, &raw.meta).await?
    } else {
        serde_json::Value::Null
    };
    let body = serde_json::to_vec(&PasteContentBody {
        paste,
        stats: stats_of(&st, &raw).await,
        content: &raw.content,
        photos,
    })
    .map_err(|_| ApiError::internal())?;
    let tag = raw.cacheable.then(|| conditional::api_tag(&body));
    if let Some(tag) = tag.as_deref()
        && conditional::none_match(conditional::parse_if_none_match(&headers).as_ref(), tag)
    {
        conditional_result("api", "304");
        return api_not_modified(tag);
    }
    pastes::count_view(&st, &call.ctx, &raw.meta).await;
    trending::track(&st, &call.ctx, &raw.meta).await;
    let mut response = Response::new(Body::from(body));
    let out = response.headers_mut();
    json_headers(out);
    out.insert(header::ACCEPT_RANGES, HeaderValue::from_static("none"));
    if let Some(tag) = tag {
        insert(out, header::ETAG, &quoted(&tag))?;
        out.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    Ok(response)
}

fn consume_body(body: &[u8]) -> Result<Option<String>> {
    let mut obj = crate::json::Obj::parse(body)?;
    let password = obj.nullable_string_member("password", false);
    let grant = obj.nullable_string_member("grant", false);
    let mut problems = obj.finish();
    if matches!(password, Some(Some(_))) {
        problems.add("password", "invalid");
    }
    problems.check()?;
    match (password, grant) {
        (Some(None), Some(grant)) => Ok(grant),
        _ => Err(ApiError::validation(crate::error::FieldErrors::new())),
    }
}

pub(crate) async fn consume_paste(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let grant = consume_body(&call.body)?;
    let consumed = pastes::consume(&st, &call.ctx, &id, grant.as_deref()).await?;
    Ok(json_response(
        StatusCode::OK,
        &ConsumedBody {
            paste: PublicPasteOut::of(
                &consumed.raw.meta,
                st.base_url(&call.ctx),
                &call.ctx,
                &ranks_of(&st, [&consumed.raw.meta]).await,
            ),
            stats: stats_of(&st, &consumed.raw).await,
            content: &consumed.raw.content,
            grant: &consumed.grant,
        },
    ))
}

pub(crate) async fn delete_paste(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    headers: HeaderMap,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let mut values = headers.get_all("x-delete-token").iter();
    let token = match (values.next(), values.next()) {
        (None, _) => None,
        (Some(value), None) => Some(
            value
                .to_str()
                .map_err(|_| ApiError::delete_token_invalid())?
                .to_owned(),
        ),
        _ => return Err(ApiError::delete_token_invalid()),
    };
    pastes::delete(&st, &call.ctx, &id, token.as_deref()).await?;
    Ok(no_content())
}

pub(crate) async fn openapi(call: Call) -> Result<Response> {
    call.query.finish()?;
    let mut response = Response::new(Body::from(OPENAPI_DOCUMENT));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/yaml"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(JSON_CSP),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
    Ok(response)
}

pub fn raw_headers(headers: &mut HeaderMap, id: &str, cache_control: &'static str) -> Result<()> {
    let disposition = HeaderValue::from_str(&format!("inline; filename=\"{id}.txt\""))
        .map_err(|_| ApiError::internal())?;
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    headers.insert(header::CONTENT_DISPOSITION, disposition);
    security_headers(headers, cache_control);
    Ok(())
}

fn security_headers(headers: &mut HeaderMap, cache_control: &'static str) {
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; default-src 'none'; frame-ancestors 'none'"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
}

struct Text(Arc<str>);

impl AsRef<[u8]> for Text {
    fn as_ref(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

fn identity(content: &Arc<str>) -> Bytes {
    Bytes::from_owner(Text(Arc::clone(content)))
}

fn choose(accepted: conditional::Accepted, raw: &Raw) -> Coding {
    let zstd_ready = raw
        .frame
        .as_ref()
        .is_some_and(|frame| conditional::zstd_passthrough_safe(frame));
    if accepted.zstd && zstd_ready {
        Coding::Zstd
    } else if accepted.gzip && raw.content.len() >= GZIP_MIN_BYTES {
        Coding::Gzip
    } else {
        Coding::Identity
    }
}

async fn encode(coding: Coding, raw: &Raw) -> (Coding, Bytes) {
    match (coding, raw.frame.as_ref()) {
        (Coding::Zstd, Some(frame)) => (Coding::Zstd, frame.clone()),
        (Coding::Gzip, _) => {
            if let Some(packed) = conditional::gzip_bounded(identity(&raw.content)).await {
                (Coding::Gzip, Bytes::from(packed))
            } else {
                (Coding::Identity, identity(&raw.content))
            }
        }
        _ => (Coding::Identity, identity(&raw.content)),
    }
}

fn conditional_result(route: &'static str, result: &'static str) {
    metrics::counter!("doxland_core_conditional_total", "route" => route, "result" => result)
        .increment(1);
}

struct Validators {
    tag: String,
    modified: String,
    cache_control: &'static str,
}

fn with_validators(headers: &mut HeaderMap, validators: &Validators) -> Result<()> {
    insert(headers, header::ETAG, &quoted(&validators.tag))?;
    insert(headers, header::LAST_MODIFIED, &validators.modified)?;
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    Ok(())
}

fn not_modified(validators: &Validators) -> Result<Response> {
    let mut response = Response::new(bodiless());
    *response.status_mut() = StatusCode::NOT_MODIFIED;
    let headers = response.headers_mut();
    security_headers(headers, validators.cache_control);
    with_validators(headers, validators)?;
    Ok(response)
}

fn unsatisfiable(size: usize) -> Result<Response> {
    let mut response = ApiError::range_not_satisfiable().into_response();
    insert(
        response.headers_mut(),
        header::CONTENT_RANGE,
        &format!("bytes */{size}"),
    )?;
    response
        .headers_mut()
        .insert(header::VARY, HeaderValue::from_static("accept-encoding"));
    Ok(response)
}

fn body_response(
    status: StatusCode,
    raw: &Raw,
    body: Bytes,
    coding: Coding,
    cache_control: &'static str,
) -> Result<Response> {
    let length = body.len();
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    raw_headers(headers, raw.meta.id.as_str(), cache_control)?;
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    if coding != Coding::Identity {
        headers.insert(
            header::CONTENT_ENCODING,
            HeaderValue::from_static(coding.as_str()),
        );
    }
    metrics::counter!("doxland_core_raw_responses_total", "coding" => coding.as_str()).increment(1);
    Ok(response)
}

#[derive(Debug, Clone, Copy)]
pub struct RawShape {
    pub revision: Option<i32>,
    pub modified: OffsetDateTime,
    pub edited: bool,
}

impl RawShape {
    pub fn current(raw: &Raw) -> RawShape {
        RawShape {
            revision: None,
            modified: raw.meta.current_time(),
            edited: raw.meta.revision > 1,
        }
    }

    fn tag(self, id: &str, blob: &str, coding: Coding) -> String {
        match self.revision {
            None => raw_tag(id, blob, coding),
            Some(n) => conditional::raw_revision_tag(id, n, blob, coding),
        }
    }
}

pub async fn raw_response(raw: &Raw, request: &HeaderMap) -> Result<Response> {
    shaped_raw_response(raw, request, RawShape::current(raw)).await
}

pub async fn shaped_raw_response(
    raw: &Raw,
    request: &HeaderMap,
    shape: RawShape,
) -> Result<Response> {
    let accepted = conditional::accepted(request);
    let (Some(hash), true) = (raw.meta.blob_hash, raw.cacheable) else {
        let (coding, body) = encode(choose(accepted, raw), raw).await;
        let mut response = body_response(StatusCode::OK, raw, body, coding, "no-store, private")?;
        response
            .headers_mut()
            .insert(header::ACCEPT_RANGES, HeaderValue::from_static("none"));
        return Ok(response);
    };
    let id = raw.meta.id.as_str();
    let blob = hash.to_hex();
    let identity_tag = shape.tag(id, &blob, Coding::Identity);
    let range = conditional::parse_range(request)
        .filter(|_| conditional::if_range_allows(request, &identity_tag));
    let coding = if range.is_some() {
        Coding::Identity
    } else {
        choose(accepted, raw)
    };
    let validators = Validators {
        tag: if coding == Coding::Identity {
            identity_tag
        } else {
            shape.tag(id, &blob, coding)
        },
        modified: http_date(shape.modified),
        cache_control: if raw.meta.visibility == Visibility::Public {
            "public, max-age=60"
        } else {
            "private, max-age=60"
        },
    };
    let unchanged = match conditional::parse_if_none_match(request) {
        Some(matcher) => conditional::none_match(Some(&matcher), &validators.tag),
        None => conditional::not_modified_since(request, shape.modified, shape.edited),
    };
    if unchanged {
        conditional_result("raw", "304");
        return not_modified(&validators);
    }
    if let Some(spec) = range {
        let size = raw.content.len();
        return match conditional::resolve_range(spec, u64::try_from(size).unwrap_or(u64::MAX)) {
            RangeOutcome::Unsatisfiable => {
                conditional_result("raw", "416");
                unsatisfiable(size)
            }
            RangeOutcome::Satisfiable { start, end } => {
                conditional_result("raw", "206");
                let start = usize::try_from(start).map_err(|_| ApiError::internal())?;
                let end = usize::try_from(end).map_err(|_| ApiError::internal())?;
                let slice = identity(&raw.content).slice(start..=end);
                let mut response = body_response(
                    StatusCode::PARTIAL_CONTENT,
                    raw,
                    slice,
                    Coding::Identity,
                    validators.cache_control,
                )?;
                let headers = response.headers_mut();
                with_validators(headers, &validators)?;
                insert(
                    headers,
                    header::CONTENT_RANGE,
                    &format!("bytes {start}-{end}/{size}"),
                )?;
                Ok(response)
            }
        };
    }
    let (sent, body) = encode(coding, raw).await;
    let validators = if sent == coding {
        validators
    } else {
        Validators {
            tag: shape.tag(id, &blob, sent),
            ..validators
        }
    };
    let mut response = body_response(StatusCode::OK, raw, body, sent, validators.cache_control)?;
    with_validators(response.headers_mut(), &validators)?;
    Ok(response)
}

pub(crate) async fn raw(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    headers: HeaderMap,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let raw = pastes::content(&st, &call.ctx, &id).await?;
    if raw.meta.status != PasteStatus::Active {
        return Err(ApiError::not_found());
    }
    raw_response(&raw, &headers).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trusted() -> Vec<IpNet> {
        vec!["127.0.0.1/32".parse().unwrap()]
    }

    #[test]
    fn forwarded_for_is_trusted_only_from_the_proxy() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", HeaderValue::from_static("203.0.113.9"));
        let local: IpAddr = "127.0.0.1".parse().unwrap();
        let remote: IpAddr = "198.51.100.1".parse().unwrap();
        assert_eq!(
            client_ip(&trusted(), local, &headers).unwrap().to_string(),
            "203.0.113.9"
        );
        assert_eq!(client_ip(&trusted(), remote, &headers).unwrap(), remote);
        assert_eq!(client_ip(&[], local, &headers).unwrap(), local);
        assert_eq!(
            client_ip(&trusted(), local, &HeaderMap::new()).unwrap(),
            local
        );
    }

    #[test]
    fn forwarded_for_must_hold_exactly_one_address() {
        let local: IpAddr = "127.0.0.1".parse().unwrap();
        for bad in ["203.0.113.9, 10.0.0.1", "unknown", "", "203.0.113.9:80"] {
            let mut headers = HeaderMap::new();
            headers.insert("x-forwarded-for", HeaderValue::from_str(bad).unwrap());
            assert!(client_ip(&trusted(), local, &headers).is_err(), "{bad}");
        }
        let mut headers = HeaderMap::new();
        headers.append("x-forwarded-for", HeaderValue::from_static("203.0.113.9"));
        headers.append("x-forwarded-for", HeaderValue::from_static("203.0.113.10"));
        assert!(client_ip(&trusted(), local, &headers).is_err());
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("::ffff:203.0.113.9"),
        );
        assert_eq!(
            client_ip(&trusted(), local, &headers).unwrap().to_string(),
            "203.0.113.9"
        );
    }

    #[test]
    fn bearer_parsing_never_falls_back_to_anonymous() {
        assert!(bearer(&HeaderMap::new()).unwrap().is_none());
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Basic abc"));
        assert!(bearer(&headers).is_err());
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer doxland_x"),
        );
        assert_eq!(bearer(&headers).unwrap().unwrap().as_str(), "doxland_x");
        for accepted in ["bearer doxland_x", "BEARER doxland_x"] {
            let mut headers = HeaderMap::new();
            headers.insert(header::AUTHORIZATION, HeaderValue::from_static(accepted));
            assert_eq!(bearer(&headers).unwrap().unwrap().as_str(), "doxland_x");
        }
        let long = format!("Bearer {}", "k".repeat(300));
        for refused in [
            "Bearer",
            "Bearer ",
            "Bearer  doxland_x",
            "Bearer a b",
            "Token doxland_x",
            long.as_str(),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(
                header::AUTHORIZATION,
                HeaderValue::from_str(refused).unwrap(),
            );
            assert!(bearer(&headers).is_err(), "{refused}");
        }
        let mut twice = HeaderMap::new();
        twice.append(header::AUTHORIZATION, HeaderValue::from_static("Bearer a"));
        twice.append(header::AUTHORIZATION, HeaderValue::from_static("Bearer a"));
        assert!(bearer(&twice).is_err());
    }
}

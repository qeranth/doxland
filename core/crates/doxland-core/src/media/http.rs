use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use doxland_media::Variant;
use doxland_seal::capabilities::{self, Kind};
use doxland_store::media::{
    BlockSource, HoldReason, NewUpload, PhotoReview, ServedVariant, UploadMode, UploadPurpose,
    UploadView, att_id_hex, parse_att_id,
};
use doxland_store::{PasteId, PasteMeta, UserId};
use http::{HeaderMap, HeaderValue, StatusCode, header};
use serde_json::{Value, json};
use time::OffsetDateTime;
use tower_http::catch_panic::CatchPanicLayer;
use uuid::Uuid;

use super::unavailable;
use crate::crypto::{b64url, b64url_decode_exact};
use crate::error::{ApiError, json_response, no_content};
use crate::http::internal::{Need, guard};
use crate::json::Obj;
use crate::model::PasteOut;
use crate::principal::Ctx;
use crate::ranks::Ranks;
use crate::ratelimit::Class;
use crate::service::moderation::actor;
use crate::service::{Call, ensure_not_banned, limit_actor, now, ranks_for, tier_of, traced};
use crate::state::AppState;
use crate::timefmt;

const UPLOADS: &str = "/internal/v1/uploads";
const ALLOWANCE: &str = "/internal/v1/uploads/allowance";
const UPLOAD_DISCARD: &str = "/internal/v1/uploads/{id}/discard";
const HELD: &str = "/internal/v1/pastes/{id}/photos/{position}/{variant}";
const SCANNER_FETCH: &str = "/internal/v1/scanner/photos/{id}/{position}";
const SCANNER_VERDICT: &str = "/internal/v1/scanner/photos/{id}/{position}/verdict";
const MOD_QUEUE: &str = "/internal/v1/mod/photos";
const MOD_ITEM: &str = "/internal/v1/mod/photos/{id}/{position}";
const MOD_APPROVE: &str = "/internal/v1/mod/photos/{id}/{position}/approve";
const MOD_REMOVE: &str = "/internal/v1/mod/photos/{id}/{position}/remove";
const MOD_BLOCK: &str = "/internal/v1/mod/photos/{id}/{position}/block";
const MOD_LIFT: &str = "/internal/v1/mod/photo-suspensions/{user}/lift";
const UPLOAD: &str = "/up/{id}";
const SERVE: &str = "/i/{serve}/{variant}";
const CAPABILITY: &str = "/e/{cap}";

const CHUNK_BODY_MAX: usize = 1_048_576;
const SCANNER_BODY_MAX: usize = 4_194_304;
const IMMUTABLE: &str = "public, max-age=31536000, immutable, s-maxage=300";
const CONTENT_POLICY: &str = "default-src 'none'; sandbox";

pub fn internal_routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .route(UPLOADS, guard(state, Need::User, post(start_upload)))
        .route(ALLOWANCE, guard(state, Need::User, get(allowance)))
        .route(
            UPLOAD_DISCARD,
            guard(state, Need::User, post(discard_upload)),
        )
        .route(HELD, guard(state, Need::User, get(held_variant)))
        .route(
            SCANNER_FETCH,
            guard(state, Need::Scanner, get(scanner_fetch)),
        )
        .route(
            SCANNER_VERDICT,
            guard(state, Need::Scanner, post(scanner_verdict)),
        )
        .route(MOD_QUEUE, guard(state, Need::Staff, get(review_queue)))
        .route(MOD_ITEM, guard(state, Need::Staff, get(review_item)))
        .route(MOD_APPROVE, guard(state, Need::Staff, post(approve)))
        .route(MOD_REMOVE, guard(state, Need::Staff, post(remove)))
        .route(MOD_BLOCK, guard(state, Need::Admin, post(block)))
        .route(MOD_LIFT, guard(state, Need::Admin, post(lift)))
}

pub fn public_routes(state: &AppState) -> Router {
    Router::new()
        .route(UPLOAD, get(upload_status).put(upload_chunk))
        .route(SERVE, get(serve_public))
        .route(CAPABILITY, get(serve_capability))
        .layer(DefaultBodyLimit::max(CHUNK_BODY_MAX))
        .layer(CatchPanicLayer::custom(|_| {
            plain(StatusCode::INTERNAL_SERVER_ERROR)
        }))
        .with_state(state.clone())
}

fn plain(status: StatusCode) -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = status;
    harden(response.headers_mut());
    response
}

fn harden(headers: &mut HeaderMap) {
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CONTENT_POLICY),
    );
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.remove(header::SET_COOKIE);
}

fn hardened(mut response: Response) -> Response {
    harden(response.headers_mut());
    response
}

fn position_of(text: &str) -> Result<i16, ApiError> {
    let ok = !text.is_empty()
        && text.len() <= 2
        && text.bytes().all(|b| b.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'));
    text.parse::<i16>()
        .ok()
        .filter(|value| ok && (0..32).contains(value))
        .ok_or_else(ApiError::not_found)
}

fn paste_of(text: &str) -> Result<PasteId, ApiError> {
    PasteId::parse(text).map_err(|_| ApiError::not_found())
}

fn upload_of(text: &str) -> Result<Uuid, ApiError> {
    Uuid::try_parse(text)
        .ok()
        .filter(|id| id.hyphenated().to_string() == text)
        .ok_or_else(ApiError::not_found)
}

fn variant_of(text: &str) -> Result<Variant, ApiError> {
    Variant::parse(text).ok_or_else(ApiError::not_found)
}

fn upload_body(view: &UploadView) -> Value {
    json!({
        "received": view.received.iter().map(|(start, end)| [start, end]).collect::<Vec<_>>(),
        "total": view.total,
        "state": view.state,
        "failure": view.failure,
    })
}

fn image_response(served: &ServedVariant, cache: &'static str, etag: Option<String>) -> Response {
    let mut response = Response::new(Body::from(served.bytes.to_vec()));
    let headers = response.headers_mut();
    let kind = served
        .content_type
        .map_or("application/octet-stream", |content| content.mime());
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Some(tag) = etag.and_then(|tag| HeaderValue::from_str(&tag).ok()) {
        headers.insert(header::ETAG, tag);
    }
    hardened(response)
}

fn single_range(headers: &HeaderMap, len: usize) -> Result<Option<(usize, usize)>, ApiError> {
    let Some(value) = headers.get(header::RANGE) else {
        return Ok(None);
    };
    let unsatisfiable = || {
        ApiError::coded(
            StatusCode::RANGE_NOT_SATISFIABLE,
            "range_not_satisfiable",
            "The requested range is not available.",
        )
    };
    let text = value.to_str().map_err(|_| unsatisfiable())?;
    let spec = text.strip_prefix("bytes=").ok_or_else(unsatisfiable)?;
    let (start, end) = spec.split_once('-').ok_or_else(unsatisfiable)?;
    let digits = |s: &str| !s.is_empty() && s.len() <= 10 && s.bytes().all(|b| b.is_ascii_digit());
    let range = match (digits(start), digits(end), start.is_empty()) {
        (true, true, _) => (
            start.parse().ok(),
            end.parse::<usize>()
                .ok()
                .map(|e| e.min(len.saturating_sub(1))),
        ),
        (true, false, _) if end.is_empty() => (start.parse().ok(), len.checked_sub(1)),
        (false, true, true) => {
            let suffix: usize = end.parse().map_err(|_| unsatisfiable())?;
            (len.checked_sub(suffix.min(len)), len.checked_sub(1))
        }
        _ => (None, None),
    };
    match range {
        (Some(start), Some(end)) if start <= end && end < len => Ok(Some((start, end))),
        _ => Err(unsatisfiable()),
    }
}

fn ranged(
    headers: &HeaderMap,
    served: &ServedVariant,
    cache: &'static str,
    etag: Option<String>,
) -> Result<Response, ApiError> {
    if let (Some(tag), Some(sent)) = (etag.as_deref(), headers.get(header::IF_NONE_MATCH))
        && sent.to_str().is_ok_and(|value| {
            value
                .split(',')
                .any(|item| item.trim() == tag || item.trim() == "*")
        })
    {
        let mut response = plain(StatusCode::NOT_MODIFIED);
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
        if let Ok(value) = HeaderValue::from_str(tag) {
            response.headers_mut().insert(header::ETAG, value);
        }
        return Ok(response);
    }
    let len = served.bytes.len();
    match single_range(headers, len)? {
        None => Ok(image_response(served, cache, etag)),
        Some((start, end)) => {
            let part = ServedVariant {
                bytes: zeroize::Zeroizing::new(served.bytes[start..=end].to_vec()),
                content_type: served.content_type,
            };
            let mut response = image_response(&part, cache, etag);
            *response.status_mut() = StatusCode::PARTIAL_CONTENT;
            if let Ok(value) = HeaderValue::from_str(&format!("bytes {start}-{end}/{len}")) {
                response.headers_mut().insert(header::CONTENT_RANGE, value);
            }
            Ok(response)
        }
    }
}

async fn allowance(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.finish()?;
    let user = call.ctx.user_id().ok_or_else(ApiError::not_found)?;
    let store = traced(&st);
    let media = store.media();
    let limits = media.limits(user, tier_of(&st, &call.ctx).await).await?;
    let suspended = media.suspended(user).await?;
    let usage = media.usage(user, &limits).await?;
    let (photos_left, slots_left) = if suspended {
        (0, 0)
    } else {
        (usage.photos_left, usage.slots_left)
    };
    Ok(json_response(
        StatusCode::OK,
        &json!({
            "photos_left": photos_left,
            "slots_left": slots_left,
            "per_paste": limits.per_paste,
            "resets_at": timefmt::seconds(usage.resets),
        }),
    ))
}

pub(crate) async fn start_upload(
    State(st): State<AppState>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let user = call.ctx.user_id().ok_or_else(ApiError::not_found)?;
    ensure_not_banned(&st, &call.ctx).await?;
    let mut obj = Obj::parse(&call.body)?;
    let purpose = obj
        .string("purpose")
        .and_then(|text| UploadPurpose::parse(&text));
    let mode = obj.string("mode").and_then(|text| UploadMode::parse(&text));
    let declared = obj
        .integer("declared_bytes")
        .and_then(|value| u64::try_from(value).ok());
    let att_id = if obj.present("att_id") {
        obj.string("att_id").map(|text| parse_att_id(&text))
    } else {
        Some(None)
    };
    let variant = if obj.present("variant") {
        obj.integer("variant")
            .map(|code| i16::try_from(code).ok().and_then(Variant::from_db_code))
    } else {
        Some(None)
    };
    let orientation = if obj.present("orientation") {
        obj.integer("orientation")
            .map(|value| u8::try_from(value).ok())
    } else {
        Some(None)
    };
    let mut problems = obj.finish();
    let (
        Some(purpose),
        Some(mode),
        Some(declared_bytes),
        Some(att_id),
        Some(variant),
        Some(orientation),
    ) = (purpose, mode, declared, att_id, variant, orientation)
    else {
        problems.add("body", "invalid");
        return Err(problems.check().err().unwrap_or_else(ApiError::bad_request));
    };
    problems.check()?;
    let class = match variant {
        Some(other) if other != Variant::Display => Class::Upload,
        _ => Class::PhotoStart,
    };
    limit_actor(&st, &call.ctx, class).await?;
    if mode == UploadMode::Public && !st.media.accepts_public() {
        return Err(unavailable());
    }
    let store = traced(&st);
    let media = store.media();
    let limits = media.limits(user, tier_of(&st, &call.ctx).await).await?;
    let staged = media
        .start_upload(
            &NewUpload {
                user,
                purpose,
                mode,
                declared_bytes,
                att_id,
                variant,
                orientation,
            },
            &limits,
        )
        .await?;
    metrics::counter!("doxland_core_photo_uploads_total", "mode" => mode.as_str(), "outcome" => "started").increment(1);
    Ok(json_response(
        StatusCode::CREATED,
        &json!({
            "id": staged.id.hyphenated().to_string(),
            "token": b64url(staged.token.as_slice()),
            "chunk": staged.chunk,
            "expires_at": timefmt::seconds(staged.expires_at),
        }),
    ))
}

async fn discard_upload(
    State(st): State<AppState>,
    Path(id): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let user = call.ctx.user_id().ok_or_else(ApiError::not_found)?;
    traced(&st)
        .media()
        .discard_upload(upload_of(&id)?, user)
        .await?;
    Ok(no_content())
}

async fn held_variant(
    State(st): State<AppState>,
    Path((id, position, variant)): Path<(String, String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let user = call.ctx.user_id().ok_or_else(ApiError::not_found)?;
    let served = traced(&st)
        .media()
        .held(
            &paste_of(&id)?,
            position_of(&position)?,
            variant_of(&variant)?,
            user,
            call.ctx.is_staff(),
        )
        .await?;
    Ok(image_response(&served, "private, no-store", None))
}

async fn scanner_fetch(
    State(st): State<AppState>,
    Path((id, position)): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let served = traced(&st)
        .media()
        .scanner_display(&paste_of(&id)?, position_of(&position)?)
        .await?;
    if served.bytes.len() > SCANNER_BODY_MAX {
        return Err(ApiError::internal());
    }
    Ok(image_response(&served, "private, no-store", None))
}

fn reference_ok(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

async fn scanner_verdict(
    State(st): State<AppState>,
    Path((id, position)): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let mut obj = Obj::parse(&call.body)?;
    let result = obj.string("result");
    let reference = obj.nullable_string_member("reference", false).flatten();
    let mut problems = obj.finish();
    let clear = match result.as_deref() {
        Some("clear") => Some(true),
        Some("match") => Some(false),
        Some("error") => None,
        _ => {
            problems.add("result", "invalid");
            None
        }
    };
    if reference
        .as_deref()
        .is_some_and(|text| !reference_ok(text) || clear != Some(false))
    {
        problems.add("reference", "invalid");
    }
    problems.check()?;
    let hold = st.media.config().hold_days;
    let outcome = traced(&st)
        .media()
        .verdict(&paste_of(&id)?, position_of(&position)?, clear, hold)
        .await?;
    Ok(json_response(
        StatusCode::OK,
        &json!({ "state": outcome.state.as_str() }),
    ))
}

fn review_body(item: &PhotoReview, meta: &PasteMeta, ctx: &Ctx, ranks: &Ranks) -> Value {
    json!({
        "paste": PasteOut::of(meta, ctx, ranks),
        "att": att_id_hex(&item.att_id),
        "position": item.position,
        "state": item.state.as_str(),
        "hold_reason": item.hold_reason.map(HoldReason::as_str),
        "w": item.width,
        "h": item.height,
        "alt": item.alt,
        "variants": item.variants.iter().map(|variant| variant.name()).collect::<Vec<_>>(),
        "reports": item.reports,
        "created_at": timefmt::seconds(item.created_at),
    })
}

async fn review_bodies(
    st: &AppState,
    ctx: &Ctx,
    items: &[PhotoReview],
) -> Result<Vec<Value>, ApiError> {
    let store = traced(st);
    let mut metas: Vec<PasteMeta> = Vec::new();
    for item in items {
        if !metas.iter().any(|meta| meta.id == item.paste_id) {
            metas.push(store.get_paste(&item.paste_id).await?);
        }
    }
    let ranks = ranks_for(st, metas.iter().filter_map(|meta| meta.owner_id).collect()).await;
    items
        .iter()
        .map(|item| {
            let meta = metas
                .iter()
                .find(|meta| meta.id == item.paste_id)
                .ok_or_else(ApiError::internal)?;
            Ok(review_body(item, meta, ctx, &ranks))
        })
        .collect()
}

fn cursor(text: &str) -> Option<(OffsetDateTime, String, i16)> {
    let mut parts = text.splitn(3, '_');
    let micros: i128 = parts.next()?.parse().ok()?;
    let paste = PasteId::parse(parts.next()?).ok()?;
    let position: i16 = parts.next()?.parse().ok()?;
    let at = OffsetDateTime::from_unix_timestamp_nanos(micros.checked_mul(1_000)?).ok()?;
    Some((at, paste.as_str().to_owned(), position))
}

async fn review_queue(State(st): State<AppState>, mut call: Call) -> Result<Response, ApiError> {
    let after = match call.query.take("after") {
        Some(text) => Some(cursor(&text).ok_or_else(|| ApiError::field("after", "invalid"))?),
        None => None,
    };
    let limit = match call.query.take("limit") {
        Some(text) => text
            .parse::<u32>()
            .ok()
            .filter(|value| (1..=50).contains(value))
            .ok_or_else(|| ApiError::field("limit", "invalid"))?,
        None => 20,
    };
    call.query.finish()?;
    let page = traced(&st).media().review_queue(after, limit).await?;
    let next = page.next.map(|(at, paste, position)| {
        format!("{}_{paste}_{position}", at.unix_timestamp_nanos() / 1_000)
    });
    let items = review_bodies(&st, &call.ctx, &page.items).await?;
    Ok(json_response(
        StatusCode::OK,
        &json!({ "items": items, "next": next }),
    ))
}

async fn review_item(
    State(st): State<AppState>,
    Path((id, position)): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let item = traced(&st)
        .media()
        .review_item(&paste_of(&id)?, position_of(&position)?)
        .await?;
    let mut bodies = review_bodies(&st, &call.ctx, std::slice::from_ref(&item)).await?;
    let body = bodies.pop().ok_or_else(ApiError::internal)?;
    Ok(json_response(StatusCode::OK, &body))
}

async fn decide(
    st: &AppState,
    path: (String, String),
    call: Call,
    approve: bool,
) -> Result<Response, ApiError> {
    let Call { ctx, query, body } = call;
    query.finish()?;
    let (id, position) = path;
    let reason = crate::service::moderation::reason_body(&body)?;
    let staff = actor(&ctx)?;
    let state = traced(st)
        .media()
        .decide(
            &paste_of(&id)?,
            position_of(&position)?,
            approve,
            &reason,
            &staff,
        )
        .await?;
    Ok(json_response(
        StatusCode::OK,
        &json!({ "state": state.as_str() }),
    ))
}

async fn approve(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    decide(&st, path, call, true).await
}

async fn remove(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    decide(&st, path, call, false).await
}

async fn block(
    State(st): State<AppState>,
    Path((id, position)): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let reason = crate::service::moderation::reason_body(&call.body)?;
    let staff = actor(&call.ctx)?;
    let source = BlockSource::Photo {
        paste: paste_of(&id)?,
        position: position_of(&position)?,
    };
    let entry = traced(&st)
        .media()
        .block(&source, st.media.config().phash_distance, &reason, &staff)
        .await?;
    Ok(json_response(
        StatusCode::OK,
        &json!({
            "exact": entry.exact.hyphenated().to_string(),
            "perceptual": entry.perceptual.hyphenated().to_string(),
            "blocked_photos": entry.blocked_photos,
        }),
    ))
}

async fn lift(
    State(st): State<AppState>,
    Path(user): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let staff = actor(&call.ctx)?;
    let user = UserId(upload_of(&user)?);
    let lifted = traced(&st).media().lift_suspension(user, &staff).await?;
    Ok(json_response(StatusCode::OK, &json!({ "lifted": lifted })))
}

fn upload_token(headers: &HeaderMap) -> Option<[u8; 32]> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    let text = value.to_str().ok()?.strip_prefix("Bearer ")?;
    let raw = b64url_decode_exact::<32>(text)?;
    (b64url(&raw) == text).then_some(raw)
}

fn content_range(headers: &HeaderMap) -> Option<(u64, u64, u64)> {
    let value = headers.get(header::CONTENT_RANGE)?.to_str().ok()?;
    let (span, total) = value.strip_prefix("bytes ")?.split_once('/')?;
    let (start, end) = span.split_once('-')?;
    let number = |text: &str| -> Option<u64> {
        (!text.is_empty()
            && text.len() <= 9
            && text.bytes().all(|b| b.is_ascii_digit())
            && (text == "0" || !text.starts_with('0')))
        .then(|| text.parse().ok())
        .flatten()
    };
    let (start, end, total) = (number(start)?, number(end)?, number(total)?);
    (start <= end && end < total).then_some((start, end, total))
}

async fn upload_status(
    State(st): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let outcome = async {
        let token = upload_token(&headers).ok_or_else(ApiError::not_found)?;
        traced(&st)
            .media()
            .upload_status(upload_of(&id)?, &token)
            .await
            .map_err(ApiError::from)
    }
    .await;
    match outcome {
        Ok(view) => hardened(json_response(StatusCode::OK, &upload_body(&view))),
        Err(error) => hardened(error.into_response()),
    }
}

async fn upload_chunk(
    State(st): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let outcome = async {
        let token = upload_token(&headers).ok_or_else(ApiError::not_found)?;
        let id = upload_of(&id)?;
        let (start, end, total) = content_range(&headers).ok_or_else(ApiError::bad_request)?;
        if u64::try_from(body.len()).ok() != Some(end - start + 1) {
            return Err(ApiError::bad_request());
        }
        traced(&st)
            .media()
            .append_chunk(id, &token, start, total, &body)
            .await
            .map_err(ApiError::from)
    }
    .await;
    match outcome {
        Ok(view) => hardened(json_response(StatusCode::OK, &upload_body(&view))),
        Err(error) => hardened(error.into_response()),
    }
}

async fn serve_public(
    State(st): State<AppState>,
    Path((serve, variant)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let outcome = async {
        let tag = b64url_decode_exact::<16>(&serve).ok_or_else(ApiError::not_found)?;
        let variant = variant_of(&variant)?;
        let (variant, served) = traced(&st).media().serve_public(&tag, variant).await?;
        ranged(
            &headers,
            &served,
            IMMUTABLE,
            Some(format!("\"{}.{}\"", b64url(&tag), variant.name())),
        )
    }
    .await;
    outcome.unwrap_or_else(|error| hardened(error.into_response()))
}

async fn serve_capability(
    State(st): State<AppState>,
    Path(cap): Path<String>,
    headers: HeaderMap,
) -> Response {
    let outcome = async {
        let store = traced(&st);
        let media = store.media();
        let at = u64::try_from(now().unix_timestamp()).unwrap_or(0);
        let ids = media.ids().await?;
        let capability = ids
            .iter()
            .find_map(|ids| capabilities::verify(ids, &cap, at).ok())
            .ok_or_else(ApiError::not_found)?;
        let variant =
            Variant::from_wire_code(capability.variant).ok_or_else(ApiError::not_found)?;
        let served = match capability.kind {
            Kind::PastePhoto => {
                let paste = capability.paste_id().ok_or_else(ApiError::not_found)?;
                media
                    .serve_protected(&paste_of(paste)?, &capability.item, variant)
                    .await?
            }
            Kind::MessagePhoto | Kind::StaffMessagePhoto => {
                media
                    .serve_message(
                        Uuid::from_bytes(capability.object),
                        &capability.item,
                        variant,
                    )
                    .await?
            }
            Kind::GroupPhoto | Kind::StaffGroupPhoto | Kind::GroupAvatar => {
                media
                    .serve_group(
                        Uuid::from_bytes(capability.object),
                        &capability.item,
                        variant,
                        capability.kind == Kind::GroupAvatar,
                    )
                    .await?
            }
        };
        ranged(
            &headers,
            &served,
            "private, max-age=600",
            Some(format!(
                "\"{}.{}\"",
                b64url(&capability.item),
                variant.name()
            )),
        )
    }
    .await;
    outcome.unwrap_or_else(|error| hardened(error.into_response()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(name: header::HeaderName, value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(name, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn upload_ranges_are_parsed_strictly() {
        let range = |value: &str| content_range(&with(header::CONTENT_RANGE, value));
        assert_eq!(
            range("bytes 0-1048575/2000000"),
            Some((0, 1_048_575, 2_000_000))
        );
        assert_eq!(
            range("bytes 1048576-1999999/2000000"),
            Some((1_048_576, 1_999_999, 2_000_000))
        );
        for bad in [
            "bytes 5-4/10",
            "bytes 0-10/10",
            "bytes 01-4/10",
            "bytes -4/10",
            "bytes 0-4/*",
            "items 0-4/10",
            "bytes 0-4/1000000000",
        ] {
            assert_eq!(range(bad), None, "{bad}");
        }
        assert_eq!(content_range(&HeaderMap::new()), None);
    }

    #[test]
    fn read_ranges_follow_the_single_range_rules() {
        let read = |value: &str| single_range(&with(header::RANGE, value), 100);
        assert_eq!(read("bytes=0-9").unwrap(), Some((0, 9)));
        assert_eq!(read("bytes=90-").unwrap(), Some((90, 99)));
        assert_eq!(read("bytes=-10").unwrap(), Some((90, 99)));
        assert_eq!(read("bytes=50-500").unwrap(), Some((50, 99)));
        for bad in [
            "bytes=100-",
            "bytes=9-0",
            "bytes=0-1,5-6",
            "chars=0-1",
            "bytes=-",
            "bytes=a-b",
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
        assert_eq!(single_range(&HeaderMap::new(), 100).unwrap(), None);
    }

    #[test]
    fn upload_tokens_come_from_one_canonical_bearer_header() {
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let token = [7u8; 32];
        let text = format!("Bearer {}", b64url(&token));
        assert_eq!(
            upload_token(&with(header::AUTHORIZATION, &text)),
            Some(token)
        );
        let mut twice = with(header::AUTHORIZATION, &text);
        twice.append(header::AUTHORIZATION, HeaderValue::from_str(&text).unwrap());
        assert_eq!(upload_token(&twice), None);
        let encoded = b64url(&token);
        let (head, last) = encoded.split_at(encoded.len() - 1);
        let index = ALPHABET
            .iter()
            .position(|c| last.as_bytes() == [*c])
            .unwrap_or(0);
        let loose = format!("Bearer {head}{}", char::from(ALPHABET[index | 1]));
        assert_eq!(upload_token(&with(header::AUTHORIZATION, &loose)), None);
        for bad in [
            format!("bearer {}", b64url(&token)),
            format!("Bearer {}", b64url(&[7u8; 31])),
            "Bearer ".to_owned(),
        ] {
            assert_eq!(
                upload_token(&with(header::AUTHORIZATION, &bad)),
                None,
                "{bad}"
            );
        }
        assert_eq!(upload_token(&HeaderMap::new()), None);
    }

    #[test]
    fn path_parts_are_canonical() {
        assert_eq!(position_of("0").unwrap(), 0);
        assert_eq!(position_of("31").unwrap(), 31);
        for bad in ["32", "01", "-1", "", "1x", "999"] {
            assert!(position_of(bad).is_err(), "{bad}");
        }
        assert!(upload_of("0190d4a4-7f00-7000-8000-000000000001").is_ok());
        assert!(upload_of("0190D4A4-7F00-7000-8000-000000000001").is_err());
        assert!(upload_of("0190d4a47f0070008000000000000001").is_err());
        let at = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
        let text = format!("{}_AbCdEfGh1234_7", at.unix_timestamp_nanos() / 1_000);
        assert_eq!(cursor(&text), Some((at, "AbCdEfGh1234".to_owned(), 7)));
        assert_eq!(cursor("x_AbCdEfGh1234_7"), None);
        assert_eq!(
            cursor(&format!(
                "{}.AbCdEfGh1234.7",
                at.unix_timestamp_nanos() / 1_000
            )),
            None
        );
        assert!(reference_ok("hash:abc-1.2_x") && !reference_ok("") && !reference_ok("a b"));
    }

    #[test]
    fn public_variants_bound_shared_caches_and_ciphertext_is_never_an_image() {
        let public = ServedVariant {
            bytes: zeroize::Zeroizing::new(vec![0xff, 0xd8, 0xff, 0xe0]),
            content_type: Some(doxland_media::ContentType::Jpeg),
        };
        let response = image_response(&public, IMMUTABLE, Some("\"t.full\"".to_owned()));
        let headers = response.headers();
        assert_eq!(
            headers[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable, s-maxage=300"
        );
        assert_eq!(headers[header::CONTENT_TYPE], "image/jpeg");
        assert!(headers.get(header::SET_COOKIE).is_none());
        let sealed = ServedVariant {
            bytes: zeroize::Zeroizing::new(vec![0x44, 0x58, 0x50, 0x31]),
            content_type: None,
        };
        let response = image_response(&sealed, "private, no-store", None);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/octet-stream"
        );
        assert_eq!(
            response.headers()[header::CONTENT_SECURITY_POLICY],
            CONTENT_POLICY
        );
    }

    #[test]
    fn every_media_answer_is_hardened() {
        let response = plain(StatusCode::NOT_FOUND);
        let headers = response.headers();
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(headers[header::CONTENT_SECURITY_POLICY], CONTENT_POLICY);
        assert_eq!(headers["cross-origin-resource-policy"], "same-origin");
        assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
    }
}

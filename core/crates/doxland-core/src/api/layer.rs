use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use axum::body::Body;
use axum::extract::{ConnectInfo, MatchedPath, RawPathParams, Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use http::request::Parts;
use http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use http_body_util::{BodyExt, Limited};

use super::catalogue::{OPS, param_kind};
use super::cursor::{self, Binding};
use super::idem::{self, Begun};
use super::op::{ANON, KEY, Op, Paging, Precondition, SESSION, Verb};
use super::{Mount, V1};
use crate::error::{ApiError, json_headers};
use crate::http::conditional::{api_tag, none_match, parse_if_none_match, quoted};
use crate::http::public::{bearer, client_ip};
use crate::http::{check_body_type, read_body, refuse_degraded_write, upload_permit, with_log};
use crate::ip;
use crate::principal::{AuthMethod, Ctx, Principal, RateSlot, Surface};
use crate::ratelimit::{self, Class};
use crate::service::{Call, QueryParams, account, limiter, subject};
use crate::signature::{self, MAX_QUERY_BYTES};
use crate::state::AppState;

pub const ANSWER_MAX: usize = 16 * 1024 * 1024;
pub const IDEMPOTENCY_REPLAYED: HeaderName = HeaderName::from_static("idempotency-replayed");
pub const VARY: &str = "accept-encoding, authorization, cookie";

#[derive(Debug, Clone, Copy)]
pub struct OpRef(pub &'static Op);

#[derive(Debug, Clone)]
pub struct Params(pub Arc<Vec<(String, String)>>);

static INDEX: LazyLock<HashMap<&'static str, Vec<&'static Op>>> = LazyLock::new(|| {
    let mut index: HashMap<&'static str, Vec<&'static Op>> = HashMap::new();
    for op in OPS {
        index.entry(op.path).or_default().push(op);
    }
    index
});

pub fn find(verb: Verb, template: &str) -> Option<&'static Op> {
    let ops = INDEX.get(template)?;
    ops.iter()
        .find(|op| op.verb == verb)
        .or_else(|| {
            (verb == Verb::Head)
                .then(|| ops.iter().find(|op| op.verb == Verb::Get))
                .flatten()
        })
        .copied()
}

pub fn by_id(id: &str) -> Option<&'static Op> {
    OPS.iter().find(|op| op.id == id)
}

fn principal_label(ctx: Option<&Ctx>) -> &'static str {
    ctx.map_or("unknown", |ctx| ctx.auth_method().as_str())
}

pub async fn serve(
    State(v1): State<V1>,
    matched: Option<MatchedPath>,
    request: Request,
    next: Next,
) -> Response {
    let started = Instant::now();
    let verb = Verb::of(request.method());
    let Some(op) = matched
        .as_ref()
        .zip(verb)
        .and_then(|(path, verb)| find(verb, path.as_str()))
    else {
        tracing::error!(kind = "api_route", "a v1 route has no operation");
        return ApiError::internal().into_response();
    };
    let rate = RateSlot::default();
    let mut ctx = None;
    let mut response = match run(&v1, op, request, next, &rate, &mut ctx).await {
        Ok(response) => response,
        Err(error) => error.into_response(),
    };
    if let Some(state) = rate.take() {
        state.apply(response.headers_mut());
    }
    finish_headers(response.headers_mut(), op);
    let status_class = match response.status().as_u16() {
        200..=299 => "2xx",
        300..=399 => "3xx",
        400..=499 => "4xx",
        _ => "5xx",
    };
    metrics::counter!(
        "doxland_api_requests_total",
        "owner" => "core",
        "operation" => op.id,
        "principal" => principal_label(ctx.as_ref()),
        "status_class" => status_class
    )
    .increment(1);
    metrics::histogram!("doxland_api_request_seconds", "owner" => "core", "operation" => op.id)
        .record(started.elapsed().as_secs_f64());
    if op.sunset.is_some() {
        metrics::counter!("doxland_api_deprecated_total", "operation" => op.id).increment(1);
    }
    response
}

fn finish_headers(headers: &mut HeaderMap, op: &Op) {
    let json_or_empty = headers
        .get(header::CONTENT_TYPE)
        .is_none_or(|value| value.as_bytes() == b"application/json");
    if op.path.starts_with(super::op::PREFIX) && json_or_empty {
        headers.insert(header::VARY, HeaderValue::from_static(VARY));
    }
    if let Some(sunset) = op.sunset {
        if let Ok(value) = HeaderValue::from_str(&format!("@{}", sunset.deprecated_unix)) {
            headers.insert(HeaderName::from_static("deprecation"), value);
        }
        headers.insert(
            HeaderName::from_static("sunset"),
            HeaderValue::from_static(sunset.sunset),
        );
        headers.insert(
            header::LINK,
            HeaderValue::from_static("</docs/api/changes>; rel=\"deprecation\""),
        );
    }
}

async fn path_params(op: &Op, parts: &mut Parts) -> Result<Vec<(String, String)>, ApiError> {
    use axum::extract::FromRequestParts;
    let raw = RawPathParams::from_request_parts(parts, &())
        .await
        .map_err(|_| ApiError::not_found())?;
    let mut out = Vec::new();
    for (name, value) in &raw {
        if !op.path.contains(&format!("{{{name}}}")) {
            continue;
        }
        let kind = param_kind(name).ok_or_else(ApiError::internal)?;
        if !kind.accepts(value) {
            return Err(ApiError::not_found());
        }
        out.push((name.to_owned(), value.to_owned()));
    }
    Ok(out)
}

fn admit(op: &Op, ctx: &Ctx) -> Result<(), ApiError> {
    match ctx.auth_method() {
        AuthMethod::Anonymous if op.allows(ANON) => {}
        AuthMethod::Anonymous => return Err(ApiError::unauthorized()),
        AuthMethod::ApiKey if op.allows(KEY) => {}
        AuthMethod::ApiKey if op.allows(SESSION) => return Err(ApiError::session_required()),
        AuthMethod::Session if op.allows(SESSION) => {}
        AuthMethod::ApiKey | AuthMethod::Session | AuthMethod::Service => {
            return Err(ApiError::forbidden());
        }
    }
    match op.role {
        Some(doxland_store::Role::Admin) if !ctx.is_admin() => Err(ApiError::forbidden()),
        Some(doxland_store::Role::Moderator) if !ctx.is_staff() => Err(ApiError::forbidden()),
        _ => Ok(()),
    }
}

pub async fn limit(st: &AppState, ctx: &Ctx, class: Class) -> Result<(), ApiError> {
    if ctx.is_anonymous() && ctx.ip.is_none() {
        return Err(ApiError::sealed());
    }
    let subject = subject(ctx)?;
    let limiter = limiter(st, ctx, class, &subject).await;
    match ratelimit::check_api(limiter, class, &subject).await {
        Ok(state) => {
            ctx.rate.record(state);
            Ok(())
        }
        Err((error, state)) => {
            ctx.rate.record(state);
            Err(error)
        }
    }
}

fn body_cap(op: &Op) -> usize {
    match op.body {
        super::op::Body::None => super::op::JSON_BODY_MAX,
        other => other.cap(),
    }
}

struct Prepared {
    ctx: Ctx,
    query: BTreeMap<String, String>,
    body: Bytes,
    permit: Option<tokio::sync::OwnedSemaphorePermit>,
}

async fn prepare_public(
    st: &AppState,
    op: &Op,
    parts: &Parts,
    body: Body,
    rate: &RateSlot,
) -> Result<Prepared, ApiError> {
    let peer = parts
        .extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip())
        .ok_or_else(ApiError::internal)?;
    let client = client_ip(&st.trusted_proxies, peer, &parts.headers)?;
    let onion = ip::is_circuit(client);
    let (ip_tag, origin) = match ip::identify(st.store.keys(), client).await {
        Ok((tag, origin)) => (Some(tag), Some(origin)),
        Err(_) if !st.store.keys().serving() => (None, None),
        Err(_) => return Err(ApiError::sealed()),
    };
    let anonymous = Ctx {
        principal: Principal::Anon,
        ip: ip_tag,
        origin: origin.clone(),
        onion,
        surface: Surface::Public,
        rate: rate.clone(),
        page: None,
    };
    let principal = match if op.event_stream {
        Ok(None)
    } else {
        bearer(&parts.headers)
    } {
        Ok(None) => Principal::Anon,
        Ok(Some(key)) => match account::authenticate(st, &key).await {
            Ok(principal) => principal,
            Err(error) => return Err(refuse_anonymously(st, op, &anonymous, error).await),
        },
        Err(error) => return Err(refuse_anonymously(st, op, &anonymous, error).await),
    };
    let raw_query = parts.uri.query();
    if raw_query.is_some_and(|q| q.len() > MAX_QUERY_BYTES) {
        return Err(ApiError::bad_request());
    }
    let (_, query) = signature::parse_query(raw_query).map_err(|_| ApiError::bad_request())?;
    let permit = if op.body == super::op::Body::Paste {
        Some(upload_permit("public", &st.public_uploads).await?)
    } else {
        None
    };
    let bytes = read_body(&parts.headers, body, body_cap(op)).await?;
    Ok(Prepared {
        ctx: Ctx {
            principal,
            ip: ip_tag,
            origin,
            onion,
            surface: Surface::Public,
            rate: rate.clone(),
            page: None,
        },
        query,
        body: bytes,
        permit,
    })
}

async fn refuse_anonymously(st: &AppState, op: &Op, anonymous: &Ctx, error: ApiError) -> ApiError {
    match limit(st, anonymous, op.rate).await {
        Ok(()) => error,
        Err(limited) => limited,
    }
}

async fn prepare_session(
    st: &AppState,
    op: &Op,
    parts: &Parts,
    body: Body,
    rate: &RateSlot,
) -> Result<Prepared, ApiError> {
    if parts.headers.contains_key(header::AUTHORIZATION) {
        return Err(ApiError::credentials_conflict());
    }
    let permit = if op.body == super::op::Body::Paste {
        Some(upload_permit("internal", &st.internal_uploads).await?)
    } else {
        None
    };
    let bytes = read_body(&parts.headers, body, body_cap(op)).await?;
    let signed = parts
        .extensions
        .get::<super::SignedPath>()
        .ok_or_else(ApiError::internal)?;
    let mut signed_parts = Request::new(());
    *signed_parts.method_mut() = parts.method.clone();
    *signed_parts.uri_mut() = signed.0.clone();
    *signed_parts.headers_mut() = parts.headers.clone();
    let (signed_parts, ()) = signed_parts.into_parts();
    let verified = super::session::verify(st, &signed_parts, &bytes).await?;
    let mut ctx = verified.ctx;
    ctx.rate = rate.clone();
    Ok(Prepared {
        ctx,
        query: verified.query,
        body: bytes,
        permit,
    })
}

fn cursor_scope(op: &Op, path: &str) -> String {
    format!("{} {path}", op.id)
}

fn unwrap_after(
    v1: &V1,
    op: &Op,
    ctx: &Ctx,
    path: &str,
    query: &mut BTreeMap<String, String>,
) -> Result<String, ApiError> {
    let filters = cursor::filters(query);
    if op.paging == Paging::Sequence {
        if query.contains_key("after") {
            return Err(ApiError::bad_request());
        }
        if let Some(since) = query.remove("since") {
            query.insert("after".to_owned(), since);
        }
        return Ok(filters);
    }
    if op.paging != Paging::Cursor {
        return Ok(filters);
    }
    let Some(outer) = query
        .get("after")
        .filter(|value| !value.is_empty())
        .cloned()
    else {
        return Ok(filters);
    };
    let viewer = cursor::viewer(ctx);
    let scope = cursor_scope(op, path);
    let inner = cursor::open(
        &v1.app.secrets.cursor_key,
        &Binding {
            operation: &scope,
            filters: &filters,
            viewer: &viewer,
        },
        &outer,
        crate::service::now().unix_timestamp(),
    )
    .map_err(|_| ApiError::invalid_cursor())?;
    query.insert("after".to_owned(), inner);
    Ok(filters)
}

fn if_match(headers: &HeaderMap) -> Result<Option<String>, ApiError> {
    let mut values = headers.get_all(header::IF_MATCH).iter();
    let Some(first) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(ApiError::bad_request());
    }
    let text = first.to_str().map_err(|_| ApiError::bad_request())?.trim();
    if text.is_empty() || text.len() > 200 {
        return Err(ApiError::bad_request());
    }
    Ok(Some(text.to_owned()))
}

fn matches_any(list: &str, tag: &str) -> bool {
    list.split(',').map(str::trim).any(|candidate| {
        candidate == "*"
            || candidate
                .strip_prefix("W/")
                .unwrap_or(candidate)
                .trim_matches('"')
                == tag
    })
}

async fn precondition(
    v1: &V1,
    op: &Op,
    parts: &Parts,
    ctx: &Ctx,
    params: &[(String, String)],
) -> Result<(), ApiError> {
    let (read, required) = match op.precondition {
        Precondition::None => return Ok(()),
        Precondition::Optional(read) => (read, false),
        Precondition::Required(read) => (read, true),
    };
    let Some(expected) = if_match(&parts.headers)? else {
        return if required {
            Err(ApiError::precondition_required())
        } else {
            Ok(())
        };
    };
    let read_op = by_id(read).ok_or_else(ApiError::internal)?;
    let current = super::wrap::current(v1, read_op, ctx, params).await?;
    if matches_any(&expected, &current) {
        return Ok(());
    }
    metrics::counter!("doxland_core_conditional_total", "route" => "api", "result" => "412")
        .increment(1);
    Err(ApiError::precondition_failed())
}

fn replay(status: StatusCode, body: Bytes) -> Response {
    let empty = body.is_empty();
    let mut response = Response::new(if empty {
        crate::error::bodiless()
    } else {
        Body::from(body)
    });
    *response.status_mut() = status;
    json_headers(response.headers_mut());
    if empty {
        response.headers_mut().remove(header::CONTENT_TYPE);
    }
    response
        .headers_mut()
        .insert(IDEMPOTENCY_REPLAYED, HeaderValue::from_static("true"));
    response
}

async fn collect(response: Response) -> Result<(http::response::Parts, Bytes), ApiError> {
    let (parts, body) = response.into_parts();
    let bytes = Limited::new(body, ANSWER_MAX)
        .collect()
        .await
        .map_err(|_| ApiError::internal())?
        .to_bytes();
    Ok((parts, bytes))
}

fn is_json(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .is_some_and(|value| value.as_bytes() == b"application/json")
}

fn rewrite_next(
    v1: &V1,
    op: &Op,
    ctx: &Ctx,
    path: &str,
    filters: &str,
    body: &Bytes,
) -> Result<Option<(Bytes, String)>, ApiError> {
    let mut value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| ApiError::internal())?;
    let Some(inner) = value.get("next").and_then(serde_json::Value::as_str) else {
        return Ok(None);
    };
    let viewer = cursor::viewer(ctx);
    let scope = cursor_scope(op, path);
    let outer = cursor::seal(
        &v1.app.secrets.cursor_key,
        &Binding {
            operation: &scope,
            filters,
            viewer: &viewer,
        },
        inner,
        crate::service::now().unix_timestamp(),
    )
    .ok_or_else(ApiError::internal)?;
    if let Some(slot) = value.get_mut("next") {
        *slot = serde_json::Value::String(outer.clone());
    }
    let bytes = serde_json::to_vec(&value).map_err(|_| ApiError::internal())?;
    Ok(Some((Bytes::from(bytes), outer)))
}

fn next_link(
    path: &str,
    filters: &str,
    query: &BTreeMap<String, String>,
    outer: &str,
) -> Option<HeaderValue> {
    let mut pairs = Vec::new();
    if !filters.is_empty() {
        pairs.push(filters.to_owned());
    }
    pairs.push(format!("after={}", signature::percent_encode(outer)));
    if let Some(limit) = query.get("limit") {
        pairs.push(format!("limit={}", signature::percent_encode(limit)));
    }
    HeaderValue::from_str(&format!("<{path}?{}>; rel=\"next\"", pairs.join("&"))).ok()
}

fn not_modified(
    parts: &http::response::Parts,
    validator: &str,
    cache: &'static str,
) -> Result<Response, ApiError> {
    let mut response = Response::new(crate::error::bodiless());
    *response.status_mut() = StatusCode::NOT_MODIFIED;
    let headers = response.headers_mut();
    json_headers(headers);
    headers.remove(header::CONTENT_TYPE);
    headers.insert(
        header::ETAG,
        HeaderValue::from_str(validator).map_err(|_| ApiError::internal())?,
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    if let Some(value) = parts.headers.get(header::LINK) {
        headers.insert(header::LINK, value.clone());
    }
    Ok(response)
}

fn cache_control(op: &Op, ctx: &Ctx) -> &'static str {
    if op.secret_answer() {
        "no-store, no-transform, private"
    } else if ctx.is_anonymous() {
        "no-cache"
    } else {
        "private, no-cache"
    }
}

async fn run(
    v1: &V1,
    op: &'static Op,
    request: Request,
    next: Next,
    rate: &RateSlot,
    seen: &mut Option<Ctx>,
) -> Result<Response, ApiError> {
    let st = &v1.app;
    if let Some(refused) = refuse_degraded_write(st.valkey.is_up(), request.method()) {
        return Err(refused);
    }
    let (mut parts, body) = request.into_parts();
    let prepared = match v1.mount {
        Mount::Public => prepare_public(st, op, &parts, body, rate).await?,
        Mount::Session => prepare_session(st, op, &parts, body, rate).await?,
    };
    let Prepared {
        ctx,
        mut query,
        body: bytes,
        permit,
    } = prepared;
    *seen = Some(ctx.clone());
    if !op.handler_rate {
        limit(st, &ctx, op.rate).await?;
    }
    let params = path_params(op, &mut parts).await?;
    if op.body == super::op::Body::None && !bytes.is_empty() {
        return Err(ApiError::bad_request());
    }
    check_body_type(&parts.method, &parts.headers, &bytes)?;
    admit(op, &ctx)?;
    let filters = unwrap_after(v1, op, &ctx, parts.uri.path(), &mut query)?;
    let first_page = !query.contains_key("after");
    let shown_query = query.clone();
    precondition(v1, op, &parts, &ctx, &params).await?;
    let claim = if op.idempotent && !op.handler_idempotency {
        match idem::begin(st, &ctx, op.id, &parts.headers, &bytes, &params).await? {
            Some(Begun::Replay { status, body }) => {
                return Ok(with_log(replay(status, body), &ctx));
            }
            Some(Begun::Fresh(claim)) => Some(claim),
            None => None,
        }
    } else {
        None
    };
    let request_headers = parts.headers.clone();
    let path = parts.uri.path().to_owned();
    parts.extensions.insert(OpRef(op));
    parts.extensions.insert(Params(Arc::new(params)));
    parts.extensions.insert(Call {
        ctx: ctx.clone(),
        query: QueryParams::new(query),
        body: bytes,
    });
    let response = next.run(Request::from_parts(parts, Body::empty())).await;
    drop(permit);
    if op.handler_rate && ctx.rate.peek().is_none() && limit(st, &ctx, op.rate).await.is_err() {
        metrics::counter!("doxland_api_late_refusals_total", "operation" => op.id).increment(1);
    }
    let answered = Answered {
        op,
        ctx: &ctx,
        claim: claim.as_ref(),
        path: &path,
        filters: &filters,
        query: &shown_query,
        request_headers: &request_headers,
        first_page,
    };
    finish(v1, &answered, response).await
}

struct Answered<'a> {
    op: &'static Op,
    ctx: &'a Ctx,
    claim: Option<&'a idem::Claim>,
    path: &'a str,
    filters: &'a str,
    query: &'a BTreeMap<String, String>,
    request_headers: &'a HeaderMap,
    first_page: bool,
}

async fn finish(
    v1: &V1,
    answered: &Answered<'_>,
    response: Response,
) -> Result<Response, ApiError> {
    let st = &v1.app;
    let Answered {
        op,
        ctx,
        claim,
        path,
        filters,
        query,
        request_headers,
        first_page,
    } = *answered;
    let status = response.status();
    let tagging = op.etag
        && !op.handler_etag
        && op.verb == Verb::Get
        && status == StatusCode::OK
        && first_page
        && !op.secret_answer()
        && is_json(response.headers())
        && !response.headers().contains_key(header::ETAG);
    let paging = op.paging == Paging::Cursor && status.is_success() && is_json(response.headers());
    if claim.is_none() && !tagging && !paging {
        return Ok(with_log(secret_headers(op, response), ctx));
    }
    let (mut answer, mut bytes) = match collect(response).await {
        Ok(collected) => collected,
        Err(error) => {
            if let Some(claim) = claim {
                idem::abandon(st, claim).await;
            }
            return Err(error);
        }
    };
    answer.headers.remove(header::CONTENT_LENGTH);
    let tag = tagging.then(|| api_tag(&bytes));
    if paging && let Some((rewritten, outer)) = rewrite_next(v1, op, ctx, path, filters, &bytes)? {
        bytes = rewritten;
        if let Some(link) = next_link(path, filters, query, &outer) {
            answer.headers.insert(header::LINK, link);
        }
    }
    if let Some(claim) = claim {
        idem::finish(st, claim, answer.status, &bytes, op.secret).await;
    }
    if let Some(tag) = tag {
        let validator = if op.paging == Paging::Cursor {
            format!("W/{}", quoted(&tag))
        } else {
            quoted(&tag)
        };
        let cache = cache_control(op, ctx);
        if none_match(parse_if_none_match(request_headers).as_ref(), &tag) {
            metrics::counter!("doxland_core_conditional_total", "route" => "api", "result" => "304")
                .increment(1);
            return Ok(with_log(not_modified(&answer, &validator, cache)?, ctx));
        }
        answer.headers.insert(
            header::ETAG,
            HeaderValue::from_str(&validator).map_err(|_| ApiError::internal())?,
        );
        answer
            .headers
            .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    }
    let response = Response::from_parts(answer, Body::from(bytes));
    Ok(with_log(secret_headers(op, response), ctx))
}

pub const NO_COMPRESS: HeaderName = HeaderName::from_static("x-doxland-compress");

fn secret_headers(op: &Op, mut response: Response) -> Response {
    if op.secret_answer() {
        let headers = response.headers_mut();
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store, no-transform, private"),
        );
        headers.insert(NO_COMPRESS, HeaderValue::from_static("no"));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::principal::{KeyPrincipal, UserPrincipal};
    use doxland_store::{Owner, Role, UserId, Username};
    use uuid::Uuid;

    fn ctx(principal: Principal) -> Ctx {
        Ctx {
            principal,
            ip: None,
            origin: None,
            onion: false,
            surface: Surface::Public,
            rate: RateSlot::default(),
            page: None,
        }
    }

    fn user(role: Role) -> Principal {
        Principal::User(UserPrincipal {
            id: UserId(Uuid::nil()),
            name: Username::parse("ayla_dev").unwrap(),
            role,
        })
    }

    fn key() -> Principal {
        Principal::Key(KeyPrincipal {
            key_id: Uuid::nil(),
            owner: Owner {
                id: UserId(Uuid::nil()),
                name: Username::parse("ayla_dev").unwrap(),
            },
        })
    }

    #[test]
    fn principals_are_admitted_by_the_operation_and_its_role() {
        let open = by_id("listPastes").unwrap();
        let account = by_id("getMe").unwrap();
        let session = by_id("addComment").unwrap();
        let staff = by_id("staffListCrews").unwrap();
        let admin = by_id("staffCloseGroup").unwrap();
        assert!(admit(open, &ctx(Principal::Anon)).is_ok());
        assert_eq!(
            admit(account, &ctx(Principal::Anon)).unwrap_err().code(),
            "unauthorized"
        );
        assert!(admit(account, &ctx(key())).is_ok());
        assert_eq!(
            admit(session, &ctx(key())).unwrap_err().code(),
            "session_required"
        );
        assert!(admit(session, &ctx(user(Role::User))).is_ok());
        assert_eq!(
            admit(staff, &ctx(user(Role::User))).unwrap_err().code(),
            "forbidden"
        );
        assert!(admit(staff, &ctx(user(Role::Moderator))).is_ok());
        assert_eq!(
            admit(admin, &ctx(user(Role::Moderator)))
                .unwrap_err()
                .code(),
            "forbidden"
        );
        assert!(admit(admin, &ctx(user(Role::Admin))).is_ok());
        assert_eq!(
            admit(staff, &ctx(key())).unwrap_err().code(),
            "session_required"
        );
        assert_eq!(
            admit(open, &ctx(Principal::Scanner)).unwrap_err().code(),
            "forbidden"
        );
    }

    #[test]
    fn head_requests_fall_back_to_the_read_operation() {
        assert_eq!(
            find(Verb::Head, "/api/v1/pastes/{id}").unwrap().id,
            "headPaste"
        );
        assert_eq!(
            find(Verb::Head, "/api/v1/pastes/{id}/comments").unwrap().id,
            "listComments"
        );
        assert!(find(Verb::Patch, "/api/v1/pastes/{id}/comments").is_none());
        assert!(find(Verb::Get, "/api/v1/unknown").is_none());
    }

    #[test]
    fn if_match_lists_are_compared_by_their_opaque_tag() {
        assert!(matches_any("\"abc\"", "abc"));
        assert!(matches_any("W/\"abc\"", "abc"));
        assert!(matches_any("\"x\", \"abc\"", "abc"));
        assert!(matches_any("*", "abc"));
        assert!(!matches_any("\"abd\"", "abc"));
        let mut headers = HeaderMap::new();
        assert_eq!(if_match(&headers).unwrap(), None);
        headers.insert(header::IF_MATCH, HeaderValue::from_static("\"abc\""));
        assert_eq!(if_match(&headers).unwrap().as_deref(), Some("\"abc\""));
        headers.append(header::IF_MATCH, HeaderValue::from_static("\"abd\""));
        assert!(if_match(&headers).is_err());
    }

    #[test]
    fn next_links_repeat_the_filters_cursor_and_limit() {
        let mut query = BTreeMap::new();
        query.insert("limit".to_owned(), "5".to_owned());
        let link = next_link(
            "/api/v1/pastes/Ab3dE5gH9jK1/comments",
            "kind=x",
            &query,
            "Q1-_",
        )
        .unwrap();
        assert_eq!(
            link.to_str().unwrap(),
            "</api/v1/pastes/Ab3dE5gH9jK1/comments?kind=x&after=Q1-_&limit=5>; rel=\"next\""
        );
    }

    #[test]
    fn answers_are_private_unless_anonymous_and_secret_answers_are_never_stored() {
        let open = by_id("listPastes").unwrap();
        let secret = by_id("getDmIdentity").unwrap();
        assert_eq!(cache_control(open, &ctx(Principal::Anon)), "no-cache");
        assert_eq!(cache_control(open, &ctx(key())), "private, no-cache");
        assert_eq!(
            cache_control(secret, &ctx(user(Role::User))),
            "no-store, no-transform, private"
        );
    }
}

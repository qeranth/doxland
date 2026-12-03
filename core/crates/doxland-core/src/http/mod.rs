pub mod budget;
pub mod coding;
pub mod conditional;
pub mod internal;
pub mod ops;
pub mod public;
pub mod server;

use std::any::Any;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use axum::body::Body;
use axum::extract::{ConnectInfo, FromRequestParts, MatchedPath, Path, Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use doxland_store::{CollectionId, PasteId};
use http::request::Parts;
use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use http_body_util::{BodyExt, LengthLimitError, Limited};
use ipnet::IpNet;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tracing::Instrument;
use uuid::Uuid;

use crate::crypto::random_bytes;
use crate::error::{ApiError, ErrorCode, json_headers};
use crate::principal::Ctx;
use crate::scope::{self, Scope};
use crate::service::Call;
use crate::state::AppState;
use crate::trace::{self, AttrValue, FinishedSpan, SpanContext, SpanKind};
use crate::validate::lowercase_uuid;

pub const INTERNAL_PASTE_BODY_MAX: usize = 13 * 1024 * 1024;
pub const INTERNAL_BODY_MAX: usize = 256 * 1024;
pub const PUBLIC_PASTE_BODY_MAX: usize = 13 * 1024 * 1024;
pub const PUBLIC_BODY_MAX: usize = 64 * 1024;
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
pub const UPLOAD_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub enum Trust {
    Loopback,
    Proxies(Arc<[IpNet]>),
}

impl Trust {
    pub fn proxies(nets: &[IpNet]) -> Trust {
        Trust::Proxies(Arc::from(nets))
    }

    pub fn allows(&self, peer: Option<IpAddr>) -> bool {
        let Some(peer) = peer.map(crate::ip::canonical) else {
            return false;
        };
        match self {
            Trust::Loopback => peer.is_loopback(),
            Trust::Proxies(nets) => nets.iter().any(|net| net.contains(&peer)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Listener {
    pub name: &'static str,
    pub permits: Arc<Semaphore>,
    pub timeout: Duration,
    pub trust: Trust,
}

impl Listener {
    pub fn new(name: &'static str, concurrency: usize, trust: Trust) -> Listener {
        Listener {
            name,
            permits: Arc::new(Semaphore::new(concurrency)),
            timeout: REQUEST_TIMEOUT,
            trust,
        }
    }
}

pub fn messages_route(path: &str) -> bool {
    let family = |prefix: &str| {
        path.strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    if family("/internal/v1/dm") || family("/internal/v1/groups") || family("/dm/live") {
        return true;
    }
    path.strip_prefix("/internal/v1/crews/")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(_, rest)| rest == "chat" || rest.starts_with("chat/"))
}

pub async fn messages_gate(State(st): State<AppState>, request: Request, next: Next) -> Response {
    if st.messages_on || !messages_route(request.uri().path()) {
        return next.run(request).await;
    }
    metrics::counter!("doxland_core_messages_off_total").increment(1);
    ApiError::messages_off().into_response()
}

#[derive(Debug, Clone)]
pub struct RequestId(pub String);

pub const REQUEST_ID_HEADER: http::HeaderName = http::HeaderName::from_static("x-request-id");

pub fn api_path(path: &str) -> bool {
    ["/api/v1/", "/internal/v1/api/", "/internal/v1/events/"]
        .iter()
        .any(|prefix| path.starts_with(prefix))
}

#[derive(Debug, Clone)]
pub struct LogInfo {
    pub ip: Option<String>,
    pub actor: &'static str,
    pub user_id: Option<String>,
}

impl LogInfo {
    pub fn of(ctx: &Ctx) -> LogInfo {
        LogInfo {
            ip: ctx.ip.map(|ip| ip.to_hex()),
            actor: ctx.actor_label(),
            user_id: ctx.user_id().map(|id| id.0.to_string()),
        }
    }
}

fn request_id(headers: &HeaderMap, trusted: bool) -> String {
    let mut values = headers.get_all("x-request-id").iter();
    let single = match (values.next(), values.next()) {
        (Some(value), None) if trusted => Some(value),
        _ => None,
    };
    single
        .and_then(|value| value.to_str().ok())
        .filter(|value| {
            (8..=64).contains(&value.len())
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        .map_or_else(|| hex::encode(random_bytes::<16>()), ToOwned::to_owned)
}

fn method_label(method: &Method) -> &'static str {
    match *method {
        Method::GET => "GET",
        Method::HEAD => "HEAD",
        Method::POST => "POST",
        Method::DELETE => "DELETE",
        Method::PUT => "PUT",
        Method::PATCH => "PATCH",
        Method::OPTIONS => "OPTIONS",
        _ => "OTHER",
    }
}

struct Served<'a> {
    listener: &'static str,
    method: &'static str,
    route: &'a str,
    status: u16,
    actor: Option<&'static str>,
    code: Option<&'static str>,
}

fn finished(context: SpanContext, served: &Served<'_>, started: SystemTime) -> FinishedSpan {
    let mut attributes = vec![
        ("http.request.method", AttrValue::Str(served.method)),
        ("http.route", AttrValue::Text(served.route.to_owned())),
        (
            "http.response.status_code",
            AttrValue::Int(i64::from(served.status)),
        ),
        ("doxland.listener", AttrValue::Str(served.listener)),
    ];
    if let Some(actor) = served.actor {
        attributes.push(("doxland.actor", AttrValue::Str(actor)));
    }
    if let Some(code) = served.code.filter(|_| served.status >= 500) {
        attributes.push(("error.type", AttrValue::Str(code)));
    }
    FinishedSpan {
        context,
        name: format!("{} {}", served.method, served.route),
        kind: SpanKind::Server,
        start_unix_nanos: trace::unix_nanos(started),
        end_unix_nanos: trace::unix_nanos(SystemTime::now()),
        attributes,
        error: served.status >= 500,
    }
}

fn tag_error(error: ApiError, enveloped: bool, id: &str) -> Response {
    if enveloped {
        error.with_request_id(id).into_response()
    } else {
        error.into_response()
    }
}

fn record(
    span: &tracing::Span,
    served: &Served<'_>,
    elapsed: Duration,
    phases: Option<crate::telemetry::Phases>,
) {
    let shown = if served.status == StatusCode::TOO_MANY_REQUESTS.as_u16() {
        crate::logging::refusals().admit(served.route, served.actor.unwrap_or("-"), Instant::now())
    } else {
        Some(0)
    };
    let millis = |spent: Duration| u64::try_from(spent.as_millis()).unwrap_or(u64::MAX);
    if let Some(suppressed) = shown {
        tracing::info!(
            parent: span,
            listener = served.listener,
            method = served.method,
            route = served.route,
            status = served.status,
            code = served.code,
            duration_ms = millis(elapsed),
            db_ms = phases.map(|p| millis(p.db)),
            valkey_ms = phases.map(|p| millis(p.valkey)),
            keyd_ms = phases.map(|p| millis(p.keyd)),
            render_ms = phases.map(|p| millis(p.render(elapsed))),
            suppressed = (suppressed > 0).then_some(suppressed),
            actor = served.actor,
            "request"
        );
    }
    if let Some(spent) = phases {
        crate::telemetry::record_phases(served.listener, elapsed, &spent);
    }
    metrics::counter!(
        "doxland_core_http_requests_total",
        "listener" => served.listener,
        "route" => served.route.to_owned(),
        "method" => served.method,
        "status" => served.status.to_string()
    )
    .increment(1);
    metrics::histogram!(
        "doxland_core_http_request_duration_seconds",
        "listener" => served.listener,
        "route" => served.route.to_owned()
    )
    .record(elapsed.as_secs_f64());
}

pub async fn observe(
    State(listener): State<Listener>,
    matched: Option<MatchedPath>,
    mut request: Request,
    next: Next,
) -> Response {
    let started = Instant::now();
    let wall = SystemTime::now();
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip());
    let trusted = listener.trust.allows(peer);
    let id = request_id(request.headers(), trusted);
    request.extensions_mut().insert(RequestId(id.clone()));
    let method = method_label(request.method());
    let route = matched.map_or_else(|| "unmatched".to_owned(), |m| m.as_str().to_owned());
    let context = SpanContext::from_headers(request.headers(), trusted, trace::ratio());
    let span = tracing::info_span!(
        "request",
        request_id = %id,
        trace_id = %context.trace_id.to_hex(),
        span_id = %context.span_id.to_hex()
    );
    let budget = scope::budget(
        request.headers(),
        trusted,
        scope::unix_millis(SystemTime::now()),
    );
    let enveloped = listener.name == "public" || api_path(request.uri().path());
    let tagged = |error: ApiError| tag_error(error, enveloped, &id);
    let mut phases = None;
    let mut response = match budget {
        Err(scope::Expired) => {
            metrics::counter!("doxland_core_deadline_expired_total", "listener" => listener.name)
                .increment(1);
            tagged(ApiError::timeout())
        }
        Ok(budget) => match Arc::clone(&listener.permits).try_acquire_owned() {
            Ok(permit) => {
                let budget = budget.min(listener.timeout);
                let mut scoped = Scope::new(budget, context.clone(), request.method());
                if enveloped {
                    scoped = scoped.with_request_id(&id);
                }
                let outcome = tokio::time::timeout(
                    budget,
                    crate::telemetry::phased(scope::enter(scoped, next.run(request))),
                )
                .instrument(span.clone())
                .await;
                drop(permit);
                match outcome {
                    Ok((response, spent)) => {
                        phases = Some(spent);
                        response
                    }
                    Err(_) => tagged(ApiError::timeout()),
                }
            }
            Err(_) => tagged(ApiError::overloaded()),
        },
    };
    if enveloped && let Ok(value) = HeaderValue::from_str(&id) {
        response.headers_mut().insert(REQUEST_ID_HEADER, value);
    }
    let elapsed = started.elapsed();
    let info = response.extensions().get::<LogInfo>().cloned();
    let served = Served {
        listener: listener.name,
        method,
        route: &route,
        status: response.status().as_u16(),
        actor: info.as_ref().map(|i| i.actor),
        code: response.extensions().get::<ErrorCode>().map(|code| code.0),
    };
    record(&span, &served, elapsed, phases);
    if context.sampled {
        trace::record(finished(context, &served, wall));
    }
    response
}

pub fn panic_response(_: Box<dyn Any + Send + 'static>) -> Response {
    tracing::error!(kind = "panic", "request handler panicked");
    ApiError::internal().into_response()
}

pub async fn not_found() -> Response {
    ApiError::not_found().into_response()
}

pub async fn method_not_allowed() -> Response {
    ApiError::method_not_allowed().into_response()
}

pub async fn upload_permit(
    listener: &'static str,
    uploads: &Arc<Semaphore>,
) -> Result<OwnedSemaphorePermit, ApiError> {
    if let Ok(permit) = Arc::clone(uploads).try_acquire_owned() {
        return Ok(permit);
    }
    let started = Instant::now();
    let waited = tokio::time::timeout(
        scope::bounded(UPLOAD_WAIT),
        Arc::clone(uploads).acquire_owned(),
    )
    .await;
    metrics::histogram!("doxland_core_upload_permit_wait_seconds", "listener" => listener)
        .record(started.elapsed().as_secs_f64());
    if let Ok(Ok(permit)) = waited {
        Ok(permit)
    } else {
        metrics::counter!("doxland_core_upload_permit_refused_total", "listener" => listener)
            .increment(1);
        Err(ApiError::overloaded())
    }
}

pub fn refuse_degraded_write(valkey_up: bool, method: &Method) -> Option<ApiError> {
    (!valkey_up && !matches!(*method, Method::GET | Method::HEAD)).then(|| {
        metrics::counter!("doxland_core_degraded_refusals_total").increment(1);
        ApiError::service_unavailable()
    })
}

pub const DATABASE_FREE_ROUTES: &[&str] = &[
    "/api/v1/health",
    "/api/v1/languages",
    "/api/v1/openapi.yaml",
    "/api/v1/ranks",
    "/internal/v1/languages",
    "/internal/v1/ranks/limits",
];

pub async fn database_gate(
    State(st): State<crate::state::AppState>,
    matched: Option<MatchedPath>,
    request: Request,
    next: Next,
) -> Response {
    let exempt = matched
        .as_ref()
        .is_some_and(|path| DATABASE_FREE_ROUTES.contains(&path.as_str()));
    if !exempt && !st.db.is_up() {
        metrics::counter!("doxland_core_db_refusals_total").increment(1);
        return ApiError::service_unavailable().into_response();
    }
    if !exempt && !st.store.keys().serving() {
        metrics::counter!("doxland_core_keys_unavailable_total").increment(1);
        return ApiError::sealed().into_response();
    }
    let response = next.run(request).await;
    if response
        .extensions()
        .get::<ErrorCode>()
        .is_some_and(|code| code.0 == "service_unavailable")
    {
        st.db.suspect();
    }
    response
}

pub async fn read_body(headers: &HeaderMap, body: Body, cap: usize) -> Result<Bytes, ApiError> {
    if let Some(length) = headers.get(header::CONTENT_LENGTH) {
        let length = length
            .to_str()
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .ok_or_else(ApiError::bad_request)?;
        if length > u64::try_from(cap).unwrap_or(u64::MAX) {
            return Err(ApiError::payload_too_large());
        }
    }
    match Limited::new(body, cap).collect().await {
        Ok(collected) => Ok(collected.to_bytes()),
        Err(error) if error.downcast_ref::<LengthLimitError>().is_some() => {
            Err(ApiError::payload_too_large())
        }
        Err(_) => Err(ApiError::bad_request()),
    }
}

pub fn check_body_type(method: &Method, headers: &HeaderMap, body: &[u8]) -> Result<(), ApiError> {
    if body.is_empty() {
        return Ok(());
    }
    if matches!(*method, Method::GET | Method::HEAD | Method::DELETE) {
        return Err(ApiError::bad_request());
    }
    let json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            let mut parts = value.split(';').map(str::trim);
            let essence = parts.next().unwrap_or_default();
            essence.eq_ignore_ascii_case("application/json")
                && parts.all(|param| param.eq_ignore_ascii_case("charset=utf-8"))
        });
    if json {
        Ok(())
    } else {
        Err(ApiError::unsupported_media_type())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Call {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Call, ApiError> {
        parts
            .extensions
            .remove::<Call>()
            .ok_or_else(ApiError::internal)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastePath(pub PasteId);

impl<S: Send + Sync> FromRequestParts<S> for PastePath {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<PastePath, ApiError> {
        let Path(raw) = Path::<String>::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::not_found())?;
        PasteId::parse(&raw)
            .map(PastePath)
            .map_err(|_| ApiError::not_found())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UuidPath(pub Uuid);

impl<S: Send + Sync> FromRequestParts<S> for UuidPath {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<UuidPath, ApiError> {
        let Path(raw) = Path::<String>::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::not_found())?;
        lowercase_uuid(&raw)
            .map(UuidPath)
            .ok_or_else(ApiError::not_found)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionPath(pub PasteId, pub i32);

impl<S: Send + Sync> FromRequestParts<S> for RevisionPath {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<RevisionPath, ApiError> {
        let Path((id, n)) = Path::<(String, String)>::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::not_found())?;
        let id = PasteId::parse(&id).map_err(|_| ApiError::not_found())?;
        let n = crate::service::revisions::revision_number(&n).ok_or_else(ApiError::not_found)?;
        Ok(RevisionPath(id, n))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffPath(pub PasteId, pub i32, pub i32);

impl<S: Send + Sync> FromRequestParts<S> for DiffPath {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<DiffPath, ApiError> {
        let Path((id, a, b)) = Path::<(String, String, String)>::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::not_found())?;
        let id = PasteId::parse(&id).map_err(|_| ApiError::not_found())?;
        let a = crate::service::revisions::revision_number(&a).ok_or_else(ApiError::not_found)?;
        let b = crate::service::revisions::revision_number(&b).ok_or_else(ApiError::not_found)?;
        if a >= b {
            return Err(ApiError::not_found());
        }
        Ok(DiffPath(id, a, b))
    }
}

pub fn json_text(status: StatusCode, body: String) -> Response {
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    json_headers(response.headers_mut());
    response
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionPath(pub CollectionId);

impl<S: Send + Sync> FromRequestParts<S> for CollectionPath {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<CollectionPath, ApiError> {
        let Path(raw) = Path::<String>::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::not_found())?;
        CollectionId::parse(&raw)
            .map(CollectionPath)
            .map_err(|_| ApiError::not_found())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemPath(pub CollectionId, pub PasteId);

impl<S: Send + Sync> FromRequestParts<S> for ItemPath {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<ItemPath, ApiError> {
        let Path((collection, paste)) = Path::<(String, String)>::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::not_found())?;
        let collection = CollectionId::parse(&collection).map_err(|_| ApiError::not_found())?;
        let paste = PasteId::parse(&paste).map_err(|_| ApiError::not_found())?;
        Ok(ItemPath(collection, paste))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobPath(pub i64);

pub fn job_id(raw: &str) -> Option<i64> {
    let canonical = !raw.is_empty()
        && raw.len() <= 19
        && raw.bytes().all(|b| b.is_ascii_digit())
        && !raw.starts_with('0');
    canonical
        .then(|| raw.parse::<i64>().ok())
        .flatten()
        .filter(|id| *id > 0)
}

impl<S: Send + Sync> FromRequestParts<S> for JobPath {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<JobPath, ApiError> {
        let Path(raw) = Path::<String>::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::not_found())?;
        job_id(&raw).map(JobPath).ok_or_else(ApiError::not_found)
    }
}

pub fn with_log(mut response: Response, ctx: &Ctx) -> Response {
    response.extensions_mut().insert(LogInfo::of(ctx));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_messages_switch_covers_exactly_the_message_route_families() {
        for path in [
            "/internal/v1/dm",
            "/internal/v1/dm/unread",
            "/internal/v1/dm/users/ayla/devices/x/bundle",
            "/internal/v1/groups",
            "/internal/v1/groups/abc/messages",
            "/internal/v1/crews/abc/chat",
            "/internal/v1/crews/abc/chat/more",
            "/dm/live",
        ] {
            assert!(messages_route(path), "{path}");
        }
        for path in [
            "/internal/v1/dmx",
            "/internal/v1/groupsx",
            "/internal/v1/crews/abc",
            "/internal/v1/crews/abc/members",
            "/internal/v1/crews/abc/chatter",
            "/internal/v1/crews/chat",
            "/internal/v1/mod/groups",
            "/internal/v1/friends",
            "/dm/livestream",
            "/internal/v1/archive",
        ] {
            assert!(!messages_route(path), "{path}");
        }
    }

    #[test]
    fn trust_policies_check_the_socket_peer() {
        let loopback = Trust::Loopback;
        assert!(loopback.allows(Some("127.0.0.1".parse().unwrap())));
        assert!(loopback.allows(Some("::1".parse().unwrap())));
        assert!(loopback.allows(Some("::ffff:127.0.0.1".parse().unwrap())));
        assert!(!loopback.allows(Some("10.0.0.1".parse().unwrap())));
        assert!(!loopback.allows(None));
        let proxies = Trust::proxies(&["10.0.0.0/8".parse().unwrap()]);
        assert!(proxies.allows(Some("10.1.2.3".parse().unwrap())));
        assert!(!proxies.allows(Some("127.0.0.1".parse().unwrap())));
        assert!(!Trust::proxies(&[]).allows(Some("127.0.0.1".parse().unwrap())));
    }

    #[test]
    fn writes_are_refused_while_valkey_is_down() {
        assert!(refuse_degraded_write(true, &Method::POST).is_none());
        assert!(refuse_degraded_write(false, &Method::GET).is_none());
        assert!(refuse_degraded_write(false, &Method::HEAD).is_none());
        for method in [Method::POST, Method::DELETE, Method::PUT, Method::PATCH] {
            let error = refuse_degraded_write(false, &method).unwrap();
            assert_eq!(error.code(), "service_unavailable");
            assert_eq!(error.retry_after(), Some(5));
        }
    }

    #[test]
    fn job_ids_are_positive_canonical_integers() {
        assert_eq!(job_id("1"), Some(1));
        assert_eq!(job_id("9223372036854775807"), Some(i64::MAX));
        for bad in [
            "0",
            "01",
            "-1",
            "9223372036854775808",
            "1e3",
            "",
            " 1",
            "12345678901234567890",
        ] {
            assert_eq!(job_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn request_ids_are_kept_only_when_well_formed() {
        let mut headers = HeaderMap::new();
        headers.insert("x-request-id", "abcd-1234-efgh".parse().unwrap());
        assert_eq!(request_id(&headers, true), "abcd-1234-efgh");
        let untrusted = request_id(&headers, false);
        assert_eq!(untrusted.len(), 32);
        assert_ne!(untrusted, "abcd-1234-efgh");
        let mut twice = headers.clone();
        twice.append("x-request-id", "abcd-1234-efgh".parse().unwrap());
        assert_ne!(request_id(&twice, true), "abcd-1234-efgh");
        for bad in [
            "short",
            "has space here",
            "semi;colon-1234",
            &"a".repeat(65),
        ] {
            headers.insert("x-request-id", bad.parse().unwrap());
            let replaced = request_id(&headers, true);
            assert_eq!(replaced.len(), 32, "{bad}");
            assert_ne!(replaced, bad);
        }
    }

    #[test]
    fn spans_carry_only_allow_listed_attributes() {
        let served = |status: u16, code: &'static str| Served {
            listener: "public",
            method: "GET",
            route: "/raw/{id}",
            status,
            actor: Some("anon"),
            code: Some(code),
        };
        let span = finished(
            SpanContext::root(true),
            &served(503, "service_unavailable"),
            SystemTime::now(),
        );
        assert!(span.error);
        assert_eq!(span.name, "GET /raw/{id}");
        assert!(
            span.attributes
                .iter()
                .all(|(key, _)| trace::ALLOWED_ATTRIBUTES.contains(key))
        );
        assert!(
            span.attributes
                .iter()
                .any(|(key, value)| *key == "error.type"
                    && *value == AttrValue::Str("service_unavailable"))
        );
        let ok = finished(
            SpanContext::root(true),
            &served(404, "not_found"),
            SystemTime::now(),
        );
        assert!(!ok.error);
        assert!(ok.attributes.iter().all(|(key, _)| *key != "error.type"));
    }
}

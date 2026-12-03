use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{MatchedPath, Request, State};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, get, post};
use doxland_intel::View;
use doxland_store::{CommentModAction, FlagInsert, PasteId, PasteMeta, PasteModAction, UserId};
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tower_http::catch_panic::CatchPanicLayer;

use crate::error::{ApiError, json_response, no_content};
use crate::fallback::NonceOutcome;
use crate::http::budget::budget;
use crate::http::conditional::download_tag;
use crate::http::{
    INTERNAL_BODY_MAX, INTERNAL_PASTE_BODY_MAX, JobPath, Listener, PastePath, UuidPath,
    check_body_type, database_gate, method_not_allowed, not_found, observe, panic_response,
    read_body, refuse_degraded_write, upload_permit, with_log,
};
use crate::ip;
use crate::json::Obj;
use crate::model::{
    ApiKeyOut, AppealOut, AuditOut, BanOut, BlockedOut, CollectionOut, CommentOut, DetectionOut,
    FlagOut, GrantOut, JobOut, LanguageOut, NoteOut, PageOut, PasteOut, ReactionsOut, ReportOut,
    RevisionOut, SearchItemOut, SocialPasteOut, ViewContent,
};
use crate::pow::Scope;
use crate::principal::{CallerKind, Ctx, Principal, RateSlot, Surface, Viewer};
use crate::ranks::Ranks;
use crate::ratelimit::Class;
use crate::service::create::{self, Creation};
use crate::service::idempotency::REPLAYED_HEADER;
use crate::service::moderation::{self, FlagWithRevisions, Preview, StaffPaste};
use crate::service::pastes;
use crate::service::pow::{self as pow_service, Solution};
use crate::service::{
    Call, QueryParams, account, discover, jobs as job_service, limit_actor, now, ranks_for,
    ranks_of, scanner, search as search_service, social,
};
use crate::signature::{self, MAX_QUERY_BYTES, MAX_SKEW_SECS, NONCE_TTL_SECS, QueryError, Signed};
use crate::state::AppState;
use crate::timefmt;

mod counts;
pub(crate) mod library;
mod revisions;
mod round5;
#[path = "social.rs"]
pub mod social_routes;
mod staff;

pub const CONCURRENCY: usize = 256;
const PREFIX: &str = "/internal/v1/";

pub(crate) type Result<T> = std::result::Result<T, ApiError>;

fn reject(reason: &'static str) -> ApiError {
    metrics::counter!("doxland_core_hmac_failures_total", "reason" => reason).increment(1);
    tracing::warn!(reason, "internal request rejected");
    ApiError::unauthorized_signature()
}

fn single<'a>(headers: &'a HeaderMap, name: &'static str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    value.to_str().ok()
}

struct Presented<'a> {
    key_id: &'a str,
    timestamp: &'a str,
    nonce: &'a str,
    actor: &'a str,
    actor_name: &'a str,
    client_ip: &'a str,
    signature: &'a str,
    page: Option<&'a str>,
}

fn presented(headers: &HeaderMap) -> Option<Presented<'_>> {
    let out = Presented {
        key_id: single(headers, "x-doxland-key-id")?,
        timestamp: single(headers, "x-doxland-timestamp")?,
        nonce: single(headers, "x-doxland-nonce")?,
        actor: single(headers, "x-doxland-actor")?,
        actor_name: single(headers, "x-doxland-actor-name")?,
        client_ip: single(headers, "x-doxland-client-ip")?,
        signature: single(headers, "x-doxland-signature")?,
        page: if headers.contains_key(crate::pages::HEADER) {
            Some(single(headers, crate::pages::HEADER)?)
        } else {
            None
        },
    };
    let valid = signature::key_id_valid(out.key_id)
        && signature::timestamp_valid(out.timestamp).is_some()
        && signature::nonce_valid(out.nonce)
        && out.actor.len() <= 64
        && out.actor_name.len() <= 24
        && out.client_ip.len() <= 45
        && out.signature.len() == 64
        && out.page.is_none_or(signature::page_valid);
    valid.then_some(out)
}

fn uploads(path: &str) -> bool {
    path == "/internal/v1/pastes"
        || path
            .strip_prefix("/internal/v1/pastes/")
            .and_then(|rest| rest.strip_suffix("/revisions"))
            .is_some_and(|id| PasteId::parse(id).is_ok())
}

struct Verified {
    request: Request,
    ctx: Ctx,
    upload: Option<OwnedSemaphorePermit>,
}

async fn fresh_nonce(st: &AppState, key_id: &str, nonce: &str, read_only: bool) -> Result<()> {
    let local_key = format!("{key_id}:{nonce}");
    if st.nonces.seen(&local_key) {
        return Err(reject("replay"));
    }
    let nonce_key = st.valkey.key(&format!("nonce:{key_id}:{nonce}"));
    match st
        .valkey
        .set_nx_ex("nonce", &nonce_key, NONCE_TTL_SECS)
        .await
    {
        Ok(true) => Ok(()),
        Ok(false) => Err(reject("replay")),
        Err(_) if read_only => match st.nonces.insert(&local_key) {
            NonceOutcome::Fresh => {
                metrics::counter!("doxland_core_nonce_fallback_total").increment(1);
                Ok(())
            }
            NonceOutcome::Replay => Err(reject("replay")),
            NonceOutcome::Full => {
                tracing::warn!(kind = "nonce_cache_full", "local nonce cache is full");
                Err(ApiError::service_unavailable())
            }
        },
        Err(error) => Err(error.into()),
    }
}

fn unkeyed_allowed(st: &AppState, principal: &Principal) -> bool {
    !st.store.keys().serving() && !matches!(principal, Principal::Anon)
}

async fn client_tag(
    st: &AppState,
    client_ip: Option<std::net::IpAddr>,
    principal: &Principal,
) -> Result<(
    Option<doxland_store::IpHash>,
    Option<crate::principal::Origin>,
)> {
    let Some(address) = client_ip else {
        return Ok((None, None));
    };
    match ip::identify(st.store.keys(), address).await {
        Ok((tag, origin)) => Ok((Some(tag), Some(origin))),
        Err(_) if unkeyed_allowed(st, principal) => Ok((None, None)),
        Err(_) => Err(ApiError::sealed()),
    }
}

fn page_of(
    raw: Option<&str>,
    caller: CallerKind,
    principal: &Principal,
    read_only: bool,
    matched: Option<&MatchedPath>,
) -> Result<Option<(crate::pages::PageId, crate::pages::Purpose)>> {
    let page = match raw.and_then(crate::pages::PageId::parse_marked) {
        Some(page) if signature::page_allowed(caller, principal) => page,
        Some(_) => return Err(reject("page")),
        None => return Ok(None),
    };
    if page.1 == crate::pages::Purpose::Prefetch
        && !crate::pages::prefetchable(read_only, matched.map(MatchedPath::as_str))
    {
        return Err(crate::pages::refuse_prefetch());
    }
    Ok(Some(page))
}

async fn verify(st: &AppState, matched: Option<MatchedPath>, request: Request) -> Result<Verified> {
    if !request.uri().path().starts_with(PREFIX) {
        return Err(ApiError::not_found());
    }
    if let Some(refused) = refuse_degraded_write(st.valkey.is_up(), request.method()) {
        return Err(refused);
    }
    let (mut parts, body) = request.into_parts();
    let headers = presented(&parts.headers).ok_or_else(|| reject("headers"))?;
    let (cap, upload) = if parts.method == Method::POST && uploads(parts.uri.path()) {
        (
            INTERNAL_PASTE_BODY_MAX,
            Some(upload_permit("internal", &st.internal_uploads).await?),
        )
    } else {
        (INTERNAL_BODY_MAX, None)
    };
    let bytes = read_body(&parts.headers, body, cap).await?;
    let path = parts.uri.path();
    if !signature::path_allowed(path) {
        return Err(reject("path"));
    }
    let raw_query = parts.uri.query();
    if raw_query.is_some_and(|q| q.len() > MAX_QUERY_BYTES) {
        return Err(ApiError::bad_request());
    }
    let (canonical_query, query) = match signature::parse_query(raw_query) {
        Ok(parsed) => parsed,
        Err(QueryError::Duplicate) => return Err(ApiError::bad_request()),
        Err(QueryError::Invalid) => return Err(reject("query")),
    };
    let key = st
        .secrets
        .internal_key(headers.key_id)
        .ok_or_else(|| reject("unknown_key"))?;
    let timestamp =
        signature::timestamp_valid(headers.timestamp).ok_or_else(|| reject("headers"))?;
    if (now().unix_timestamp() - timestamp).abs() > MAX_SKEW_SECS {
        return Err(reject("skew"));
    }
    let signed = Signed {
        method: parts.method.as_str(),
        path,
        canonical_query: &canonical_query,
        timestamp: headers.timestamp,
        nonce: headers.nonce,
        key_id: headers.key_id,
        actor: headers.actor,
        actor_name: headers.actor_name,
        client_ip: headers.client_ip,
        page: headers.page,
    };
    if !signed.verify(&key.key, &bytes, headers.signature) {
        return Err(reject("signature"));
    }
    let (principal, client_ip) = signature::parse_actor(
        headers.actor,
        headers.actor_name,
        headers.client_ip,
        key.caller,
    )
    .ok_or_else(|| reject("actor"))?;
    let read_only = matches!(parts.method, Method::GET | Method::HEAD);
    let page = page_of(
        headers.page,
        key.caller,
        &principal,
        read_only,
        matched.as_ref(),
    )?;
    fresh_nonce(st, headers.key_id, headers.nonce, read_only).await?;
    check_body_type(&parts.method, &parts.headers, &bytes)?;
    let (ip, origin) = client_tag(st, client_ip, &principal).await?;
    let mut ctx = Ctx {
        principal,
        ip,
        origin,
        onion: client_ip.is_some_and(ip::is_circuit),
        surface: Surface::Internal,
        rate: RateSlot::default(),
        page: None,
    };
    if let Some(page) = page {
        ctx.page = crate::pages::admit(st, &ctx, page, read_only).await?;
    }
    parts.extensions.insert(Call {
        ctx: ctx.clone(),
        query: QueryParams::new(query),
        body: bytes,
    });
    Ok(Verified {
        request: Request::from_parts(parts, Body::empty()),
        ctx,
        upload,
    })
}

async fn authenticate(
    State(st): State<AppState>,
    matched: Option<MatchedPath>,
    request: Request,
    next: Next,
) -> Response {
    match verify(&st, matched, request).await {
        Ok(verified) => {
            let response = with_log(next.run(verified.request).await, &verified.ctx);
            drop(verified.upload);
            response
        }
        Err(error) => error.into_response(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Need {
    AnonOrUser,
    Anon,
    User,
    Staff,
    Admin,
    Scanner,
    Pay,
    Announcer,
    Any,
}

#[derive(Debug, Clone)]
struct Guard {
    state: AppState,
    need: Need,
}

fn allowed(need: Need, ctx: &Ctx) -> bool {
    match need {
        Need::AnonOrUser => matches!(ctx.principal, Principal::Anon | Principal::User(_)),
        Need::Anon => matches!(ctx.principal, Principal::Anon),
        Need::User => matches!(ctx.principal, Principal::User(_)),
        Need::Staff => ctx.is_staff(),
        Need::Admin => ctx.is_admin(),
        Need::Scanner => matches!(ctx.principal, Principal::Scanner),
        Need::Pay => matches!(ctx.principal, Principal::Pay),
        Need::Announcer => matches!(ctx.principal, Principal::Announcer),
        Need::Any => matches!(
            ctx.principal,
            Principal::Anon | Principal::User(_) | Principal::Scanner
        ),
    }
}

async fn with_permit(semaphore: &Arc<Semaphore>, request: Request, next: Next) -> Response {
    match Arc::clone(semaphore).try_acquire_owned() {
        Ok(permit) => {
            let response = next.run(request).await;
            drop(permit);
            response
        }
        Err(_) => ApiError::overloaded().into_response(),
    }
}

async fn enforce(State(guard): State<Guard>, request: Request, next: Next) -> Response {
    let Some(ctx) = request
        .extensions()
        .get::<Call>()
        .map(|call| call.ctx.clone())
    else {
        return ApiError::internal().into_response();
    };
    if !allowed(guard.need, &ctx) {
        return ApiError::forbidden().into_response();
    }
    match guard.need {
        Need::Staff | Need::Admin => {
            if let Err(error) = limit_actor(&guard.state, &ctx, Class::Mod).await {
                return error.into_response();
            }
            next.run(request).await
        }
        Need::Scanner => with_permit(&guard.state.scanner, request, next).await,
        Need::Pay => with_permit(&guard.state.pay, request, next).await,
        Need::Announcer => with_permit(&guard.state.announcer, request, next).await,
        Need::AnonOrUser | Need::Anon | Need::User | Need::Any => next.run(request).await,
    }
}

pub(crate) fn guard(
    state: &AppState,
    need: Need,
    router: MethodRouter<AppState>,
) -> MethodRouter<AppState> {
    router.route_layer(from_fn_with_state(
        Guard {
            state: state.clone(),
            need,
        },
        enforce,
    ))
}

pub fn handlers(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router: MethodRouter<AppState>| guard(state, need, router);
    Router::new()
        .route(
            "/internal/v1/pastes",
            g(Need::AnonOrUser, post(create_paste)),
        )
        .route(
            "/internal/v1/pastes/{id}/view",
            g(Need::AnonOrUser, get(view_paste)),
        )
        .route(
            "/internal/v1/pastes/{id}/meta",
            g(Need::AnonOrUser, get(paste_meta)),
        )
        .route(
            "/internal/v1/pastes/{id}/content",
            g(Need::AnonOrUser, get(paste_content)),
        )
        .route(
            "/internal/v1/pastes/{id}/consume",
            g(Need::AnonOrUser, post(consume_paste)),
        )
        .route(
            "/internal/v1/pastes/{id}/delete",
            g(Need::AnonOrUser, post(delete_paste)),
        )
        .route(
            "/internal/v1/comments/{id}/delete",
            g(Need::User, post(delete_comment)),
        )
        .route("/internal/v1/feed/home", g(Need::AnonOrUser, get(home)))
        .route("/internal/v1/archive", g(Need::AnonOrUser, get(archive)))
        .route("/internal/v1/search", g(Need::AnonOrUser, get(search)))
        .route(
            "/internal/v1/users/{id}/pastes",
            g(Need::AnonOrUser, get(user_pastes)),
        )
        .route("/internal/v1/stats", g(Need::AnonOrUser, get(stats)))
        .route("/internal/v1/languages", g(Need::Any, get(languages)))
        .route(
            "/internal/v1/reports",
            g(Need::AnonOrUser, post(create_report)),
        )
        .route(
            "/internal/v1/pow/challenge",
            g(Need::AnonOrUser, post(pow_challenge)),
        )
        .route("/internal/v1/pow/verify", g(Need::Anon, post(pow_verify)))
        .route(
            "/internal/v1/account/api-keys",
            g(Need::User, get(list_api_keys).post(create_api_key)),
        )
        .route(
            "/internal/v1/account/api-keys/{id}/revoke",
            g(Need::User, post(revoke_api_key)),
        )
        .route(
            "/internal/v1/scanner/pastes/{id}",
            g(Need::Scanner, get(scanner_paste)),
        )
        .route(
            "/internal/v1/scanner/flags",
            g(Need::Scanner, post(scanner_flag)),
        )
        .merge(moderation_routes(state))
        .merge(revisions::routes(state))
        .merge(library::routes(state))
        .merge(staff::routes(state))
        .merge(round5::routes(state))
        .merge(social_routes::routes(state))
        .merge(social_routes::comment_routes(state))
        .merge(crate::e2e::internal_routes(state))
        .merge(crate::media::internal_routes(state))
        .merge(crate::dm::routes(state))
        .merge(crate::crews::routes(state))
        .merge(crate::live::routes(state))
        .merge(crate::styles::routes(state))
        .merge(crate::friends::routes(state))
        .merge(crate::groups::routes(state))
        .merge(counts::routes(state))
}

pub fn router(state: &AppState, listener: Listener) -> Router {
    handlers(state)
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(from_fn_with_state(
            state.clone(),
            crate::http::messages_gate,
        ))
        .layer(from_fn_with_state(state.clone(), authenticate))
        .layer(from_fn_with_state(state.clone(), budget))
        .layer(from_fn_with_state(state.clone(), database_gate))
        .layer(from_fn_with_state(listener, observe))
        .layer(CatchPanicLayer::custom(panic_response))
        .with_state(state.clone())
}

fn moderation_routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router: MethodRouter<AppState>| guard(state, need, router);
    Router::new()
        .route("/internal/v1/mod/stats", g(Need::Staff, get(mod_stats)))
        .route("/internal/v1/mod/pastes", g(Need::Staff, get(mod_pastes)))
        .route(
            "/internal/v1/mod/pastes/{id}",
            g(Need::Staff, get(mod_paste)),
        )
        .route(
            "/internal/v1/mod/pastes/{id}/hide",
            g(Need::Staff, post(mod_hide)),
        )
        .route(
            "/internal/v1/mod/pastes/{id}/remove",
            g(Need::Staff, post(mod_remove)),
        )
        .route(
            "/internal/v1/mod/pastes/{id}/restore",
            g(Need::Staff, post(mod_restore)),
        )
        .route(
            "/internal/v1/mod/pastes/{id}/purge",
            g(Need::Admin, post(mod_purge)),
        )
        .route(
            "/internal/v1/mod/pastes/{id}/pin",
            g(Need::Staff, post(mod_pin)),
        )
        .route(
            "/internal/v1/mod/pastes/{id}/unpin",
            g(Need::Staff, post(mod_unpin)),
        )
        .route(
            "/internal/v1/mod/pastes/{id}/block",
            g(Need::Admin, post(mod_block)),
        )
        .route(
            "/internal/v1/mod/pastes/{id}/ban-creator",
            g(Need::Admin, post(mod_ban_creator)),
        )
        .route(
            "/internal/v1/mod/comments/{id}",
            g(Need::Staff, get(mod_comment)),
        )
        .route(
            "/internal/v1/mod/comments/{id}/hide",
            g(Need::Staff, post(mod_comment_hide)),
        )
        .route(
            "/internal/v1/mod/comments/{id}/restore",
            g(Need::Staff, post(mod_comment_restore)),
        )
        .route(
            "/internal/v1/mod/comments/{id}/delete",
            g(Need::Staff, post(mod_comment_delete)),
        )
        .route("/internal/v1/mod/reports", g(Need::Staff, get(mod_reports)))
        .route(
            "/internal/v1/mod/reports/{id}",
            g(Need::Staff, get(mod_report)),
        )
        .route(
            "/internal/v1/mod/reports/{id}/resolve",
            g(Need::Staff, post(mod_resolve_report)),
        )
        .route("/internal/v1/mod/flags", g(Need::Staff, get(mod_flags)))
        .route("/internal/v1/mod/flags/{id}", g(Need::Staff, get(mod_flag)))
        .route(
            "/internal/v1/mod/flags/{id}/resolve",
            g(Need::Staff, post(mod_resolve_flag)),
        )
        .merge(admin_routes(state))
}

fn admin_routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router: MethodRouter<AppState>| guard(state, need, router);
    Router::new()
        .route(
            "/internal/v1/mod/blocklist",
            g(Need::Admin, get(mod_blocklist).post(mod_blocklist_add)),
        )
        .route(
            "/internal/v1/mod/blocklist/{id}/delete",
            g(Need::Admin, post(mod_blocklist_delete)),
        )
        .route(
            "/internal/v1/mod/bans",
            g(Need::Admin, get(mod_bans).post(mod_ban_add)),
        )
        .route(
            "/internal/v1/mod/bans/{id}/lift",
            g(Need::Admin, post(mod_ban_lift)),
        )
        .route(
            "/internal/v1/mod/bans/lift-subject",
            g(Need::Admin, post(mod_ban_lift_subject)),
        )
        .route("/internal/v1/mod/jobs", g(Need::Admin, get(mod_jobs)))
        .route(
            "/internal/v1/mod/jobs/{id}/retry",
            g(Need::Admin, post(mod_job_retry)),
        )
        .route("/internal/v1/mod/audit", g(Need::Admin, get(mod_audit)))
        .route(
            "/internal/v1/mod/audit/verify",
            g(Need::Admin, post(mod_audit_verify)),
        )
}

pub(crate) fn ok<T: Serialize>(value: &T) -> Response {
    json_response(StatusCode::OK, value)
}

pub(crate) fn created<T: Serialize>(value: &T) -> Response {
    json_response(StatusCode::CREATED, value)
}

#[derive(Serialize)]
struct PasteBody<'a> {
    paste: PasteOut<'a>,
}

#[derive(Serialize)]
struct CreatedBody<'a> {
    paste: PasteOut<'a>,
    delete_token: Option<&'a str>,
    detection: Option<DetectionOut>,
}

#[derive(Serialize)]
struct OwnerViewer {
    #[serde(flatten)]
    viewer: Viewer,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    keyring: Option<crate::e2e::KeyringOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    e2e_root: Option<String>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    crew: Option<CrewKeyOut>,
}

#[derive(Serialize)]
struct CrewLineOut {
    tag: String,
    mode: &'static str,
}

#[derive(Serialize)]
struct CrewKeyOut {
    #[serde(rename = "crew_entry")]
    entry: String,
    #[serde(rename = "crew_epoch")]
    epoch: i32,
    #[serde(rename = "crew_id")]
    id: uuid::Uuid,
    #[serde(rename = "crew_tag")]
    tag: String,
}

#[derive(Serialize)]
struct WithCrew<T> {
    #[serde(flatten)]
    paste: T,
    #[serde(skip_serializing_if = "Option::is_none")]
    crew: Option<CrewLineOut>,
}

#[derive(Default)]
struct CrewPart {
    line: Option<CrewLineOut>,
    key: Option<CrewKeyOut>,
}

async fn crew_part(st: &AppState, ctx: &Ctx, meta: &PasteMeta) -> Result<CrewPart> {
    let bound = matches!(
        meta.visibility,
        doxland_store::Visibility::Public | doxland_store::Visibility::Crew
    );
    if !bound {
        return Ok(CrewPart::default());
    }
    let Some(entry) = crate::service::traced(st)
        .crews()
        .entry_for(&meta.id, ctx.user_id())
        .await?
    else {
        return Ok(CrewPart::default());
    };
    let Some(crew) = crate::service::traced(st).crews().by_id(entry.crew).await? else {
        return Ok(CrewPart::default());
    };
    let key = match (entry.member, entry.entry, entry.epoch) {
        (true, Some(sealed), Some(epoch)) => Some(CrewKeyOut {
            entry: crate::crypto::b64url(&sealed),
            epoch,
            id: crew.crew_id,
            tag: crew.tag.clone(),
        }),
        _ => None,
    };
    let line = (crew.state == doxland_store::crews::CrewState::Active).then(|| CrewLineOut {
        tag: crew.tag,
        mode: entry.mode.as_str(),
    });
    Ok(CrewPart { line, key })
}

async fn owner_viewer(
    st: &AppState,
    ctx: &Ctx,
    meta: &PasteMeta,
    viewer: Viewer,
    crew: Option<CrewKeyOut>,
) -> OwnerViewer {
    let keyring = if viewer.is_owner && meta.encrypted {
        crate::e2e::keyring(st, ctx, &[meta])
            .await
            .of(&meta.id)
            .cloned()
    } else {
        None
    };
    let root_known = keyring
        .as_ref()
        .is_some_and(|found| found.e2e_root.is_some());
    let e2e_root = if crew.is_some() && !root_known {
        meta.e2e_root
            .as_ref()
            .map(|root| crate::crypto::b64url(root))
    } else {
        None
    };
    OwnerViewer {
        viewer,
        keyring,
        e2e_root,
        crew: crew.filter(|_| meta.e2e_root.is_some()),
    }
}

#[derive(Serialize)]
struct ViewBody<'a> {
    paste: WithCrew<SocialPasteOut<'a>>,
    viewer: OwnerViewer,
    content: &'a ViewContent,
    reactions: Option<ReactionsOut<'a>>,
    next: bool,
    photos: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    comments: Option<serde_json::Value>,
}

fn comment_limit(ctx: &Ctx, raw: Option<String>) -> Result<Option<u32>> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let limit = crate::service::parse_limit(&raw)
        .filter(|limit| *limit <= social::COMMENT_PAGE)
        .ok_or_else(ApiError::bad_request)?;
    if ctx.user_id().is_none() {
        return Err(ApiError::bad_request());
    }
    Ok(Some(limit))
}

async fn first_comments(
    st: &AppState,
    ctx: &Ctx,
    meta: &PasteMeta,
    limit: Option<u32>,
) -> Option<serde_json::Value> {
    let limit = limit?;
    if !meta.comments_enabled || meta.ephemeral() {
        return Some(serde_json::Value::Null);
    }
    let query =
        QueryParams::new(std::iter::once(("limit".to_owned(), limit.to_string())).collect());
    let (page, next) = match social::comment_page(st, ctx, &meta.id, query).await {
        Ok(found) => found,
        Err(error) => {
            metrics::counter!("doxland_core_degraded_total", "part" => "view_comments")
                .increment(1);
            tracing::warn!(
                code = error.code(),
                "the view answer leaves its first comment page to a separate call"
            );
            return None;
        }
    };
    let ranks = social_routes::comment_ranks(st, &page.items).await;
    serde_json::to_value(PageOut {
        items: page
            .items
            .iter()
            .map(|view| crate::model::ThreadCommentOut::new(view, &ranks))
            .collect(),
        next,
    })
    .ok()
}

#[derive(Serialize)]
struct ConsumedBody<'a> {
    paste: PasteOut<'a>,
    viewer: Viewer,
    content: &'a ViewContent,
    grant: &'a GrantOut,
}

#[derive(Serialize)]
struct MetaBody<'a> {
    paste: WithCrew<PasteOut<'a>>,
    viewer: OwnerViewer,
    photos: serde_json::Value,
}

#[derive(Serialize)]
struct ContentBody<'a> {
    paste: PasteOut<'a>,
    content: &'a str,
    etag: Option<String>,
}

pub(crate) fn paste_page<'a>(
    items: &'a [doxland_store::PasteMeta],
    next: Option<String>,
    ctx: &Ctx,
    ranks: &Ranks,
) -> PageOut<PasteOut<'a>> {
    PageOut {
        items: items
            .iter()
            .map(|meta| PasteOut::of(meta, ctx, ranks))
            .collect(),
        next,
    }
}

pub fn replayed(mut response: Value, delete_token: Option<String>) -> Response {
    if let Some(map) = response.as_object_mut() {
        map.insert(
            "delete_token".to_owned(),
            delete_token.map_or(Value::Null, Value::String),
        );
    }
    let mut reply = json_response(StatusCode::CREATED, &response);
    reply.headers_mut().insert(
        HeaderName::from_static(REPLAYED_HEADER),
        HeaderValue::from_static("true"),
    );
    reply
}

async fn create_paste(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    Ok(
        match create::create(&st, &call.ctx, &call.body, None).await? {
            Creation::Created(created_paste) => created(&CreatedBody {
                paste: PasteOut::of(
                    &created_paste.meta,
                    &call.ctx,
                    &ranks_of(&st, [&created_paste.meta]).await,
                ),
                delete_token: created_paste.delete_token.as_deref(),
                detection: created_paste.detection.as_ref().map(DetectionOut::new),
            }),
            Creation::Replayed {
                response,
                delete_token,
            } => replayed(response, delete_token),
        },
    )
}

fn grant_param(query: &mut QueryParams) -> Option<String> {
    query.take("grant").filter(|token| !token.is_empty())
}

async fn view_paste(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    mut call: Call,
) -> Result<Response> {
    let grant = grant_param(&mut call.query);
    let view = pastes::view_param(call.query.take("as").as_deref())?;
    let comments = comment_limit(&call.ctx, call.query.take("comments"))?;
    call.query.finish()?;
    let viewed = pastes::view(&st, &call.ctx, &id, grant.as_deref(), view).await?;
    let (social, photos, crew, comments) = tokio::join!(
        discover::view_extras(&st, &call.ctx, &viewed.meta),
        photos_of(&st, &call.ctx, &viewed.meta),
        crew_part(&st, &call.ctx, &viewed.meta),
        first_comments(&st, &call.ctx, &viewed.meta, comments),
    );
    let (social, photos, crew) = (social?, photos?, crew?);
    Ok(ok(&ViewBody {
        paste: WithCrew {
            paste: social.extras.out(&viewed.meta, &call.ctx),
            crew: crew.line,
        },
        viewer: owner_viewer(&st, &call.ctx, &viewed.meta, viewed.viewer, crew.key).await,
        content: &viewed.content,
        reactions: social.reactions.as_ref().map(ReactionsOut::new),
        next: social.next,
        photos,
        comments,
    }))
}

async fn paste_meta(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let (meta, viewer) = pastes::meta(&st, &call.ctx, &id).await?;
    let photos = photos_of(&st, &call.ctx, &meta).await?;
    let crew = crew_part(&st, &call.ctx, &meta).await?;
    let viewer = owner_viewer(&st, &call.ctx, &meta, viewer, crew.key).await;
    Ok(ok(&MetaBody {
        paste: WithCrew {
            paste: PasteOut::of(&meta, &call.ctx, &ranks_of(&st, [&meta]).await),
            crew: crew.line,
        },
        viewer,
        photos,
    }))
}

async fn photos_of(st: &AppState, ctx: &Ctx, meta: &PasteMeta) -> Result<serde_json::Value> {
    if meta.photo_count == 0 {
        return Ok(serde_json::Value::Null);
    }
    crate::media::view(st, ctx, meta).await
}

async fn paste_content(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let raw = pastes::content(&st, &call.ctx, &id).await?;
    let etag = raw
        .meta
        .blob_hash
        .filter(|_| raw.cacheable)
        .map(|hash| download_tag(raw.meta.id.as_str(), &hash.to_hex()));
    Ok(ok(&ContentBody {
        paste: PasteOut::of(&raw.meta, &call.ctx, &ranks_of(&st, [&raw.meta]).await),
        content: &raw.content,
        etag,
    }))
}

async fn consume_paste(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let mut obj = Obj::parse(&call.body)?;
    let unlock = obj.nullable_string_member("unlock_token", false);
    let grant = obj.nullable_string("grant");
    let view = obj.nullable_string("as");
    let mut problems = obj.finish();
    if matches!(unlock, Some(Some(_))) {
        problems.add("unlock_token", "invalid");
    }
    let view = view.and_then(|raw| match raw.as_deref().map(View::parse) {
        None => Some(None),
        Some(Some(view)) => Some(Some(view)),
        Some(None) => {
            problems.add("as", "invalid");
            None
        }
    });
    problems.check()?;
    let (Some(grant), Some(view)) = (grant, view) else {
        return Err(ApiError::validation(crate::error::FieldErrors::new()));
    };
    let consumed = pastes::consume(&st, &call.ctx, &id, grant.as_deref()).await?;
    let content = pastes::render(&st, &consumed.raw.meta, consumed.raw.content, view).await;
    Ok(ok(&ConsumedBody {
        paste: PasteOut::of(
            &consumed.raw.meta,
            &call.ctx,
            &ranks_of(&st, [&consumed.raw.meta]).await,
        ),
        viewer: consumed.raw.viewer,
        content: &content,
        grant: &consumed.grant,
    }))
}

async fn delete_paste(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let mut obj = Obj::parse(&call.body)?;
    let token = obj.nullable_string("delete_token");
    obj.finish().check()?;
    let token = token.ok_or_else(|| ApiError::field("delete_token", "required"))?;
    pastes::delete(&st, &call.ctx, &id, token.as_deref()).await?;
    Ok(no_content())
}

#[derive(Serialize)]
struct CommentBody<'a> {
    comment: CommentOut<'a>,
}

async fn delete_comment(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    social::delete_own_comment(&st, &call.ctx, id).await?;
    Ok(no_content())
}

#[derive(Serialize)]
struct HomeBody<'a> {
    pinned: Vec<PasteOut<'a>>,
    recent: Vec<PasteOut<'a>>,
}

async fn home(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let (pinned, recent) = pastes::home(&st, &call.ctx).await?;
    let ranks = ranks_of(&st, pinned.iter().chain(&recent)).await;
    Ok(ok(&HomeBody {
        pinned: pinned
            .iter()
            .map(|m| PasteOut::of(m, &call.ctx, &ranks))
            .collect(),
        recent: recent
            .iter()
            .map(|m| PasteOut::of(m, &call.ctx, &ranks))
            .collect(),
    }))
}

async fn archive(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = pastes::archive(&st, &call.ctx, call.query).await?;
    let ranks = ranks_of(&st, &page.items).await;
    Ok(ok(&paste_page(&page.items, next, &call.ctx, &ranks)))
}

#[derive(Serialize)]
struct SearchBody<'a> {
    query: &'a str,
    mode: &'static str,
    items: Vec<SearchItemOut<'a>>,
    next: Option<&'a str>,
}

async fn search(State(st): State<AppState>, call: Call) -> Result<Response> {
    let results = search_service::search(&st, &call.ctx, call.query).await?;
    let ranks = ranks_of(&st, results.page.items.iter().map(|hit| &hit.meta)).await;
    let mode = results.page.mode.as_str();
    Ok(ok(&SearchBody {
        query: &results.query,
        mode,
        items: results
            .page
            .items
            .iter()
            .zip(&results.snippets)
            .map(|(hit, snippet)| SearchItemOut {
                paste: PasteOut::of(&hit.meta, &call.ctx, &ranks),
                snippet: snippet.as_deref(),
                matched: mode,
            })
            .collect(),
        next: results.next.as_deref(),
    }))
}

async fn user_pastes(
    State(st): State<AppState>,
    UuidPath(owner): UuidPath,
    call: Call,
) -> Result<Response> {
    let (page, next) = pastes::user_pastes(&st, &call.ctx, UserId(owner), call.query, 50).await?;
    let ranks = ranks_of(&st, &page.items).await;
    let metas: Vec<&doxland_store::PasteMeta> = page.items.iter().collect();
    let keyring = crate::e2e::keyring(&st, &call.ctx, &metas).await;
    Ok(ok(&OwnPageOut {
        items: page
            .items
            .iter()
            .map(|meta| OwnPasteOut {
                paste: PasteOut::of(meta, &call.ctx, &ranks),
                keyring: keyring.of(&meta.id),
            })
            .collect(),
        next,
    }))
}

#[derive(Serialize)]
pub(super) struct OwnPasteOut<'a> {
    #[serde(flatten)]
    pub(super) paste: PasteOut<'a>,
    #[serde(flatten)]
    pub(super) keyring: Option<&'a crate::e2e::KeyringOut>,
}

#[derive(Serialize)]
struct OwnPageOut<'a> {
    items: Vec<OwnPasteOut<'a>>,
    next: Option<String>,
}

#[derive(Serialize)]
struct StatsBody {
    active_pastes: i64,
    pastes_last_24h: i64,
}

async fn stats(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let stats = pastes::stats(&st).await?;
    Ok(ok(&StatsBody {
        active_pastes: stats.active_pastes,
        pastes_last_24h: stats.pastes_last_24h,
    }))
}

#[derive(Debug, Serialize)]
pub struct LanguagesBody {
    pub languages: Vec<LanguageOut>,
}

async fn languages(call: Call) -> Result<Response> {
    call.query.finish()?;
    Ok(ok(&LanguagesBody {
        languages: crate::model::languages(),
    }))
}

#[derive(Serialize)]
struct ReportCreatedBody {
    report: ReportStub,
}

#[derive(Serialize)]
struct ReportStub {
    id: uuid::Uuid,
    status: &'static str,
}

async fn create_report(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let report = social::create_report(&st, &call.ctx, &call.body).await?;
    Ok(created(&ReportCreatedBody {
        report: ReportStub {
            id: report.id,
            status: report.status.as_str(),
        },
    }))
}

#[derive(Debug, Serialize)]
pub struct ChallengeBody {
    pub challenge: String,
    pub bits: u8,
    pub expires_at: String,
}

pub fn challenge_body(challenge: crate::pow::Challenge) -> Result<ChallengeBody> {
    let expires_at = time::OffsetDateTime::from_unix_timestamp(challenge.exp)
        .map_err(|_| ApiError::internal())?;
    Ok(ChallengeBody {
        challenge: challenge.text,
        bits: challenge.bits,
        expires_at: timefmt::seconds(expires_at),
    })
}

async fn pow_challenge(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let mut obj = Obj::parse(&call.body)?;
    let scope = obj.string("scope");
    let scope = scope.and_then(|raw| {
        let parsed = Scope::parse(&raw);
        if parsed.is_none() {
            obj.fail("scope", "invalid");
        }
        parsed
    });
    obj.finish().check()?;
    let scope = scope.ok_or_else(|| ApiError::field("scope", "required"))?;
    let challenge = pow_service::challenge(&st, &call.ctx, scope).await?;
    Ok(ok(&challenge_body(challenge)?))
}

#[derive(Serialize)]
struct ValidBody {
    valid: bool,
}

async fn pow_verify(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let mut obj = Obj::parse(&call.body)?;
    let scope = obj.string("scope");
    let challenge = obj.string("challenge");
    let nonce = obj.string("nonce");
    if scope
        .as_deref()
        .is_some_and(|s| s != Scope::Register.as_str())
    {
        obj.fail("scope", "invalid");
    }
    obj.finish().check()?;
    let (Some(challenge), Some(nonce)) = (challenge, nonce) else {
        return Err(ApiError::validation(crate::error::FieldErrors::new()));
    };
    if challenge.len() > 128 || nonce.len() > 20 {
        return Err(ApiError::pow_invalid());
    }
    pow_service::consume(
        &st,
        &call.ctx,
        Scope::Register,
        &Solution { challenge, nonce },
    )
    .await?;
    Ok(ok(&ValidBody { valid: true }))
}

#[derive(Serialize)]
struct KeysBody<'a> {
    items: Vec<ApiKeyOut<'a>>,
}

#[derive(Serialize)]
struct KeyCreatedBody<'a> {
    api_key: ApiKeyOut<'a>,
    key: &'a str,
}

async fn list_api_keys(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let keys = account::list(&st, &call.ctx).await?;
    Ok(ok(&KeysBody {
        items: keys.iter().map(ApiKeyOut::new).collect(),
    }))
}

async fn create_api_key(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let (key, secret) = account::create(&st, &call.ctx, &call.body).await?;
    Ok(created(&KeyCreatedBody {
        api_key: ApiKeyOut::new(&key),
        key: &secret,
    }))
}

async fn revoke_api_key(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    account::revoke(&st, &call.ctx, id).await?;
    Ok(no_content())
}

#[derive(Serialize)]
struct ScanBody<'a> {
    paste_id: &'a str,
    revision: i32,
    blob_hash: String,
    status: &'static str,
    visibility: &'static str,
    kind: Option<&'static str>,
    title: &'a str,
    title_tag: String,
    content_tag: String,
    content: &'a str,
    blocklist: serde_json::Value,
}

async fn scanner_paste(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    mut call: Call,
) -> Result<Response> {
    let revision = scanner::revision_param(&mut call.query)?;
    call.query.finish()?;
    let target = scanner::target(&st, &id, revision).await?;
    Ok(ok(&ScanBody {
        paste_id: target.target.paste_id.as_str(),
        revision: target.target.revision,
        blob_hash: target.target.blob_hash.to_hex(),
        status: target.target.status.as_str(),
        visibility: target.target.visibility.as_str(),
        kind: target.target.kind.map(doxland_store::Kind::as_str),
        title: &target.target.title,
        title_tag: hex::encode(target.target.title_tag),
        content_tag: hex::encode(target.target.content_tag),
        content: &target.target.content,
        blocklist: scanner::blocklist_object(&target),
    }))
}

#[derive(Serialize)]
struct FlagCreatedBody<'a> {
    flag: FlagOut<'a>,
    created: bool,
}

async fn scanner_flag(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    Ok(match scanner::add_flag(&st, &call.body).await? {
        FlagInsert::Created(flag) => created(&FlagCreatedBody {
            flag: FlagOut::new(&flag),
            created: true,
        }),
        FlagInsert::Duplicate(flag) => ok(&FlagCreatedBody {
            flag: FlagOut::new(&flag),
            created: false,
        }),
    })
}

pub(crate) fn staff_out<'a>(paste: &'a StaffPaste, ranks: &Ranks) -> PasteOut<'a> {
    PasteOut::staff(&paste.meta, paste.has_creator_ip, ranks)
}

pub(crate) fn staff_ranks<'a>(
    st: &'a AppState,
    pastes: impl IntoIterator<Item = &'a StaffPaste>,
) -> impl std::future::Future<Output = Ranks> + Send + 'a {
    ranks_of(st, pastes.into_iter().map(|paste| &paste.meta))
}

pub(crate) fn comment_ranks<'a>(
    st: &'a AppState,
    comments: &[doxland_store::Comment],
) -> impl std::future::Future<Output = Ranks> + Send + 'a {
    ranks_for(
        st,
        comments.iter().map(|comment| comment.author_id).collect(),
    )
}

#[derive(Serialize)]
struct ModStatsBody {
    active_pastes: i64,
    pastes_last_24h: i64,
    hidden_pastes: i64,
    removed_pastes: i64,
    open_reports: i64,
    open_flags: i64,
    active_bans: i64,
    blocked_hashes: i64,
    open_appeals: i64,
    hidden_collections: i64,
    channel_restrictions: i64,
}

async fn mod_stats(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let s = moderation::stats(&st).await?;
    Ok(ok(&ModStatsBody {
        active_pastes: s.active_pastes,
        pastes_last_24h: s.pastes_last_24h,
        hidden_pastes: s.hidden_pastes,
        removed_pastes: s.removed_pastes,
        open_reports: s.open_reports,
        open_flags: s.open_flags,
        active_bans: s.active_bans,
        blocked_hashes: s.blocked_hashes,
        open_appeals: s.open_appeals,
        hidden_collections: s.hidden_collections,
        channel_restrictions: s.channel_restrictions,
    }))
}

async fn mod_pastes(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (items, next) = moderation::pastes(&st, call.query).await?;
    let ranks = staff_ranks(&st, &items).await;
    Ok(ok(&PageOut {
        items: items.iter().map(|paste| staff_out(paste, &ranks)).collect(),
        next,
    }))
}

#[derive(Serialize)]
#[serde(untagged)]
enum PreviewOut<'a> {
    Plain(&'a crate::preview::Plain),
    Encrypted { mode: &'static str },
}

#[derive(Serialize)]
pub(crate) struct FlagDetailOut<'a> {
    #[serde(flatten)]
    flag: FlagOut<'a>,
    revisions: &'a [i32],
}

pub(crate) fn flag_detail(flag: &FlagWithRevisions) -> FlagDetailOut<'_> {
    FlagDetailOut {
        flag: FlagOut::new(&flag.flag),
        revisions: &flag.revisions,
    }
}

#[derive(Serialize)]
struct ModPasteBody<'a> {
    paste: PasteOut<'a>,
    preview: Option<PreviewOut<'a>>,
    reports: Vec<ReportOut<'a>>,
    flags: Vec<FlagDetailOut<'a>>,
    revisions: Vec<RevisionOut<'a>>,
    notes: Vec<NoteOut<'a>>,
    appeal: Option<AppealOut<'a>>,
}

async fn mod_paste(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let detail = Box::pin(moderation::paste(&st, &call.ctx, &id)).await?;
    let ranks = staff_ranks(&st, [&detail.paste]).await;
    let channel = crate::service::traced(&st).channel_state(&id).await?;
    Ok(ok(&ModPasteBody {
        paste: staff_out(&detail.paste, &ranks).with_channel(channel),
        preview: detail.preview.as_ref().map(|preview| match preview {
            Preview::Plain(lines) => PreviewOut::Plain(lines),
            Preview::Encrypted => PreviewOut::Encrypted { mode: "encrypted" },
        }),
        reports: detail.reports.iter().map(ReportOut::new).collect(),
        flags: detail.flags.iter().map(flag_detail).collect(),
        revisions: detail
            .revisions
            .iter()
            .map(|revision| RevisionOut::new(revision, true))
            .collect(),
        notes: detail.notes.iter().map(NoteOut::new).collect(),
        appeal: detail
            .appeal
            .as_ref()
            .map(|appeal| AppealOut::new(appeal, true)),
    }))
}

async fn moderate(
    st: &AppState,
    id: &doxland_store::PasteId,
    call: Call,
    action: PasteModAction,
) -> Result<Response> {
    call.query.finish()?;
    let paste = moderation::moderate(st, &call.ctx, id, action, &call.body).await?;
    let ranks = staff_ranks(st, [&paste]).await;
    Ok(ok(&PasteBody {
        paste: staff_out(&paste, &ranks),
    }))
}

async fn mod_hide(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    moderate(&st, &id, call, PasteModAction::Hide).await
}

async fn mod_remove(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    moderate(&st, &id, call, PasteModAction::Remove).await
}

async fn mod_restore(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    moderate(&st, &id, call, PasteModAction::Restore).await
}

async fn mod_purge(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    moderate(&st, &id, call, PasteModAction::Purge).await
}

async fn mod_pin(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    moderation::pin(&st, &call.ctx, &id, true).await?;
    Ok(no_content())
}

async fn mod_unpin(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    moderation::pin(&st, &call.ctx, &id, false).await?;
    Ok(no_content())
}

#[derive(Serialize)]
struct BlockEntryOut<'a> {
    #[serde(flatten)]
    entry: BlockedOut<'a>,
    existing: bool,
}

#[derive(Serialize)]
struct EntriesBody<'a> {
    entries: Vec<BlockEntryOut<'a>>,
}

async fn mod_block(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let entries = moderation::block(&st, &call.ctx, &id, &call.body).await?;
    Ok(created(&EntriesBody {
        entries: entries
            .iter()
            .map(|(entry, existing)| BlockEntryOut {
                entry: BlockedOut::new(entry),
                existing: *existing,
            })
            .collect(),
    }))
}

#[derive(Serialize)]
struct BanBody<'a> {
    ban: BanOut<'a>,
}

async fn mod_ban_creator(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let ban = moderation::ban_creator(&st, &call.ctx, &id, &call.body).await?;
    Ok(created(&BanBody {
        ban: BanOut::new(&ban),
    }))
}

async fn mod_comment(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let comment = moderation::comment(&st, id).await?;
    let ranks = comment_ranks(&st, std::slice::from_ref(&comment)).await;
    Ok(ok(&CommentBody {
        comment: CommentOut::new(&comment, &ranks),
    }))
}

async fn moderate_comment(
    st: &AppState,
    id: uuid::Uuid,
    call: Call,
    action: CommentModAction,
) -> Result<Response> {
    call.query.finish()?;
    let comment = moderation::moderate_comment(st, &call.ctx, id, action, &call.body).await?;
    let ranks = comment_ranks(st, std::slice::from_ref(&comment)).await;
    Ok(ok(&CommentBody {
        comment: CommentOut::new(&comment, &ranks),
    }))
}

async fn mod_comment_hide(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    moderate_comment(&st, id, call, CommentModAction::Hide).await
}

async fn mod_comment_restore(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    moderate_comment(&st, id, call, CommentModAction::Restore).await
}

async fn mod_comment_delete(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    moderate_comment(&st, id, call, CommentModAction::Delete).await
}

async fn mod_reports(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = moderation::reports(&st, call.query).await?;
    Ok(ok(&PageOut {
        items: page.items.iter().map(ReportOut::new).collect(),
        next,
    }))
}

#[derive(Serialize)]
struct ReportBody<'a> {
    report: ReportOut<'a>,
}

#[derive(Serialize)]
struct ReportDetailBody<'a> {
    report: ReportOut<'a>,
    paste: Option<PasteOut<'a>>,
    collection: Option<CollectionOut<'a>>,
    review_token: Option<&'a str>,
}

async fn mod_report(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let detail = moderation::report(&st, &call.ctx, id).await?;
    let ranks = ranks_for(
        &st,
        detail
            .paste
            .iter()
            .filter_map(|paste| paste.meta.owner_id)
            .chain(detail.collection.iter().map(|c| c.owner_id))
            .collect(),
    )
    .await;
    Ok(ok(&ReportDetailBody {
        report: ReportOut::new(&detail.report),
        paste: detail.paste.as_ref().map(|paste| staff_out(paste, &ranks)),
        collection: detail
            .collection
            .as_ref()
            .map(|collection| CollectionOut::new(collection, &ranks)),
        review_token: detail.review_token.as_ref().map(|token| token.as_str()),
    }))
}

async fn mod_resolve_report(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let report = moderation::resolve_report(&st, &call.ctx, id, &call.body).await?;
    Ok(ok(&ReportBody {
        report: ReportOut::new(&report),
    }))
}

async fn mod_flags(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = moderation::flags(&st, call.query).await?;
    Ok(ok(&PageOut {
        items: page.items.iter().map(FlagOut::new).collect(),
        next,
    }))
}

#[derive(Serialize)]
struct FlagBody<'a> {
    flag: FlagOut<'a>,
}

#[derive(Serialize)]
struct FlagDetailBody<'a> {
    flag: FlagDetailOut<'a>,
    paste: Option<PasteOut<'a>>,
}

async fn mod_flag(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let (flag, paste) = moderation::flag(&st, id).await?;
    let ranks = staff_ranks(&st, paste.iter()).await;
    Ok(ok(&FlagDetailBody {
        flag: flag_detail(&flag),
        paste: paste.as_ref().map(|paste| staff_out(paste, &ranks)),
    }))
}

async fn mod_resolve_flag(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let flag = moderation::resolve_flag(&st, &call.ctx, id, &call.body).await?;
    Ok(ok(&FlagBody {
        flag: FlagOut::new(&flag),
    }))
}

async fn mod_blocklist(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = moderation::blocklist(&st, &call.ctx, call.query).await?;
    Ok(ok(&PageOut {
        items: page.items.iter().map(BlockedOut::new).collect(),
        next,
    }))
}

#[derive(Serialize)]
struct EntryBody<'a> {
    entry: BlockedOut<'a>,
}

async fn mod_blocklist_add(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let entry = moderation::add_blocklist(&st, &call.ctx, &call.body).await?;
    Ok(created(&EntryBody {
        entry: BlockedOut::new(&entry),
    }))
}

async fn mod_blocklist_delete(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    moderation::remove_blocklist(&st, &call.ctx, id, &call.body).await?;
    Ok(no_content())
}

async fn mod_bans(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = moderation::bans(&st, &call.ctx, call.query).await?;
    Ok(ok(&PageOut {
        items: page.items.iter().map(BanOut::new).collect(),
        next,
    }))
}

async fn mod_ban_add(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let ban = moderation::add_ban(&st, &call.ctx, &call.body).await?;
    Ok(created(&BanBody {
        ban: BanOut::new(&ban),
    }))
}

async fn mod_ban_lift(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let ban = moderation::lift_ban(&st, &call.ctx, id, &call.body).await?;
    Ok(ok(&BanBody {
        ban: BanOut::new(&ban),
    }))
}

#[derive(Serialize)]
struct LiftedBody {
    lifted: u64,
}

async fn mod_ban_lift_subject(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let lifted = moderation::lift_subject(&st, &call.ctx, &call.body).await?;
    Ok(ok(&LiftedBody { lifted }))
}

#[derive(Serialize)]
struct JobBody<'a> {
    job: JobOut<'a>,
}

async fn mod_jobs(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = job_service::list(&st, &call.ctx, call.query).await?;
    Ok(ok(&PageOut {
        items: page.items.iter().map(JobOut::new).collect(),
        next,
    }))
}

async fn mod_job_retry(
    State(st): State<AppState>,
    JobPath(id): JobPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let job = job_service::retry(&st, &call.ctx, id).await?;
    Ok(ok(&JobBody {
        job: JobOut::new(&job),
    }))
}

#[derive(Serialize)]
struct AuditBody<'a> {
    items: Vec<AuditOut<'a>>,
    next_before: Option<i64>,
}

async fn mod_audit(State(st): State<AppState>, call: Call) -> Result<Response> {
    let page = moderation::audit(&st, &call.ctx, call.query).await?;
    Ok(ok(&AuditBody {
        items: page.items.iter().map(AuditOut::new).collect(),
        next_before: page.next_before,
    }))
}

#[derive(Serialize)]
struct VerifyBody {
    ok: bool,
    checked: i64,
    first_bad_seq: Option<i64>,
}

async fn mod_audit_verify(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let result = moderation::verify_audit(&st, &call.ctx).await?;
    Ok(ok(&VerifyBody {
        ok: result.ok,
        checked: result.checked,
        first_bad_seq: result.first_bad_seq,
    }))
}

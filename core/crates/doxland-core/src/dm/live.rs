use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, HttpBody};
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use bytes::Bytes;
use doxland_store::UserId;
use http::{HeaderMap, HeaderValue, StatusCode, header};
use hyper::body::{Frame, SizeHint};
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{Notify, broadcast, mpsc};
use uuid::Uuid;

use super::wire::{done, ids_subkey, object, uuid_member};
use crate::api::events::hub::{Admission, Audience, Event};
use crate::crypto::{b64url, hmac_sha256, random_bytes};
use crate::error::{ApiError, json_response};
use crate::service::{Call, limit_actor, now, traced};
use crate::state::AppState;

pub const TOKEN_SECONDS: u64 = 600;
pub const STREAM_MAX: Duration = Duration::from_mins(10);
pub const CHECK_EVERY: Duration = Duration::from_secs(15);
pub const KEEPALIVE_EVERY: Duration = Duration::from_secs(25);
const TOKEN_CHARS: usize = 43;
const FAMILY: &str = "doxland:core:live";
const RECORD_LEN: usize = 32;

struct Registry {
    waiters: Mutex<HashMap<Uuid, Arc<Notify>>>,
}

static REGISTRY: LazyLock<Registry> = LazyLock::new(|| Registry {
    waiters: Mutex::new(HashMap::new()),
});

fn waiter(device: Uuid) -> Arc<Notify> {
    let mut waiters = REGISTRY
        .waiters
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    Arc::clone(waiters.entry(device).or_default())
}

fn release(device: Uuid, notify: &Arc<Notify>) {
    let mut waiters = REGISTRY
        .waiters
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if waiters
        .get(&device)
        .is_some_and(|found| Arc::ptr_eq(found, notify) && Arc::strong_count(found) <= 2)
    {
        waiters.remove(&device);
    }
}

pub fn wake(devices: &[Uuid]) {
    let waiters = REGISTRY
        .waiters
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    for device in devices {
        if let Some(found) = waiters.get(device) {
            found.notify_waiters();
        }
    }
}

pub fn forget(devices: &[Uuid]) {
    wake(devices);
}

async fn token_tag(st: &AppState, token: &[u8; 32]) -> Result<[u8; 16], ApiError> {
    let ids = st.store.keys().core_ids().await?;
    let key = ids_subkey(st, "live-token", ids.version()).await?;
    let full = hmac_sha256(&key, &[b"doxland-live-token-v1\0", token]);
    let mut out = [0u8; 16];
    out.copy_from_slice(&full[..16]);
    Ok(out)
}

fn cache_key(st: &AppState, tag: &[u8; 16]) -> String {
    st.valkey.key(&format!("live:{}", hex::encode(tag)))
}

pub async fn mint(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let user = call.ctx.user_id().ok_or_else(ApiError::forbidden)?;
    let mut obj = object(&call.body)?;
    let device = uuid_member(&mut obj, "device")?;
    done(&obj)?;
    limit_actor(&st, &call.ctx, crate::ratelimit::Class::DmFetch).await?;
    let known = traced(&st)
        .dm()
        .devices(user)
        .await?
        .iter()
        .any(|row| row.device_id == device);
    if !known {
        return Err(super::wire::refusal_error(
            doxland_store::dm::Refusal::DeviceRemoved,
        ));
    }
    let token: [u8; 32] = random_bytes();
    let tag = token_tag(&st, &token).await?;
    let mut record = [0u8; RECORD_LEN];
    record[..16].copy_from_slice(user.0.as_bytes());
    record[16..].copy_from_slice(device.as_bytes());
    let row = hex::encode(tag);
    let sealed = crate::keys::seal_cached(st.store.keys(), FAMILY, &row, &record)
        .await
        .ok_or_else(ApiError::sealed)?;
    st.valkey
        .set_bytes_ex("live_token", &cache_key(&st, &tag), &sealed, TOKEN_SECONDS)
        .await?;
    let expires = now() + time::Duration::seconds(i64::try_from(TOKEN_SECONDS).unwrap_or(600));
    metrics::counter!("doxland_core_dm_live_tokens_total").increment(1);
    let mut response = json_response(
        StatusCode::CREATED,
        &json!({"token": b64url(&token), "expires_at": crate::timefmt::seconds(expires)}),
    );
    response
        .headers_mut()
        .insert("x-doxland-compress", HeaderValue::from_static("no"));
    Ok(response)
}

fn bearer(headers: &HeaderMap) -> Option<[u8; 32]> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    let text = value.to_str().ok()?.strip_prefix("Bearer ")?;
    if text.len() != TOKEN_CHARS {
        return None;
    }
    let raw = crate::crypto::b64url_decode(text)?;
    (b64url(&raw) == text)
        .then(|| raw.try_into().ok())
        .flatten()
}

async fn resolve(st: &AppState, token: &[u8; 32]) -> Option<(UserId, Uuid)> {
    let tag = token_tag(st, token).await.ok()?;
    let sealed = st
        .valkey
        .get_bytes("live_token", &cache_key(st, &tag))
        .await
        .ok()??;
    let opened = crate::keys::open_cached(
        st.store.keys(),
        FAMILY,
        &hex::encode(tag),
        &sealed,
        RECORD_LEN,
    )
    .await?;
    if opened.len() != RECORD_LEN {
        return None;
    }
    let user = Uuid::from_slice(&opened[..16]).ok()?;
    let device = Uuid::from_slice(&opened[16..]).ok()?;
    Some((UserId(user), device))
}

struct LiveBody {
    receiver: mpsc::Receiver<Bytes>,
    _admission: Admission,
}

impl HttpBody for LiveBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        self.receiver
            .poll_recv(cx)
            .map(|item| item.map(|chunk| Ok(Frame::data(chunk))))
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::default()
    }
}

fn event(count: usize, groups: i64) -> Bytes {
    let data: Value = json!({"pending": count, "groups": groups});
    Bytes::from(format!("event: pending\ndata: {data}\n\n"))
}

fn concerns(event: &Event, user: UserId, device: Uuid) -> bool {
    match &event.audience {
        Audience::Device(target) => *target == device,
        Audience::Account(target) => *target == user,
        Audience::Group { members, .. } => members.contains(&user),
        Audience::Everyone => true,
        Audience::Paste(_) | Audience::Live | Audience::Staff | Audience::Session(_) => false,
    }
}

async fn pump(
    st: AppState,
    user: UserId,
    device: Uuid,
    sender: mpsc::Sender<Bytes>,
    mut events: broadcast::Receiver<Arc<Event>>,
) {
    let notify = waiter(device);
    let deadline = tokio::time::Instant::now() + STREAM_MAX;
    let mut last = (usize::MAX, i64::MIN);
    let mut keepalive = tokio::time::Instant::now() + KEEPALIVE_EVERY;
    loop {
        let count = match traced(&st).dm().pending_count(user, device).await {
            Ok(found) => usize::try_from(found).unwrap_or(0),
            Err(_) => break,
        };
        let Ok(groups) = crate::groups::unread_count(&st, user).await else {
            break;
        };
        if (count, groups) != last {
            if sender.send(event(count, groups)).await.is_err() {
                break;
            }
            last = (count, groups);
        }
        let wake_at = (tokio::time::Instant::now() + CHECK_EVERY)
            .min(deadline)
            .min(keepalive);
        let notified = notify.notified();
        tokio::select! {
            () = notified => {}
            () = tokio::time::sleep_until(wake_at) => {}
            received = events.recv() => match received {
                Ok(event) if !concerns(&event, user, device) => continue,
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            },
        }
        let at = tokio::time::Instant::now();
        if at >= deadline {
            break;
        }
        if at >= keepalive {
            if sender
                .send(Bytes::from_static(b": keepalive\n\n"))
                .await
                .is_err()
            {
                break;
            }
            keepalive = at + KEEPALIVE_EVERY;
        }
    }
    release(device, &notify);
    metrics::gauge!("doxland_core_dm_live_streams").decrement(1.0);
}

async fn stream(State(st): State<AppState>, headers: HeaderMap) -> Response {
    let refused = || {
        ApiError::coded(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "The live token is not valid.",
        )
    };
    let Some(token) = bearer(&headers) else {
        return refused().into_response();
    };
    let Some((user, device)) = resolve(&st, &token).await else {
        metrics::counter!("doxland_core_dm_live_refused_total").increment(1);
        return refused().into_response();
    };
    let admission = match st.events.admit(None, Some(user), None) {
        Ok(admission) => admission,
        Err(error) => return error.into_response(),
    };
    let (sender, receiver) = mpsc::channel(8);
    metrics::gauge!("doxland_core_dm_live_streams").increment(1.0);
    tokio::spawn(pump(
        st.clone(),
        user,
        device,
        sender,
        st.events.subscribe(),
    ));
    let mut response = Response::new(Body::new(LiveBody {
        receiver,
        _admission: admission,
    }));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("x-doxland-compress", HeaderValue::from_static("no"));
    response
}

pub fn routes(state: &AppState) -> Router {
    Router::new()
        .route("/dm/live", get(stream))
        .with_state(state.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bearer_tokens_are_exact() {
        let token = [9u8; 32];
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", b64url(&token)))
                .unwrap_or_else(|_| unreachable!()),
        );
        assert_eq!(bearer(&headers), Some(token));
        let mut lower = HeaderMap::new();
        lower.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("bearer {}", b64url(&token)))
                .unwrap_or_else(|_| unreachable!()),
        );
        assert_eq!(bearer(&lower), None);
        let mut twice = headers.clone();
        twice.append(header::AUTHORIZATION, HeaderValue::from_static("Bearer x"));
        assert_eq!(bearer(&twice), None);
        assert_eq!(bearer(&HeaderMap::new()), None);
    }

    #[test]
    fn events_carry_only_counts() {
        let chunk = event(2, 3);
        let text = std::str::from_utf8(&chunk).unwrap_or_default();
        let data = text
            .strip_prefix("event: pending\ndata: ")
            .and_then(|rest| rest.strip_suffix("\n\n"))
            .unwrap_or_default();
        let parsed: Value = serde_json::from_str(data).unwrap_or_default();
        assert_eq!(parsed, json!({"pending": 2, "groups": 3}));
    }

    #[test]
    fn hub_events_wake_only_the_streams_they_concern() {
        let user = UserId(Uuid::from_u128(1));
        let device = Uuid::from_u128(2);
        let event = |audience| Event {
            seq: 1,
            at: std::time::Instant::now(),
            name: "dm.message",
            data: json!({}),
            audience,
            coalesce: None,
        };
        assert!(concerns(&event(Audience::Device(device)), user, device));
        assert!(!concerns(
            &event(Audience::Device(Uuid::from_u128(3))),
            user,
            device
        ));
        assert!(concerns(&event(Audience::Account(user)), user, device));
        assert!(concerns(
            &event(Audience::Group {
                gid: Uuid::from_u128(4),
                members: Arc::from(vec![user])
            }),
            user,
            device
        ));
        assert!(!concerns(&event(Audience::Live), user, device));
        assert!(concerns(&event(Audience::Everyone), user, device));
    }

    #[tokio::test]
    async fn wakes_reach_registered_waiters() {
        let device = Uuid::from_u128(77);
        let notify = waiter(device);
        let waiting = notify.notified();
        wake(&[device]);
        tokio::time::timeout(Duration::from_secs(1), waiting)
            .await
            .unwrap_or_else(|_| unreachable!());
        release(device, &notify);
    }
}

use std::collections::{BTreeMap, BTreeSet};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, HttpBody};
use axum::extract::State;
use axum::response::Response;
use bytes::Bytes;
use doxland_store::UserId;
use http::{HeaderMap, HeaderValue, header};
use hyper::body::{Frame, SizeHint};
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{broadcast, mpsc};

use super::hub::{Admission, Audience, Event};
use super::token::{self, Record};
use super::topic::Topic;
use crate::error::ApiError;
use crate::principal::{Ctx, Principal, RateSlot, Surface, UserPrincipal};
use crate::service::{Call, now};
use crate::state::AppState;

pub const QUEUE_FRAMES: usize = 64;
pub const STREAM_LIFE: Duration = Duration::from_mins(10);
pub const CHECK_EVERY: Duration = Duration::from_secs(15);
pub const KEEPALIVE_EVERY: Duration = Duration::from_secs(25);
pub const DRAIN_TIMEOUT: Duration = Duration::from_secs(30);
pub const RETRY_MS: u64 = 1000;
pub const BATCH_MAX: usize = 64;
const LAST_EVENT_ID: &str = "last-event-id";

struct StreamBody {
    receiver: mpsc::Receiver<Bytes>,
    _admission: Admission,
}

impl HttpBody for StreamBody {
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

pub fn frame(id: Option<&str>, name: &str, data: &Value) -> Bytes {
    let mut text = String::with_capacity(64);
    if let Some(id) = id {
        text.push_str("id: ");
        text.push_str(id);
        text.push('\n');
    }
    text.push_str("event: ");
    text.push_str(name);
    text.push_str("\ndata: ");
    text.push_str(&data.to_string());
    text.push_str("\n\n");
    Bytes::from(text)
}

fn names(topics: &BTreeSet<Topic>) -> Vec<String> {
    topics.iter().map(Topic::name).collect()
}

fn last_event_id(headers: &HeaderMap) -> Option<String> {
    let mut values = headers.get_all(LAST_EVENT_ID).iter();
    let value = values.next()?;
    if values.next().is_some() || value.len() > 64 {
        return Some(String::new());
    }
    Some(value.to_str().unwrap_or_default().to_owned())
}

fn reader(ctx: &Ctx) -> Ctx {
    Ctx {
        principal: ctx.principal.clone(),
        ip: ctx.ip,
        origin: ctx.origin.clone(),
        onion: ctx.onion,
        surface: Surface::Internal,
        rate: RateSlot::default(),
        page: None,
    }
}

struct Pump {
    st: AppState,
    record: Record,
    ctx: Ctx,
    topics: BTreeSet<Topic>,
    sender: mpsc::Sender<Bytes>,
    counts: Option<Value>,
}

enum Sent {
    Kept,
    Closed,
}

impl Pump {
    async fn send(&self, bytes: Bytes) -> Sent {
        match tokio::time::timeout(DRAIN_TIMEOUT, self.sender.send(bytes)).await {
            Ok(Ok(())) => Sent::Kept,
            Ok(Err(_)) => Sent::Closed,
            Err(_) => {
                metrics::counter!("doxland_core_events_dropped_total", "reason" => "slow_client")
                    .increment(1);
                Sent::Closed
            }
        }
    }

    fn device_topics(&self) -> Vec<uuid::Uuid> {
        self.topics
            .iter()
            .filter_map(|topic| match topic {
                Topic::Device(device) => Some(*device),
                _ => None,
            })
            .collect()
    }

    fn frames_for(&self, event: &Event) -> Vec<Bytes> {
        let id = self.st.events.id_of(event.seq);
        let wanted = |topic: Topic| self.topics.contains(&topic);
        match &event.audience {
            Audience::Account(user) if self.record.account == Some(*user) && wanted(Topic::Me) => {
                vec![frame(Some(&id), event.name, &event.data)]
            }
            Audience::Device(device) if wanted(Topic::Device(*device)) => {
                vec![frame(Some(&id), event.name, &event.data)]
            }
            Audience::Paste(paste) if wanted(Topic::Paste(paste.clone())) => {
                vec![frame(Some(&id), event.name, &event.data)]
            }
            Audience::Live if wanted(Topic::Live) => {
                vec![frame(Some(&id), event.name, &event.data)]
            }
            Audience::Staff if wanted(Topic::Staff) => {
                vec![frame(Some(&id), event.name, &event.data)]
            }
            Audience::Group { members, .. } => {
                let member = self
                    .record
                    .account
                    .is_some_and(|account| members.contains(&account));
                if !member {
                    return Vec::new();
                }
                self.device_topics()
                    .into_iter()
                    .map(|device| {
                        let mut data = event.data.clone();
                        if let Some(map) = data.as_object_mut() {
                            map.insert(
                                "device".to_owned(),
                                Value::String(device.hyphenated().to_string()),
                            );
                        }
                        frame(Some(&id), event.name, &data)
                    })
                    .collect()
            }
            Audience::Everyone => {
                vec![frame(
                    None,
                    "reset",
                    &json!({"topics": names(&self.topics)}),
                )]
            }
            Audience::Account(_)
            | Audience::Device(_)
            | Audience::Paste(_)
            | Audience::Live
            | Audience::Staff
            | Audience::Session(_) => Vec::new(),
        }
    }

    async fn deliver(&mut self, batch: Vec<Arc<Event>>) -> Sent {
        let mut newest: BTreeMap<String, u64> = BTreeMap::new();
        for event in &batch {
            if let Some(key) = &event.coalesce {
                newest.insert(key.clone(), event.seq);
            }
        }
        for event in batch {
            if let Some(key) = &event.coalesce
                && newest.get(key) != Some(&event.seq)
            {
                metrics::counter!("doxland_core_events_dropped_total", "reason" => "coalesced")
                    .increment(1);
                continue;
            }
            if let Audience::Session(session) = event.audience
                && self.record.session == Some(session)
            {
                for topic in names(&self.topics) {
                    if let Sent::Closed = self
                        .send(frame(
                            None,
                            "topic_closed",
                            &json!({"topic": topic, "reason": "session"}),
                        ))
                        .await
                    {
                        return Sent::Closed;
                    }
                }
                return Sent::Closed;
            }
            if event.name == "inbox.count" {
                self.counts = Some(event.data.clone());
            }
            for bytes in self.frames_for(&event) {
                metrics::counter!("doxland_core_events_delivered_total", "type" => event.name)
                    .increment(1);
                if let Sent::Closed = self.send(bytes).await {
                    return Sent::Closed;
                }
            }
        }
        Sent::Kept
    }

    async fn recheck(&mut self) -> Sent {
        if token::revoked(&self.st, &self.record).await {
            for topic in names(&self.topics) {
                if let Sent::Closed = self
                    .send(frame(
                        None,
                        "topic_closed",
                        &json!({"topic": topic, "reason": "session"}),
                    ))
                    .await
                {
                    return Sent::Closed;
                }
            }
            return Sent::Closed;
        }
        let mut closed = Vec::new();
        for topic in &self.topics {
            if matches!(topic, Topic::Paste(_) | Topic::Device(_))
                && !token::allowed(&self.st, &self.ctx, topic)
                    .await
                    .unwrap_or(true)
            {
                closed.push(topic.clone());
            }
        }
        for topic in closed {
            self.topics.remove(&topic);
            if let Sent::Closed = self
                .send(frame(
                    None,
                    "topic_closed",
                    &json!({"topic": topic.name(), "reason": "access"}),
                ))
                .await
            {
                return Sent::Closed;
            }
        }
        if self.topics.contains(&Topic::Me)
            && let Some(user) = self.record.account
            && let Ok(counts) = crate::service::counts::of(&self.st, user).await
            && let Ok(value) = serde_json::to_value(counts)
            && self.counts.as_ref() != Some(&value)
        {
            self.counts = Some(value.clone());
            return self.send(frame(None, "inbox.count", &value)).await;
        }
        Sent::Kept
    }
}

async fn pump(mut pump: Pump, mut events: broadcast::Receiver<Arc<Event>>, resume: Option<String>) {
    let mut resumed = false;
    let mut gap = false;
    if let Some(text) = resume {
        match pump
            .st
            .events
            .parse_id(&text)
            .and_then(|seq| pump.st.events.since(seq))
        {
            Some(replay) => {
                resumed = true;
                let ready = frame(
                    None,
                    "ready",
                    &json!({"topics": names(&pump.topics), "resumed": true, "server_time": crate::timefmt::seconds(now())}),
                );
                if let Sent::Closed = pump.send(ready).await {
                    return;
                }
                if let Sent::Closed = pump.deliver(replay).await {
                    return;
                }
            }
            None => gap = true,
        }
    }
    if !resumed {
        let ready = frame(
            None,
            "ready",
            &json!({"topics": names(&pump.topics), "resumed": false, "server_time": crate::timefmt::seconds(now())}),
        );
        if let Sent::Closed = pump.send(ready).await {
            return;
        }
        if gap {
            let reset = frame(None, "reset", &json!({"topics": names(&pump.topics)}));
            if let Sent::Closed = pump.send(reset).await {
                return;
            }
        }
    }
    let started = tokio::time::Instant::now();
    let deadline = started + STREAM_LIFE;
    let mut check = started + CHECK_EVERY;
    let mut keepalive = started + KEEPALIVE_EVERY;
    loop {
        if pump.topics.is_empty() {
            break;
        }
        tokio::select! {
            received = events.recv() => {
                let mut batch = Vec::new();
                match received {
                    Ok(event) => batch.push(event),
                    Err(RecvError::Lagged(_)) => {
                        metrics::counter!("doxland_core_events_dropped_total", "reason" => "lagged").increment(1);
                        let reset = frame(None, "reset", &json!({"topics": names(&pump.topics)}));
                        if let Sent::Closed = pump.send(reset).await {
                            return;
                        }
                        continue;
                    }
                    Err(RecvError::Closed) => break,
                }
                while batch.len() < BATCH_MAX {
                    match events.try_recv() {
                        Ok(event) => batch.push(event),
                        Err(_) => break,
                    }
                }
                if let Sent::Closed = pump.deliver(batch).await {
                    return;
                }
            }
            () = tokio::time::sleep_until(check) => {
                check = tokio::time::Instant::now() + CHECK_EVERY;
                if let Sent::Closed = pump.recheck().await {
                    return;
                }
            }
            () = tokio::time::sleep_until(keepalive) => {
                keepalive = tokio::time::Instant::now() + KEEPALIVE_EVERY;
                if let Sent::Closed = pump.send(Bytes::from_static(b": ka\n\n")).await {
                    return;
                }
            }
            () = tokio::time::sleep_until(deadline) => break,
        }
    }
    let bye = frame(None, "bye", &json!({"retry_ms": RETRY_MS}));
    if let Sent::Closed = pump.send(bye).await {
        tracing::debug!(kind = "events_stream", "the stream closed before bye");
    }
}

pub async fn stream(
    State(st): State<AppState>,
    headers: HeaderMap,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let token = token::parse_bearer(&headers).ok_or_else(ApiError::unauthorized)?;
    let (tag, record) = token::resolve(&st, &token)
        .await
        .ok_or_else(ApiError::unauthorized)?;
    if token::revoked(&st, &record).await {
        return Err(ApiError::unauthorized());
    }
    let address = if record.account.is_none() {
        call.ctx.ip
    } else {
        None
    };
    let admission = st.events.admit(Some(tag), record.account, address)?;
    let ctx = match (record.account, record.role) {
        (Some(id), Some(role)) => Ctx {
            principal: Principal::User(UserPrincipal {
                id,
                name: username(&st, id).await?,
                role,
            }),
            ..call.ctx.clone()
        },
        _ => call.ctx.clone(),
    };
    let topics: BTreeSet<Topic> = record.topics.iter().cloned().collect();
    let events = st.events.subscribe();
    let (sender, receiver) = mpsc::channel(QUEUE_FRAMES);
    let resume = last_event_id(&headers);
    tokio::spawn(pump(
        Pump {
            st: st.clone(),
            ctx: reader(&ctx),
            record,
            topics,
            sender,
            counts: None,
        },
        events,
        resume,
    ));
    let mut response = Response::new(Body::new(StreamBody {
        receiver,
        _admission: admission,
    }));
    let out = response.headers_mut();
    out.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    out.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, no-transform"),
    );
    out.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    out.insert("x-accel-buffering", HeaderValue::from_static("no"));
    out.insert("x-doxland-compress", HeaderValue::from_static("no"));
    Ok(response)
}

async fn username(st: &AppState, user: UserId) -> Result<doxland_store::Username, ApiError> {
    let found = crate::service::traced(st)
        .directory_entries(&[user])
        .await?
        .remove(&user)
        .ok_or_else(ApiError::unauthorized)?;
    Ok(found.username)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_follow_the_event_stream_format() {
        let bytes = frame(Some("AAAA"), "inbox.count", &json!({"notifications": 2}));
        assert_eq!(
            std::str::from_utf8(&bytes).unwrap(),
            "id: AAAA\nevent: inbox.count\ndata: {\"notifications\":2}\n\n"
        );
        let bytes = frame(None, "bye", &json!({"retry_ms": 1000}));
        assert!(
            std::str::from_utf8(&bytes)
                .unwrap()
                .starts_with("event: bye\n")
        );
    }

    #[test]
    fn last_event_ids_are_single_and_short() {
        let mut headers = HeaderMap::new();
        assert_eq!(last_event_id(&headers), None);
        headers.insert(LAST_EVENT_ID, HeaderValue::from_static("AAAA"));
        assert_eq!(last_event_id(&headers).as_deref(), Some("AAAA"));
        headers.append(LAST_EVENT_ID, HeaderValue::from_static("BBBB"));
        assert_eq!(last_event_id(&headers).as_deref(), Some(""));
    }
}

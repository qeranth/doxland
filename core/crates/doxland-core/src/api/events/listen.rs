use std::sync::Arc;
use std::time::Duration;

use doxland_store::social::ReactionTarget;
use doxland_store::{PasteId, UserId};
use serde_json::{Value, json};
use sqlx::postgres::PgListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use uuid::Uuid;

use super::hub::Audience;
use crate::model::CountsOut;
use crate::service::traced;
use crate::state::AppState;

pub const CHANNEL: &str = "doxland_api_events";
pub const PAYLOAD_MAX: usize = 1024;
pub const RETRY_AFTER: Duration = Duration::from_secs(2);
pub const GROUP_FANOUT_MAX: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Comment {
        paste: PasteId,
        comment: Uuid,
    },
    Reaction {
        paste: PasteId,
        comment: Option<Uuid>,
    },
    Revision {
        paste: PasteId,
        revision: i64,
    },
    Photo {
        paste: PasteId,
        position: i64,
        state: String,
        owner: Option<UserId>,
    },
    Notification {
        user: UserId,
        id: Uuid,
        kind: String,
    },
    Account {
        user: UserId,
    },
    DirectMessage {
        device: Uuid,
        user: Option<UserId>,
    },
    GroupMessage {
        group: Uuid,
    },
    GroupState {
        group: Uuid,
    },
    Live {
        seq: i64,
    },
    StaffQueue,
}

fn uuid_of(value: &Value, key: &str) -> Option<Uuid> {
    value
        .get(key)
        .and_then(Value::as_str)
        .and_then(crate::validate::lowercase_uuid)
}

fn paste_of(value: &Value) -> Option<PasteId> {
    value
        .get("p")
        .and_then(Value::as_str)
        .and_then(|text| PasteId::parse(text).ok())
}

pub fn parse(payload: &str) -> Option<Notice> {
    if payload.len() > PAYLOAD_MAX {
        return None;
    }
    let value: Value = serde_json::from_str(payload).ok()?;
    let user = |key: &str| uuid_of(&value, key).map(UserId);
    Some(match value.get("t")?.as_str()? {
        "paste.comment" => Notice::Comment {
            paste: paste_of(&value)?,
            comment: uuid_of(&value, "c")?,
        },
        "paste.reaction" => Notice::Reaction {
            paste: paste_of(&value)?,
            comment: uuid_of(&value, "c"),
        },
        "paste.revision" => Notice::Revision {
            paste: paste_of(&value)?,
            revision: value.get("r")?.as_i64()?,
        },
        "photo.state" => Notice::Photo {
            paste: paste_of(&value)?,
            position: value.get("n")?.as_i64()?,
            state: value
                .get("x")?
                .as_str()
                .filter(|s| s.len() <= 16 && s.bytes().all(|b| b.is_ascii_lowercase()))?
                .to_owned(),
            owner: user("o"),
        },
        "notification" => Notice::Notification {
            user: user("u")?,
            id: uuid_of(&value, "i")?,
            kind: value
                .get("k")?
                .as_str()
                .filter(|s| {
                    s.len() <= 24 && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
                })?
                .to_owned(),
        },
        "account" => Notice::Account { user: user("u")? },
        "dm.message" => Notice::DirectMessage {
            device: uuid_of(&value, "d")?,
            user: user("u"),
        },
        "group.message" => Notice::GroupMessage {
            group: uuid_of(&value, "g")?,
        },
        "group.state" => Notice::GroupState {
            group: uuid_of(&value, "g")?,
        },
        "live.item" => Notice::Live {
            seq: value.get("q")?.as_i64()?,
        },
        "staff.queue" => Notice::StaffQueue,
        _ => return None,
    })
}

async fn inbox(st: &AppState, user: UserId) {
    match crate::service::counts::of(st, user).await {
        Ok(counts) => match serde_json::to_value(counts) {
            Ok(data) => st.events.publish(
                "inbox.count",
                data,
                Audience::Account(user),
                Some("inbox.count".to_owned()),
            ),
            Err(_) => metrics::counter!("doxland_core_events_dropped_total", "reason" => "encode")
                .increment(1),
        },
        Err(_) => metrics::counter!("doxland_core_events_dropped_total", "reason" => "counts")
            .increment(1),
    }
}

async fn reaction_counts(st: &AppState, paste: &PasteId, comment: Option<Uuid>) -> Option<Value> {
    let store = traced(st);
    match comment {
        None => {
            let mut counts = store
                .reaction_counts(std::slice::from_ref(paste))
                .await
                .ok()?;
            let counts = counts.remove(paste).unwrap_or_default();
            serde_json::to_value(CountsOut(&counts)).ok()
        }
        Some(comment) => {
            let keys = store.social_keys().await.ok()?;
            let state = store
                .reactions(&keys, &ReactionTarget::Comment(comment), None)
                .await
                .ok()?;
            serde_json::to_value(CountsOut(&state.counts)).ok()
        }
    }
}

async fn members(st: &AppState, group: Uuid) -> Option<Arc<[UserId]>> {
    let (_, members) = traced(st).groups().members(group).await.ok()?;
    let users: Vec<UserId> = members
        .into_iter()
        .map(|member| member.user)
        .take(GROUP_FANOUT_MAX)
        .collect();
    Some(Arc::from(users))
}

async fn reaction(st: &AppState, paste: PasteId, comment: Option<Uuid>) {
    let counts = reaction_counts(st, &paste, comment)
        .await
        .unwrap_or(Value::Null);
    let target = if comment.is_some() {
        "comment"
    } else {
        "paste"
    };
    let key = format!(
        "paste.reaction:{}",
        comment.map_or_else(|| "paste".to_owned(), |c| c.hyphenated().to_string())
    );
    st.events.publish(
        "paste.reaction",
        json!({
            "paste_id": paste.as_str(),
            "target": target,
            "comment_id": comment.map(|c| c.hyphenated().to_string()),
            "counts": counts,
        }),
        Audience::Paste(paste),
        Some(key),
    );
}

fn photo(st: &AppState, paste: PasteId, position: i64, state: &str, owner: Option<UserId>) {
    let data = json!({"paste_id": paste.as_str(), "position": position, "state": state});
    if let Some(owner) = owner {
        st.events
            .publish("photo.state", data.clone(), Audience::Account(owner), None);
    }
    if state == "public" {
        st.events
            .publish("photo.state", data, Audience::Paste(paste), None);
    }
}

async fn group(st: &AppState, group: Uuid, name: &'static str) {
    let Some(members) = members(st, group).await else {
        return;
    };
    st.events.publish(
        name,
        json!({"gid": group.hyphenated().to_string()}),
        Audience::Group {
            gid: group,
            members: Arc::clone(&members),
        },
        Some(format!("{name}:{group}")),
    );
    if name == "group.message" {
        for user in members.iter() {
            inbox(st, *user).await;
        }
    }
}

async fn staff(st: &AppState) {
    if let Ok(stats) = traced(st).mod_stats().await {
        st.events.publish(
            "staff.queue",
            json!({
                "open_reports": stats.open_reports,
                "open_flags": stats.open_flags,
                "open_appeals": stats.open_appeals,
            }),
            Audience::Staff,
            Some("staff.queue".to_owned()),
        );
    }
}

pub async fn deliver(st: &AppState, notice: Notice) {
    let hub = &st.events;
    match notice {
        Notice::Comment { paste, comment } => hub.publish(
            "paste.comment",
            json!({"paste_id": paste.as_str(), "comment_id": comment.hyphenated().to_string()}),
            Audience::Paste(paste),
            None,
        ),
        Notice::Reaction { paste, comment } => reaction(st, paste, comment).await,
        Notice::Revision { paste, revision } => hub.publish(
            "paste.revision",
            json!({"paste_id": paste.as_str(), "revision": revision}),
            Audience::Paste(paste),
            None,
        ),
        Notice::Photo {
            paste,
            position,
            state,
            owner,
        } => photo(st, paste, position, &state, owner),
        Notice::Notification { user, id, kind } => {
            hub.publish(
                "notification",
                json!({"id": id.hyphenated().to_string(), "kind": kind}),
                Audience::Account(user),
                None,
            );
            inbox(st, user).await;
        }
        Notice::Account { user } => inbox(st, user).await,
        Notice::DirectMessage { device, user } => {
            hub.publish(
                "dm.message",
                json!({"device": device.hyphenated().to_string()}),
                Audience::Device(device),
                Some(format!("dm.message:{device}")),
            );
            if let Some(user) = user {
                inbox(st, user).await;
            }
        }
        Notice::GroupMessage { group: gid } => group(st, gid, "group.message").await,
        Notice::GroupState { group: gid } => group(st, gid, "group.state").await,
        Notice::Live { seq } => hub.publish("live.item", json!({"seq": seq}), Audience::Live, None),
        Notice::StaffQueue => staff(st).await,
    }
}

async fn session(st: &AppState, mut listener: PgListener, shutdown: &mut watch::Receiver<bool>) {
    loop {
        tokio::select! {
            received = listener.try_recv() => match received {
                Ok(Some(notification)) => {
                    match parse(notification.payload()) {
                        Some(notice) => {
                            let started = std::time::Instant::now();
                            deliver(st, notice).await;
                            metrics::histogram!("doxland_core_event_delivery_seconds")
                                .record(started.elapsed().as_secs_f64());
                        }
                        None => metrics::counter!("doxland_core_events_dropped_total", "reason" => "payload").increment(1),
                    }
                }
                Ok(None) => {
                    metrics::counter!("doxland_core_events_dropped_total", "reason" => "listener_reconnect").increment(1);
                    tracing::warn!(kind = "events_listener", "the event listener reconnected; streams are told to refetch");
                    st.events.publish("reset", json!({}), Audience::Everyone, None);
                }
                Err(_) => {
                    tracing::warn!(kind = "events_listener", "the event listener lost its connection");
                    st.events.publish("reset", json!({}), Audience::Everyone, None);
                    return;
                }
            },
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return;
                }
            }
        }
    }
}

pub fn spawn(
    st: AppState,
    pool: sqlx::PgPool,
    mut shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if let Ok(mut listener) = PgListener::connect_with(&pool).await {
                if listener.listen(CHANNEL).await.is_ok() {
                    session(&st, listener, &mut shutdown).await;
                } else {
                    tracing::warn!(
                        kind = "events_listener",
                        "the event channel could not be joined"
                    );
                }
            } else {
                tracing::warn!(
                    kind = "events_listener",
                    "the event listener could not connect"
                );
            }
            if *shutdown.borrow() {
                return;
            }
            tokio::select! {
                () = tokio::time::sleep(RETRY_AFTER) => {}
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        return;
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_parse_only_their_documented_shapes() {
        let user = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b";
        assert_eq!(
            parse(&format!(r#"{{"t":"account","u":"{user}"}}"#)),
            Some(Notice::Account {
                user: UserId(Uuid::parse_str(user).unwrap())
            })
        );
        assert!(matches!(
            parse(r#"{"t":"paste.reaction","p":"Ab3dE5gH9jK1"}"#),
            Some(Notice::Reaction { comment: None, .. })
        ));
        assert_eq!(parse(r#"{"t":"staff.queue"}"#), Some(Notice::StaffQueue));
        for bad in [
            "",
            "not json",
            r#"{"t":"unknown"}"#,
            r#"{"t":"paste.comment","p":"short","c":"x"}"#,
            r#"{"t":"account","u":"0199A2B4-1C3D-7E5F-8A9B-0C1D2E3F4A5B"}"#,
            r#"{"t":"photo.state","p":"Ab3dE5gH9jK1","n":1,"x":"<b>"}"#,
            &format!(
                r#"{{"t":"live.item","q":1,"pad":"{}"}}"#,
                "x".repeat(PAYLOAD_MAX)
            ),
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}

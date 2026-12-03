use doxland_store::UserId;
use serde::Serialize;

use crate::error::ApiError;
use crate::service::traced;
use crate::state::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub notifications: i64,
    pub messages: Option<i64>,
    pub groups: Option<i64>,
    pub friend_requests: i64,
    pub crew_requests: i64,
}

pub async fn of(st: &AppState, me: UserId) -> Result<Counts, ApiError> {
    let store = traced(st);
    let notifications = async { store.unread_notifications(me).await.map_err(ApiError::from) };
    let pending = async { store.pending_requests(me).await.map_err(ApiError::from) };
    let messages = async {
        if st.messages_on {
            Ok(Some(store.dm().unread(me).await?.conversations))
        } else {
            Ok(None)
        }
    };
    let groups = async {
        if st.messages_on {
            crate::groups::unread_count(st, me).await.map(Some)
        } else {
            Ok(None)
        }
    };
    let (notifications, pending, messages, groups) =
        tokio::try_join!(notifications, pending, messages, groups)?;
    Ok(Counts {
        notifications,
        messages,
        groups,
        friend_requests: pending.friend_requests,
        crew_requests: pending.crew_requests,
    })
}

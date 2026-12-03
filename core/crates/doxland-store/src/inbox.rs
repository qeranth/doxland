use crate::Store;
use crate::db;
use crate::error::StoreResult;
use crate::types::{PendingRequests, UserId};

pub const PENDING_CAP: i64 = 999;

pub(crate) const PENDING: &str = "SELECT \
     (SELECT count(*) FROM (SELECT 1 FROM friend_requests WHERE owner_id = $1 AND direction = 'in' \
      AND expires_day > CURRENT_DATE LIMIT $2) f) AS friends, \
     (SELECT count(*) FROM (SELECT 1 FROM crew_invites i JOIN crews c ON c.crew_id = i.crew_id \
      WHERE i.user_id = $1 AND i.expires_at > now() AND c.state = 'active' LIMIT $2) invited) \
     + (SELECT count(*) FROM (SELECT 1 FROM crew_members m JOIN crew_requests r ON r.crew_id = m.crew_id \
      JOIN crews c ON c.crew_id = m.crew_id WHERE m.user_id = $1 AND m.role IN ('owner', 'admin') \
      AND r.expires_at > now() AND c.state = 'active' LIMIT $2) asked) AS crews";

pub(crate) async fn pending(store: &Store, user: UserId) -> StoreResult<PendingRequests> {
    let mut conn = store.acquire().await?;
    let (friends, crews): (i64, i64) = sqlx::query_as(PENDING)
        .bind(user.0)
        .bind(PENDING_CAP)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(PendingRequests {
        friend_requests: friends.clamp(0, PENDING_CAP),
        crew_requests: crews.clamp(0, PENDING_CAP),
    })
}

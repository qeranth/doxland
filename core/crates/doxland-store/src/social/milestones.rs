use sqlx::PgConnection;
use uuid::Uuid;

use crate::db;
use crate::error::StoreResult;
use crate::social::notifications::{Notice, notify};
use crate::social::{NotificationType, mark_dirty};
use crate::types::UserId;

pub const THRESHOLDS: [i32; 4] = [10, 100, 1000, 10_000];

pub(crate) const REACHED: &str = "WITH ins AS (INSERT INTO paste_milestones (paste_id, threshold) \
     SELECT p.id, t.threshold FROM pastes p CROSS JOIN unnest($2::int4[]) AS t(threshold) \
     WHERE p.id = ANY($1) AND p.views >= t.threshold AND p.owner_id IS NOT NULL \
     AND p.purpose IS NULL AND p.status <> 'deleted' ORDER BY p.id, t.threshold \
     ON CONFLICT DO NOTHING RETURNING paste_id, threshold) \
     SELECT ins.paste_id, max(ins.threshold)::int4, p.owner_id FROM ins \
     JOIN pastes p ON p.id = ins.paste_id GROUP BY ins.paste_id, p.owner_id ORDER BY ins.paste_id";

pub(crate) async fn check(conn: &mut PgConnection, ids: &[&str]) -> StoreResult<u64> {
    if ids.is_empty() {
        return Ok(0);
    }
    let reached: Vec<(String, i32, Uuid)> = sqlx::query_as(REACHED)
        .bind(ids)
        .bind(THRESHOLDS.as_slice())
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut owners = Vec::with_capacity(reached.len());
    for (paste, threshold, owner) in &reached {
        let mut notice = Notice::new(UserId(*owner), NotificationType::Milestone);
        notice.paste_id = Some(paste.clone());
        notice.threshold = Some(*threshold);
        notify(conn, notice).await?;
        owners.push(UserId(*owner));
    }
    mark_dirty(conn, &owners).await?;
    Ok(u64::try_from(reached.len()).unwrap_or(0))
}

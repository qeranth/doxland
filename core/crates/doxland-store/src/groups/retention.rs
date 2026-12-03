use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use super::members::{devices_of, drop_user_group, load, roster};
use super::{
    ACKED_KEEP_MINUTES, ENDED_KEEP_DAYS, GROUP_LOCK, Groups, MemberState, counted, cursor_tags,
};
use crate::db;
use crate::error::StoreResult;
use crate::types::UserId;

pub const PRUNE_BATCH: i64 = 5_000;
pub const PASSED_GROUPS: i64 = 100;
pub const DAILY_KEEP_DAYS: i64 = 2;
pub const VOLUME_KEEP_DAYS: i64 = 31;

pub(crate) const EXPIRED_MESSAGES: &str = "DELETE FROM group_messages WHERE ctid = ANY(ARRAY(SELECT ctid FROM group_messages \
     WHERE expires_at <= $1 LIMIT $2))";
pub(crate) const BUSY: &str = "SELECT g.group_id FROM groups g WHERE g.state = 'active' \
     AND EXISTS (SELECT 1 FROM group_messages m WHERE m.group_id = g.group_id) \
     ORDER BY g.activity_min DESC LIMIT $1";
const CURSORS: &str = "SELECT seq FROM group_cursors WHERE cursor_tag = ANY($1)";
const PASSED: &str = "DELETE FROM group_messages WHERE group_id = $1 AND seq <= $2";
pub(crate) const ACKED: &str = "DELETE FROM group_key_copies WHERE ctid = ANY(ARRAY(SELECT ctid FROM group_key_copies \
     WHERE acked_at <= $1 LIMIT $2))";
pub(crate) const COPIES: &str = "DELETE FROM group_key_copies WHERE ctid = ANY(ARRAY(SELECT ctid FROM group_key_copies \
     WHERE expires_at <= $1 LIMIT $2))";
const SENDS: &str = "DELETE FROM group_sends WHERE ctid = ANY(ARRAY(SELECT ctid FROM group_sends \
     WHERE expires_at <= $1 LIMIT $2))";
const INVITES: &str = "SELECT group_id, member_tag, member_sealed, tag_v FROM group_members \
     WHERE state = 'invited' AND invite_expires <= $1 ORDER BY invite_expires LIMIT $2";
const DROP_INVITE: &str =
    "DELETE FROM group_members WHERE group_id = $1 AND member_tag = $2 AND state = 'invited'";
const REFUSALS: &str = "DELETE FROM user_groups WHERE ctid = ANY(ARRAY(SELECT ctid FROM user_groups \
     WHERE state = 'refused' AND refused_until <= $1 LIMIT $2))";
const ENDED: &str = "DELETE FROM groups WHERE group_id IN (SELECT g.group_id FROM groups g \
     WHERE g.ended_at <= $1 AND NOT g.tags_left AND NOT EXISTS (SELECT 1 FROM reports r WHERE r.group_id = g.group_id) \
     ORDER BY g.ended_at LIMIT $2)";
const DAILY: &str = "DELETE FROM group_daily WHERE day < $1";
const WINDOWS: &str = "DELETE FROM group_windows WHERE start < $1";
const VOLUME: &str = "DELETE FROM group_volume WHERE day < $1";
const PENDING: &str = "SELECT count(*) FROM (SELECT 1 FROM group_key_copies WHERE acked_at IS NULL LIMIT 1000000) AS c";
const STALE: &str = "UPDATE groups SET rotation_due = true WHERE group_id IN (SELECT group_id FROM groups \
     WHERE state = 'active' AND NOT rotation_due AND epoch_since < $1 LIMIT $2)";
const NOTICES: &str = "DELETE FROM group_notices WHERE notified_at < $1";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PruneReport {
    pub expired: u64,
    pub passed: u64,
    pub photos: u64,
    pub acked: u64,
    pub copies: u64,
    pub sends: u64,
    pub invites: u64,
    pub refusals: u64,
    pub ended: u64,
    pub stale: u64,
    pub tagged: u64,
    pub counters: u64,
    pub pending_copies: i64,
}

impl Groups<'_> {
    pub async fn prune(&self) -> StoreResult<PruneReport> {
        self.store()
            .timed("groups.prune", async {
                let store = self.store();
                let now = OffsetDateTime::now_utc();
                let mut report = PruneReport::default();
                let mut conn = store.acquire().await?;
                report.expired = sqlx::query(EXPIRED_MESSAGES)
                    .bind(now)
                    .bind(PRUNE_BATCH)
                    .execute(&mut *conn)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                for (sql, at, slot) in [
                    (
                        ACKED,
                        now - Duration::minutes(ACKED_KEEP_MINUTES),
                        &mut report.acked,
                    ),
                    (COPIES, now, &mut report.copies),
                    (SENDS, now, &mut report.sends),
                    (REFUSALS, now, &mut report.refusals),
                ] {
                    *slot += sqlx::query(sql)
                        .bind(at)
                        .bind(PRUNE_BATCH)
                        .execute(&mut *conn)
                        .await
                        .map_err(db::db)?
                        .rows_affected();
                }
                report.stale = sqlx::query(STALE)
                    .bind(now - Duration::days(super::EPOCH_DAYS))
                    .bind(PRUNE_BATCH)
                    .execute(&mut *conn)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                report.ended = sqlx::query(ENDED)
                    .bind(now - Duration::days(ENDED_KEEP_DAYS))
                    .bind(PRUNE_BATCH)
                    .execute(&mut *conn)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                let today = now.date();
                for (sql, keep) in [(DAILY, DAILY_KEEP_DAYS), (VOLUME, VOLUME_KEEP_DAYS)] {
                    report.counters += sqlx::query(sql)
                        .bind(today - Duration::days(keep))
                        .execute(&mut *conn)
                        .await
                        .map_err(db::db)?
                        .rows_affected();
                }
                for (sql, keep) in [
                    (WINDOWS, Duration::days(DAILY_KEEP_DAYS)),
                    (NOTICES, Duration::days(1)),
                ] {
                    report.counters += sqlx::query(sql)
                        .bind(now - keep)
                        .execute(&mut *conn)
                        .await
                        .map_err(db::db)?
                        .rows_affected();
                }
                drop(conn);
                report.photos = crate::media::expire_group_photos(store, now, 1_000).await?;
                report.tagged = self.finish_tags().await?;
                report.invites = self.expire_invites(now).await?;
                report.passed = self.drop_passed().await?;
                let mut conn = store.acquire().await?;
                report.pending_copies = sqlx::query_scalar(PENDING)
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(db::db)?;
                counted("prune", "ok");
                Ok(report)
            })
            .await
    }

    async fn expire_invites(&self, now: OffsetDateTime) -> StoreResult<u64> {
        let store = self.store();
        let tags = store.keys().tag_set().await?;
        let mut tx = store.begin().await?;
        let rows: Vec<(Uuid, Vec<u8>, Vec<u8>, i16)> = sqlx::query_as(INVITES)
            .bind(now)
            .bind(PRUNE_BATCH)
            .fetch_all(&mut *tx)
            .await
            .map_err(db::db)?;
        let mut dropped = 0;
        for (group, tag, sealed, tag_v) in rows {
            let dek = super::group_key(store, &mut tx, group).await?;
            let user = super::open_member(&dek, group, &tag, tag_v, &sealed)?;
            dropped += sqlx::query(DROP_INVITE)
                .bind(group)
                .bind(&tag)
                .execute(&mut *tx)
                .await
                .map_err(db::db)?
                .rows_affected();
            drop_user_group(&mut tx, &tags, user, group).await?;
        }
        tx.commit().await.map_err(db::db)?;
        Ok(dropped)
    }

    async fn drop_passed(&self) -> StoreResult<u64> {
        let store = self.store();
        let tags = store.keys().tag_set().await?;
        let mut conn = store.acquire().await?;
        let busy: Vec<Uuid> = sqlx::query_scalar(BUSY)
            .bind(PASSED_GROUPS)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        drop(conn);
        let mut passed = 0;
        for group in busy {
            let mut tx = store.begin().await?;
            db::xact_lock_for(&mut tx, GROUP_LOCK, group).await?;
            let Some(row) = load(&mut tx, group, false)
                .await?
                .filter(super::GroupRow::active)
            else {
                continue;
            };
            let members: Vec<UserId> = roster(store, &mut tx, &row)
                .await?
                .into_iter()
                .filter(|m| m.state == MemberState::Member)
                .map(|m| m.user)
                .collect();
            let devices: Vec<Uuid> = devices_of(&mut tx, &members)
                .await?
                .into_iter()
                .map(|(device, _)| device)
                .collect();
            if devices.is_empty() {
                continue;
            }
            let mut lowest: Option<i64> = None;
            for device in &devices {
                let seqs: Vec<i64> = sqlx::query_scalar(CURSORS)
                    .bind(cursor_tags(&tags, &[*device], group))
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let seen = seqs.into_iter().max().unwrap_or(0);
                lowest = Some(lowest.map_or(seen, |low| low.min(seen)));
            }
            if let Some(low) = lowest.filter(|low| *low > 0) {
                passed += sqlx::query(PASSED)
                    .bind(group)
                    .bind(low)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
            }
            tx.commit().await.map_err(db::db)?;
        }
        Ok(passed)
    }
}

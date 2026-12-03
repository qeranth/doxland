use crate::Store;
use crate::api_keys;
use crate::db::{self, BOOKMARK_LOCK, COLLECTION_LOCK};
use crate::error::{StoreError, StoreResult};
use crate::pastes::tombstone;
use crate::types::{ERASE_BATCH_MAX, EraseReport, InvalidValue, TombstoneReason, UserId};

pub(crate) const REMAINING: &str = "SELECT count(*) FROM pastes WHERE owner_id = $1 \
     AND status IN ('active', 'hidden')";
pub(crate) const LOCK_BATCH: &str = "SELECT id FROM pastes WHERE owner_id = $1 \
     AND status IN ('active', 'hidden') ORDER BY id LIMIT $2 FOR UPDATE";
pub(crate) const DELETE_COLLECTIONS: &str =
    "DELETE FROM collections WHERE owner_id = $1 RETURNING id";
pub(crate) const DELETE_BOOKMARKS: &str = "DELETE FROM bookmarks WHERE user_id = $1";
pub(crate) const LOCK_COMMENTED: &str = "SELECT id FROM pastes WHERE id IN (SELECT DISTINCT \
     paste_id FROM comments WHERE author_id = $1) ORDER BY id FOR NO KEY UPDATE";
pub(crate) const DELETE_COMMENTS: &str = "WITH gone AS (DELETE FROM comments \
     WHERE author_id = $1 RETURNING paste_id, status), \
     counted AS (SELECT paste_id, count(*) FILTER (WHERE status = 'visible')::int4 AS n, \
     count(*) AS total FROM gone GROUP BY paste_id), \
     fixed AS (UPDATE pastes p SET comment_count = greatest(0, p.comment_count - c.n) \
     FROM counted c WHERE p.id = c.paste_id AND c.n > 0 RETURNING 1) \
     SELECT COALESCE(sum(total), 0)::int8 FROM counted";
pub(crate) const DELETE_PINS: &str = "DELETE FROM profile_pins WHERE user_id = $1";
pub(crate) const DELETE_BIO: &str = "DELETE FROM profile_bios WHERE user_id = $1";
pub(crate) const CLOSE_APPEALS: &str = "UPDATE appeals SET status = 'closed', decided_at = now() \
     WHERE owner_id = $1 AND status = 'open'";

fn count(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

pub(crate) async fn run(store: &Store, owner: UserId, batch: u32) -> StoreResult<EraseReport> {
    if !(1..=ERASE_BATCH_MAX).contains(&batch) {
        return Err(StoreError::Invalid(InvalidValue("batch")));
    }
    let mut report = EraseReport::default();
    let mut tx = store.begin().await?;
    let remaining: i64 = sqlx::query_scalar(REMAINING)
        .bind(owner.0)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    let last = remaining <= i64::from(batch);
    if last {
        db::xact_lock_for(&mut tx, COLLECTION_LOCK, owner.0).await?;
        db::xact_lock_for(&mut tx, BOOKMARK_LOCK, owner.0).await?;
        let collections: Vec<String> = sqlx::query_scalar(DELETE_COLLECTIONS)
            .bind(owner.0)
            .fetch_all(&mut *tx)
            .await
            .map_err(db::db)?;
        let refs: Vec<&str> = collections.iter().map(String::as_str).collect();
        crate::keys::shred(&mut tx, doxland_seal::Domain::COLLECTION, &refs).await?;
        report.collections_deleted = u64::try_from(collections.len()).unwrap_or(u64::MAX);
        report.bookmarks_deleted = sqlx::query(DELETE_BOOKMARKS)
            .bind(owner.0)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?
            .rows_affected();
    }
    let ids: Vec<String> = sqlx::query_scalar(LOCK_BATCH)
        .bind(owner.0)
        .bind(i64::from(batch))
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let done = tombstone(&mut tx, store.trace(), &refs, TombstoneReason::Owner, None).await?;
    report.pastes_deleted = done.pastes;
    report.appeals_closed = done.appeals_closed;
    let left: i64 = sqlx::query_scalar(REMAINING)
        .bind(owner.0)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    report.pastes_left = count(left);
    if last && left == 0 {
        sqlx::query(LOCK_COMMENTED)
            .bind(owner.0)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        let deleted: i64 = sqlx::query_scalar(DELETE_COMMENTS)
            .bind(owner.0)
            .fetch_one(&mut *tx)
            .await
            .map_err(db::db)?;
        report.comments_deleted = count(deleted);
        report.appeals_closed += sqlx::query(CLOSE_APPEALS)
            .bind(owner.0)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?
            .rows_affected();
        report.api_keys_revoked = api_keys::revoke_all_on(&mut tx, owner).await?;
        for sql in [DELETE_PINS, DELETE_BIO] {
            sqlx::query(sql)
                .bind(owner.0)
                .execute(&mut *tx)
                .await
                .map_err(db::db)?;
        }
        crate::media::shred_owner(store, &mut tx, owner).await?;
        crate::dm::close_account(&mut tx, owner).await?;
        crate::crews::on_ban(&mut tx, store.trace(), owner).await?;
        crate::groups::on_ban(store, &mut tx, owner).await?;
        crate::friends::erase(store, &mut tx, owner).await?;
        crate::social::erase::account(&mut tx, owner).await?;
        crate::vault::forget_user(&mut tx, owner).await?;
        let account = owner.0.hyphenated().to_string();
        crate::keys::shred(&mut tx, doxland_seal::Domain::ACCOUNT, &[account.as_str()]).await?;
    }
    done.announce(&mut tx).await?;
    tx.commit().await.map_err(db::db)?;
    tracing::info!(
        code = "account_erase",
        pastes_deleted = report.pastes_deleted,
        pastes_left = report.pastes_left,
        comments_deleted = report.comments_deleted,
        collections_deleted = report.collections_deleted,
        bookmarks_deleted = report.bookmarks_deleted,
        appeals_closed = report.appeals_closed,
        api_keys_revoked = report.api_keys_revoked,
    );
    Ok(report)
}

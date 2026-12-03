use time::OffsetDateTime;

use crate::Store;
use crate::db::{self, BOOKMARK_LOCK};
use crate::error::{StoreError, StoreResult};
use crate::pastes::{SELECT_BY_ID, fetch_row, gone_row};
use crate::rows::{PasteRow, paste_columns};
use crate::types::{BOOKMARKS_MAX, Bookmark, Keyset, Page, PageRequest, PasteId, UserId};

pub(crate) const EXISTS: &str =
    "SELECT EXISTS (SELECT 1 FROM bookmarks WHERE user_id = $1 AND paste_id = $2)";
pub(crate) const COUNT: &str = "SELECT count(*) FROM bookmarks WHERE user_id = $1";
pub(crate) const INSERT: &str = "INSERT INTO bookmarks (user_id, paste_id) VALUES ($1, $2) \
     ON CONFLICT (user_id, paste_id) DO NOTHING";
pub(crate) const DELETE: &str = "DELETE FROM bookmarks WHERE user_id = $1 AND paste_id = $2";
pub(crate) const LIST: &str = concat!(
    "SELECT bm.created_at AS bookmarked_at, ",
    paste_columns!(),
    " FROM bookmarks bm JOIN pastes p ON p.id = bm.paste_id WHERE bm.user_id = $1 \
     AND (bm.created_at, bm.paste_id) < (COALESCE($2::timestamptz, 'infinity'), \
     COALESCE($3::text, '')) ORDER BY bm.created_at DESC, bm.paste_id DESC LIMIT $4"
);

#[derive(sqlx::FromRow)]
struct BookmarkRow {
    bookmarked_at: OffsetDateTime,
    #[sqlx(flatten)]
    paste: PasteRow,
}

pub(crate) async fn add(store: &Store, user: UserId, paste_id: &PasteId) -> StoreResult<bool> {
    let mut tx = store.begin().await?;
    db::xact_lock_for(&mut tx, BOOKMARK_LOCK, user.0).await?;
    let row = fetch_row(&mut tx, SELECT_BY_ID, paste_id).await?;
    if row.gone_or_deleted() {
        return Err(gone_row(&row));
    }
    if row.is_bio() {
        return Err(StoreError::NotFound);
    }
    let present: bool = sqlx::query_scalar(EXISTS)
        .bind(user.0)
        .bind(paste_id.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    if present {
        return Ok(false);
    }
    let count: i64 = sqlx::query_scalar(COUNT)
        .bind(user.0)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    if count >= BOOKMARKS_MAX {
        return Err(StoreError::LimitExceeded("bookmarks"));
    }
    let added = sqlx::query(INSERT)
        .bind(user.0)
        .bind(paste_id.as_str())
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    tx.commit().await.map_err(db::db)?;
    Ok(added.rows_affected() == 1)
}

pub(crate) async fn remove(store: &Store, user: UserId, paste_id: &PasteId) -> StoreResult<bool> {
    let mut conn = store.acquire().await?;
    let removed = sqlx::query(DELETE)
        .bind(user.0)
        .bind(paste_id.as_str())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(removed.rows_affected() == 1)
}

pub(crate) async fn contains(store: &Store, user: UserId, paste_id: &PasteId) -> StoreResult<bool> {
    let mut conn = store.acquire().await?;
    sqlx::query_scalar(EXISTS)
        .bind(user.0)
        .bind(paste_id.as_str())
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

pub(crate) async fn list(
    store: &Store,
    user: UserId,
    page: &PageRequest,
) -> StoreResult<Page<Bookmark>> {
    let limit = db::limit(page.limit);
    let (at, after) = db::after_paste(page)?;
    let mut conn = store.acquire().await?;
    let mut rows: Vec<BookmarkRow> = sqlx::query_as(LIST)
        .bind(user.0)
        .bind(at)
        .bind(after)
        .bind(db::fetch_limit(limit))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    crate::rows::unlock_all(&store.keys, rows.iter_mut().map(|row| &mut row.paste)).await?;
    let items = rows
        .into_iter()
        .map(|row| {
            Ok(Bookmark {
                created_at: row.bookmarked_at,
                paste: row.paste.into_meta()?,
            })
        })
        .collect::<StoreResult<Vec<_>>>()?;
    Ok(db::page(items, limit, |bookmark| Keyset {
        at: bookmark.created_at,
        id: bookmark.paste.id.as_str().to_owned(),
    }))
}

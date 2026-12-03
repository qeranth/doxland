use std::collections::{BTreeMap, BTreeSet};

use doxland_seal::Domain;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use super::files::{self, Kind};
use super::uploads::{self, UploadRow, settled_columns, upload_columns};
use super::{ATT_ID_LEN, PhotoState, media_ids, photo_ref, quota};
use crate::Store;
use crate::db;
use crate::error::StoreResult;
use crate::keys;
use crate::types::UserId;

pub(super) const EXPIRE_UPLOADS: &str = concat!(
    "UPDATE staged_uploads SET state = 'expired', ",
    settled_columns!(),
    " WHERE id IN (SELECT id FROM staged_uploads \
     WHERE state IN ('open', 'complete', 'processing', 'ready') AND expires_at <= $1 \
     ORDER BY expires_at LIMIT $2 FOR UPDATE SKIP LOCKED) RETURNING ",
    upload_columns!()
);
pub(super) const OWNER_UPLOADS: &str = concat!(
    "UPDATE staged_uploads SET state = 'discarded', ",
    settled_columns!(),
    " WHERE user_id = $1 \
     AND state IN ('open', 'complete', 'processing', 'ready') RETURNING ",
    upload_columns!()
);
pub(super) const RELEASE: &str = "DELETE FROM photo_variants v USING unnest($1::text[], $2::bytea[]) AS d(paste_id, att_id), pastes p \
     WHERE v.paste_id = d.paste_id AND v.att_id = d.att_id AND p.id = v.paste_id \
     RETURNING v.file_tag, v.stored_bytes, p.owner_id";
pub(super) const PASTE_PHOTOS: &str = "SELECT paste_id, att_id FROM photos WHERE paste_id = ANY($1) AND hold_until IS NULL \
     ORDER BY paste_id, att_id FOR UPDATE";
pub(super) const OWNER_PASTES: &str = "SELECT DISTINCT p.id FROM pastes p JOIN photos ph ON ph.paste_id = p.id \
     WHERE p.owner_id = $1 AND p.status <> 'deleted'";
pub(super) const PRUNE_UPLOADS: &str = "DELETE FROM staged_uploads WHERE id IN (SELECT id FROM staged_uploads \
     WHERE state IN ('bound', 'discarded', 'failed', 'expired') AND expires_at <= $1 \
     ORDER BY expires_at LIMIT $2 FOR UPDATE SKIP LOCKED)";
const SETTLED_KEPT: time::Duration = time::Duration::days(1);
pub(super) const HOLDS_ENDED: &str = "SELECT paste_id, att_id FROM photos WHERE hold_until IS NOT NULL AND hold_until <= $1 \
     ORDER BY hold_until LIMIT $2 FOR UPDATE SKIP LOCKED";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExpireReport {
    pub uploads: u64,
    pub pruned: u64,
    pub holds: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Doomed {
    pub paste: String,
    pub att_id: [u8; ATT_ID_LEN],
}

pub(crate) fn att_of(bytes: &[u8]) -> StoreResult<[u8; ATT_ID_LEN]> {
    bytes
        .try_into()
        .map_err(|_| db::corrupt_row("photo att_id"))
}

async fn release(conn: &mut PgConnection, doomed: &[Doomed]) -> StoreResult<()> {
    if doomed.is_empty() {
        return Ok(());
    }
    let pastes: Vec<&str> = doomed.iter().map(|item| item.paste.as_str()).collect();
    let atts: Vec<Vec<u8>> = doomed.iter().map(|item| item.att_id.to_vec()).collect();
    let variants: Vec<(Vec<u8>, i32, Option<Uuid>)> = sqlx::query_as(RELEASE)
        .bind(&pastes)
        .bind(&atts)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut tags = Vec::with_capacity(variants.len());
    let mut freed: BTreeMap<Uuid, i64> = BTreeMap::new();
    for (tag, bytes, owner) in variants {
        tags.push(
            tag.try_into()
                .map_err(|_| db::corrupt_row("media file tag"))?,
        );
        if let Some(owner) = owner {
            *freed.entry(owner).or_default() += i64::from(bytes);
        }
    }
    files::trash(conn, &tags, Kind::Media).await?;
    for (owner, bytes) in freed {
        quota::add_total(conn, UserId(owner), -bytes).await?;
    }
    let refs: Vec<String> = doomed
        .iter()
        .map(|item| photo_ref(&item.paste, &item.att_id))
        .collect();
    let refs: Vec<&str> = refs.iter().map(String::as_str).collect();
    keys::shred(conn, Domain::PHOTO, &refs).await?;
    Ok(())
}

pub(crate) async fn drop_photos(conn: &mut PgConnection, doomed: &[Doomed]) -> StoreResult<()> {
    release(conn, doomed).await?;
    let pastes: Vec<&str> = doomed.iter().map(|item| item.paste.as_str()).collect();
    let atts: Vec<Vec<u8>> = doomed.iter().map(|item| item.att_id.to_vec()).collect();
    sqlx::query(
        "DELETE FROM photos ph USING unnest($1::text[], $2::bytea[]) AS d(paste_id, att_id) \
         WHERE ph.paste_id = d.paste_id AND ph.att_id = d.att_id",
    )
    .bind(&pastes)
    .bind(&atts)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    metrics::counter!("doxland_core_photos_total", "world" => "any", "outcome" => "removed")
        .increment(u64::try_from(doomed.len()).unwrap_or(u64::MAX));
    Ok(())
}

pub(crate) async fn close_photos(
    conn: &mut PgConnection,
    doomed: &[Doomed],
    state: PhotoState,
    block_reason: Option<&str>,
    hold_until: Option<OffsetDateTime>,
) -> StoreResult<()> {
    if hold_until.is_none() {
        release(conn, doomed).await?;
    }
    let pastes: Vec<&str> = doomed.iter().map(|item| item.paste.as_str()).collect();
    let atts: Vec<Vec<u8>> = doomed.iter().map(|item| item.att_id.to_vec()).collect();
    sqlx::query(
        "UPDATE photos ph SET state = $3, hold_reason = NULL, phash = NULL, phash_sealed = NULL, alt_sealed = NULL, \
         hold_until = $4, block_reason = $5 FROM unnest($1::text[], $2::bytea[]) AS d(paste_id, att_id) \
         WHERE ph.paste_id = d.paste_id AND ph.att_id = d.att_id",
    )
    .bind(&pastes)
    .bind(&atts)
    .bind(state.as_str())
    .bind(hold_until)
    .bind(block_reason)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    sqlx::query("SELECT 1 FROM pastes WHERE id = ANY($1) ORDER BY id FOR UPDATE")
        .bind(&pastes)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    sqlx::query(
        "UPDATE pastes p SET photo_count = (SELECT count(*) FROM photos ph WHERE ph.paste_id = p.id AND ph.state = 'public') \
         WHERE p.id = ANY($1) AND NOT p.encrypted",
    )
    .bind(&pastes)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    Ok(())
}

async fn doomed_of(
    conn: &mut PgConnection,
    sql: &'static str,
    bind: Vec<String>,
) -> StoreResult<Vec<Doomed>> {
    let rows: Vec<(String, Vec<u8>)> = sqlx::query_as(sql)
        .bind(bind)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    rows.into_iter()
        .map(|(paste, att)| {
            Ok(Doomed {
                paste,
                att_id: att_of(&att)?,
            })
        })
        .collect()
}

pub async fn shred_pastes(conn: &mut PgConnection, ids: &[&str]) -> StoreResult<u64> {
    if ids.is_empty() {
        return Ok(0);
    }
    let owned: Vec<String> = ids.iter().map(|id| (*id).to_owned()).collect();
    let doomed = doomed_of(conn, PASTE_PHOTOS, owned.clone()).await?;
    drop_photos(conn, &doomed).await?;
    sqlx::query("DELETE FROM photo_manifests WHERE paste_id = ANY($1)")
        .bind(&owned)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    sqlx::query("UPDATE pastes SET photo_count = 0 WHERE id = ANY($1) AND photo_count <> 0")
        .bind(&owned)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(u64::try_from(doomed.len()).unwrap_or(u64::MAX))
}

pub async fn shred_owner(store: &Store, conn: &mut PgConnection, user: UserId) -> StoreResult<u64> {
    let pastes: Vec<String> = sqlx::query_scalar(OWNER_PASTES)
        .bind(user.0)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let refs: Vec<&str> = pastes.iter().map(String::as_str).collect();
    let shredded = shred_pastes(conn, &refs).await?;
    let open: Vec<UploadRow> = sqlx::query_as(OWNER_UPLOADS)
        .bind(user.0)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    for row in &open {
        let ids = media_ids(&store.keys, row.ids_version()?).await?;
        uploads::shred(conn, row, &ids).await?;
    }
    metrics::counter!("doxland_core_media_shreds_total", "cause" => "owner").increment(shredded);
    Ok(shredded)
}

pub(super) const MESSAGE_PHOTOS_DUE: &str = "DELETE FROM dm_photos WHERE (conv_id, att_id, variant) IN \
     (SELECT conv_id, att_id, variant FROM dm_photos WHERE expires_at <= $1 ORDER BY expires_at LIMIT $2 \
      FOR UPDATE SKIP LOCKED) RETURNING conv_id, att_id, file_tag";
pub(super) const MESSAGE_PHOTOS_OF: &str =
    "DELETE FROM dm_photos WHERE conv_id = $1 RETURNING conv_id, att_id, file_tag";

async fn release_message_photos(
    conn: &mut PgConnection,
    rows: Vec<(Uuid, Vec<u8>, Vec<u8>)>,
) -> StoreResult<u64> {
    let mut tags = Vec::with_capacity(rows.len());
    let mut photos: BTreeSet<(Uuid, [u8; ATT_ID_LEN])> = BTreeSet::new();
    for (conversation, att, tag) in rows {
        tags.push(
            tag.try_into()
                .map_err(|_| db::corrupt_row("media file tag"))?,
        );
        photos.insert((conversation, att_of(&att)?));
    }
    files::trash(conn, &tags, Kind::Media).await?;
    let mut gone = Vec::new();
    for (conversation, att) in &photos {
        let left: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM dm_photos WHERE conv_id = $1 AND att_id = $2)",
        )
        .bind(conversation)
        .bind(att.to_vec())
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
        if !left {
            gone.push(photo_ref(&conversation.hyphenated().to_string(), att));
        }
    }
    let refs: Vec<&str> = gone.iter().map(String::as_str).collect();
    keys::shred(conn, Domain::PHOTO, &refs).await?;
    Ok(u64::try_from(tags.len()).unwrap_or(u64::MAX))
}

pub async fn drop_message_photos(conn: &mut PgConnection, conversation: Uuid) -> StoreResult<u64> {
    let rows: Vec<(Uuid, Vec<u8>, Vec<u8>)> = sqlx::query_as(MESSAGE_PHOTOS_OF)
        .bind(conversation)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    release_message_photos(conn, rows).await
}

pub(crate) async fn expire_message_photos(
    store: &Store,
    now: OffsetDateTime,
    batch: u32,
) -> StoreResult<u64> {
    let mut tx = store.begin().await?;
    let rows: Vec<(Uuid, Vec<u8>, Vec<u8>)> = sqlx::query_as(MESSAGE_PHOTOS_DUE)
        .bind(now)
        .bind(i64::from(batch.clamp(1, 1000)))
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let released = release_message_photos(&mut tx, rows).await?;
    tx.commit().await.map_err(db::db)?;
    metrics::counter!("doxland_core_media_shreds_total", "cause" => "message_expired")
        .increment(released);
    Ok(released)
}

pub(super) const GROUP_PHOTOS_DUE: &str = "DELETE FROM group_photos WHERE (group_id, att_id, variant) IN \
     (SELECT group_id, att_id, variant FROM group_photos WHERE expires_at <= $1 ORDER BY expires_at LIMIT $2 \
      FOR UPDATE SKIP LOCKED) RETURNING group_id, att_id, file_tag";
pub(super) const GROUP_PHOTOS_OF: &str =
    "DELETE FROM group_photos WHERE group_id = $1 RETURNING group_id, att_id, file_tag";
pub(super) const GROUP_AVATAR_OF: &str =
    "DELETE FROM group_photos WHERE group_id = $1 AND seq = 0 RETURNING group_id, att_id, file_tag";
pub(super) const GROUP_PHOTO_LEFT: &str =
    "SELECT EXISTS (SELECT 1 FROM group_photos WHERE group_id = $1 AND att_id = $2)";

async fn release_group_photos(
    conn: &mut PgConnection,
    rows: Vec<(Uuid, Vec<u8>, Vec<u8>)>,
) -> StoreResult<u64> {
    let mut tags = Vec::with_capacity(rows.len());
    let mut photos: BTreeSet<(Uuid, [u8; ATT_ID_LEN])> = BTreeSet::new();
    for (group, att, tag) in rows {
        tags.push(
            tag.try_into()
                .map_err(|_| db::corrupt_row("media file tag"))?,
        );
        photos.insert((group, att_of(&att)?));
    }
    files::trash(conn, &tags, Kind::Media).await?;
    let mut gone = Vec::new();
    for (group, att) in &photos {
        let left: bool = sqlx::query_scalar(GROUP_PHOTO_LEFT)
            .bind(group)
            .bind(att.to_vec())
            .fetch_one(&mut *conn)
            .await
            .map_err(db::db)?;
        if !left {
            gone.push(photo_ref(&group.hyphenated().to_string(), att));
        }
    }
    let refs: Vec<&str> = gone.iter().map(String::as_str).collect();
    keys::shred(conn, Domain::PHOTO, &refs).await?;
    Ok(u64::try_from(tags.len()).unwrap_or(u64::MAX))
}

pub async fn drop_group_photos(conn: &mut PgConnection, group: Uuid) -> StoreResult<u64> {
    let rows: Vec<(Uuid, Vec<u8>, Vec<u8>)> = sqlx::query_as(GROUP_PHOTOS_OF)
        .bind(group)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let released = release_group_photos(conn, rows).await?;
    metrics::counter!("doxland_core_media_shreds_total", "cause" => "group_ended")
        .increment(released);
    Ok(released)
}

pub async fn drop_group_avatar(conn: &mut PgConnection, group: Uuid) -> StoreResult<u64> {
    let rows: Vec<(Uuid, Vec<u8>, Vec<u8>)> = sqlx::query_as(GROUP_AVATAR_OF)
        .bind(group)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let released = release_group_photos(conn, rows).await?;
    metrics::counter!("doxland_core_media_shreds_total", "cause" => "group_avatar")
        .increment(released);
    Ok(released)
}

pub(crate) async fn expire_group_photos(
    store: &Store,
    now: OffsetDateTime,
    batch: u32,
) -> StoreResult<u64> {
    let mut tx = store.begin().await?;
    let rows: Vec<(Uuid, Vec<u8>, Vec<u8>)> = sqlx::query_as(GROUP_PHOTOS_DUE)
        .bind(now)
        .bind(i64::from(batch.clamp(1, 1000)))
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let released = release_group_photos(&mut tx, rows).await?;
    tx.commit().await.map_err(db::db)?;
    metrics::counter!("doxland_core_media_shreds_total", "cause" => "group_expired")
        .increment(released);
    Ok(released)
}

pub async fn hold_personal_data(
    store: &Store,
    conn: &mut PgConnection,
    paste: &str,
) -> StoreResult<u64> {
    let pending = sqlx::query(
        "UPDATE photos SET hold_reason = 'personal_data' WHERE paste_id = $1 AND world = 'public' AND state = 'pending'",
    )
    .bind(paste)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?
    .rows_affected();
    let public: Vec<(Vec<u8>, i64)> = sqlx::query_as(
        "SELECT att_id, phash FROM photos WHERE paste_id = $1 AND world = 'public' AND state = 'public' FOR UPDATE",
    )
    .bind(paste)
    .fetch_all(&mut *conn)
    .await
    .map_err(db::db)?;
    for (att, phash) in &public {
        let att = att_of(att)?;
        let sealed = super::photos::seal_phash(store, conn, paste, &att, *phash).await?;
        sqlx::query(
            "UPDATE photos SET state = 'review', hold_reason = 'personal_data', phash = NULL, phash_sealed = $3 \
             WHERE paste_id = $1 AND att_id = $2",
        )
        .bind(paste)
        .bind(att.to_vec())
        .bind(sealed)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    }
    if !public.is_empty() {
        sqlx::query("SELECT 1 FROM pastes WHERE id = $1 FOR UPDATE")
            .bind(paste)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        sqlx::query(
            "UPDATE pastes p SET photo_count = (SELECT count(*) FROM photos ph WHERE ph.paste_id = p.id AND ph.state = 'public') \
             WHERE p.id = $1",
        )
        .bind(paste)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    }
    Ok(pending + u64::try_from(public.len()).unwrap_or(u64::MAX))
}

pub(crate) async fn expire(
    store: &Store,
    now: OffsetDateTime,
    batch: u32,
) -> StoreResult<ExpireReport> {
    let limit = i64::from(batch.clamp(1, 1000));
    let mut tx = store.begin().await?;
    let expired: Vec<UploadRow> = sqlx::query_as(EXPIRE_UPLOADS)
        .bind(now)
        .bind(limit)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    for row in &expired {
        let ids = media_ids(&store.keys, row.ids_version()?).await?;
        uploads::shred(&mut tx, row, &ids).await?;
    }
    let pruned = sqlx::query(PRUNE_UPLOADS)
        .bind(now - SETTLED_KEPT)
        .bind(limit)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?
        .rows_affected();
    let held: Vec<(String, Vec<u8>)> = sqlx::query_as(HOLDS_ENDED)
        .bind(now)
        .bind(limit)
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let held: Vec<Doomed> = held
        .into_iter()
        .map(|(paste, att)| {
            Ok(Doomed {
                paste,
                att_id: att_of(&att)?,
            })
        })
        .collect::<StoreResult<_>>()?;
    close_photos(
        &mut tx,
        &held,
        PhotoState::Blocked,
        Some("child_safety"),
        None,
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    let report = ExpireReport {
        uploads: u64::try_from(expired.len()).unwrap_or(u64::MAX),
        pruned,
        holds: u64::try_from(held.len()).unwrap_or(u64::MAX),
    };
    metrics::counter!("doxland_core_photo_uploads_total", "mode" => "any", "outcome" => "expired")
        .increment(report.uploads);
    metrics::counter!("doxland_core_media_shreds_total", "cause" => "hold_ended")
        .increment(report.holds);
    Ok(report)
}

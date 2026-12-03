use doxland_seal::dxs1::Binding;
use doxland_seal::media::MediaIds;
use doxland_seal::registry::Purpose;
use doxland_seal::{Domain, PurposeKeyId};
use sqlx::PgConnection;
use uuid::Uuid;

use super::shred::{Doomed, att_of, close_photos};
use super::{PhotoState, current_ids, media_ids, photos};
use crate::Store;
use crate::audit::{self, Entry};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::{keyd_error, seal_text};
use crate::types::{ModActor, PasteId};
use crate::validate;

const VERSIONS_MAX: u32 = 8;
pub(super) const MATCHES: &str = "SELECT EXISTS (SELECT 1 FROM photo_blocklist WHERE kind = 'exact' AND exact_tag = ANY($1)) \
     OR EXISTS (SELECT 1 FROM photo_blocklist WHERE kind = 'perceptual' AND bit_count((phash # $2)::bit(64)) <= $3)";
pub(super) const EXACT_HITS: &str = "SELECT paste_id, att_id FROM photos WHERE exact_tag = $1 AND state = 'public' \
     AND world = 'public' FOR UPDATE";
pub(super) const PERCEPTUAL_HITS: &str = "SELECT paste_id, att_id FROM photos WHERE phash IS NOT NULL \
     AND bit_count((phash # $1)::bit(64)) <= $2 AND state = 'public' AND world = 'public' FOR UPDATE";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockSource {
    Photo { paste: PasteId, position: i16 },
    Digest { pixel_digest: [u8; 32], phash: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockEntry {
    pub exact: Uuid,
    pub perceptual: Uuid,
    pub blocked_photos: u64,
}

pub(crate) async fn versions(keys: &crate::keys::Keys) -> StoreResult<Vec<MediaIds>> {
    let current = current_ids(keys).await?;
    let mut version = current.version();
    let mut out = vec![current];
    while version > 1 && out.len() < usize::try_from(VERSIONS_MAX).unwrap_or(8) {
        version -= 1;
        match keys
            .keyd()
            .purpose_key(PurposeKeyId::CoreIds, version)
            .await
        {
            Ok(_) => out.push(media_ids(keys, version).await?),
            Err(doxland_seal::client::KeydError::Status(_)) => break,
            Err(error) => return Err(keyd_error(error)),
        }
    }
    Ok(out)
}

pub(crate) async fn matches(
    conn: &mut PgConnection,
    exact: &[[u8; 32]],
    phash: u64,
    distance: u32,
) -> StoreResult<bool> {
    let exact: Vec<Vec<u8>> = exact.iter().map(|tag| tag.to_vec()).collect();
    sqlx::query_scalar(MATCHES)
        .bind(exact)
        .bind(i64::from_be_bytes(phash.to_be_bytes()))
        .bind(i32::try_from(distance.min(64)).unwrap_or(64))
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

async fn insert(
    store: &Store,
    conn: &mut PgConnection,
    kind: &'static str,
    exact: Option<&[u8; 32]>,
    phash: Option<u64>,
    reason: &str,
    actor: &ModActor,
) -> StoreResult<Uuid> {
    let id = Uuid::now_v7();
    let reference = id.hyphenated().to_string();
    let dek = store
        .keys
        .object_key_or_create(conn, Domain::BLOCKLIST, &reference)
        .await?;
    let sealed = seal_text(
        &dek,
        Purpose::BLOCK_REASON,
        &Binding::new("photo_blocklist", "reason", &reference, 0),
        reason,
    )?
    .ok_or(StoreError::Field {
        field: "reason",
        code: "required",
    })?;
    let inserted: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO photo_blocklist (id, kind, exact_tag, phash, reason_sealed, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING RETURNING id",
    )
    .bind(id)
    .bind(kind)
    .bind(exact.map(|tag| tag.to_vec()))
    .bind(phash.map(|value| i64::from_be_bytes(value.to_be_bytes())))
    .bind(sealed)
    .bind(actor.id.0)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db::db)?;
    if let Some(id) = inserted {
        return Ok(id);
    }
    crate::keys::shred(conn, Domain::BLOCKLIST, &[&reference]).await?;
    let existing: Uuid = match (exact, phash) {
        (Some(tag), _) => sqlx::query_scalar(
            "SELECT id FROM photo_blocklist WHERE kind = 'exact' AND exact_tag = $1",
        )
        .bind(tag.to_vec())
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?,
        (None, Some(value)) => sqlx::query_scalar(
            "SELECT id FROM photo_blocklist WHERE kind = 'perceptual' AND phash = $1",
        )
        .bind(i64::from_be_bytes(value.to_be_bytes()))
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?,
        (None, None) => return Err(StoreError::NotFound),
    };
    Ok(existing)
}

pub(crate) async fn add(
    store: &Store,
    source: &BlockSource,
    distance: u32,
    reason: &str,
    actor: &ModActor,
) -> StoreResult<BlockEntry> {
    validate::staff(actor)?;
    let reason = validate::reason(reason)?;
    let mut tx = store.begin().await?;
    let (exact, phash) = match source {
        BlockSource::Digest {
            pixel_digest,
            phash,
        } => (
            current_ids(&store.keys).await?.exact_tag(pixel_digest),
            *phash,
        ),
        BlockSource::Photo { paste, position } => {
            photos::fingerprint(store, &mut tx, paste, *position).await?
        }
    };
    let exact_id = insert(store, &mut tx, "exact", Some(&exact), None, reason, actor).await?;
    let perceptual_id = insert(
        store,
        &mut tx,
        "perceptual",
        None,
        Some(phash),
        reason,
        actor,
    )
    .await?;
    let mut hits: Vec<(String, Vec<u8>)> = sqlx::query_as(EXACT_HITS)
        .bind(exact.to_vec())
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    let near: Vec<(String, Vec<u8>)> = sqlx::query_as(PERCEPTUAL_HITS)
        .bind(i64::from_be_bytes(phash.to_be_bytes()))
        .bind(i32::try_from(distance.min(64)).unwrap_or(64))
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    hits.extend(near);
    hits.sort();
    hits.dedup();
    let doomed: Vec<Doomed> = hits
        .into_iter()
        .map(|(paste, att)| {
            Ok(Doomed {
                paste,
                att_id: att_of(&att)?,
            })
        })
        .collect::<StoreResult<_>>()?;
    close_photos(&mut tx, &doomed, PhotoState::Blocked, Some("hash"), None).await?;
    let target = exact_id.hyphenated().to_string();
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: "photo.block",
            target_type: "blocklist",
            target_id: &target,
            reason,
            details: serde_json::json!({ "photos_blocked": doomed.len() }),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    metrics::counter!("doxland_core_photos_total", "world" => "public", "outcome" => "blocked")
        .increment(u64::try_from(doomed.len()).unwrap_or(u64::MAX));
    Ok(BlockEntry {
        exact: exact_id,
        perceptual: perceptual_id,
        blocked_photos: u64::try_from(doomed.len()).unwrap_or(u64::MAX),
    })
}

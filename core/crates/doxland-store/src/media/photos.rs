use doxland_media::{ContentType, Variant};
use doxland_seal::dxs1;
use doxland_seal::registry::Purpose;
use doxland_seal::{DataKey, Domain};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::bind::{
    VARIANTS_TABLE, alt_binding, manifest_binding, phash_photo_binding, variant_object,
};
use super::files::{self, Kind};
use super::shred::{Doomed, att_of, close_photos};
use super::{
    ATT_ID_LEN, HoldReason, PhotoState, Refusal, photo_ref, quota, refused, variant_binding,
    variant_of,
};
use crate::Store;
use crate::audit::{self, Entry};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::{open_text, sealed_error};
use crate::outbox;
use crate::types::{EventType, ModActor, PasteId, PasteStatus, UserId};
use crate::validate;

type ServeRow = (String, Vec<u8>, i16, i32, Vec<u8>, i16);
type VariantRow = (Vec<u8>, i16, i32, Option<i32>, Option<i32>);
type FingerprintRow = (Vec<u8>, Option<Vec<u8>>, Option<i64>, String);

const REEMIT_AFTER: time::Duration = time::Duration::minutes(10);
const REEMIT_FOR: time::Duration = time::Duration::hours(24);
const QUEUE_MAX: u32 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VariantSize {
    pub variant: Variant,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicItem {
    pub att_id: [u8; ATT_ID_LEN],
    pub position: i16,
    pub state: PhotoState,
    pub hold_reason: Option<HoldReason>,
    pub content_type: ContentType,
    pub width: u32,
    pub height: u32,
    pub alt: String,
    pub serve: Option<[u8; 16]>,
    pub variants: Vec<Variant>,
    pub sizes: Vec<VariantSize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtectedSlot {
    pub att_id: [u8; ATT_ID_LEN],
    pub position: i16,
    pub variants: Vec<(Variant, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhotoView {
    Public(Vec<PublicItem>),
    Protected {
        manifest: Option<Vec<u8>>,
        slots: Vec<ProtectedSlot>,
    },
}

pub struct ServedVariant {
    pub bytes: Zeroizing<Vec<u8>>,
    pub content_type: Option<ContentType>,
}

impl std::fmt::Debug for ServedVariant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServedVariant")
            .field("len", &self.bytes.len())
            .field("content_type", &self.content_type)
            .finish()
    }
}

pub type HeldVariant = ServedVariant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerdictOutcome {
    pub state: PhotoState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoReview {
    pub paste_id: PasteId,
    pub att_id: [u8; ATT_ID_LEN],
    pub position: i16,
    pub state: PhotoState,
    pub hold_reason: Option<HoldReason>,
    pub block_reason: Option<String>,
    pub world: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub alt: String,
    pub variants: Vec<Variant>,
    pub created_at: OffsetDateTime,
    pub reports: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewPage {
    pub items: Vec<PhotoReview>,
    pub next: Option<(OffsetDateTime, String, i16)>,
}

#[derive(sqlx::FromRow)]
struct PhotoRow {
    paste_id: String,
    att_id: Vec<u8>,
    position: i16,
    world: String,
    state: String,
    hold_reason: Option<String>,
    block_reason: Option<String>,
    content_type: Option<i16>,
    width: Option<i32>,
    height: Option<i32>,
    alt_sealed: Option<Vec<u8>>,
    alt_v: i32,
    serve_tag: Option<Vec<u8>>,
    created_at: OffsetDateTime,
}

macro_rules! photo_columns {
    () => {
        "ph.paste_id, ph.att_id, ph.position, ph.world, ph.state, ph.hold_reason, ph.block_reason, ph.content_type, \
         ph.width, ph.height, ph.alt_sealed, ph.alt_v, ph.serve_tag, ph.created_at"
    };
}

pub(super) const PHOTOS_OF: &str = concat!(
    "SELECT ",
    photo_columns!(),
    " FROM photos ph WHERE ph.paste_id = $1 ORDER BY ph.position"
);
pub(super) const PHOTO_AT: &str = concat!(
    "SELECT ",
    photo_columns!(),
    " FROM photos ph WHERE ph.paste_id = $1 AND ph.position = $2"
);
pub(super) const PHOTO_AT_LOCK: &str = concat!(
    "SELECT ",
    photo_columns!(),
    " FROM photos ph WHERE ph.paste_id = $1 AND ph.position = $2 FOR UPDATE"
);
pub(super) const QUEUE: &str = concat!(
    "SELECT ",
    photo_columns!(),
    " FROM photos ph WHERE (ph.state = 'review' OR (ph.block_reason = 'child_safety' AND ph.decided_at IS NULL)) \
     AND (ph.created_at, ph.paste_id, ph.position) > (COALESCE($1, '-infinity'::timestamptz), COALESCE($2, ''), COALESCE($3, -1)) \
     ORDER BY ph.created_at, ph.paste_id, ph.position LIMIT $4"
);

pub(super) const VARIANTS_OF: &str = "SELECT variant, stored_bytes FROM photo_variants WHERE paste_id = $1 AND att_id = $2 ORDER BY variant";
pub(super) const VARIANTS_OF_PASTE: &str = "SELECT att_id, variant, stored_bytes, width, height FROM photo_variants \
     WHERE paste_id = $1 ORDER BY att_id, variant";
pub(super) const VARIANT_FILE: &str = "SELECT stored_bytes, file_tag FROM photo_variants WHERE paste_id = $1 AND att_id = $2 AND variant = $3";
pub(super) const MANIFEST_AT: &str =
    "SELECT manifest_sealed FROM photo_manifests WHERE paste_id = $1 AND revision = $2";
pub(super) const SERVE_PUBLIC: &str = "SELECT ph.paste_id, ph.att_id, ph.content_type, v.stored_bytes, v.file_tag, v.variant \
     FROM photos ph \
     JOIN photo_variants v ON v.paste_id = ph.paste_id AND v.att_id = ph.att_id \
     AND (v.variant = $2 OR ($2 = $3 AND v.variant = $4 AND NOT EXISTS (SELECT 1 FROM photo_variants t \
          WHERE t.paste_id = ph.paste_id AND t.att_id = ph.att_id AND t.variant = $3))) \
     JOIN pastes p ON p.id = ph.paste_id \
     WHERE ph.serve_tag = $1 AND ph.state = 'public' AND p.status = 'active' \
     AND (p.expires_at IS NULL OR p.expires_at > now())";
pub(super) const SERVE_PROTECTED: &str = "SELECT v.stored_bytes, v.file_tag FROM photo_variants v \
     JOIN photos ph ON ph.paste_id = v.paste_id AND ph.att_id = v.att_id JOIN pastes p ON p.id = v.paste_id \
     WHERE v.paste_id = $1 AND v.att_id = $2 AND v.variant = $3 AND ph.world = 'e2e' \
     AND p.encrypted AND p.status = 'active' AND (p.expires_at IS NULL OR p.expires_at > now())";
pub(super) const SERVE_MESSAGE: &str = "SELECT stored_bytes, file_tag FROM dm_photos \
     WHERE conv_id = $1 AND att_id = $2 AND variant = $3 AND expires_at > now()";
pub(super) const SERVE_GROUP: &str = "SELECT p.stored_bytes, p.file_tag FROM group_photos p \
     JOIN groups g ON g.group_id = p.group_id AND g.state = 'active' \
     WHERE p.group_id = $1 AND p.att_id = $2 AND p.variant = $3 AND (p.seq = 0) = $4 \
     AND (p.expires_at IS NULL OR p.expires_at > now())";
pub(super) const REEMIT: &str = "UPDATE photos SET event_at = $1, events = events + 1 WHERE (paste_id, att_id) IN \
     (SELECT paste_id, att_id FROM photos WHERE state = 'pending' AND event_at <= $2 AND created_at > $3 \
      AND events < 200 ORDER BY event_at LIMIT $4 FOR UPDATE SKIP LOCKED) RETURNING paste_id, position";
pub(super) const OPEN_REPORTS: &str =
    "SELECT count(*) FROM reports WHERE paste_id = $1 AND att_id = $2 AND status = 'open'";

impl PhotoRow {
    fn att(&self) -> StoreResult<[u8; ATT_ID_LEN]> {
        att_of(&self.att_id)
    }

    fn state(&self) -> StoreResult<PhotoState> {
        PhotoState::parse(&self.state)
    }

    fn content_type(&self) -> StoreResult<ContentType> {
        self.content_type
            .and_then(|code| u8::try_from(code).ok())
            .and_then(ContentType::from_code)
            .ok_or_else(|| db::corrupt_row("photo content type"))
    }

    fn dimension(value: Option<i32>) -> StoreResult<u32> {
        value
            .and_then(|v| u32::try_from(v).ok())
            .ok_or_else(|| db::corrupt_row("photo dimension"))
    }
}

async fn variants_of(
    conn: &mut PgConnection,
    paste: &str,
    att: &[u8; ATT_ID_LEN],
) -> StoreResult<Vec<(Variant, u32)>> {
    let rows: Vec<(i16, i32)> = sqlx::query_as(VARIANTS_OF)
        .bind(paste)
        .bind(att.to_vec())
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    rows.into_iter()
        .map(|(code, stored)| {
            Ok((
                variant_of(code)?,
                u32::try_from(stored).map_err(|_| db::corrupt_row("photo size"))?,
            ))
        })
        .collect()
}

type StoredVariant = ([u8; ATT_ID_LEN], Variant, u32, Option<(u32, u32)>);

#[derive(Debug, Default)]
struct PasteVariants {
    rows: Vec<StoredVariant>,
}

impl PasteVariants {
    async fn load(conn: &mut PgConnection, paste: &str) -> StoreResult<PasteVariants> {
        let rows: Vec<VariantRow> = sqlx::query_as(VARIANTS_OF_PASTE)
            .bind(paste)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        let mut out = Vec::with_capacity(rows.len());
        for (att, code, stored, width, height) in rows {
            let size = match (width, height) {
                (Some(width), Some(height)) => Some((
                    u32::try_from(width).map_err(|_| db::corrupt_row("photo variant width"))?,
                    u32::try_from(height).map_err(|_| db::corrupt_row("photo variant height"))?,
                )),
                (None, None) => None,
                _ => return Err(db::corrupt_row("photo variant size")),
            };
            out.push((
                att_of(&att)?,
                variant_of(code)?,
                u32::try_from(stored).map_err(|_| db::corrupt_row("photo size"))?,
                size,
            ));
        }
        Ok(PasteVariants { rows: out })
    }

    fn stored(&self, att: &[u8; ATT_ID_LEN]) -> Vec<(Variant, u32)> {
        self.rows
            .iter()
            .filter(|(id, _, _, _)| id == att)
            .map(|(_, variant, stored, _)| (*variant, *stored))
            .collect()
    }

    fn sizes(&self, att: &[u8; ATT_ID_LEN]) -> StoreResult<Vec<VariantSize>> {
        self.rows
            .iter()
            .filter(|(id, _, _, _)| id == att)
            .map(|(_, variant, _, size)| {
                let (width, height) = size.ok_or_else(|| db::corrupt_row("photo variant size"))?;
                Ok(VariantSize {
                    variant: *variant,
                    width,
                    height,
                })
            })
            .collect()
    }
}

async fn photo_key(
    store: &Store,
    conn: &mut PgConnection,
    reference: &str,
) -> StoreResult<DataKey> {
    store
        .keys
        .object_key(conn, Domain::PHOTO, reference)
        .await?
        .ok_or(StoreError::NotFound)
}

async fn alt_of(store: &Store, conn: &mut PgConnection, row: &PhotoRow) -> StoreResult<String> {
    let Some(sealed) = row.alt_sealed.as_deref() else {
        return Ok(String::new());
    };
    let photo = photo_ref(&row.paste_id, &row.att()?);
    let dek = photo_key(store, conn, &photo).await?;
    let version = u32::try_from(row.alt_v).map_err(|_| db::corrupt_row("alt version"))?;
    open_text(
        Some(&dek),
        Purpose::PHOTO_ALT,
        &alt_binding(&photo, version),
        Some(sealed),
    )
}

async fn protected_view(
    store: &Store,
    conn: &mut PgConnection,
    paste: &PasteId,
    revision: i32,
    rows: &[PhotoRow],
) -> StoreResult<PhotoView> {
    let stored = PasteVariants::load(conn, paste.as_str()).await?;
    let mut slots = Vec::with_capacity(rows.len());
    for row in rows.iter().filter(|row| row.world == "e2e") {
        let att = row.att()?;
        slots.push(ProtectedSlot {
            att_id: att,
            position: row.position,
            variants: stored.stored(&att),
        });
    }
    let sealed: Option<Vec<u8>> = sqlx::query_scalar(MANIFEST_AT)
        .bind(paste.as_str())
        .bind(revision)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let manifest = match sealed {
        Some(sealed) => {
            let dek = store
                .keys
                .object_key(conn, Domain::PASTE, paste.as_str())
                .await?
                .ok_or_else(|| db::corrupt_row("paste key"))?;
            let version = u32::try_from(revision).map_err(|_| db::corrupt_row("revision"))?;
            let opened = dxs1::open(
                &dek,
                Purpose::PHOTO_MANIFEST,
                &manifest_binding(paste.as_str(), version),
                &sealed,
            )
            .map_err(sealed_error)?;
            Some(opened.to_vec())
        }
        None => None,
    };
    Ok(PhotoView::Protected { manifest, slots })
}

async fn public_item(
    store: &Store,
    conn: &mut PgConnection,
    row: &PhotoRow,
    stored: &PasteVariants,
) -> StoreResult<PublicItem> {
    let state = row.state()?;
    let att = row.att()?;
    let visible = matches!(
        state,
        PhotoState::Public | PhotoState::Pending | PhotoState::Review
    );
    let (sizes, alt) = if visible {
        (stored.sizes(&att)?, alt_of(store, conn, row).await?)
    } else {
        (Vec::new(), String::new())
    };
    let variants = sizes.iter().map(|size| size.variant).collect();
    let serve = match (state, row.serve_tag.as_deref()) {
        (PhotoState::Public, Some(tag)) => {
            Some(tag.try_into().map_err(|_| db::corrupt_row("serve tag"))?)
        }
        _ => None,
    };
    Ok(PublicItem {
        att_id: att,
        position: row.position,
        state,
        hold_reason: HoldReason::parse(row.hold_reason.as_deref())?,
        content_type: row.content_type()?,
        width: PhotoRow::dimension(row.width)?,
        height: PhotoRow::dimension(row.height)?,
        alt,
        serve,
        variants,
        sizes,
    })
}

pub(crate) async fn view(
    store: &Store,
    paste: &PasteId,
    viewer: Option<UserId>,
    staff: bool,
) -> StoreResult<Option<PhotoView>> {
    let mut conn = store.acquire().await?;
    let head: Option<(Option<Uuid>, bool, i32)> = sqlx::query_as(
        "SELECT owner_id, encrypted, revision FROM pastes WHERE id = $1 AND status <> 'deleted'",
    )
    .bind(paste.as_str())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db::db)?;
    let Some((owner, encrypted, revision)) = head else {
        return Ok(None);
    };
    let rows: Vec<PhotoRow> = sqlx::query_as(PHOTOS_OF)
        .bind(paste.as_str())
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    if rows.is_empty() {
        return Ok(None);
    }
    if encrypted {
        return protected_view(store, &mut conn, paste, revision, &rows)
            .await
            .map(Some);
    }
    let privileged = staff || viewer.is_some_and(|user| owner == Some(user.0));
    let stored = PasteVariants::load(&mut conn, paste.as_str()).await?;
    let mut items = Vec::new();
    for row in rows.iter().filter(|row| row.world == "public") {
        if privileged || row.state()? == PhotoState::Public {
            items.push(public_item(store, &mut conn, row, &stored).await?);
        }
    }
    Ok(Some(PhotoView::Public(items)))
}

async fn read_variant(
    store: &Store,
    conn: &mut PgConnection,
    table: &'static str,
    reference: &str,
    variant: Variant,
    stored: i32,
    tag: Vec<u8>,
) -> StoreResult<Zeroizing<Vec<u8>>> {
    let len = usize::try_from(stored).map_err(|_| db::corrupt_row("photo size"))?;
    let binding = variant_binding(reference, variant);
    let object = doxland_seal::media::MediaObject {
        table,
        ..variant_object(&binding, len)
    };
    let tag: [u8; 32] = tag
        .try_into()
        .map_err(|_| db::corrupt_row("media file tag"))?;
    let dek = photo_key(store, conn, reference).await?;
    let file = files::read(
        store,
        tag,
        Kind::Media,
        object.file_len().map_err(sealed_error)?,
    )
    .await?;
    object.open(&dek, &file).map_err(sealed_error)
}

pub(crate) async fn serve_public(
    store: &Store,
    serve: &[u8; 16],
    variant: Variant,
) -> StoreResult<(Variant, ServedVariant)> {
    let mut conn = store.acquire().await?;
    let row: Option<ServeRow> = sqlx::query_as(SERVE_PUBLIC)
        .bind(serve.to_vec())
        .bind(variant.db_code())
        .bind(Variant::Thumb.db_code())
        .bind(Variant::Display.db_code())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let (paste, att, content_type, stored, tag, served) = row.ok_or(StoreError::NotFound)?;
    let variant = variant_of(served)?;
    let reference = photo_ref(&paste, &att_of(&att)?);
    let bytes = read_variant(
        store,
        &mut conn,
        VARIANTS_TABLE,
        &reference,
        variant,
        stored,
        tag,
    )
    .await?;
    let content_type = u8::try_from(content_type)
        .ok()
        .and_then(ContentType::from_code)
        .ok_or_else(|| db::corrupt_row("photo content type"))?;
    if !content_type.starts(&bytes) {
        return Err(db::corrupt_row("photo bytes"));
    }
    Ok((
        variant,
        ServedVariant {
            bytes,
            content_type: Some(content_type),
        },
    ))
}

pub(crate) async fn serve_protected(
    store: &Store,
    paste: &PasteId,
    att_id: &[u8; ATT_ID_LEN],
    variant: Variant,
) -> StoreResult<ServedVariant> {
    let mut conn = store.acquire().await?;
    let row: Option<(i32, Vec<u8>)> = sqlx::query_as(SERVE_PROTECTED)
        .bind(paste.as_str())
        .bind(att_id.to_vec())
        .bind(variant.db_code())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let (stored, tag) = row.ok_or(StoreError::NotFound)?;
    let reference = photo_ref(paste.as_str(), att_id);
    let bytes = read_variant(
        store,
        &mut conn,
        VARIANTS_TABLE,
        &reference,
        variant,
        stored,
        tag,
    )
    .await?;
    if doxland_e2e::photo::validate_photo(&bytes).is_err() {
        return Err(db::corrupt_row("photo envelope"));
    }
    Ok(ServedVariant {
        bytes,
        content_type: None,
    })
}

pub(crate) async fn serve_message(
    store: &Store,
    conversation: Uuid,
    att_id: &[u8; ATT_ID_LEN],
    variant: Variant,
) -> StoreResult<ServedVariant> {
    let mut conn = store.acquire().await?;
    let row: Option<(i32, Vec<u8>)> = sqlx::query_as(SERVE_MESSAGE)
        .bind(conversation)
        .bind(att_id.to_vec())
        .bind(variant.db_code())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let (stored, tag) = row.ok_or(StoreError::NotFound)?;
    let reference = photo_ref(&conversation.hyphenated().to_string(), att_id);
    let bytes = read_variant(
        store,
        &mut conn,
        "dm_photos",
        &reference,
        variant,
        stored,
        tag,
    )
    .await?;
    Ok(ServedVariant {
        bytes,
        content_type: None,
    })
}

pub(crate) async fn serve_group(
    store: &Store,
    group: Uuid,
    att_id: &[u8; ATT_ID_LEN],
    variant: Variant,
    avatar: bool,
) -> StoreResult<ServedVariant> {
    let mut conn = store.acquire().await?;
    let row: Option<(i32, Vec<u8>)> = sqlx::query_as(SERVE_GROUP)
        .bind(group)
        .bind(att_id.to_vec())
        .bind(variant.db_code())
        .bind(avatar)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let (stored, tag) = row.ok_or(StoreError::NotFound)?;
    let reference = photo_ref(&group.hyphenated().to_string(), att_id);
    let bytes = read_variant(
        store,
        &mut conn,
        "group_photos",
        &reference,
        variant,
        stored,
        tag,
    )
    .await?;
    Ok(ServedVariant {
        bytes,
        content_type: None,
    })
}

async fn public_bytes(
    store: &Store,
    conn: &mut PgConnection,
    row: &PhotoRow,
    variant: Variant,
) -> StoreResult<ServedVariant> {
    let att = row.att()?;
    let stored: Option<(i32, Vec<u8>)> = sqlx::query_as(VARIANT_FILE)
        .bind(&row.paste_id)
        .bind(att.to_vec())
        .bind(variant.db_code())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let (len, tag) = stored.ok_or(StoreError::NotFound)?;
    let reference = photo_ref(&row.paste_id, &att);
    let bytes = read_variant(store, conn, VARIANTS_TABLE, &reference, variant, len, tag).await?;
    let content_type = row.content_type()?;
    if !content_type.starts(&bytes) {
        return Err(db::corrupt_row("photo bytes"));
    }
    Ok(ServedVariant {
        bytes,
        content_type: Some(content_type),
    })
}

pub(crate) async fn held(
    store: &Store,
    paste: &PasteId,
    position: i16,
    variant: Variant,
    viewer: UserId,
    staff: bool,
) -> StoreResult<HeldVariant> {
    let mut conn = store.acquire().await?;
    let owner: Option<Option<Uuid>> =
        sqlx::query_scalar("SELECT owner_id FROM pastes WHERE id = $1 AND status <> 'deleted'")
            .bind(paste.as_str())
            .fetch_optional(&mut *conn)
            .await
            .map_err(db::db)?;
    let owner = owner.ok_or(StoreError::NotFound)?;
    if !staff && owner != Some(viewer.0) {
        return Err(StoreError::NotFound);
    }
    let row: PhotoRow = sqlx::query_as(PHOTO_AT)
        .bind(paste.as_str())
        .bind(position)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?;
    let state = row.state()?;
    if row.world != "public"
        || !matches!(
            state,
            PhotoState::Pending | PhotoState::Review | PhotoState::Public
        )
    {
        return Err(StoreError::NotFound);
    }
    public_bytes(store, &mut conn, &row, variant).await
}

pub(crate) async fn scanner_display(
    store: &Store,
    paste: &PasteId,
    position: i16,
) -> StoreResult<HeldVariant> {
    let mut conn = store.acquire().await?;
    let row: PhotoRow = sqlx::query_as(PHOTO_AT)
        .bind(paste.as_str())
        .bind(position)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?;
    if row.world != "public" {
        return Err(StoreError::NotFound);
    }
    if row.state()? != PhotoState::Pending {
        return Err(refused(Refusal::Stale));
    }
    public_bytes(store, &mut conn, &row, Variant::Display).await
}

pub(crate) async fn seal_phash(
    store: &Store,
    conn: &mut PgConnection,
    paste: &str,
    att: &[u8; ATT_ID_LEN],
    phash: i64,
) -> StoreResult<Vec<u8>> {
    let photo = photo_ref(paste, att);
    let dek = photo_key(store, conn, &photo).await?;
    dxs1::seal(
        &dek,
        Purpose::PHOTO_HASH,
        &phash_photo_binding(&photo),
        &phash.to_be_bytes(),
    )
    .map_err(sealed_error)
}

async fn open_phash(
    store: &Store,
    conn: &mut PgConnection,
    paste: &str,
    att: &[u8; ATT_ID_LEN],
) -> StoreResult<i64> {
    let sealed: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT phash_sealed FROM photos WHERE paste_id = $1 AND att_id = $2")
            .bind(paste)
            .bind(att.to_vec())
            .fetch_one(&mut *conn)
            .await
            .map_err(db::db)?;
    let sealed = sealed.ok_or_else(|| db::corrupt_row("photo phash"))?;
    let photo = photo_ref(paste, att);
    let dek = photo_key(store, conn, &photo).await?;
    let bytes = dxs1::open(
        &dek,
        Purpose::PHOTO_HASH,
        &phash_photo_binding(&photo),
        &sealed,
    )
    .map_err(sealed_error)?;
    let raw: [u8; 8] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| db::corrupt_row("photo phash"))?;
    Ok(i64::from_be_bytes(raw))
}

async fn publish(
    store: &Store,
    conn: &mut PgConnection,
    paste: &str,
    att: &[u8; ATT_ID_LEN],
) -> StoreResult<()> {
    let phash = open_phash(store, conn, paste, att).await?;
    sqlx::query(
        "UPDATE photos SET state = 'public', hold_reason = NULL, phash = $3, phash_sealed = NULL WHERE paste_id = $1 AND att_id = $2",
    )
    .bind(paste)
    .bind(att.to_vec())
    .bind(phash)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    recount(conn, paste).await
}

async fn recount(conn: &mut PgConnection, paste: &str) -> StoreResult<()> {
    sqlx::query("SELECT 1 FROM pastes WHERE id = $1 FOR UPDATE")
        .bind(paste)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    sqlx::query(
        "UPDATE pastes p SET photo_count = (SELECT count(*) FROM photos ph WHERE ph.paste_id = p.id AND ph.state = 'public') \
         WHERE p.id = $1 AND NOT p.encrypted",
    )
    .bind(paste)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn verdict(
    store: &Store,
    paste: &PasteId,
    position: i16,
    clear: Option<bool>,
    hold_days: u32,
) -> StoreResult<VerdictOutcome> {
    let mut tx = store.begin().await?;
    let row: PhotoRow = sqlx::query_as(PHOTO_AT_LOCK)
        .bind(paste.as_str())
        .bind(position)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?;
    if row.world != "public" {
        return Err(StoreError::NotFound);
    }
    if row.state()? != PhotoState::Pending {
        return Err(refused(Refusal::Stale));
    }
    let att = row.att()?;
    let state = match clear {
        None => {
            metrics::counter!("doxland_core_photo_verdicts_total", "result" => "error")
                .increment(1);
            PhotoState::Pending
        }
        Some(true) => {
            if row.hold_reason.is_some() {
                sqlx::query(
                    "UPDATE photos SET state = 'review' WHERE paste_id = $1 AND att_id = $2",
                )
                .bind(paste.as_str())
                .bind(att.to_vec())
                .execute(&mut *tx)
                .await
                .map_err(db::db)?;
                metrics::counter!("doxland_core_photos_total", "world" => "public", "outcome" => "review").increment(1);
                PhotoState::Review
            } else {
                publish(store, &mut tx, paste.as_str(), &att).await?;
                metrics::counter!("doxland_core_photos_total", "world" => "public", "outcome" => "public").increment(1);
                PhotoState::Public
            }
        }
        Some(false) => {
            let owner: Option<Uuid> =
                sqlx::query_scalar("SELECT owner_id FROM pastes WHERE id = $1")
                    .bind(paste.as_str())
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
            if let Some(owner) = owner {
                quota::suspend(&mut tx, UserId(owner)).await?;
            }
            let hold = (hold_days > 0)
                .then(|| OffsetDateTime::now_utc() + time::Duration::days(i64::from(hold_days)));
            let doomed = [Doomed {
                paste: paste.as_str().to_owned(),
                att_id: att,
            }];
            close_photos(
                &mut tx,
                &doomed,
                PhotoState::Blocked,
                Some("child_safety"),
                hold,
            )
            .await?;
            let pinned: Option<bool> = sqlx::query_scalar(
                "UPDATE pastes SET status = 'hidden', status_changed_at = now() WHERE id = $1 AND status = 'active' \
                 RETURNING EXISTS (SELECT 1 FROM pins WHERE paste_id = $1)",
            )
            .bind(paste.as_str())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db::db)?;
            if let Some(pinned) = pinned {
                outbox::push(
                    &mut tx,
                    store.trace(),
                    EventType::PasteUpdated,
                    paste.as_str(),
                    &outbox::updated_payload(paste.as_str(), "status", PasteStatus::Hidden, pinned),
                )
                .await?;
            }
            metrics::counter!("doxland_core_photos_total", "world" => "public", "outcome" => "blocked").increment(1);
            tracing::warn!(
                code = "photo_child_safety_match",
                "a public photo matched the child-safety check"
            );
            PhotoState::Blocked
        }
    };
    tx.commit().await.map_err(db::db)?;
    Ok(VerdictOutcome { state })
}

async fn review_of(
    store: &Store,
    conn: &mut PgConnection,
    row: &PhotoRow,
) -> StoreResult<PhotoReview> {
    let att = row.att()?;
    let state = row.state()?;
    let visible = row.world == "public"
        && matches!(
            state,
            PhotoState::Pending | PhotoState::Review | PhotoState::Public
        );
    let reports: i64 = sqlx::query_scalar(OPEN_REPORTS)
        .bind(&row.paste_id)
        .bind(att.to_vec())
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(PhotoReview {
        paste_id: PasteId::parse(&row.paste_id).map_err(|_| db::corrupt_row("paste id"))?,
        att_id: att,
        position: row.position,
        state,
        hold_reason: HoldReason::parse(row.hold_reason.as_deref())?,
        block_reason: row.block_reason.clone(),
        world: row.world.clone(),
        width: row.width.and_then(|v| u32::try_from(v).ok()),
        height: row.height.and_then(|v| u32::try_from(v).ok()),
        alt: if visible {
            alt_of(store, conn, row).await?
        } else {
            String::new()
        },
        variants: if visible {
            variants_of(conn, &row.paste_id, &att)
                .await?
                .into_iter()
                .map(|(variant, _)| variant)
                .collect()
        } else {
            Vec::new()
        },
        created_at: row.created_at,
        reports,
    })
}

pub(crate) async fn queue(
    store: &Store,
    after: Option<(OffsetDateTime, String, i16)>,
    limit: u32,
) -> StoreResult<ReviewPage> {
    let limit = limit.clamp(1, QUEUE_MAX);
    let mut conn = store.acquire().await?;
    let (at, paste, position) = match &after {
        Some((at, paste, position)) => (Some(*at), Some(paste.clone()), Some(*position)),
        None => (None, None, None),
    };
    let rows: Vec<PhotoRow> = sqlx::query_as(QUEUE)
        .bind(at)
        .bind(paste)
        .bind(position)
        .bind(i64::from(limit) + 1)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
    let mut items = Vec::with_capacity(rows.len());
    for row in rows
        .iter()
        .take(usize::try_from(limit).unwrap_or(usize::MAX))
    {
        items.push(review_of(store, &mut conn, row).await?);
    }
    let next = if more {
        items.last().map(|item| {
            (
                item.created_at,
                item.paste_id.as_str().to_owned(),
                item.position,
            )
        })
    } else {
        None
    };
    Ok(ReviewPage { items, next })
}

pub(crate) async fn review_item(
    store: &Store,
    paste: &PasteId,
    position: i16,
) -> StoreResult<PhotoReview> {
    let mut conn = store.acquire().await?;
    let row: PhotoRow = sqlx::query_as(PHOTO_AT)
        .bind(paste.as_str())
        .bind(position)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?;
    review_of(store, &mut conn, &row).await
}

pub(crate) async fn decide(
    store: &Store,
    paste: &PasteId,
    position: i16,
    approve: bool,
    reason: &str,
    actor: &ModActor,
) -> StoreResult<PhotoState> {
    validate::staff(actor)?;
    let reason = validate::reason(reason)?;
    let mut tx = store.begin().await?;
    let row: PhotoRow = sqlx::query_as(PHOTO_AT_LOCK)
        .bind(paste.as_str())
        .bind(position)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)?;
    let state = row.state()?;
    let att = row.att()?;
    let child_safety = row.block_reason.as_deref() == Some("child_safety");
    let outcome = match (approve, state) {
        (true, PhotoState::Review) => {
            publish(store, &mut tx, paste.as_str(), &att).await?;
            PhotoState::Public
        }
        (false, PhotoState::Review | PhotoState::Pending | PhotoState::Public)
            if row.world == "public" =>
        {
            let doomed = [Doomed {
                paste: paste.as_str().to_owned(),
                att_id: att,
            }];
            close_photos(&mut tx, &doomed, PhotoState::Removed, None, None).await?;
            PhotoState::Removed
        }
        (false, PhotoState::Blocked) if child_safety => PhotoState::Blocked,
        _ => return Err(refused(Refusal::Stale)),
    };
    sqlx::query(
        "UPDATE photos SET decided_at = now(), decided_by = $3 WHERE paste_id = $1 AND att_id = $2",
    )
    .bind(paste.as_str())
    .bind(att.to_vec())
    .bind(actor.id.0)
    .execute(&mut *tx)
    .await
    .map_err(db::db)?;
    let target = format!("{}/{}", paste.as_str(), row.position);
    audit::append(
        &store.keys,
        &mut tx,
        actor,
        Entry {
            action: if approve {
                "photo.approve"
            } else {
                "photo.remove"
            },
            target_type: "photo",
            target_id: &target,
            reason,
            details: serde_json::json!({ "state": outcome.as_str() }),
        },
    )
    .await?;
    tx.commit().await.map_err(db::db)?;
    metrics::counter!("doxland_core_photos_total", "world" => "public", "outcome" => outcome.as_str()).increment(1);
    Ok(outcome)
}

pub(crate) async fn fingerprint(
    store: &Store,
    conn: &mut PgConnection,
    paste: &PasteId,
    position: i16,
) -> StoreResult<([u8; 32], u64)> {
    let row: Option<FingerprintRow> = sqlx::query_as(
        "SELECT att_id, exact_tag, phash, state FROM photos WHERE paste_id = $1 AND position = $2 AND world = 'public' FOR UPDATE",
    )
    .bind(paste.as_str())
    .bind(position)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db::db)?;
    let (att, exact, phash, state) = row.ok_or(StoreError::NotFound)?;
    let att = att_of(&att)?;
    let exact: [u8; 32] = exact
        .ok_or(StoreError::NotFound)?
        .try_into()
        .map_err(|_| db::corrupt_row("exact tag"))?;
    let phash = match (phash, PhotoState::parse(&state)?) {
        (Some(value), _) => value,
        (None, PhotoState::Pending | PhotoState::Review) => {
            open_phash(store, conn, paste.as_str(), &att).await?
        }
        (None, _) => return Err(StoreError::NotFound),
    };
    Ok((exact, u64::from_be_bytes(phash.to_be_bytes())))
}

pub(crate) async fn reemit(store: &Store, now: OffsetDateTime, batch: u32) -> StoreResult<u64> {
    let mut tx = store.begin().await?;
    let due: Vec<(String, i16)> = sqlx::query_as(REEMIT)
        .bind(now)
        .bind(now - REEMIT_AFTER)
        .bind(now - REEMIT_FOR)
        .bind(i64::from(batch.clamp(1, 500)))
        .fetch_all(&mut *tx)
        .await
        .map_err(db::db)?;
    for (paste, position) in &due {
        outbox::push(
            &mut tx,
            store.trace(),
            EventType::PhotoCreated,
            paste,
            &serde_json::json!({ "paste_id": paste, "position": position }),
        )
        .await?;
    }
    tx.commit().await.map_err(db::db)?;
    let count = u64::try_from(due.len()).unwrap_or(u64::MAX);
    metrics::counter!("doxland_core_photo_events_reemitted_total").increment(count);
    Ok(count)
}

pub(crate) async fn count(store: &Store, paste: &PasteId) -> StoreResult<i16> {
    let mut conn = store.acquire().await?;
    sqlx::query_scalar("SELECT photo_count FROM pastes WHERE id = $1")
        .bind(paste.as_str())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?
        .ok_or(StoreError::NotFound)
}

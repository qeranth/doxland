use std::fmt;

use doxland_media::Variant;
use doxland_seal::Domain;
use doxland_seal::dxs1::{self, Binding};
use doxland_seal::media::MediaIds;
use doxland_seal::registry::Purpose;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::files::{self, Kind};
use super::quota::{self, Charge, PhotoLimits};
use super::{
    ATT_ID_LEN, CHUNK_LEN, E2E_UPLOAD_MAX, PUBLIC_UPLOAD_MAX, Refusal, UPLOAD_LIFETIME,
    current_ids, field, media_ids, refused, upload_ref,
};
use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::{self, sealed_error};
use crate::types::UserId;

pub(crate) const TABLE: &str = "staged_uploads";
const CHUNK_COLUMN: &str = "chunk";
macro_rules! upload_columns {
    () => {
        "id, user_id, purpose, mode, declared_bytes, att_id, variant, orientation, token_tag, ids_v, chunks, \
         state, failure, attempts, expires_at"
    };
}

pub(crate) use upload_columns;

macro_rules! settled_columns {
    () => {
        "retry_at = NULL, content_type = NULL, width = NULL, height = NULL, exact_tag = NULL, phash_sealed = NULL, \
         hold_document = NULL"
    };
}

pub(crate) use settled_columns;

pub(super) const SELECT_UPLOAD: &str = concat!(
    "SELECT ",
    upload_columns!(),
    " FROM staged_uploads WHERE id = $1"
);
pub(super) const LOCK_UPLOAD: &str = concat!(
    "SELECT ",
    upload_columns!(),
    " FROM staged_uploads WHERE id = $1 FOR UPDATE"
);
const APPEND_CHUNK: &str = concat!(
    "UPDATE staged_uploads SET chunks = array_append(chunks, $2) WHERE id = $1 RETURNING ",
    upload_columns!()
);
const SET_STATE: &str = concat!(
    "UPDATE staged_uploads SET state = $2, failure = $3, ",
    settled_columns!(),
    " WHERE id = $1 RETURNING ",
    upload_columns!()
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UploadPurpose {
    PastePhoto,
    MessagePhoto,
    GroupPhoto,
    GroupAvatar,
}

impl UploadPurpose {
    pub const fn as_str(self) -> &'static str {
        match self {
            UploadPurpose::PastePhoto => "paste_photo",
            UploadPurpose::MessagePhoto => "message_photo",
            UploadPurpose::GroupPhoto => "group_photo",
            UploadPurpose::GroupAvatar => "group_avatar",
        }
    }

    pub fn parse(value: &str) -> Option<UploadPurpose> {
        match value {
            "paste_photo" => Some(UploadPurpose::PastePhoto),
            "message_photo" => Some(UploadPurpose::MessagePhoto),
            "group_photo" => Some(UploadPurpose::GroupPhoto),
            "group_avatar" => Some(UploadPurpose::GroupAvatar),
            _ => None,
        }
    }

    pub const fn accepts(self, variant: Variant) -> bool {
        match self {
            UploadPurpose::GroupAvatar => matches!(variant, Variant::Thumb | Variant::Display),
            UploadPurpose::PastePhoto | UploadPurpose::MessagePhoto | UploadPurpose::GroupPhoto => {
                true
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UploadMode {
    E2e,
    Public,
}

impl UploadMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            UploadMode::E2e => "e2e",
            UploadMode::Public => "public",
        }
    }

    pub fn parse(value: &str) -> Option<UploadMode> {
        match value {
            "e2e" => Some(UploadMode::E2e),
            "public" => Some(UploadMode::Public),
            _ => None,
        }
    }

    pub const fn max_bytes(self) -> u64 {
        match self {
            UploadMode::E2e => E2E_UPLOAD_MAX,
            UploadMode::Public => PUBLIC_UPLOAD_MAX,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewUpload {
    pub user: UserId,
    pub purpose: UploadPurpose,
    pub mode: UploadMode,
    pub declared_bytes: u64,
    pub att_id: Option<[u8; ATT_ID_LEN]>,
    pub variant: Option<Variant>,
    pub orientation: Option<u8>,
}

impl NewUpload {
    fn check(&self) -> StoreResult<()> {
        let shape = match self.mode {
            UploadMode::E2e => {
                self.att_id.is_some_and(|att| att != [0; ATT_ID_LEN])
                    && self
                        .variant
                        .is_some_and(|variant| self.purpose.accepts(variant))
                    && self.orientation.is_none()
            }
            UploadMode::Public => {
                self.purpose == UploadPurpose::PastePhoto
                    && self.att_id.is_none()
                    && self.variant.is_none()
                    && self.orientation.is_some_and(|o| (1..=8).contains(&o))
            }
        };
        if !shape {
            return Err(field("mode", "invalid"));
        }
        if self.declared_bytes == 0 || self.declared_bytes > self.mode.max_bytes() {
            return Err(field("declared_bytes", "too_large"));
        }
        Ok(())
    }

    fn charge(&self) -> StoreResult<Charge> {
        let bytes =
            i64::try_from(self.declared_bytes).map_err(|_| field("declared_bytes", "too_large"))?;
        let counts_slot = self.mode == UploadMode::E2e && self.variant == Some(Variant::Display);
        Ok(Charge {
            photos: i32::from(self.mode == UploadMode::Public),
            slots: i32::from(counts_slot),
            bytes,
        })
    }
}

pub struct StagedUpload {
    pub id: Uuid,
    pub token: Zeroizing<[u8; 32]>,
    pub chunk: usize,
    pub expires_at: OffsetDateTime,
}

impl fmt::Debug for StagedUpload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StagedUpload")
            .field("id", &self.id)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadView {
    pub received: Vec<(u64, u64)>,
    pub total: u64,
    pub state: &'static str,
    pub failure: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct UploadRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub purpose: String,
    pub mode: String,
    pub declared_bytes: i64,
    pub att_id: Option<Vec<u8>>,
    pub variant: Option<i16>,
    pub orientation: Option<i16>,
    pub token_tag: Vec<u8>,
    pub ids_v: i32,
    pub chunks: Vec<i32>,
    pub state: String,
    pub failure: Option<String>,
    pub attempts: i16,
    pub expires_at: OffsetDateTime,
}

impl UploadRow {
    pub(crate) fn mode(&self) -> StoreResult<UploadMode> {
        UploadMode::parse(&self.mode).ok_or_else(|| db::corrupt_row("upload mode"))
    }

    pub(crate) fn purpose(&self) -> StoreResult<UploadPurpose> {
        UploadPurpose::parse(&self.purpose).ok_or_else(|| db::corrupt_row("upload purpose"))
    }

    pub(crate) fn total(&self) -> StoreResult<usize> {
        usize::try_from(self.declared_bytes).map_err(|_| db::corrupt_row("upload size"))
    }

    pub(crate) fn chunk_count(&self) -> StoreResult<usize> {
        Ok(self.total()?.div_ceil(CHUNK_LEN))
    }

    pub(crate) fn chunk_len(&self, index: usize) -> StoreResult<usize> {
        let total = self.total()?;
        let start = index * CHUNK_LEN;
        if start >= total {
            return Err(db::corrupt_row("upload chunk"));
        }
        Ok(CHUNK_LEN.min(total - start))
    }

    pub(crate) fn ids_version(&self) -> StoreResult<u32> {
        u32::try_from(self.ids_v).map_err(|_| db::corrupt_row("upload key version"))
    }

    pub(crate) fn att_id(&self) -> StoreResult<Option<[u8; ATT_ID_LEN]>> {
        self.att_id
            .as_deref()
            .map(|bytes| {
                bytes
                    .try_into()
                    .map_err(|_| db::corrupt_row("upload att_id"))
            })
            .transpose()
    }

    pub(crate) fn variant(&self) -> StoreResult<Option<Variant>> {
        self.variant.map(super::variant_of).transpose()
    }

    pub(crate) fn live(&self) -> bool {
        matches!(
            self.state.as_str(),
            "open" | "complete" | "processing" | "ready"
        )
    }

    pub(crate) fn chunk_files(&self, ids: &MediaIds) -> StoreResult<Vec<[u8; 32]>> {
        (0..self.chunk_count()?)
            .map(|index| chunk_tag(ids, self.id, index))
            .collect()
    }
}

pub(crate) fn chunk_tag(ids: &MediaIds, upload: Uuid, index: usize) -> StoreResult<[u8; 32]> {
    ids.file_tag(TABLE, &format!("{}/{index}", upload_ref(upload)))
        .map_err(sealed_error)
}

fn chunk_binding(row: &str) -> Binding<'_> {
    Binding::new(TABLE, CHUNK_COLUMN, row, 0)
}

pub(crate) async fn load(
    conn: &mut PgConnection,
    id: Uuid,
    lock: bool,
) -> StoreResult<Option<UploadRow>> {
    sqlx::query_as::<_, UploadRow>(if lock { LOCK_UPLOAD } else { SELECT_UPLOAD })
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)
}

fn view(row: &UploadRow) -> StoreResult<UploadView> {
    let total = u64::try_from(row.declared_bytes).map_err(|_| db::corrupt_row("upload size"))?;
    let mut indices: Vec<u64> = row
        .chunks
        .iter()
        .map(|index| u64::try_from(*index).map_err(|_| db::corrupt_row("upload chunk")))
        .collect::<StoreResult<_>>()?;
    indices.sort_unstable();
    let chunk = u64::try_from(CHUNK_LEN).unwrap_or(u64::MAX);
    let mut received: Vec<(u64, u64)> = Vec::new();
    for index in indices {
        let start = index * chunk;
        let end = total.min(start + chunk);
        match received.last_mut() {
            Some(last) if last.1 == start => last.1 = end,
            _ => received.push((start, end)),
        }
    }
    let state = match (row.state.as_str(), row.mode.as_str()) {
        ("open", _) => "receiving",
        ("complete", "public") | ("processing", _) => "processing",
        ("complete" | "ready", _) => "complete",
        ("failed", _) => "failed",
        ("expired", _) => "expired",
        _ => return Err(StoreError::NotFound),
    };
    Ok(UploadView {
        received,
        total,
        state,
        failure: row.failure.clone(),
    })
}

async fn authenticate(store: &Store, row: &UploadRow, token: &[u8; 32]) -> StoreResult<MediaIds> {
    let ids = media_ids(&store.keys, row.ids_version()?).await?;
    if !ids.upload_token_matches(token, &row.token_tag) {
        return Err(StoreError::NotFound);
    }
    if !(row.live() || matches!(row.state.as_str(), "failed" | "expired")) {
        return Err(StoreError::NotFound);
    }
    Ok(ids)
}

pub(crate) async fn start(
    store: &Store,
    new: &NewUpload,
    limits: &PhotoLimits,
) -> StoreResult<StagedUpload> {
    new.check()?;
    if limits.per_paste == 0 {
        return Err(refused(Refusal::Suspended));
    }
    let charge = new.charge()?;
    let ids = current_ids(&store.keys).await?;
    let mut token = Zeroizing::new([0u8; 32]);
    *token = doxland_seal::random_array().map_err(sealed_error)?;
    let id = Uuid::now_v7();
    let now = OffsetDateTime::now_utc();
    let expires_at = now + UPLOAD_LIFETIME;
    let mut tx = store.begin().await?;
    quota::lock_user(&mut tx, new.user).await?;
    quota::charge(&mut tx, new.user, limits, charge, now).await?;
    store
        .keys
        .object_key_or_create(&mut tx, Domain::UPLOAD, &upload_ref(id))
        .await?;
    sqlx::query(
        "INSERT INTO staged_uploads (id, user_id, purpose, mode, declared_bytes, att_id, variant, orientation, \
         token_tag, ids_v, state, expires_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, 'open', $11)",
    )
    .bind(id)
    .bind(new.user.0)
    .bind(new.purpose.as_str())
    .bind(new.mode.as_str())
    .bind(i64::try_from(new.declared_bytes).map_err(|_| field("declared_bytes", "too_large"))?)
    .bind(new.att_id.map(|att| att.to_vec()))
    .bind(new.variant.map(Variant::db_code))
    .bind(new.orientation.map(i16::from))
    .bind(ids.upload_token_tag(&token).to_vec())
    .bind(i32::try_from(ids.version()).map_err(|_| db::corrupt_row("key version"))?)
    .bind(expires_at)
    .execute(&mut *tx)
    .await
    .map_err(db::db)?;
    tx.commit().await.map_err(db::db)?;
    metrics::counter!("doxland_core_photo_uploads_total", "mode" => new.mode.as_str(), "outcome" => "started")
        .increment(1);
    Ok(StagedUpload {
        id,
        token,
        chunk: CHUNK_LEN,
        expires_at,
    })
}

pub(crate) async fn status(store: &Store, id: Uuid, token: &[u8; 32]) -> StoreResult<UploadView> {
    let mut conn = store.acquire().await?;
    let row = load(&mut conn, id, false)
        .await?
        .ok_or(StoreError::NotFound)?;
    drop(conn);
    authenticate(store, &row, token).await?;
    view(&row)
}

pub(crate) async fn read_chunk(
    store: &Store,
    row: &UploadRow,
    ids: &MediaIds,
    dek: &doxland_seal::DataKey,
    index: usize,
) -> StoreResult<Zeroizing<Vec<u8>>> {
    let len = row.chunk_len(index)?;
    let sealed_len = dxs1::sealed_len(&Purpose::STAGED_CHUNK, len).map_err(sealed_error)?;
    let file = files::read(
        store,
        chunk_tag(ids, row.id, index)?,
        Kind::Chunk,
        sealed_len,
    )
    .await?;
    let binding_row = format!("{}/{index}", upload_ref(row.id));
    let data = dxs1::open(
        dek,
        Purpose::STAGED_CHUNK,
        &chunk_binding(&binding_row),
        &file,
    )
    .map_err(sealed_error)?;
    if data.len() != len {
        return Err(db::corrupt_row("upload chunk"));
    }
    Ok(data)
}

pub(crate) async fn assemble(
    store: &Store,
    row: &UploadRow,
    ids: &MediaIds,
    dek: &doxland_seal::DataKey,
) -> StoreResult<Zeroizing<Vec<u8>>> {
    let total = row.total()?;
    let mut out = Zeroizing::new(Vec::new());
    out.try_reserve_exact(total)
        .map_err(|_| StoreError::Invalid(crate::types::InvalidValue("upload size")))?;
    for index in 0..row.chunk_count()? {
        out.extend_from_slice(&read_chunk(store, row, ids, dek, index).await?);
    }
    if out.len() != total {
        return Err(db::corrupt_row("upload size"));
    }
    Ok(out)
}

pub(crate) async fn upload_key(
    store: &Store,
    conn: &mut PgConnection,
    id: Uuid,
) -> StoreResult<doxland_seal::DataKey> {
    store
        .keys
        .object_key(conn, Domain::UPLOAD, &upload_ref(id))
        .await?
        .ok_or_else(|| refused(Refusal::UploadExpired))
}

fn chunk_index(row: &UploadRow, start: u64, total: u64, len: usize) -> StoreResult<usize> {
    let declared = u64::try_from(row.declared_bytes).map_err(|_| db::corrupt_row("upload size"))?;
    let chunk = u64::try_from(CHUNK_LEN).unwrap_or(u64::MAX);
    if total != declared || !start.is_multiple_of(chunk) || start >= total {
        return Err(refused(Refusal::UploadRange));
    }
    let index = usize::try_from(start / chunk).map_err(|_| refused(Refusal::UploadRange))?;
    if row.chunk_len(index)? != len {
        return Err(refused(Refusal::UploadRange));
    }
    Ok(index)
}

pub(crate) async fn append(
    store: &Store,
    id: Uuid,
    token: &[u8; 32],
    start: u64,
    total: u64,
    bytes: &[u8],
) -> StoreResult<UploadView> {
    let mut tx = store.begin().await?;
    let row = load(&mut tx, id, true).await?.ok_or(StoreError::NotFound)?;
    let ids = authenticate(store, &row, token).await?;
    if row.state == "expired" || (row.live() && row.expires_at <= OffsetDateTime::now_utc()) {
        return Err(refused(Refusal::UploadExpired));
    }
    let index = chunk_index(&row, start, total, bytes.len())?;
    let position = i32::try_from(index).map_err(|_| refused(Refusal::UploadRange))?;
    let dek = upload_key(store, &mut tx, id).await?;
    if row.chunks.contains(&position) {
        let stored = read_chunk(store, &row, &ids, &dek, index).await?;
        if stored.as_slice() != bytes {
            return Err(refused(Refusal::UploadRange));
        }
        tx.commit().await.map_err(db::db)?;
        return view(&row);
    }
    if row.state != "open" {
        return Err(refused(Refusal::UploadRange));
    }
    let binding_row = format!("{}/{index}", upload_ref(id));
    let sealed = dxs1::seal(
        &dek,
        Purpose::STAGED_CHUNK,
        &chunk_binding(&binding_row),
        bytes,
    )
    .map_err(sealed_error)?;
    files::write(store, chunk_tag(&ids, id, index)?, Kind::Chunk, sealed).await?;
    let mut updated: UploadRow = sqlx::query_as::<_, UploadRow>(APPEND_CHUNK)
        .bind(id)
        .bind(position)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    metrics::counter!("doxland_core_photo_upload_bytes_total", "world" => updated.mode.clone())
        .increment(u64::try_from(bytes.len()).unwrap_or(0));
    if updated.chunks.len() == updated.chunk_count()? {
        updated = complete(store, &mut tx, updated, &ids, &dek).await?;
    }
    tx.commit().await.map_err(db::db)?;
    view(&updated)
}

async fn complete(
    store: &Store,
    conn: &mut PgConnection,
    row: UploadRow,
    ids: &MediaIds,
    dek: &doxland_seal::DataKey,
) -> StoreResult<UploadRow> {
    match row.mode()? {
        UploadMode::Public => {
            sqlx::query(
                "INSERT INTO jobs (kind, dedupe_key) VALUES ('media.process', 'media.process') \
                 ON CONFLICT (kind, dedupe_key) WHERE dedupe_key IS NOT NULL AND state IN ('queued', 'running') \
                 DO NOTHING",
            )
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
            set_state(conn, row.id, "complete", None).await
        }
        UploadMode::E2e => {
            let assembled = assemble(store, &row, ids, dek).await?;
            let declared = (row.att_id()?, row.variant()?);
            let valid = doxland_e2e::photo::validate_photo(&assembled).is_ok_and(|photo| {
                declared.0 == Some(photo.header.att_id)
                    && declared.1.map(Variant::wire_code) == Some(photo.header.variant)
            });
            if valid {
                set_state(conn, row.id, "complete", None).await
            } else {
                metrics::counter!("doxland_core_photo_uploads_total", "mode" => "e2e", "outcome" => "format")
                    .increment(1);
                let failed = set_state(conn, row.id, "failed", Some("format")).await?;
                shred(conn, &failed, ids).await?;
                Ok(failed)
            }
        }
    }
}

pub(crate) async fn set_state(
    conn: &mut PgConnection,
    id: Uuid,
    state: &str,
    failure: Option<&str>,
) -> StoreResult<UploadRow> {
    sqlx::query_as::<_, UploadRow>(SET_STATE)
        .bind(id)
        .bind(state)
        .bind(failure)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

pub(crate) async fn shred(
    conn: &mut PgConnection,
    row: &UploadRow,
    ids: &MediaIds,
) -> StoreResult<()> {
    keys::shred(conn, Domain::UPLOAD, &[&upload_ref(row.id)]).await?;
    files::trash(conn, &row.chunk_files(ids)?, Kind::Chunk).await?;
    let staged: Vec<Vec<u8>> =
        sqlx::query_scalar("DELETE FROM staged_variants WHERE upload_id = $1 RETURNING file_tag")
            .bind(row.id)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
    let staged: Vec<[u8; 32]> = staged
        .into_iter()
        .map(|tag| {
            tag.try_into()
                .map_err(|_| db::corrupt_row("media file tag"))
        })
        .collect::<StoreResult<_>>()?;
    files::trash(conn, &staged, Kind::Media).await
}

pub(crate) async fn discard(store: &Store, id: Uuid, owner: UserId) -> StoreResult<()> {
    let mut tx = store.begin().await?;
    let row = load(&mut tx, id, true).await?.ok_or(StoreError::NotFound)?;
    if row.user_id != owner.0 || !row.live() {
        return Err(StoreError::NotFound);
    }
    let ids = media_ids(&store.keys, row.ids_version()?).await?;
    let discarded = set_state(&mut tx, id, "discarded", None).await?;
    shred(&mut tx, &discarded, &ids).await?;
    tx.commit().await.map_err(db::db)?;
    metrics::counter!("doxland_core_photo_uploads_total", "mode" => row.mode.clone(), "outcome" => "discarded")
        .increment(1);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(declared: i64, chunks: Vec<i32>) -> UploadRow {
        UploadRow {
            id: Uuid::nil(),
            user_id: Uuid::nil(),
            purpose: "paste_photo".to_owned(),
            mode: "e2e".to_owned(),
            declared_bytes: declared,
            att_id: Some(vec![1; 16]),
            variant: Some(3),
            orientation: None,
            token_tag: vec![0; 32],
            ids_v: 1,
            chunks,
            state: "open".to_owned(),
            failure: None,
            attempts: 0,
            expires_at: OffsetDateTime::now_utc(),
        }
    }

    #[test]
    fn chunks_must_start_on_the_grid_and_have_their_exact_length() {
        let chunk = u64::try_from(CHUNK_LEN).unwrap();
        let upload = row(2 * 1_048_576 + 10, vec![]);
        let total = 2 * chunk + 10;
        assert_eq!(chunk_index(&upload, 0, total, CHUNK_LEN).unwrap(), 0);
        assert_eq!(chunk_index(&upload, 2 * chunk, total, 10).unwrap(), 2);
        for (start, len) in [
            (1, CHUNK_LEN),
            (chunk, CHUNK_LEN - 1),
            (2 * chunk, 11),
            (3 * chunk, 1),
        ] {
            assert!(
                chunk_index(&upload, start, total, len).is_err(),
                "{start} {len}"
            );
        }
        assert!(chunk_index(&upload, 0, total + 1, CHUNK_LEN).is_err());
    }

    #[test]
    fn received_ranges_are_merged_and_sorted() {
        let upload = row(3 * 1_048_576 + 5, vec![3, 0, 1]);
        let seen = view(&upload).unwrap();
        assert_eq!(
            seen.received,
            vec![(0, 2 * 1_048_576), (3 * 1_048_576, 3 * 1_048_576 + 5)]
        );
        assert_eq!(seen.state, "receiving");
        let mut public = row(10, vec![0]);
        public.mode = "public".to_owned();
        public.state = "complete".to_owned();
        assert_eq!(view(&public).unwrap().state, "processing");
        public.state = "ready".to_owned();
        assert_eq!(view(&public).unwrap().state, "complete");
        public.state = "bound".to_owned();
        assert!(view(&public).is_err());
    }

    #[test]
    fn new_uploads_follow_the_mode_rules() {
        let base = NewUpload {
            user: UserId(Uuid::nil()),
            purpose: UploadPurpose::PastePhoto,
            mode: UploadMode::E2e,
            declared_bytes: 5000,
            att_id: Some([1; 16]),
            variant: Some(Variant::Display),
            orientation: None,
        };
        assert!(base.check().is_ok());
        assert_eq!(
            base.charge().unwrap(),
            Charge {
                photos: 0,
                slots: 1,
                bytes: 5000
            }
        );
        let thumb = NewUpload {
            variant: Some(Variant::Thumb),
            ..base.clone()
        };
        assert_eq!(thumb.charge().unwrap().slots, 0);
        assert!(
            NewUpload {
                orientation: Some(1),
                ..base.clone()
            }
            .check()
            .is_err()
        );
        assert!(
            NewUpload {
                att_id: Some([0; 16]),
                ..base.clone()
            }
            .check()
            .is_err()
        );
        assert!(
            NewUpload {
                declared_bytes: E2E_UPLOAD_MAX + 1,
                ..base.clone()
            }
            .check()
            .is_err()
        );
        assert!(
            NewUpload {
                declared_bytes: 0,
                ..base.clone()
            }
            .check()
            .is_err()
        );
        let public = NewUpload {
            mode: UploadMode::Public,
            att_id: None,
            variant: None,
            orientation: Some(6),
            declared_bytes: PUBLIC_UPLOAD_MAX,
            ..base.clone()
        };
        assert!(public.check().is_ok());
        assert_eq!(
            public.charge().unwrap(),
            Charge {
                photos: 1,
                slots: 0,
                bytes: i64::try_from(PUBLIC_UPLOAD_MAX).unwrap()
            }
        );
        assert!(
            NewUpload {
                purpose: UploadPurpose::MessagePhoto,
                ..public.clone()
            }
            .check()
            .is_err()
        );
        assert!(
            NewUpload {
                orientation: Some(9),
                ..public.clone()
            }
            .check()
            .is_err()
        );
        assert!(
            NewUpload {
                declared_bytes: PUBLIC_UPLOAD_MAX + 1,
                ..public
            }
            .check()
            .is_err()
        );
    }
}

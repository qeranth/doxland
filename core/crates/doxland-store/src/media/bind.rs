use std::collections::{BTreeMap, BTreeSet};

use doxland_media::Variant;
use doxland_seal::dxs1::{self, Binding};
use doxland_seal::media::{MediaIds, MediaObject};
use doxland_seal::registry::Purpose;
use doxland_seal::{DataKey, Domain};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::files::{self, Kind};
use super::process::{FILE_COLUMN, phash_binding, staged_binding, staged_object};
use super::quota::{self, PhotoLimits};
use super::shred::{Doomed, att_of, drop_photos};
use super::uploads::{self, UploadMode, UploadPurpose, UploadRow};
use super::{
    ALT_MAX_BYTES, ALT_MAX_CHARS, ATT_ID_LEN, HoldReason, MESSAGE_PHOTOS_MAX, PASTE_SLOTS_MAX,
    PhotoState, Refusal, blocklist, current_ids, field, media_ids, photo_ref, refused, upload_ref,
    variant_binding, variant_of,
};
use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::{seal_text, sealed_error};
use crate::outbox;
use crate::types::{EventType, PasteId, UserId};

pub(crate) const VARIANTS_TABLE: &str = "photo_variants";
pub(crate) const PHOTOS_TABLE: &str = "photos";
pub(crate) const MANIFESTS_TABLE: &str = "photo_manifests";
const DM_TABLE: &str = "dm_photos";
const GROUP_TABLE: &str = "group_photos";
const GROUP_PHOTO_INSERT: &str = "INSERT INTO group_photos (group_id, seq, att_id, variant, stored_bytes, \
     body_len, file_tag, expires_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum World {
    E2e,
    Public,
}

impl World {
    pub const fn as_str(self) -> &'static str {
        match self {
            World::E2e => "e2e",
            World::Public => "public",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attachment {
    NewProtected {
        att_id: [u8; ATT_ID_LEN],
        position: u8,
        uploads: Vec<Uuid>,
    },
    Kept {
        att_id: [u8; ATT_ID_LEN],
        position: u8,
        alt: Option<String>,
    },
    NewPublic {
        position: u8,
        upload: Uuid,
        alt: String,
    },
}

impl Attachment {
    fn position(&self) -> u8 {
        match self {
            Attachment::NewProtected { position, .. }
            | Attachment::Kept { position, .. }
            | Attachment::NewPublic { position, .. } => *position,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct PhotoInput {
    pub world: World,
    pub items: Vec<Attachment>,
    pub manifest: Option<Vec<u8>>,
    pub limits: PhotoLimits,
    pub phash_distance: u32,
}

impl std::fmt::Debug for PhotoInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhotoInput")
            .field("world", &self.world)
            .field("items", &self.items.len())
            .field("manifest", &self.manifest.as_ref().map(Vec::len))
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BindReport {
    pub photo_count: i16,
    pub added: u16,
    pub removed: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagePhoto {
    pub att_id: [u8; ATT_ID_LEN],
    pub uploads: Vec<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundVariant {
    pub att_id: [u8; ATT_ID_LEN],
    pub variant: Variant,
    pub body_len: u32,
    pub stored_bytes: u32,
}

pub(crate) fn variant_object(binding: &str, len: usize) -> MediaObject<'_> {
    MediaObject {
        purpose: Purpose::PHOTO_VARIANT,
        table: VARIANTS_TABLE,
        column: FILE_COLUMN,
        binding,
        len,
    }
}

pub(crate) fn alt_binding(photo: &str, version: u32) -> Binding<'_> {
    Binding::new(PHOTOS_TABLE, "alt", photo, version)
}

pub(crate) fn phash_photo_binding(photo: &str) -> Binding<'_> {
    Binding::new(PHOTOS_TABLE, "phash", photo, 0)
}

pub(crate) fn manifest_binding(paste: &str, revision: u32) -> Binding<'_> {
    Binding::new(MANIFESTS_TABLE, "manifest", paste, revision)
}

pub fn clean_alt(raw: &str) -> StoreResult<String> {
    let alt = raw.trim_matches(|c: char| c.is_whitespace());
    let forbidden = alt.chars().any(|c| {
        (c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
            || matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
    });
    if forbidden || alt.chars().count() > ALT_MAX_CHARS || alt.len() > ALT_MAX_BYTES {
        return Err(field("attachments", "alt"));
    }
    Ok(alt.to_owned())
}

struct Files {
    ids: MediaIds,
    tags: Vec<[u8; 32]>,
}

impl Files {
    async fn current(store: &Store) -> StoreResult<Files> {
        Ok(Files {
            ids: current_ids(&store.keys).await?,
            tags: Vec::new(),
        })
    }

    async fn put(
        &mut self,
        store: &Store,
        object: MediaObject<'_>,
        dek: &DataKey,
        data: &[u8],
    ) -> StoreResult<([u8; 32], i32)> {
        let tag = self
            .ids
            .file_tag(object.table, object.binding)
            .map_err(sealed_error)?;
        let sealed = object.seal(dek, data).map_err(sealed_error)?;
        files::intend(store, &[tag], Kind::Media).await?;
        files::write(store, tag, Kind::Media, sealed).await?;
        self.tags.push(tag);
        let stored = i32::try_from(data.len()).map_err(|_| db::corrupt_row("photo size"))?;
        Ok((tag, stored))
    }

    async fn settle(&self, conn: &mut PgConnection) -> StoreResult<()> {
        files::keep(conn, &self.tags).await
    }
}

fn check_positions(items: &[Attachment]) -> StoreResult<()> {
    let positions: BTreeSet<u8> = items.iter().map(Attachment::position).collect();
    let dense = positions.len() == items.len()
        && positions
            .iter()
            .enumerate()
            .all(|(at, position)| usize::from(*position) == at);
    if !dense {
        return Err(field("attachments", "positions"));
    }
    let mut atts = BTreeSet::new();
    for item in items {
        let att = match item {
            Attachment::NewProtected { att_id, .. } | Attachment::Kept { att_id, .. } => {
                Some(*att_id)
            }
            Attachment::NewPublic { .. } => None,
        };
        if let Some(att) = att
            && (att == [0; ATT_ID_LEN] || !atts.insert(att))
        {
            return Err(field("attachments", "duplicate"));
        }
    }
    Ok(())
}

fn check_world(input: &PhotoInput) -> StoreResult<()> {
    let count = input.items.len();
    if count > PASTE_SLOTS_MAX || (count > input.limits.per_paste && input.world == World::Public) {
        return Err(field("attachments", "slot_count"));
    }
    for item in &input.items {
        let fits = match (input.world, item) {
            (World::E2e, Attachment::NewProtected { uploads, .. }) => {
                (1..=4).contains(&uploads.len())
            }
            (World::E2e, Attachment::Kept { alt, .. }) => alt.is_none(),
            (World::Public, Attachment::Kept { .. } | Attachment::NewPublic { .. }) => true,
            _ => false,
        };
        if !fits {
            return Err(field("attachments", "upload_mode"));
        }
    }
    match input.world {
        World::E2e => {
            if count > 0 && !doxland_e2e::photo::is_slot_count(count, input.limits.per_paste) {
                return Err(field("attachments", "slot_count"));
            }
            if (count > 0) != input.manifest.is_some() {
                return Err(field("manifest", "required"));
            }
        }
        World::Public => {
            if input.manifest.is_some() {
                return Err(field("attachments", "upload_mode"));
            }
        }
    }
    Ok(())
}

const fn list_field(purpose: UploadPurpose) -> &'static str {
    match purpose {
        UploadPurpose::PastePhoto => "attachments",
        UploadPurpose::MessagePhoto | UploadPurpose::GroupPhoto => "photos",
        UploadPurpose::GroupAvatar => "avatar",
    }
}

async fn locked_upload(
    conn: &mut PgConnection,
    id: Uuid,
    owner: UserId,
    mode: UploadMode,
    purpose: UploadPurpose,
    ready: &str,
) -> StoreResult<UploadRow> {
    let unusable = || field(list_field(purpose), "upload");
    let row = uploads::load(conn, id, true).await?.ok_or_else(unusable)?;
    let usable = row.user_id == owner.0
        && row.mode()? == mode
        && row.purpose()? == purpose
        && row.state == ready
        && row.expires_at > OffsetDateTime::now_utc();
    if usable { Ok(row) } else { Err(unusable()) }
}

async fn finish_upload(store: &Store, conn: &mut PgConnection, row: &UploadRow) -> StoreResult<()> {
    let bound = uploads::set_state(conn, row.id, "bound", None).await?;
    let ids = media_ids(&store.keys, row.ids_version()?).await?;
    uploads::shred(conn, &bound, &ids).await
}

struct ProtectedVariant {
    variant: Variant,
    envelope: Zeroizing<Vec<u8>>,
    body_len: u32,
}

async fn protected_variants(
    store: &Store,
    conn: &mut PgConnection,
    owner: UserId,
    att_id: &[u8; ATT_ID_LEN],
    ids_list: &[Uuid],
    purpose: UploadPurpose,
) -> StoreResult<(Vec<ProtectedVariant>, Vec<UploadRow>)> {
    let unusable = || field(list_field(purpose), "upload");
    let distinct: BTreeSet<Uuid> = ids_list.iter().copied().collect();
    if distinct.len() != ids_list.len() || ids_list.is_empty() || ids_list.len() > 4 {
        return Err(unusable());
    }
    let mut variants = Vec::with_capacity(ids_list.len());
    let mut rows = Vec::with_capacity(ids_list.len());
    for id in ids_list {
        let row = locked_upload(conn, *id, owner, UploadMode::E2e, purpose, "complete").await?;
        if row.att_id()? != Some(*att_id) {
            return Err(unusable());
        }
        let variant = row
            .variant()?
            .ok_or_else(|| db::corrupt_row("upload variant"))?;
        let ids = media_ids(&store.keys, row.ids_version()?).await?;
        let dek = uploads::upload_key(store, conn, row.id).await?;
        let envelope = uploads::assemble(store, &row, &ids, &dek).await?;
        let photo = doxland_e2e::photo::validate_photo(&envelope).map_err(|_| unusable())?;
        if photo.header.att_id != *att_id || photo.header.variant != variant.wire_code() {
            return Err(unusable());
        }
        let body_len = photo.header.body_len;
        variants.push(ProtectedVariant {
            variant,
            envelope,
            body_len,
        });
        rows.push(row);
    }
    let codes: BTreeSet<i16> = variants.iter().map(|item| item.variant.db_code()).collect();
    if codes.len() != variants.len() || !codes.contains(&Variant::Display.db_code()) {
        return Err(unusable());
    }
    Ok((variants, rows))
}

fn conflict(error: sqlx::Error) -> StoreError {
    if db::unique_violation(
        &error,
        &[
            "photos_pkey",
            "photos_position",
            "photos_serve",
            "dm_photos_pkey",
            "group_photos_pkey",
        ],
    ) {
        field("attachments", "duplicate")
    } else {
        db::db(error)
    }
}

struct StagedPhoto {
    content_type: i16,
    width: i32,
    height: i32,
    exact: [u8; 32],
    phash: [u8; 8],
    hold_document: bool,
}

async fn staged_photo(
    conn: &mut PgConnection,
    upload: Uuid,
    dek: &DataKey,
) -> StoreResult<StagedPhoto> {
    let staged: (i16, i32, i32, Vec<u8>, Vec<u8>, bool) = sqlx::query_as(
        "SELECT content_type, width, height, exact_tag, phash_sealed, hold_document FROM staged_uploads WHERE id = $1",
    )
    .bind(upload)
    .fetch_one(&mut *conn)
    .await
    .map_err(db::db)?;
    let (content_type, width, height, exact, phash_sealed, hold_document) = staged;
    let phash = dxs1::open(
        dek,
        Purpose::STAGED_CHUNK,
        &phash_binding(&upload_ref(upload)),
        &phash_sealed,
    )
    .map_err(sealed_error)?;
    Ok(StagedPhoto {
        content_type,
        width,
        height,
        exact: exact
            .try_into()
            .map_err(|_| db::corrupt_row("staged exact tag"))?,
        phash: phash
            .as_slice()
            .try_into()
            .map_err(|_| db::corrupt_row("staged phash"))?,
        hold_document,
    })
}

struct Binder<'a> {
    store: &'a Store,
    paste: &'a str,
    owner: UserId,
    distance: u32,
    files: Files,
    stored: i64,
    added: u16,
}

impl Binder<'_> {
    async fn protected(
        &mut self,
        conn: &mut PgConnection,
        att_id: &[u8; ATT_ID_LEN],
        position: u8,
        list: &[Uuid],
    ) -> StoreResult<()> {
        let (variants, rows) = protected_variants(
            self.store,
            conn,
            self.owner,
            att_id,
            list,
            UploadPurpose::PastePhoto,
        )
        .await?;
        let photo = photo_ref(self.paste, att_id);
        let dek = self
            .store
            .keys
            .object_key_or_create(conn, Domain::PHOTO, &photo)
            .await?;
        sqlx::query(
            "INSERT INTO photos (paste_id, att_id, position, world, state) VALUES ($1, $2, $3, 'e2e', 'public')",
        )
        .bind(self.paste)
        .bind(att_id.to_vec())
        .bind(i16::from(position))
        .execute(&mut *conn)
        .await
        .map_err(conflict)?;
        for item in &variants {
            let binding = variant_binding(&photo, item.variant);
            let object = variant_object(&binding, item.envelope.len());
            let (tag, stored) = self
                .files
                .put(self.store, object, &dek, &item.envelope)
                .await?;
            self.stored += i64::from(stored);
            sqlx::query(
                "INSERT INTO photo_variants (paste_id, att_id, variant, stored_bytes, body_len, file_tag) \
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(self.paste)
            .bind(att_id.to_vec())
            .bind(item.variant.db_code())
            .bind(stored)
            .bind(i32::try_from(item.body_len).map_err(|_| db::corrupt_row("photo body"))?)
            .bind(tag.to_vec())
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        }
        for row in &rows {
            finish_upload(self.store, conn, row).await?;
        }
        self.added += 1;
        Ok(())
    }

    async fn public(
        &mut self,
        conn: &mut PgConnection,
        position: u8,
        upload: Uuid,
        alt: &str,
    ) -> StoreResult<()> {
        let row = locked_upload(
            conn,
            upload,
            self.owner,
            UploadMode::Public,
            UploadPurpose::PastePhoto,
            "ready",
        )
        .await?;
        let upload_ids = media_ids(&self.store.keys, row.ids_version()?).await?;
        let upload_dek = uploads::upload_key(self.store, conn, upload).await?;
        let staged = staged_photo(conn, upload, &upload_dek).await?;
        if blocklist::matches(
            conn,
            &[staged.exact],
            u64::from_be_bytes(staged.phash),
            self.distance,
        )
        .await?
        {
            let failed = uploads::set_state(conn, upload, "failed", Some("blocked")).await?;
            uploads::shred(conn, &failed, &upload_ids).await?;
            metrics::counter!("doxland_core_photos_total", "world" => "public", "outcome" => "blocked").increment(1);
            return Err(field("attachments", "blocked"));
        }
        let att_id: [u8; ATT_ID_LEN] = doxland_seal::random_array().map_err(sealed_error)?;
        let photo = photo_ref(self.paste, &att_id);
        let dek = self
            .store
            .keys
            .object_key_or_create(conn, Domain::PHOTO, &photo)
            .await?;
        let serve = self
            .files
            .ids
            .serve_tag(self.paste, &att_id)
            .map_err(sealed_error)?;
        let phash_sealed = dxs1::seal(
            &dek,
            Purpose::PHOTO_HASH,
            &phash_photo_binding(&photo),
            &staged.phash,
        )
        .map_err(sealed_error)?;
        let alt_sealed = seal_text(&dek, Purpose::PHOTO_ALT, &alt_binding(&photo, 1), alt)?;
        sqlx::query(
            "INSERT INTO photos (paste_id, att_id, position, world, state, hold_reason, exact_tag, phash_sealed, \
             content_type, width, height, alt_sealed, alt_v, serve_tag, event_at, events) \
             VALUES ($1, $2, $3, 'public', 'pending', $4, $5, $6, $7, $8, $9, $10, $11, $12, now(), 1)",
        )
        .bind(self.paste)
        .bind(att_id.to_vec())
        .bind(i16::from(position))
        .bind(staged.hold_document.then_some(HoldReason::Document.as_str()))
        .bind(staged.exact.to_vec())
        .bind(phash_sealed)
        .bind(staged.content_type)
        .bind(staged.width)
        .bind(staged.height)
        .bind(&alt_sealed)
        .bind(i32::from(alt_sealed.is_some()))
        .bind(serve.to_vec())
        .execute(&mut *conn)
        .await
        .map_err(conflict)?;
        self.copy_staged(conn, upload, &upload_dek, &att_id, &dek)
            .await?;
        finish_upload(self.store, conn, &row).await?;
        outbox::push(
            conn,
            self.store.trace(),
            EventType::PhotoCreated,
            self.paste,
            &serde_json::json!({ "paste_id": self.paste, "position": position }),
        )
        .await?;
        self.added += 1;
        Ok(())
    }

    async fn copy_staged(
        &mut self,
        conn: &mut PgConnection,
        upload: Uuid,
        upload_dek: &DataKey,
        att_id: &[u8; ATT_ID_LEN],
        dek: &DataKey,
    ) -> StoreResult<()> {
        let photo = photo_ref(self.paste, att_id);
        let staged: Vec<(i16, i32, i32, i32, Vec<u8>)> = sqlx::query_as(
            "SELECT variant, width, height, stored_bytes, file_tag FROM staged_variants WHERE upload_id = $1 ORDER BY variant",
        )
        .bind(upload)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
        if !staged.iter().any(|row| row.0 == Variant::Display.db_code()) {
            return Err(db::corrupt_row("staged variants"));
        }
        for (code, width, height, staged_len, staged_tag) in staged {
            let variant = variant_of(code)?;
            let len = usize::try_from(staged_len).map_err(|_| db::corrupt_row("staged size"))?;
            let staged_name = staged_binding(upload, variant);
            let staged_file = staged_object(&staged_name, len);
            let staged_tag: [u8; 32] = staged_tag
                .try_into()
                .map_err(|_| db::corrupt_row("staged file tag"))?;
            let sealed = files::read(
                self.store,
                staged_tag,
                Kind::Media,
                staged_file.file_len().map_err(sealed_error)?,
            )
            .await?;
            let image = staged_file
                .open(upload_dek, &sealed)
                .map_err(sealed_error)?;
            let binding = variant_binding(&photo, variant);
            let object = variant_object(&binding, image.len());
            let (tag, stored) = self.files.put(self.store, object, dek, &image).await?;
            self.stored += i64::from(stored);
            sqlx::query(
                "INSERT INTO photo_variants (paste_id, att_id, variant, stored_bytes, width, height, file_tag) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
            )
            .bind(self.paste)
            .bind(att_id.to_vec())
            .bind(code)
            .bind(stored)
            .bind(width)
            .bind(height)
            .bind(tag.to_vec())
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        }
        Ok(())
    }
}

async fn reseal_alt(
    store: &Store,
    conn: &mut PgConnection,
    paste: &str,
    att_id: &[u8; ATT_ID_LEN],
    alt: &str,
) -> StoreResult<()> {
    let photo = photo_ref(paste, att_id);
    let dek = store
        .keys
        .object_key(conn, Domain::PHOTO, &photo)
        .await?
        .ok_or_else(|| field("attachments", "upload"))?;
    let version: i32 =
        sqlx::query_scalar("SELECT alt_v FROM photos WHERE paste_id = $1 AND att_id = $2")
            .bind(paste)
            .bind(att_id.to_vec())
            .fetch_one(&mut *conn)
            .await
            .map_err(db::db)?;
    let next = version
        .checked_add(1)
        .ok_or_else(|| field("attachments", "alt"))?;
    let sealed = seal_text(
        &dek,
        Purpose::PHOTO_ALT,
        &alt_binding(
            &photo,
            u32::try_from(next).map_err(|_| field("attachments", "alt"))?,
        ),
        alt,
    )?;
    sqlx::query(
        "UPDATE photos SET alt_sealed = $3, alt_v = $4 WHERE paste_id = $1 AND att_id = $2",
    )
    .bind(paste)
    .bind(att_id.to_vec())
    .bind(sealed)
    .bind(next)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    Ok(())
}

async fn store_manifest(
    store: &Store,
    conn: &mut PgConnection,
    paste: &str,
    revision: i32,
    manifest: Option<&[u8]>,
) -> StoreResult<()> {
    sqlx::query("DELETE FROM photo_manifests WHERE paste_id = $1")
        .bind(paste)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    let Some(manifest) = manifest else {
        return Ok(());
    };
    doxland_e2e::photo::validate_manifest(manifest)
        .map_err(|_| field("manifest", "invalid_envelope"))?;
    let version = u32::try_from(revision).map_err(|_| field("manifest", "envelope_revision"))?;
    let dek = store
        .keys
        .object_key_or_create(conn, Domain::PASTE, paste)
        .await?;
    let sealed = dxs1::seal(
        &dek,
        Purpose::PHOTO_MANIFEST,
        &manifest_binding(paste, version),
        manifest,
    )
    .map_err(sealed_error)?;
    sqlx::query(
        "INSERT INTO photo_manifests (paste_id, revision, manifest_sealed) VALUES ($1, $2, $3)",
    )
    .bind(paste)
    .bind(revision)
    .bind(sealed)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    Ok(())
}

async fn retire(conn: &mut PgConnection, paste: &str, items: &[Attachment]) -> StoreResult<u16> {
    let current: Vec<(Vec<u8>, String, Option<OffsetDateTime>)> = sqlx::query_as(
        "SELECT att_id, state, hold_until FROM photos WHERE paste_id = $1 ORDER BY position FOR UPDATE",
    )
    .bind(paste)
    .fetch_all(&mut *conn)
    .await
    .map_err(db::db)?;
    let mut existing: BTreeMap<[u8; ATT_ID_LEN], (PhotoState, bool)> = BTreeMap::new();
    for (att, state, hold) in current {
        existing.insert(att_of(&att)?, (PhotoState::parse(&state)?, hold.is_some()));
    }
    let kept: BTreeSet<[u8; ATT_ID_LEN]> = items
        .iter()
        .filter_map(|item| match item {
            Attachment::Kept { att_id, .. } => Some(*att_id),
            Attachment::NewProtected { .. } | Attachment::NewPublic { .. } => None,
        })
        .collect();
    for att in &kept {
        let usable = existing.get(att).is_some_and(|(state, _)| {
            matches!(
                state,
                PhotoState::Pending | PhotoState::Review | PhotoState::Public
            )
        });
        if !usable {
            return Err(field("attachments", "upload"));
        }
    }
    if existing.values().any(|(_, held)| *held) {
        return Err(refused(Refusal::Unavailable));
    }
    let doomed: Vec<Doomed> = existing
        .keys()
        .filter(|att| !kept.contains(*att))
        .map(|att| Doomed {
            paste: paste.to_owned(),
            att_id: *att,
        })
        .collect();
    drop_photos(conn, &doomed).await?;
    Ok(u16::try_from(doomed.len()).unwrap_or(u16::MAX))
}

async fn arrange_kept(
    store: &Store,
    conn: &mut PgConnection,
    paste: &str,
    items: &[Attachment],
) -> StoreResult<()> {
    for item in items {
        if let Attachment::Kept {
            att_id,
            position,
            alt,
        } = item
        {
            sqlx::query("UPDATE photos SET position = $3 WHERE paste_id = $1 AND att_id = $2")
                .bind(paste)
                .bind(att_id.to_vec())
                .bind(i16::from(*position))
                .execute(&mut *conn)
                .await
                .map_err(db::db)?;
            if let Some(alt) = alt {
                reseal_alt(store, conn, paste, att_id, &clean_alt(alt)?).await?;
            }
        }
    }
    Ok(())
}

async fn recount(conn: &mut PgConnection, paste: &str, input: &PhotoInput) -> StoreResult<i16> {
    let count: i16 = match input.world {
        World::E2e => {
            i16::try_from(input.items.len()).map_err(|_| field("attachments", "slot_count"))?
        }
        World::Public => sqlx::query_scalar(
            "SELECT count(*)::int2 FROM photos WHERE paste_id = $1 AND state = 'public'",
        )
        .bind(paste)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?,
    };
    sqlx::query("UPDATE pastes SET photo_count = $2 WHERE id = $1")
        .bind(paste)
        .bind(count)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(count)
}

pub async fn bind_paste(
    store: &Store,
    conn: &mut PgConnection,
    paste: &PasteId,
    owner: UserId,
    revision: i32,
    input: &PhotoInput,
) -> StoreResult<BindReport> {
    check_world(input)?;
    check_positions(&input.items)?;
    let id = paste.as_str();
    let encrypted: bool = sqlx::query_scalar(
        "SELECT encrypted FROM pastes WHERE id = $1 AND owner_id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(owner.0)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db::db)?
    .ok_or_else(|| field("attachments", "upload_mode"))?;
    if encrypted != (input.world == World::E2e) {
        return Err(field("attachments", "upload_mode"));
    }
    quota::lock_user(conn, owner).await?;
    if !input.items.is_empty() && quota::is_suspended(conn, owner).await? {
        return Err(refused(Refusal::Suspended));
    }
    let removed = retire(conn, id, &input.items).await?;
    arrange_kept(store, conn, id, &input.items).await?;
    let mut binder = Binder {
        store,
        paste: id,
        owner,
        distance: input.phash_distance,
        files: Files::current(store).await?,
        stored: 0,
        added: 0,
    };
    for item in &input.items {
        match item {
            Attachment::NewProtected {
                att_id,
                position,
                uploads: list,
            } => {
                binder.protected(conn, att_id, *position, list).await?;
            }
            Attachment::NewPublic {
                position,
                upload,
                alt,
            } => {
                binder
                    .public(conn, *position, *upload, &clean_alt(alt)?)
                    .await?;
            }
            Attachment::Kept { .. } => {}
        }
    }
    binder.files.settle(conn).await?;
    quota::add_total(conn, owner, binder.stored).await?;
    store_manifest(store, conn, id, revision, input.manifest.as_deref()).await?;
    let photo_count = recount(conn, id, input).await?;
    metrics::counter!("doxland_core_photos_total", "world" => input.world.as_str(), "outcome" => "uploaded")
        .increment(u64::from(binder.added));
    Ok(BindReport {
        photo_count,
        added: binder.added,
        removed,
    })
}

pub async fn bind_message_photos(
    store: &Store,
    conn: &mut PgConnection,
    conversation: Uuid,
    seq: i64,
    sender: UserId,
    photos: &[MessagePhoto],
    expires_at: OffsetDateTime,
) -> StoreResult<Vec<BoundVariant>> {
    if photos.len() > MESSAGE_PHOTOS_MAX || !doxland_e2e::photo::is_message_slot_count(photos.len())
    {
        return Err(field("photos", "slot_count"));
    }
    let atts: BTreeSet<[u8; ATT_ID_LEN]> = photos.iter().map(|item| item.att_id).collect();
    if atts.len() != photos.len() || atts.contains(&[0; ATT_ID_LEN]) {
        return Err(field("photos", "duplicate"));
    }
    quota::lock_user(conn, sender).await?;
    if quota::is_suspended(conn, sender).await? {
        return Err(refused(Refusal::Suspended));
    }
    let mut files = Files::current(store).await?;
    let mut out = Vec::new();
    let thread = conversation.hyphenated().to_string();
    let mut stored_total = 0i64;
    for message in photos {
        let (variants, rows) = protected_variants(
            store,
            conn,
            sender,
            &message.att_id,
            &message.uploads,
            UploadPurpose::MessagePhoto,
        )
        .await?;
        let reference = photo_ref(&thread, &message.att_id);
        let dek = store
            .keys
            .object_key_or_create(conn, Domain::PHOTO, &reference)
            .await?;
        for item in &variants {
            let binding = variant_binding(&reference, item.variant);
            let object = MediaObject {
                table: DM_TABLE,
                ..variant_object(&binding, item.envelope.len())
            };
            let (tag, stored) = files.put(store, object, &dek, &item.envelope).await?;
            stored_total += i64::from(stored);
            sqlx::query(
                "INSERT INTO dm_photos (conv_id, seq, att_id, variant, stored_bytes, body_len, file_tag, expires_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(conversation)
            .bind(seq)
            .bind(message.att_id.to_vec())
            .bind(item.variant.db_code())
            .bind(stored)
            .bind(i32::try_from(item.body_len).map_err(|_| db::corrupt_row("photo body"))?)
            .bind(tag.to_vec())
            .bind(expires_at)
            .execute(&mut *conn)
            .await
            .map_err(conflict)?;
            out.push(BoundVariant {
                att_id: message.att_id,
                variant: item.variant,
                body_len: item.body_len,
                stored_bytes: u32::try_from(stored).map_err(|_| db::corrupt_row("photo size"))?,
            });
        }
        for row in &rows {
            finish_upload(store, conn, row).await?;
        }
    }
    files.settle(conn).await?;
    metrics::counter!("doxland_core_photos_total", "world" => "message", "outcome" => "uploaded")
        .increment(u64::try_from(photos.len()).unwrap_or(u64::MAX));
    tracing::debug!(
        variants = out.len(),
        bytes = stored_total,
        "message photos bound"
    );
    Ok(out)
}

const FORK_SOURCE: &str = "SELECT att_id, position, exact_tag, phash, content_type, width, height, alt_sealed, \
     alt_v, decided_at, decided_by FROM photos WHERE paste_id = $1 AND world = 'public' AND state = 'public' \
     AND hold_until IS NULL ORDER BY position LIMIT $2";
const FORK_VARIANTS: &str = "SELECT variant, stored_bytes, width, height, file_tag FROM photo_variants \
     WHERE paste_id = $1 AND att_id = $2 ORDER BY variant";
type ForkVariant = (i16, i32, Option<i32>, Option<i32>, Vec<u8>);
const FORK_PHOTO: &str = "INSERT INTO photos (paste_id, att_id, position, world, state, exact_tag, phash, \
     content_type, width, height, alt_sealed, alt_v, serve_tag, decided_at, decided_by) \
     VALUES ($1, $2, $3, 'public', 'public', $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)";
const FORK_VARIANT: &str = "INSERT INTO photo_variants (paste_id, att_id, variant, stored_bytes, width, height, \
     file_tag) VALUES ($1, $2, $3, $4, $5, $6, $7)";
const FORK_COUNT: &str = "UPDATE pastes SET photo_count = (SELECT count(*) FROM photos \
     WHERE paste_id = $1 AND state = 'public') WHERE id = $1";

type ForkSource = (
    Vec<u8>,
    i16,
    Vec<u8>,
    Option<i64>,
    i16,
    i32,
    i32,
    Option<Vec<u8>>,
    i32,
    Option<OffsetDateTime>,
    Option<Uuid>,
);

struct ForkTarget<'a> {
    fork: &'a PasteId,
    att_id: [u8; ATT_ID_LEN],
    source_ref: &'a str,
    fork_ref: &'a str,
}

async fn copy_variant(
    store: &Store,
    conn: &mut PgConnection,
    files: &mut Files,
    (source_dek, dek): (&DataKey, &DataKey),
    target: &ForkTarget<'_>,
    (code, stored, width, height, tag): ForkVariant,
) -> StoreResult<i64> {
    let variant = variant_of(code)?;
    let len = usize::try_from(stored).map_err(|_| db::corrupt_row("photo size"))?;
    let source_binding = variant_binding(target.source_ref, variant);
    let source_object = variant_object(&source_binding, len);
    let tag: [u8; 32] = tag
        .try_into()
        .map_err(|_| db::corrupt_row("media file tag"))?;
    let sealed = files::read(
        store,
        tag,
        Kind::Media,
        source_object.file_len().map_err(sealed_error)?,
    )
    .await?;
    let image = source_object
        .open(source_dek, &sealed)
        .map_err(sealed_error)?;
    let binding = variant_binding(target.fork_ref, variant);
    let object = variant_object(&binding, image.len());
    let (new_tag, new_stored) = files.put(store, object, dek, &image).await?;
    sqlx::query(FORK_VARIANT)
        .bind(target.fork.as_str())
        .bind(target.att_id.to_vec())
        .bind(code)
        .bind(new_stored)
        .bind(width)
        .bind(height)
        .bind(new_tag.to_vec())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(i64::from(new_stored))
}

fn fork_alt(
    (source_dek, source_ref): (&DataKey, &str),
    (dek, fork_ref): (&DataKey, &str),
    sealed: Option<&[u8]>,
    alt_v: i32,
) -> StoreResult<Option<Vec<u8>>> {
    let alt = match sealed {
        Some(sealed) => crate::keys::open_text(
            Some(source_dek),
            Purpose::PHOTO_ALT,
            &alt_binding(
                source_ref,
                u32::try_from(alt_v).map_err(|_| db::corrupt_row("alt version"))?,
            ),
            Some(sealed),
        )?,
        None => String::new(),
    };
    seal_text(dek, Purpose::PHOTO_ALT, &alt_binding(fork_ref, 1), &alt)
}

async fn fork_variants(
    conn: &mut PgConnection,
    source: &PasteId,
    att: &[u8],
) -> StoreResult<Vec<ForkVariant>> {
    let variants: Vec<ForkVariant> = sqlx::query_as(FORK_VARIANTS)
        .bind(source.as_str())
        .bind(att)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    if variants
        .iter()
        .any(|item| item.0 == Variant::Display.db_code())
    {
        Ok(variants)
    } else {
        Err(db::corrupt_row("photo variants"))
    }
}

pub async fn copy_public_photos(
    store: &Store,
    conn: &mut PgConnection,
    source: &PasteId,
    fork: &PasteId,
    owner: UserId,
    max: usize,
) -> StoreResult<u16> {
    if source == fork || max == 0 {
        return Ok(0);
    }
    let rows: Vec<ForkSource> = sqlx::query_as(FORK_SOURCE)
        .bind(source.as_str())
        .bind(i64::try_from(max.min(PASTE_SLOTS_MAX)).unwrap_or(0))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    if rows.is_empty() {
        return Ok(0);
    }
    quota::lock_user(conn, owner).await?;
    let mut files = Files::current(store).await?;
    let mut stored_total = 0i64;
    let mut copied = 0u16;
    for (index, row) in rows.into_iter().enumerate() {
        let (
            att,
            _,
            exact,
            phash,
            content_type,
            width,
            height,
            alt_sealed,
            alt_v,
            decided_at,
            decided_by,
        ) = row;
        let source_att = att_of(&att)?;
        let source_ref = photo_ref(source.as_str(), &source_att);
        let source_dek = store
            .keys
            .object_key(conn, Domain::PHOTO, &source_ref)
            .await?
            .ok_or_else(|| db::corrupt_row("photo key"))?;
        let att_id: [u8; ATT_ID_LEN] = doxland_seal::random_array().map_err(sealed_error)?;
        let fork_ref = photo_ref(fork.as_str(), &att_id);
        let dek = store
            .keys
            .object_key_or_create(conn, Domain::PHOTO, &fork_ref)
            .await?;
        let alt_sealed = fork_alt(
            (&source_dek, &source_ref),
            (&dek, &fork_ref),
            alt_sealed.as_deref(),
            alt_v,
        )?;
        let serve = files
            .ids
            .serve_tag(fork.as_str(), &att_id)
            .map_err(sealed_error)?;
        sqlx::query(FORK_PHOTO)
            .bind(fork.as_str())
            .bind(att_id.to_vec())
            .bind(i16::try_from(index).map_err(|_| field("attachments", "slot_count"))?)
            .bind(&exact)
            .bind(phash)
            .bind(content_type)
            .bind(width)
            .bind(height)
            .bind(&alt_sealed)
            .bind(i32::from(alt_sealed.is_some()))
            .bind(serve.to_vec())
            .bind(decided_at)
            .bind(decided_by)
            .execute(&mut *conn)
            .await
            .map_err(conflict)?;
        let variants = fork_variants(conn, source, &att).await?;
        let target = ForkTarget {
            fork,
            att_id,
            source_ref: &source_ref,
            fork_ref: &fork_ref,
        };
        for variant in variants {
            stored_total += copy_variant(
                store,
                conn,
                &mut files,
                (&source_dek, &dek),
                &target,
                variant,
            )
            .await?;
        }
        copied += 1;
    }
    files.settle(conn).await?;
    finish_fork(conn, owner, fork, stored_total, copied).await
}

async fn finish_fork(
    conn: &mut PgConnection,
    owner: UserId,
    fork: &PasteId,
    stored_total: i64,
    copied: u16,
) -> StoreResult<u16> {
    quota::add_total(conn, owner, stored_total).await?;
    sqlx::query(FORK_COUNT)
        .bind(fork.as_str())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    metrics::counter!("doxland_core_photos_total", "world" => "public", "outcome" => "forked")
        .increment(u64::from(copied));
    Ok(copied)
}

pub async fn bind_group_photos(
    store: &Store,
    conn: &mut PgConnection,
    group: Uuid,
    seq: i64,
    sender: UserId,
    photos: &[MessagePhoto],
    expires_at: Option<OffsetDateTime>,
) -> StoreResult<Vec<BoundVariant>> {
    let avatar = seq == 0;
    let shaped = if avatar {
        photos.len() == 1 && expires_at.is_none()
    } else {
        seq > 0
            && expires_at.is_some()
            && photos.len() <= MESSAGE_PHOTOS_MAX
            && doxland_e2e::photo::is_message_slot_count(photos.len())
    };
    if !shaped {
        return Err(field("photos", "slot_count"));
    }
    let purpose = if avatar {
        UploadPurpose::GroupAvatar
    } else {
        UploadPurpose::GroupPhoto
    };
    let atts: BTreeSet<[u8; ATT_ID_LEN]> = photos.iter().map(|item| item.att_id).collect();
    if atts.len() != photos.len() || atts.contains(&[0; ATT_ID_LEN]) {
        return Err(field("photos", "duplicate"));
    }
    quota::lock_user(conn, sender).await?;
    if quota::is_suspended(conn, sender).await? {
        return Err(refused(Refusal::Suspended));
    }
    let mut files = Files::current(store).await?;
    let mut out = Vec::new();
    let owner = group.hyphenated().to_string();
    for message in photos {
        let (variants, rows) = protected_variants(
            store,
            conn,
            sender,
            &message.att_id,
            &message.uploads,
            purpose,
        )
        .await?;
        if variants.iter().any(|item| !purpose.accepts(item.variant)) {
            return Err(field(list_field(purpose), "upload"));
        }
        let reference = photo_ref(&owner, &message.att_id);
        let dek = store
            .keys
            .object_key_or_create(conn, Domain::PHOTO, &reference)
            .await?;
        for item in &variants {
            let binding = variant_binding(&reference, item.variant);
            let object = MediaObject {
                table: GROUP_TABLE,
                ..variant_object(&binding, item.envelope.len())
            };
            let (tag, stored) = files.put(store, object, &dek, &item.envelope).await?;
            sqlx::query(GROUP_PHOTO_INSERT)
                .bind(group)
                .bind(seq)
                .bind(message.att_id.to_vec())
                .bind(item.variant.db_code())
                .bind(stored)
                .bind(i32::try_from(item.body_len).map_err(|_| db::corrupt_row("photo body"))?)
                .bind(tag.to_vec())
                .bind(expires_at)
                .execute(&mut *conn)
                .await
                .map_err(conflict)?;
            out.push(BoundVariant {
                att_id: message.att_id,
                variant: item.variant,
                body_len: item.body_len,
                stored_bytes: u32::try_from(stored).map_err(|_| db::corrupt_row("photo size"))?,
            });
        }
        for row in &rows {
            finish_upload(store, conn, row).await?;
        }
    }
    files.settle(conn).await?;
    metrics::counter!(
        "doxland_core_photos_total",
        "world" => if avatar { "group_avatar" } else { "group" },
        "outcome" => "uploaded"
    )
    .increment(u64::try_from(photos.len()).unwrap_or(u64::MAX));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Tier;

    fn input(world: World, items: Vec<Attachment>, manifest: bool) -> PhotoInput {
        PhotoInput {
            world,
            items,
            manifest: manifest.then(|| vec![1]),
            limits: PhotoLimits::for_tier(Tier::User, false),
            phash_distance: 10,
        }
    }

    fn protected(att: u8, position: u8) -> Attachment {
        Attachment::NewProtected {
            att_id: [att; 16],
            position,
            uploads: vec![Uuid::from_bytes([att; 16])],
        }
    }

    #[test]
    fn positions_are_dense_and_atts_unique() {
        assert!(check_positions(&[protected(1, 0), protected(2, 1)]).is_ok());
        assert!(check_positions(&[protected(1, 1), protected(2, 2)]).is_err());
        assert!(check_positions(&[protected(1, 0), protected(2, 0)]).is_err());
        assert!(check_positions(&[protected(1, 0), protected(1, 1)]).is_err());
        assert!(check_positions(&[protected(0, 0)]).is_err());
        assert!(check_positions(&[]).is_ok());
    }

    #[test]
    fn worlds_and_slot_buckets_are_enforced() {
        assert!(check_world(&input(World::E2e, vec![protected(1, 0)], true)).is_ok());
        assert!(check_world(&input(World::E2e, vec![protected(1, 0)], false)).is_err());
        assert!(check_world(&input(World::E2e, vec![], true)).is_err());
        assert!(check_world(&input(World::E2e, vec![], false)).is_ok());
        let three: Vec<Attachment> = (0..3).map(|i| protected(i + 1, i)).collect();
        assert!(check_world(&input(World::E2e, three, true)).is_err());
        let nine: Vec<Attachment> = (0..9).map(|i| protected(i + 1, i)).collect();
        assert!(check_world(&input(World::E2e, nine, true)).is_err());
        let public = Attachment::NewPublic {
            position: 0,
            upload: Uuid::nil(),
            alt: String::new(),
        };
        assert!(check_world(&input(World::Public, vec![public.clone()], false)).is_ok());
        assert!(check_world(&input(World::Public, vec![public.clone()], true)).is_err());
        assert!(check_world(&input(World::E2e, vec![public], true)).is_err());
        assert!(check_world(&input(World::Public, vec![protected(1, 0)], false)).is_err());
        let kept_alt = Attachment::Kept {
            att_id: [1; 16],
            position: 0,
            alt: Some("x".to_owned()),
        };
        assert!(check_world(&input(World::E2e, vec![kept_alt], true)).is_err());
    }

    #[test]
    fn descriptions_are_cleaned_and_bounded() {
        assert_eq!(clean_alt("  a red bike  ").unwrap(), "a red bike");
        assert_eq!(clean_alt("").unwrap(), "");
        assert!(clean_alt("a\u{0}b").is_err());
        assert!(clean_alt("left\u{202E}right").is_err());
        assert!(clean_alt(&"a".repeat(281)).is_err());
        assert!(clean_alt(&"\u{00e9}".repeat(280)).is_ok());
        assert_eq!(clean_alt("line\nbreak").unwrap(), "line\nbreak");
    }
}

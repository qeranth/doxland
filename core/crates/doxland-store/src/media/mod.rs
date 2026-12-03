mod bind;
mod blocklist;
mod files;
mod photos;
#[cfg(test)]
mod plans;
mod process;
mod quota;
mod shred;
mod uploads;

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use doxland_media::Variant;
use doxland_seal::PurposeKeyId;
use doxland_seal::media::MediaIds;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::Store;
use crate::error::{StoreError, StoreResult};
use crate::keys::{Keys, keyd_error, sealed_error};
use crate::types::{PasteId, Tier, UserId};

pub use bind::{
    Attachment, BindReport, MessagePhoto, PhotoInput, World, bind_group_photos,
    bind_message_photos, bind_paste, copy_public_photos,
};
pub use blocklist::{BlockEntry, BlockSource};
pub use photos::{
    HeldVariant, PhotoReview, PhotoView, ProtectedSlot, PublicItem, ReviewPage, ServedVariant,
    VariantSize, VerdictOutcome,
};
pub use process::{Claimed, Processed};
pub use quota::{PhotoLimits, PhotoUse};
pub use shred::{
    ExpireReport, drop_group_avatar, drop_group_photos, drop_message_photos, hold_personal_data,
    shred_owner, shred_pastes,
};
pub(crate) use shred::{expire_group_photos, expire_message_photos};
pub use uploads::{NewUpload, StagedUpload, UploadMode, UploadPurpose, UploadView};

pub const ATT_ID_LEN: usize = 16;
pub const CHUNK_LEN: usize = 1_048_576;
pub const UPLOAD_LIFETIME: time::Duration = time::Duration::hours(24);
pub const PUBLIC_UPLOAD_MAX: u64 = 20_971_520;
pub const E2E_UPLOAD_MAX: u64 = 12_586_091;
pub const PASTE_SLOTS_MAX: usize = 32;
pub const MESSAGE_PHOTOS_MAX: usize = 4;
pub const OLDEST_STATES: [PhotoState; 2] = [PhotoState::Pending, PhotoState::Review];
const OLDEST: &str = "SELECT floor(extract(epoch FROM now() - created_at))::int8 FROM photos \
     WHERE state = $1 ORDER BY created_at LIMIT 1";
pub const ALT_MAX_CHARS: usize = 280;
pub const ALT_MAX_BYTES: usize = 1024;
pub const NEW_ACCOUNT_DAYS: i64 = 7;
pub const PROCESS_ATTEMPTS: i16 = 3;

const MEDIA_LOCK: i32 = 7201;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Suspended,
    PhotoLimit,
    StorageFull,
    UploadExpired,
    UploadRange,
    Unavailable,
    Stale,
    Gone,
}

impl Refusal {
    pub const fn code(self) -> &'static str {
        match self {
            Refusal::Suspended => "media_suspended",
            Refusal::PhotoLimit => "photo_limit",
            Refusal::StorageFull => "photo_storage_full",
            Refusal::UploadExpired => "upload_expired",
            Refusal::UploadRange => "upload_range",
            Refusal::Unavailable => "photo_unavailable",
            Refusal::Stale => "stale",
            Refusal::Gone => "gone",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("media refusal: {}", .0.code())]
    Refused(Refusal),
    #[error("daily photo limit reached")]
    Limit { resets: OffsetDateTime },
    #[error("photo storage full")]
    Full { used: i64, max: i64 },
}

impl Error {
    pub const fn code(&self) -> &'static str {
        match self {
            Error::Refused(refusal) => refusal.code(),
            Error::Limit { .. } => Refusal::PhotoLimit.code(),
            Error::Full { .. } => Refusal::StorageFull.code(),
        }
    }
}

pub(crate) fn refused(refusal: Refusal) -> StoreError {
    StoreError::from(Error::Refused(refusal))
}

pub(crate) fn field(field: &'static str, code: &'static str) -> StoreError {
    StoreError::Field { field, code }
}

pub fn att_id_hex(att_id: &[u8; ATT_ID_LEN]) -> String {
    hex::encode(att_id)
}

pub fn parse_att_id(text: &str) -> Option<[u8; ATT_ID_LEN]> {
    if text.len() != 2 * ATT_ID_LEN || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    let mut out = [0u8; ATT_ID_LEN];
    hex::decode_to_slice(text, &mut out).ok()?;
    (out != [0; ATT_ID_LEN]).then_some(out)
}

pub(crate) fn photo_ref(paste: &str, att_id: &[u8; ATT_ID_LEN]) -> String {
    format!("{paste}/{}", URL_SAFE_NO_PAD.encode(att_id))
}

pub(crate) fn variant_binding(photo: &str, variant: Variant) -> String {
    format!("{photo}/{}", variant.db_code())
}

pub(crate) fn upload_ref(id: Uuid) -> String {
    id.hyphenated().to_string()
}

pub(crate) async fn media_ids(keys: &Keys, version: u32) -> StoreResult<MediaIds> {
    let (got, key) = keys
        .keyd()
        .purpose_key(PurposeKeyId::CoreIds, version)
        .await
        .map_err(keyd_error)?;
    MediaIds::new(&key, got).map_err(sealed_error)
}

pub(crate) async fn current_ids(keys: &Keys) -> StoreResult<MediaIds> {
    media_ids(keys, 0).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PhotoState {
    Pending,
    Review,
    Public,
    Blocked,
    Removed,
}

impl PhotoState {
    pub const fn as_str(self) -> &'static str {
        match self {
            PhotoState::Pending => "pending",
            PhotoState::Review => "review",
            PhotoState::Public => "public",
            PhotoState::Blocked => "blocked",
            PhotoState::Removed => "removed",
        }
    }

    pub fn parse(value: &str) -> StoreResult<PhotoState> {
        Ok(match value {
            "pending" => PhotoState::Pending,
            "review" => PhotoState::Review,
            "public" => PhotoState::Public,
            "blocked" => PhotoState::Blocked,
            "removed" => PhotoState::Removed,
            _ => return Err(crate::db::corrupt_row("photo state")),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HoldReason {
    Document,
    PersonalData,
}

impl HoldReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            HoldReason::Document => "document",
            HoldReason::PersonalData => "personal_data",
        }
    }

    pub fn parse(value: Option<&str>) -> StoreResult<Option<HoldReason>> {
        Ok(match value {
            None => None,
            Some("document") => Some(HoldReason::Document),
            Some("personal_data") => Some(HoldReason::PersonalData),
            Some(_) => return Err(crate::db::corrupt_row("hold reason")),
        })
    }
}

pub(crate) fn variant_of(code: i16) -> StoreResult<Variant> {
    Variant::from_db_code(code).ok_or_else(|| crate::db::corrupt_row("photo variant"))
}

#[derive(Clone, Copy)]
pub struct Media<'a> {
    store: &'a Store,
}

impl fmt::Debug for Media<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Media")
    }
}

impl<'a> Media<'a> {
    pub(crate) fn new(store: &'a Store) -> Media<'a> {
        Media { store }
    }

    pub async fn ids(&self) -> StoreResult<Vec<MediaIds>> {
        blocklist::versions(&self.store.keys).await
    }

    pub async fn limits(&self, user: UserId, tier: Tier) -> StoreResult<PhotoLimits> {
        self.store
            .timed("media.limits", quota::limits(self.store, user, tier))
            .await
    }

    pub async fn copy_into_fork(
        &self,
        source: &PasteId,
        fork: &PasteId,
        owner: UserId,
        max: usize,
    ) -> StoreResult<u16> {
        self.store
            .timed("media.copy_into_fork", async {
                let mut tx = self.store.begin().await?;
                let copied =
                    bind::copy_public_photos(self.store, &mut tx, source, fork, owner, max).await?;
                tx.commit().await.map_err(crate::db::db)?;
                Ok(copied)
            })
            .await
    }

    pub async fn oldest(&self) -> StoreResult<Vec<(PhotoState, i64)>> {
        self.store
            .timed("media.oldest", async {
                let mut conn = self.store.acquire().await?;
                let mut out = Vec::with_capacity(OLDEST_STATES.len());
                for state in OLDEST_STATES {
                    let age: Option<i64> = sqlx::query_scalar(OLDEST)
                        .bind(state.as_str())
                        .fetch_optional(&mut *conn)
                        .await
                        .map_err(crate::db::db)?;
                    out.push((state, age.unwrap_or(0).max(0)));
                }
                Ok(out)
            })
            .await
    }

    pub async fn usage(&self, user: UserId, limits: &PhotoLimits) -> StoreResult<PhotoUse> {
        self.store
            .timed("media.usage", quota::usage(self.store, user, limits))
            .await
    }

    pub async fn suspended(&self, user: UserId) -> StoreResult<bool> {
        self.store
            .timed("media.suspended", quota::suspended(self.store, user))
            .await
    }

    pub async fn lift_suspension(
        &self,
        user: UserId,
        actor: &crate::types::ModActor,
    ) -> StoreResult<bool> {
        self.store
            .timed(
                "media.lift_suspension",
                quota::lift(self.store, user, actor),
            )
            .await
    }

    pub async fn start_upload(
        &self,
        new: &NewUpload,
        limits: &PhotoLimits,
    ) -> StoreResult<StagedUpload> {
        self.store
            .timed(
                "media.start_upload",
                uploads::start(self.store, new, limits),
            )
            .await
    }

    pub async fn upload_status(&self, id: Uuid, token: &[u8; 32]) -> StoreResult<UploadView> {
        self.store
            .timed(
                "media.upload_status",
                uploads::status(self.store, id, token),
            )
            .await
    }

    pub async fn append_chunk(
        &self,
        id: Uuid,
        token: &[u8; 32],
        start: u64,
        total: u64,
        bytes: &[u8],
    ) -> StoreResult<UploadView> {
        self.store
            .timed(
                "media.append_chunk",
                uploads::append(self.store, id, token, start, total, bytes),
            )
            .await
    }

    pub async fn discard_upload(&self, id: Uuid, owner: UserId) -> StoreResult<()> {
        self.store
            .timed(
                "media.discard_upload",
                uploads::discard(self.store, id, owner),
            )
            .await
    }

    pub async fn claim_processing(&self, limit: u32) -> StoreResult<Vec<Claimed>> {
        self.store
            .timed("media.claim_processing", process::claim(self.store, limit))
            .await
    }

    pub async fn processed(
        &self,
        claimed: &Claimed,
        result: Result<Processed, &'static str>,
    ) -> StoreResult<()> {
        self.store
            .timed(
                "media.processed",
                process::finish(self.store, claimed, result),
            )
            .await
    }

    pub async fn retry_processing(
        &self,
        claimed: &Claimed,
        failure: &'static str,
    ) -> StoreResult<bool> {
        self.store
            .timed(
                "media.retry_processing",
                process::retry(self.store, claimed, failure),
            )
            .await
    }

    pub async fn view(
        &self,
        paste: &PasteId,
        viewer: Option<UserId>,
        staff: bool,
    ) -> StoreResult<Option<PhotoView>> {
        self.store
            .timed("media.view", photos::view(self.store, paste, viewer, staff))
            .await
    }

    pub async fn serve_public(
        &self,
        serve: &[u8; 16],
        variant: Variant,
    ) -> StoreResult<(Variant, ServedVariant)> {
        self.store
            .timed(
                "media.serve_public",
                photos::serve_public(self.store, serve, variant),
            )
            .await
    }

    pub async fn serve_protected(
        &self,
        paste: &PasteId,
        att_id: &[u8; ATT_ID_LEN],
        variant: Variant,
    ) -> StoreResult<ServedVariant> {
        self.store
            .timed(
                "media.serve_protected",
                photos::serve_protected(self.store, paste, att_id, variant),
            )
            .await
    }

    pub async fn serve_message(
        &self,
        conversation: Uuid,
        att_id: &[u8; ATT_ID_LEN],
        variant: Variant,
    ) -> StoreResult<ServedVariant> {
        self.store
            .timed(
                "media.serve_message",
                photos::serve_message(self.store, conversation, att_id, variant),
            )
            .await
    }

    pub async fn serve_group(
        &self,
        group: Uuid,
        att_id: &[u8; ATT_ID_LEN],
        variant: Variant,
        avatar: bool,
    ) -> StoreResult<ServedVariant> {
        self.store
            .timed(
                "media.serve_group",
                photos::serve_group(self.store, group, att_id, variant, avatar),
            )
            .await
    }

    pub async fn held(
        &self,
        paste: &PasteId,
        position: i16,
        variant: Variant,
        viewer: UserId,
        staff: bool,
    ) -> StoreResult<HeldVariant> {
        self.store
            .timed(
                "media.held",
                photos::held(self.store, paste, position, variant, viewer, staff),
            )
            .await
    }

    pub async fn scanner_display(
        &self,
        paste: &PasteId,
        position: i16,
    ) -> StoreResult<HeldVariant> {
        self.store
            .timed(
                "media.scanner_display",
                photos::scanner_display(self.store, paste, position),
            )
            .await
    }

    pub async fn verdict(
        &self,
        paste: &PasteId,
        position: i16,
        clear: Option<bool>,
        hold_days: u32,
    ) -> StoreResult<VerdictOutcome> {
        self.store
            .timed(
                "media.verdict",
                photos::verdict(self.store, paste, position, clear, hold_days),
            )
            .await
    }

    pub async fn review_queue(
        &self,
        after: Option<(OffsetDateTime, String, i16)>,
        limit: u32,
    ) -> StoreResult<ReviewPage> {
        self.store
            .timed(
                "media.review_queue",
                photos::queue(self.store, after, limit),
            )
            .await
    }

    pub async fn review_item(&self, paste: &PasteId, position: i16) -> StoreResult<PhotoReview> {
        self.store
            .timed(
                "media.review_item",
                photos::review_item(self.store, paste, position),
            )
            .await
    }

    pub async fn decide(
        &self,
        paste: &PasteId,
        position: i16,
        approve: bool,
        reason: &str,
        actor: &crate::types::ModActor,
    ) -> StoreResult<PhotoState> {
        self.store
            .timed(
                "media.decide",
                photos::decide(self.store, paste, position, approve, reason, actor),
            )
            .await
    }

    pub async fn block(
        &self,
        source: &BlockSource,
        distance: u32,
        reason: &str,
        actor: &crate::types::ModActor,
    ) -> StoreResult<BlockEntry> {
        self.store
            .timed(
                "media.block",
                blocklist::add(self.store, source, distance, reason, actor),
            )
            .await
    }

    pub async fn expire(&self, now: OffsetDateTime, batch: u32) -> StoreResult<ExpireReport> {
        self.store
            .timed("media.expire", shred::expire(self.store, now, batch))
            .await
    }

    pub async fn expire_message_photos(&self, now: OffsetDateTime, batch: u32) -> StoreResult<u64> {
        self.store
            .timed(
                "media.expire_message_photos",
                shred::expire_message_photos(self.store, now, batch),
            )
            .await
    }

    pub async fn sweep_files(&self, now: OffsetDateTime, batch: u32) -> StoreResult<u64> {
        self.store
            .timed("media.sweep_files", files::sweep(self.store, now, batch))
            .await
    }

    pub async fn reemit(&self, now: OffsetDateTime, batch: u32) -> StoreResult<u64> {
        self.store
            .timed("media.reemit", photos::reemit(self.store, now, batch))
            .await
    }

    pub async fn prune_quota(&self, today: time::Date) -> StoreResult<u64> {
        self.store
            .timed("media.prune_quota", quota::prune(self.store, today))
            .await
    }

    pub async fn photo_count(&self, paste: &PasteId) -> StoreResult<i16> {
        self.store
            .timed("media.photo_count", photos::count(self.store, paste))
            .await
    }
}

use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::Store;
use crate::channel::{self, blocking_of, verdict_of};
use crate::db::{self, PROFILE_LOCK};
use crate::error::{StoreError, StoreResult};
use crate::pastes::{
    self, ContentRow, LOCK_BY_ID, SHARE_BY_ID, decode_content, fetch_row, prepare_checked,
    tombstone,
};
use crate::revisions::{self, Target};
use crate::rows::{PasteRow, listable, metas, paste_columns};
use crate::types::{
    Bio, BioResult, BioState, Display, IntelChange, InvalidValue, NewBio, NewPaste, PINS_MAX,
    PasteEdit, PasteId, PasteMeta, PasteStatus, Profile, Purpose, REVISIONS_MAX, Rank,
    SearchConfig, Tier, TierRule, TombstoneReason, UserId, VerdictOutcome, Visibility,
};
use crate::validate;

const CREATE_ATTEMPTS: usize = 4;

pub(crate) const BIO_LINK: &str = "SELECT paste_id FROM profile_bios WHERE user_id = $1";
pub(crate) const BIO_LINK_LOCK: &str =
    "SELECT paste_id FROM profile_bios WHERE user_id = $1 FOR UPDATE";
pub(crate) const LINK_BIO: &str = "INSERT INTO profile_bios (user_id, paste_id) VALUES ($1, $2) \
     ON CONFLICT (user_id) DO UPDATE SET paste_id = EXCLUDED.paste_id, updated_at = now()";
pub(crate) const UNLINK_BIO: &str = "DELETE FROM profile_bios WHERE user_id = $1";
pub(crate) const CLEAR_PINS: &str = "DELETE FROM profile_pins WHERE user_id = $1";
pub(crate) const INSERT_PINS: &str = "INSERT INTO profile_pins (user_id, paste_id, position) \
     SELECT $1, v.id, v.ord::int2 FROM unnest($2::text[]) WITH ORDINALITY AS v(id, ord)";
pub(crate) const PINS: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM profile_pins pp JOIN pastes p ON p.id = pp.paste_id WHERE pp.user_id = $1 \
     AND p.owner_id = $1 AND ",
    listable!("p"),
    " AND NOT p.burn_after_read AND p.max_views IS NULL \
     AND p.purpose IS NULL ORDER BY pp.position"
);
pub(crate) const PROFILE_RANK: &str = "SELECT COALESCE((SELECT rank FROM user_ranks \
     WHERE user_id = $1), 'none'), EXISTS (SELECT 1 FROM banned_actors b WHERE b.kind = 'user' \
     AND b.subject = $1::text AND b.lifted_at IS NULL \
     AND (b.expires_at IS NULL OR b.expires_at > now()))";
pub(crate) const BIO: &str = concat!(
    "SELECT ",
    paste_columns!(),
    ", b.storage AS blob_storage, b.data AS blob_data, b.size_bytes AS blob_size, \
     b.stored_bytes AS blob_stored, b.sealed AS blob_sealed, pb.updated_at AS bio_updated_at, ",
    verdict_of!("p"),
    " AS verdict, ",
    blocking_of!("p"),
    " AS blocking_flags, (SELECT count(*) FROM reports r WHERE r.paste_id = p.id \
     AND r.status = 'open' AND r.reason IN ('personal_data', 'illegal')) AS held_reports \
     FROM profile_bios pb JOIN pastes p ON p.id = pb.paste_id \
     LEFT JOIN blobs b ON b.hash = p.blob_hash WHERE pb.user_id = $1"
);
pub(crate) const TOUCH_BIO: &str = "UPDATE profile_bios SET updated_at = now() WHERE user_id = $1";

#[derive(sqlx::FromRow)]
struct BioRow {
    #[sqlx(flatten)]
    content: ContentRow,
    bio_updated_at: OffsetDateTime,
    verdict: Option<String>,
    blocking_flags: Vec<String>,
    held_reports: i64,
}

impl BioRow {
    fn state(&self) -> StoreResult<BioState> {
        let row = &self.content.paste;
        if row.gone_or_deleted() {
            return Ok(BioState::None);
        }
        if row.stored_status()? != PasteStatus::Active {
            return Ok(BioState::Hidden);
        }
        if !self.blocking_flags.is_empty() || self.held_reports > 0 {
            return Ok(BioState::Held);
        }
        match self.verdict.as_deref() {
            None => Ok(BioState::Pending),
            Some(outcome) => match VerdictOutcome::parse(outcome)
                .map_err(|_| db::corrupt_row("verdict outcome"))?
            {
                VerdictOutcome::Incomplete => Ok(BioState::Pending),
                VerdictOutcome::Clean | VerdictOutcome::Flagged => Ok(BioState::Shown),
            },
        }
    }
}

async fn lock_profile(conn: &mut PgConnection, user: UserId) -> StoreResult<()> {
    db::xact_lock_for(conn, PROFILE_LOCK, user.0).await
}

async fn require_elite(conn: &mut PgConnection, user: UserId, rule: TierRule) -> StoreResult<()> {
    let tier = channel::rank_for_update(conn, user).await?.tier();
    if tier == Tier::Elite {
        Ok(())
    } else {
        Err(StoreError::TierLimit { rule, tier })
    }
}

fn bio_paste(bio: &NewBio) -> NewPaste {
    NewPaste {
        id: PasteId::generate(),
        owner: Some(bio.owner.clone()),
        title: String::new(),
        syntax: "text".to_owned(),
        display: Display::Text,
        intel: None,
        search_config: SearchConfig::Simple,
        visibility: Visibility::Unlisted,
        expires_at: None,
        burn_after_read: false,
        encrypted: false,
        comments_enabled: false,
        content: bio.content.clone(),
        delete_token_hash: None,
        creator_ip_hash: bio.creator_ip_hash,
        creator_ip: None,
        creator_api_key: None,
        searchable: false,
        syntax_detected: false,
        forked_from: None,
        max_views: None,
        e2e: None,
        photos: None,
        crew: None,
    }
}

async fn create_bio(
    store: &Store,
    conn: &mut PgConnection,
    bio: &NewBio,
) -> StoreResult<PasteMeta> {
    let mut paste = bio_paste(bio);
    validate::new_paste(&paste, OffsetDateTime::now_utc())?;
    for _ in 0..CREATE_ATTEMPTS {
        let prepared = match prepare_checked(store, conn, &paste, Some(Purpose::Bio)).await {
            Err(StoreError::Conflict("id")) => {
                paste.id = PasteId::generate();
                continue;
            }
            other => other?,
        };
        match pastes::insert(store, conn, &paste, &prepared).await {
            Err(StoreError::Conflict("id")) => paste.id = PasteId::generate(),
            Ok(meta) => {
                sqlx::query(LINK_BIO)
                    .bind(bio.owner.id.0)
                    .bind(meta.id.as_str())
                    .execute(&mut *conn)
                    .await
                    .map_err(db::db)?;
                return Ok(meta);
            }
            Err(error) => return Err(error),
        }
    }
    Err(StoreError::Conflict("id"))
}

async fn edit_bio(
    store: &Store,
    conn: &mut PgConnection,
    bio: &NewBio,
    row: &PasteRow,
) -> StoreResult<PasteMeta> {
    let id = PasteId::parse(&row.id).map_err(|_| db::corrupt_row("paste id"))?;
    let edit = PasteEdit {
        paste_id: id,
        owner: bio.owner.id,
        base_revision: row.revision,
        title: None,
        content: Some(bio.content.clone()),
        syntax: None,
        display: None,
        intel: IntelChange::Clear,
        search_config: SearchConfig::Simple,
        visibility: None,
        expires_at: None,
        message: String::new(),
        e2e: None,
        photos: None,
        crew_entry: None,
    };
    let staged = revisions::stage(&edit).await?;
    let meta = revisions::edit_on(store, conn, &edit, staged, Target::Bio).await?;
    sqlx::query(TOUCH_BIO)
        .bind(bio.owner.id.0)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(meta)
}

pub(crate) async fn set_bio(store: &Store, bio: &NewBio) -> StoreResult<BioResult> {
    validate::bio(&bio.content)?;
    let user = bio.owner.id;
    let mut tx = store.begin().await?;
    lock_profile(&mut tx, user).await?;
    require_elite(&mut tx, user, TierRule::Bio).await?;
    let linked: Option<String> = sqlx::query_scalar(BIO_LINK)
        .bind(user.0)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    let current = match linked {
        Some(id) => {
            let id = PasteId::parse(&id).map_err(|_| db::corrupt_row("bio paste"))?;
            let row = fetch_row(&mut tx, LOCK_BY_ID, &id).await?;
            Some(row).filter(|row| !row.gone_or_deleted())
        }
        None => None,
    };
    let meta = match current {
        None => create_bio(store, &mut tx, bio).await?,
        Some(row) if row.stored_status()? != PasteStatus::Active => {
            return Err(StoreError::Conflict("not_editable"));
        }
        Some(row) if row.revision >= REVISIONS_MAX => {
            tombstone(
                &mut tx,
                store.trace(),
                &[row.id.as_str()],
                TombstoneReason::Owner,
                None,
            )
            .await?;
            create_bio(store, &mut tx, bio).await?
        }
        Some(row) => edit_bio(store, &mut tx, bio, &row).await?,
    };
    tx.commit().await.map_err(db::db)?;
    Ok(BioResult {
        paste: meta,
        state: BioState::Pending,
    })
}

pub(crate) async fn delete_bio(store: &Store, user: UserId) -> StoreResult<PasteId> {
    let mut tx = store.begin().await?;
    lock_profile(&mut tx, user).await?;
    let linked: Option<String> = sqlx::query_scalar(BIO_LINK)
        .bind(user.0)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    let id = PasteId::parse(&linked.ok_or(StoreError::NotFound)?)
        .map_err(|_| db::corrupt_row("bio paste"))?;
    let row = fetch_row(&mut tx, LOCK_BY_ID, &id).await?;
    let confirmed: Option<String> = sqlx::query_scalar(BIO_LINK_LOCK)
        .bind(user.0)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    if confirmed.as_deref() != Some(row.id.as_str()) {
        return Err(StoreError::NotFound);
    }
    let removed = !row.gone_or_deleted() && row.stored_status()? == PasteStatus::Removed;
    let live = !row.gone_or_deleted() && !removed;
    if live {
        tombstone(
            &mut tx,
            store.trace(),
            &[row.id.as_str()],
            TombstoneReason::Owner,
            None,
        )
        .await?;
    }
    sqlx::query(UNLINK_BIO)
        .bind(user.0)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    tx.commit().await.map_err(db::db)?;
    if live || removed {
        Ok(id)
    } else {
        Err(StoreError::NotFound)
    }
}

fn pinnable(row: &PasteRow, user: UserId) -> bool {
    row.owner_id == Some(user.0) && row.listable() && !row.ephemeral() && !row.is_bio()
}

pub(crate) async fn set_pins(
    store: &Store,
    user: UserId,
    ids: &[PasteId],
) -> StoreResult<Vec<PasteMeta>> {
    let duplicated = ids
        .iter()
        .enumerate()
        .any(|(at, id)| ids[..at].contains(id));
    if ids.len() > PINS_MAX || duplicated {
        return Err(StoreError::Invalid(InvalidValue("paste_ids")));
    }
    let mut tx = store.begin().await?;
    lock_profile(&mut tx, user).await?;
    require_elite(&mut tx, user, TierRule::Pins).await?;
    let mut sorted: Vec<&PasteId> = ids.iter().collect();
    sorted.sort();
    let mut rows = Vec::with_capacity(ids.len());
    for id in sorted {
        let row = match fetch_row(&mut tx, SHARE_BY_ID, id).await {
            Err(StoreError::NotFound) => return Err(StoreError::Conflict("not_pinnable")),
            other => other?,
        };
        if !pinnable(&row, user) {
            return Err(StoreError::Conflict("not_pinnable"));
        }
        rows.push(row);
    }
    sqlx::query(CLEAR_PINS)
        .bind(user.0)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    let ordered: Vec<&str> = ids.iter().map(PasteId::as_str).collect();
    sqlx::query(INSERT_PINS)
        .bind(user.0)
        .bind(&ordered)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    tx.commit().await.map_err(db::db)?;
    let mut metas = metas(store.keys(), rows).await?;
    metas.sort_by_key(|meta| ids.iter().position(|id| *id == meta.id));
    Ok(metas)
}

pub(crate) async fn profile(
    store: &Store,
    user: UserId,
    viewer: Option<UserId>,
    staff: bool,
) -> StoreResult<Profile> {
    let mut tx = store
        .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .await?;
    let (rank, banned): (String, bool) = sqlx::query_as(PROFILE_RANK)
        .bind(user.0)
        .fetch_one(&mut *tx)
        .await
        .map_err(db::db)?;
    let rank = Rank::parse(&rank).map_err(|_| db::corrupt_row("rank"))?;
    let found: Option<BioRow> = sqlx::query_as(BIO)
        .bind(user.0)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    let pins: Vec<PasteRow> = if rank == Rank::Elite {
        sqlx::query_as(PINS)
            .bind(user.0)
            .fetch_all(&mut *tx)
            .await
            .map_err(db::db)?
    } else {
        Vec::new()
    };
    tx.commit().await.map_err(db::db)?;
    let owner = viewer == Some(user);
    let (bio, bio_state) = match found {
        None => (None, BioState::None),
        Some(mut row) => {
            let state = row.state()?;
            let status = row.content.paste.stored_status()?;
            let readable =
                state != BioState::None && (staff || (owner && status != PasteStatus::Removed));
            let shown = state == BioState::Shown && rank == Rank::Elite && !banned;
            let bio = if shown || readable {
                let (text, _) = decode_content(store, &mut row.content).await?;
                Some(Bio {
                    text,
                    paste_id: PasteId::parse(&row.content.paste.id)
                        .map_err(|_| db::corrupt_row("bio paste"))?,
                    updated_at: row.bio_updated_at,
                })
            } else {
                None
            };
            (bio, state)
        }
    };
    Ok(Profile {
        user_id: user,
        rank,
        bio,
        bio_state,
        pins: metas(store.keys(), pins).await?,
    })
}

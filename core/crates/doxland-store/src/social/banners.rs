use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::Store;
use crate::channel::{self, blocking_of, verdict_of};
use crate::db::{self, PROFILE_LOCK};
use crate::error::{StoreError, StoreResult};
use crate::pastes::{
    self, ContentRow, LOCK_BY_ID, decode_content, fetch_row, prepare_checked, tombstone,
};
use crate::revisions::{self, Target};
use crate::rows::{PasteRow, paste_columns};
use crate::types::{
    BioState, Display, IntelChange, IpHash, NewPaste, Owner, PasteEdit, PasteId, PasteMeta,
    PasteStatus, Purpose, REVISIONS_MAX, Rank, SearchConfig, TombstoneReason, UserId,
    VerdictOutcome, Visibility,
};
use crate::validate;

pub const BANNER_LINES_MAX: usize = 12;
pub const BANNER_COLUMNS_MAX: usize = 80;
pub const BANNER_BYTES_MAX: usize = 3900;
const CREATE_ATTEMPTS: usize = 4;

pub(crate) const LINK: &str = "SELECT paste_id FROM profile_banners WHERE user_id = $1";
pub(crate) const LINK_LOCK: &str =
    "SELECT paste_id FROM profile_banners WHERE user_id = $1 FOR UPDATE";
pub(crate) const SET_LINK: &str = "INSERT INTO profile_banners (user_id, paste_id) VALUES ($1, $2) \
     ON CONFLICT (user_id) DO UPDATE SET paste_id = EXCLUDED.paste_id, updated_at = now()";
pub(crate) const UNLINK: &str = "DELETE FROM profile_banners WHERE user_id = $1";
pub(crate) const TOUCH: &str = "UPDATE profile_banners SET updated_at = now() WHERE user_id = $1";
pub(crate) const BANNER: &str = concat!(
    "SELECT ",
    paste_columns!(),
    ", b.storage AS blob_storage, b.data AS blob_data, b.size_bytes AS blob_size, \
     b.stored_bytes AS blob_stored, b.sealed AS blob_sealed, pb.updated_at AS banner_updated_at, ",
    verdict_of!("p"),
    " AS verdict, ",
    blocking_of!("p"),
    " AS blocking_flags, (SELECT count(*) FROM reports r WHERE r.paste_id = p.id \
     AND r.status = 'open' AND r.reason IN ('personal_data', 'illegal')) AS held_reports \
     FROM profile_banners pb JOIN pastes p ON p.id = pb.paste_id \
     LEFT JOIN blobs b ON b.hash = p.blob_hash WHERE pb.user_id = $1"
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerProblem {
    TooLong,
    Invalid,
    TooWide,
    TooManyLines,
}

impl BannerProblem {
    pub fn code(self) -> &'static str {
        match self {
            BannerProblem::TooLong => "too_long",
            BannerProblem::Invalid => "invalid",
            BannerProblem::TooWide => "too_wide",
            BannerProblem::TooManyLines => "too_many_lines",
        }
    }
}

fn allowed(c: char) -> bool {
    (' '..='~').contains(&c) || ('\u{2500}'..='\u{257F}').contains(&c)
}

pub fn check_banner(text: &str) -> Result<(), BannerProblem> {
    if text.len() > BANNER_BYTES_MAX {
        return Err(BannerProblem::TooLong);
    }
    if text.trim().is_empty() || text.chars().any(|c| c != '\n' && !allowed(c)) {
        return Err(BannerProblem::Invalid);
    }
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.len() > BANNER_LINES_MAX {
        return Err(BannerProblem::TooManyLines);
    }
    if lines
        .iter()
        .any(|line| line.chars().count() > BANNER_COLUMNS_MAX)
    {
        return Err(BannerProblem::TooWide);
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct BannerRow {
    #[sqlx(flatten)]
    content: ContentRow,
    banner_updated_at: OffsetDateTime,
    verdict: Option<String>,
    blocking_flags: Vec<String>,
    held_reports: i64,
}

impl BannerRow {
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

#[derive(Clone, PartialEq, Eq)]
pub struct Banner {
    pub text: Option<String>,
    pub state: BioState,
    pub updated_at: OffsetDateTime,
}

impl std::fmt::Debug for Banner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Banner")
            .field("state", &self.state)
            .field("updated_at", &self.updated_at)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct NewBanner {
    pub owner: Owner,
    pub content: String,
    pub creator_ip_hash: Option<IpHash>,
}

impl std::fmt::Debug for NewBanner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewBanner")
            .field("owner", &self.owner)
            .finish_non_exhaustive()
    }
}

fn banner_paste(banner: &NewBanner) -> NewPaste {
    NewPaste {
        id: PasteId::generate(),
        owner: Some(banner.owner.clone()),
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
        content: banner.content.clone(),
        delete_token_hash: None,
        creator_ip_hash: banner.creator_ip_hash,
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

async fn create(
    store: &Store,
    conn: &mut PgConnection,
    banner: &NewBanner,
) -> StoreResult<PasteMeta> {
    let mut paste = banner_paste(banner);
    validate::new_paste(&paste, OffsetDateTime::now_utc())?;
    for _ in 0..CREATE_ATTEMPTS {
        let prepared = match prepare_checked(store, conn, &paste, Some(Purpose::Banner)).await {
            Err(StoreError::Conflict("id")) => {
                paste.id = PasteId::generate();
                continue;
            }
            other => other?,
        };
        match pastes::insert(store, conn, &paste, &prepared).await {
            Err(StoreError::Conflict("id")) => paste.id = PasteId::generate(),
            Ok(meta) => {
                sqlx::query(SET_LINK)
                    .bind(banner.owner.id.0)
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

async fn edit(
    store: &Store,
    conn: &mut PgConnection,
    banner: &NewBanner,
    row: &PasteRow,
) -> StoreResult<PasteMeta> {
    let id = PasteId::parse(&row.id).map_err(|_| db::corrupt_row("paste id"))?;
    let change = PasteEdit {
        paste_id: id,
        owner: banner.owner.id,
        base_revision: row.revision,
        title: None,
        content: Some(banner.content.clone()),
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
    let staged = revisions::stage(&change).await?;
    let meta = revisions::edit_on(store, conn, &change, staged, Target::Bio).await?;
    sqlx::query(TOUCH)
        .bind(banner.owner.id.0)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(meta)
}

impl Store {
    pub async fn set_banner(&self, banner: &NewBanner) -> StoreResult<PasteMeta> {
        self.timed("set_banner", async {
            check_banner(&banner.content).map_err(|problem| StoreError::Field {
                field: "content",
                code: problem.code(),
            })?;
            let user = banner.owner.id;
            let mut tx = self.begin().await?;
            db::xact_lock_for(&mut tx, PROFILE_LOCK, user.0).await?;
            if channel::rank_for_update(&mut tx, user).await? == Rank::None {
                return Err(StoreError::Refused("rank_required"));
            }
            let linked: Option<String> = sqlx::query_scalar(LINK)
                .bind(user.0)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db::db)?;
            let current = match linked {
                Some(id) => {
                    let id = PasteId::parse(&id).map_err(|_| db::corrupt_row("banner paste"))?;
                    let row = fetch_row(&mut tx, LOCK_BY_ID, &id).await?;
                    Some(row).filter(|row| !row.gone_or_deleted())
                }
                None => None,
            };
            let meta = match current {
                None => create(self, &mut tx, banner).await?,
                Some(row) if row.stored_status()? != PasteStatus::Active => {
                    return Err(StoreError::Conflict("not_editable"));
                }
                Some(row) if row.revision >= REVISIONS_MAX => {
                    tombstone(
                        &mut tx,
                        self.trace(),
                        &[row.id.as_str()],
                        TombstoneReason::Owner,
                        None,
                    )
                    .await?;
                    create(self, &mut tx, banner).await?
                }
                Some(row) => edit(self, &mut tx, banner, &row).await?,
            };
            tx.commit().await.map_err(db::db)?;
            Ok(meta)
        })
        .await
    }

    pub async fn delete_banner(&self, user: UserId) -> StoreResult<PasteId> {
        self.timed("delete_banner", async {
            let mut tx = self.begin().await?;
            db::xact_lock_for(&mut tx, PROFILE_LOCK, user.0).await?;
            let linked: Option<String> = sqlx::query_scalar(LINK)
                .bind(user.0)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db::db)?;
            let id = PasteId::parse(&linked.ok_or(StoreError::NotFound)?)
                .map_err(|_| db::corrupt_row("banner paste"))?;
            let row = fetch_row(&mut tx, LOCK_BY_ID, &id).await?;
            let confirmed: Option<String> = sqlx::query_scalar(LINK_LOCK)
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
                    self.trace(),
                    &[row.id.as_str()],
                    TombstoneReason::Owner,
                    None,
                )
                .await?;
            }
            sqlx::query(UNLINK)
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
        })
        .await
    }

    pub async fn banner(
        &self,
        user: UserId,
        viewer: Option<UserId>,
        staff: bool,
    ) -> StoreResult<Option<Banner>> {
        self.timed("banner", async {
            let mut tx = self
                .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
                .await?;
            let (rank, banned): (String, bool) = sqlx::query_as(crate::profile::PROFILE_RANK)
                .bind(user.0)
                .fetch_one(&mut *tx)
                .await
                .map_err(db::db)?;
            let rank = Rank::parse(&rank).map_err(|_| db::corrupt_row("rank"))?;
            let found: Option<BannerRow> = sqlx::query_as(BANNER)
                .bind(user.0)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db::db)?;
            tx.commit().await.map_err(db::db)?;
            let Some(mut row) = found else {
                return Ok(None);
            };
            let state = row.state()?;
            if state == BioState::None {
                return Ok(None);
            }
            let status = row.content.paste.stored_status()?;
            let owner = viewer == Some(user);
            let readable = staff || (owner && status != PasteStatus::Removed);
            let shown = state == BioState::Shown && rank != Rank::None && !banned;
            let text = if shown || readable {
                Some(decode_content(self, &mut row.content).await?.0)
            } else {
                None
            };
            if text.is_none() && !owner && !staff {
                return Ok(None);
            }
            Ok(Some(Banner {
                text,
                state,
                updated_at: row.banner_updated_at,
            }))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banners_follow_the_shape_rules() {
        assert_eq!(check_banner(" _ \n|_|"), Ok(()));
        assert_eq!(check_banner("┌──┐\n└──┘"), Ok(()));
        assert_eq!(check_banner(&"x".repeat(80)), Ok(()));
        assert_eq!(check_banner(&"x".repeat(81)), Err(BannerProblem::TooWide));
        assert_eq!(check_banner(&"─".repeat(80)), Ok(()));
        assert_eq!(check_banner(&["x"; 12].join("\n")), Ok(()));
        assert_eq!(
            check_banner(&["x"; 13].join("\n")),
            Err(BannerProblem::TooManyLines)
        );
        assert_eq!(check_banner("  \n "), Err(BannerProblem::Invalid));
        assert_eq!(check_banner("tab\there"), Err(BannerProblem::Invalid));
        assert_eq!(check_banner("crlf\r\n"), Err(BannerProblem::Invalid));
        assert_eq!(check_banner("é"), Err(BannerProblem::Invalid));
        assert_eq!(check_banner("█"), Err(BannerProblem::Invalid));
        assert_eq!(
            check_banner(&"x\n".repeat(2000)),
            Err(BannerProblem::TooLong)
        );
    }
}

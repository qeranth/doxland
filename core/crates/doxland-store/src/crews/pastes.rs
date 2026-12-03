use doxland_seal::Domain;
use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{Crews, PAGE_MAX, PASTE_ENTRY_LEN, Refusal, locked, refused, role_in};
use crate::db;
use crate::error::StoreResult;
use crate::keys::{self as sealing, Keys};
use crate::rows::{PasteRow, metas, paste_columns};
use crate::types::{InvalidValue, Keyset, Page, PasteId, PasteMeta, UserId};

type EntryRow = (Uuid, String, Option<i32>, Option<Vec<u8>>, Option<i32>);

const TABLE: &str = "core.crew_pastes";
const INSERT: &str = "INSERT INTO crew_pastes (paste_id, crew_id, mode, epoch, entry_sealed, entry_v) \
     VALUES ($1, $2, $3, $4, $5, $6)";
const CURRENT: &str =
    "SELECT crew_id, mode, epoch, entry_sealed, entry_v FROM crew_pastes WHERE paste_id = $1";
const REFRESH: &str = "UPDATE crew_pastes SET epoch = $2, entry_sealed = $3, entry_v = $4 \
     WHERE paste_id = $1 AND entry_v = $5";
const LIST: &str = concat!(
    "SELECT ",
    paste_columns!(),
    ", c.mode, c.epoch, c.entry_sealed, c.entry_v, c.added_at FROM crew_pastes c \
     JOIN pastes p ON p.id = c.paste_id WHERE c.crew_id = $1 AND p.status = 'active' \
     AND (p.expires_at IS NULL OR p.expires_at > now()) AND p.consumed_at IS NULL \
     AND (c.mode = 'public' AND p.visibility = 'public' OR (c.mode = 'members' AND $2 AND p.visibility = 'crew')) \
     AND ($3::timestamptz IS NULL OR (c.added_at, c.paste_id) < ($3, $4::text)) \
     ORDER BY c.added_at DESC, c.paste_id DESC LIMIT $5"
);
const RANK: &str =
    "SELECT count(*) FROM crew_pastes WHERE crew_id = $1 AND (added_at, paste_id) > ($2, $3)";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PasteMode {
    Public,
    Members,
}

impl PasteMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            PasteMode::Public => "public",
            PasteMode::Members => "members",
        }
    }

    fn parse(value: &str) -> StoreResult<PasteMode> {
        match value {
            "public" => Ok(PasteMode::Public),
            "members" => Ok(PasteMode::Members),
            _ => Err(db::corrupt_row("crew paste mode")),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct CrewBinding {
    pub crew: Uuid,
    pub mode: PasteMode,
    pub entry: Option<(i32, Vec<u8>)>,
}

impl std::fmt::Debug for CrewBinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CrewBinding")
            .field("crew", &self.crew)
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrewEntry {
    pub crew: Uuid,
    pub mode: PasteMode,
    pub epoch: Option<i32>,
    pub entry: Option<Vec<u8>>,
    pub entry_v: Option<i32>,
    pub member: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CrewPaste {
    pub paste: PasteMeta,
    pub mode: PasteMode,
    pub epoch: Option<i32>,
    pub entry: Option<Vec<u8>>,
    pub added_at: OffsetDateTime,
}

#[derive(sqlx::FromRow)]
struct ListRow {
    #[sqlx(flatten)]
    paste: PasteRow,
    mode: String,
    epoch: Option<i32>,
    entry_sealed: Option<Vec<u8>>,
    entry_v: Option<i32>,
    added_at: OffsetDateTime,
}

fn binding(paste: &str, version: i32) -> StoreResult<Binding<'_>> {
    Ok(Binding::new(
        TABLE,
        "entry",
        paste,
        u32::try_from(version).map_err(|_| InvalidValue("version"))?,
    ))
}

async fn seal_entry(
    keys: &Keys,
    conn: &mut PgConnection,
    paste: &str,
    version: i32,
    entry: &[u8],
) -> StoreResult<Vec<u8>> {
    if entry.len() != PASTE_ENTRY_LEN {
        return Err(InvalidValue("crew entry").into());
    }
    let dek = keys
        .object_key_or_create(conn, Domain::PASTE, paste)
        .await?;
    sealing::seal_bytes(&dek, Purpose::CREW_ENTRY, &binding(paste, version)?, entry)
}

pub async fn bind_paste(
    conn: &mut PgConnection,
    keys: &Keys,
    paste: &PasteId,
    owner: UserId,
    bound: &CrewBinding,
) -> StoreResult<()> {
    let crew = locked(conn, bound.crew).await?;
    if role_in(conn, bound.crew, owner).await?.is_none() || !crew.state_active() {
        return Err(refused(Refusal::NotMember));
    }
    let (epoch, sealed, version) = match (bound.mode, &bound.entry) {
        (PasteMode::Public, None) => (None, None, None),
        (PasteMode::Members, Some((epoch, entry))) => {
            if crew.rotation_due {
                return Err(refused(Refusal::RotationDue));
            }
            if *epoch != crew.key_epoch || crew.key_epoch < 1 {
                return Err(refused(Refusal::EpochConflict));
            }
            let sealed = seal_entry(keys, conn, paste.as_str(), 1, entry).await?;
            (Some(*epoch), Some(sealed), Some(1))
        }
        _ => return Err(InvalidValue("crew binding").into()),
    };
    sqlx::query(INSERT)
        .bind(paste.as_str())
        .bind(bound.crew)
        .bind(bound.mode.as_str())
        .bind(epoch)
        .bind(sealed)
        .bind(version)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    super::counted(match bound.mode {
        PasteMode::Public => "paste_public",
        PasteMode::Members => "paste_members",
    });
    Ok(())
}

pub async fn refresh_entry(
    conn: &mut PgConnection,
    keys: &Keys,
    paste: &PasteId,
    owner: UserId,
    epoch: i32,
    entry: &[u8],
    expected: i32,
) -> StoreResult<i32> {
    let current: Option<EntryRow> = sqlx::query_as(CURRENT)
        .bind(paste.as_str())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let Some((crew_id, mode, _, _, Some(version))) = current else {
        return Err(InvalidValue("crew entry").into());
    };
    if PasteMode::parse(&mode)? != PasteMode::Members || version != expected {
        return Err(refused(Refusal::EpochConflict));
    }
    let crew = locked(conn, crew_id).await?;
    if role_in(conn, crew_id, owner).await?.is_none() {
        return Err(refused(Refusal::NotMember));
    }
    if crew.rotation_due {
        return Err(refused(Refusal::RotationDue));
    }
    if epoch != crew.key_epoch {
        return Err(refused(Refusal::EpochConflict));
    }
    let next = version.checked_add(1).ok_or(InvalidValue("version"))?;
    let sealed = seal_entry(keys, conn, paste.as_str(), next, entry).await?;
    let updated = sqlx::query(REFRESH)
        .bind(paste.as_str())
        .bind(epoch)
        .bind(sealed)
        .bind(next)
        .bind(version)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?
        .rows_affected();
    if updated != 1 {
        return Err(refused(Refusal::EpochConflict));
    }
    Ok(next)
}

fn open_entry(
    dek: Option<&doxland_seal::DataKey>,
    paste: &str,
    version: Option<i32>,
    sealed: Option<&[u8]>,
) -> StoreResult<Option<Vec<u8>>> {
    match (dek, version, sealed) {
        (Some(dek), Some(version), Some(sealed)) => {
            sealing::open_bytes(dek, Purpose::CREW_ENTRY, &binding(paste, version)?, sealed)
                .map(Some)
        }
        _ => Ok(None),
    }
}

impl Crews<'_> {
    pub async fn entry_for(
        &self,
        paste: &PasteId,
        user: Option<UserId>,
    ) -> StoreResult<Option<CrewEntry>> {
        self.store()
            .timed("crews.entry_for", async {
                let mut conn = self.store().acquire().await?;
                let current: Option<EntryRow> = sqlx::query_as(CURRENT)
                    .bind(paste.as_str())
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let Some((crew, mode, epoch, sealed, version)) = current else {
                    return Ok(None);
                };
                let member = match user {
                    Some(user) => role_in(&mut conn, crew, user).await?.is_some(),
                    None => false,
                };
                let entry = if member {
                    let dek = self
                        .store()
                        .keys()
                        .object_key(&mut conn, Domain::PASTE, paste.as_str())
                        .await?;
                    open_entry(dek.as_ref(), paste.as_str(), version, sealed.as_deref())?
                } else {
                    None
                };
                Ok(Some(CrewEntry {
                    crew,
                    mode: PasteMode::parse(&mode)?,
                    epoch,
                    entry,
                    entry_v: version,
                    member,
                }))
            })
            .await
    }

    pub async fn pastes(
        &self,
        crew: Uuid,
        member: bool,
        after: Option<&Keyset>,
        limit: u32,
    ) -> StoreResult<Page<CrewPaste>> {
        let limit = usize::try_from(limit.clamp(1, PAGE_MAX)).unwrap_or(1);
        let (at, id) = match after {
            Some(keyset) => (
                Some(keyset.at),
                Some(
                    PasteId::parse(&keyset.id)
                        .map_err(|_| InvalidValue("cursor"))?
                        .as_str()
                        .to_owned(),
                ),
            ),
            None => (None, None),
        };
        self.store()
            .timed("crews.pastes", async {
                let mut conn = self.store().acquire().await?;
                if let (Some(at), Some(id)) = (at, id.as_deref()) {
                    let deeper: i64 = sqlx::query_scalar(RANK)
                        .bind(crew)
                        .bind(at)
                        .bind(id)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db::db)?;
                    if deeper >= super::PASTES_MAX {
                        return Ok(Page {
                            items: Vec::new(),
                            next: None,
                        });
                    }
                }
                let rows: Vec<ListRow> = sqlx::query_as(LIST)
                    .bind(crew)
                    .bind(member)
                    .bind(at)
                    .bind(id.as_deref())
                    .bind(db::fetch_limit(limit))
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let mut extras = Vec::with_capacity(rows.len());
                let mut pastes = Vec::with_capacity(rows.len());
                for row in rows {
                    let entry = if member && row.mode == "members" {
                        let dek = self
                            .store()
                            .keys()
                            .object_key(&mut conn, Domain::PASTE, &row.paste.id)
                            .await?;
                        open_entry(
                            dek.as_ref(),
                            &row.paste.id,
                            row.entry_v,
                            row.entry_sealed.as_deref(),
                        )?
                    } else {
                        None
                    };
                    extras.push((PasteMode::parse(&row.mode)?, row.epoch, entry, row.added_at));
                    pastes.push(row.paste);
                }
                let metas = metas(self.store().keys(), pastes).await?;
                let items: Vec<CrewPaste> = metas
                    .into_iter()
                    .zip(extras)
                    .map(|(paste, (mode, epoch, entry, added_at))| CrewPaste {
                        paste,
                        mode,
                        epoch,
                        entry,
                        added_at,
                    })
                    .collect();
                Ok(db::page(items, limit, |item: &CrewPaste| Keyset {
                    at: item.added_at,
                    id: item.paste.id.as_str().to_owned(),
                }))
            })
            .await
    }
}

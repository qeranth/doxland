use doxland_seal::Domain;
use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose;
use sqlx::PgConnection;
use uuid::Uuid;

use super::{
    CREW_LOCK, CrewRole, Crews, ENTRY_LEN, EPOCH_LEN, GRANT_LEN, KEY_LEN, LINK_LEN, LOG_MAX,
    Refusal, counted, crew_key, crew_ref, locked, refused, role_in,
};
use crate::db;
use crate::error::StoreResult;
use crate::keys::{self as sealing, Keys};
use crate::types::{InvalidValue, UserId, Username};

type IdentityRow = (Uuid, String, i32, Vec<u8>, Vec<u8>);

const LOG_PAGE: i64 = 2_000;
const LOG_TABLE: &str = "core.crew_log";
const EPOCH_TABLE: &str = "core.crew_epochs";
const GRANT_TABLE: &str = "core.crew_grants";
const KEY_TABLE: &str = "core.crew_keys";

const INSERT_ENTRY: &str = "INSERT INTO crew_log (crew_id, seq, entry_sealed) VALUES ($1, $2, $3)";
const SUCCEEDED: &str =
    "UPDATE crews SET succession_due = false, rotation_due = true WHERE crew_id = $1";
const ADVANCE: &str =
    "UPDATE crews SET log_head = log_head + 1 WHERE crew_id = $1 AND log_head = $2";
const LOG: &str =
    "SELECT seq, entry_sealed FROM crew_log WHERE crew_id = $1 AND seq > $2 ORDER BY seq LIMIT $3";
const EPOCHS: &str =
    "SELECT epoch, record_sealed FROM crew_epochs WHERE crew_id = $1 ORDER BY epoch";
const INSERT_EPOCH: &str =
    "INSERT INTO crew_epochs (crew_id, epoch, record_sealed) VALUES ($1, $2, $3)";
const SET_EPOCH: &str = "UPDATE crews SET key_epoch = $2, rotation_due = false, epoch_since = now() \
     WHERE crew_id = $1 AND key_epoch = $3 AND membership_v = $4";
const INSERT_GRANT: &str = "INSERT INTO crew_grants (crew_id, epoch, user_id, grant_sealed) VALUES ($1, $2, $3, $4) \
     ON CONFLICT DO NOTHING";
const INSERT_KEY: &str = "INSERT INTO crew_keys (crew_id, epoch, user_id, entry_sealed) VALUES ($1, $2, $3, $4) \
     ON CONFLICT DO NOTHING";
const DROP_GRANT: &str =
    "DELETE FROM crew_grants WHERE crew_id = $1 AND epoch = $2 AND user_id = $3";
const GRANTS: &str = "SELECT epoch, grant_sealed FROM crew_grants WHERE crew_id = $1 AND user_id = $2 ORDER BY epoch";
const KEYS: &str =
    "SELECT epoch, entry_sealed FROM crew_keys WHERE crew_id = $1 AND user_id = $2 ORDER BY epoch";
const ELIGIBLE: &str = "SELECT user_id FROM crew_members WHERE crew_id = $1 UNION \
     SELECT user_id FROM crew_invites WHERE crew_id = $1 AND signed AND expires_at > now()";
const MISSING: &str = "SELECT m.user_id FROM crew_members m WHERE m.crew_id = $1 \
     AND NOT EXISTS (SELECT 1 FROM crew_keys k WHERE k.crew_id = m.crew_id AND k.user_id = m.user_id AND k.epoch = $2) \
     AND NOT EXISTS (SELECT 1 FROM crew_grants g WHERE g.crew_id = m.crew_id AND g.user_id = m.user_id AND g.epoch = $2)";
const IDENTITIES: &str = "SELECT i.user_id, d.username, i.aik_version, i.identity_sealed, k.wrapped \
     FROM dm_identities i JOIN user_directory d ON d.user_id = i.user_id \
     JOIN object_keys k ON k.domain = $2 AND k.ref = i.user_id::text \
     WHERE i.user_id = ANY($1) AND d.state = 'active'";
const VISIBLE_PEOPLE: &str = "SELECT user_id, 'member' FROM crew_members WHERE crew_id = $1 UNION \
     SELECT user_id, 'invitee' FROM crew_invites WHERE crew_id = $1 AND expires_at > now() AND $2 UNION \
     SELECT user_id, 'requester' FROM crew_requests WHERE crew_id = $1 AND expires_at > now() AND $2";

#[derive(Clone, PartialEq, Eq)]
pub struct Bootstrap {
    pub entry: Vec<u8>,
    pub epoch: Vec<u8>,
    pub key: Vec<u8>,
}

impl std::fmt::Debug for Bootstrap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Bootstrap(..)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Epoch {
    pub epoch: i32,
    pub record: Vec<u8>,
    pub link: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rotation {
    pub epoch: i32,
    pub record: Vec<u8>,
    pub link: Option<Vec<u8>>,
    pub grants: Vec<(UserId, Vec<u8>)>,
    pub own: Vec<u8>,
    pub membership_v: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrewIdentity {
    pub user_id: UserId,
    pub username: Username,
    pub aik_version: u32,
    pub dxid: Vec<u8>,
    pub state: &'static str,
}

fn identity_state(found: &[(Uuid, String)], user: Uuid) -> &'static str {
    let states: Vec<&str> = found
        .iter()
        .filter(|(id, _)| *id == user)
        .map(|(_, state)| state.as_str())
        .collect();
    if states.contains(&"member") {
        "member"
    } else if states.contains(&"invitee") {
        "invitee"
    } else {
        "requester"
    }
}

fn entry_row(crew: Uuid, seq: i64) -> String {
    format!("{}/{seq}", crew.hyphenated())
}

fn member_row(crew: Uuid, user: UserId, epoch: i32) -> String {
    format!("{}/{}/{epoch}", crew.hyphenated(), user.0.hyphenated())
}

fn epoch_row(crew: Uuid, epoch: i32) -> String {
    format!("{}/{epoch}", crew.hyphenated())
}

pub(crate) async fn append_entry(
    conn: &mut PgConnection,
    keys: &Keys,
    crew: Uuid,
    seq: i64,
    entry: &[u8],
) -> StoreResult<()> {
    if entry.len() != ENTRY_LEN || !(0..LOG_MAX).contains(&seq) {
        return Err(InvalidValue("crew log entry").into());
    }
    let dek = crew_key(keys, conn, crew).await?;
    let row = entry_row(crew, seq);
    let sealed = sealing::seal_bytes(
        &dek,
        Purpose::CREW_LOG,
        &Binding::new(LOG_TABLE, "entry", &row, 0),
        entry,
    )?;
    let advanced = sqlx::query(ADVANCE)
        .bind(crew)
        .bind(seq)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?
        .rows_affected();
    if advanced != 1 {
        return Err(refused(Refusal::LogConflict));
    }
    sqlx::query(INSERT_ENTRY)
        .bind(crew)
        .bind(seq)
        .bind(sealed)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn put_grant(
    conn: &mut PgConnection,
    keys: &Keys,
    crew: Uuid,
    epoch: i32,
    user: UserId,
    grant: &[u8],
) -> StoreResult<()> {
    if grant.len() != GRANT_LEN || epoch < 1 {
        return Err(InvalidValue("crew grant").into());
    }
    let dek = crew_key(keys, conn, crew).await?;
    let row = member_row(crew, user, epoch);
    let sealed = sealing::seal_bytes(
        &dek,
        Purpose::CREW_GRANT,
        &Binding::new(GRANT_TABLE, "grant", &row, 0),
        grant,
    )?;
    sqlx::query(INSERT_GRANT)
        .bind(crew)
        .bind(epoch)
        .bind(user.0)
        .bind(sealed)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

async fn put_key(
    conn: &mut PgConnection,
    keys: &Keys,
    crew: Uuid,
    epoch: i32,
    user: UserId,
    key: &[u8],
) -> StoreResult<()> {
    if key.len() != KEY_LEN || epoch < 1 {
        return Err(InvalidValue("crew key").into());
    }
    let dek = crew_key(keys, conn, crew).await?;
    let row = member_row(crew, user, epoch);
    let sealed = sealing::seal_bytes(
        &dek,
        Purpose::CREW_KEY,
        &Binding::new(KEY_TABLE, "entry", &row, 0),
        key,
    )?;
    sqlx::query(INSERT_KEY)
        .bind(crew)
        .bind(epoch)
        .bind(user.0)
        .bind(sealed)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    sqlx::query(DROP_GRANT)
        .bind(crew)
        .bind(epoch)
        .bind(user.0)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

async fn put_epoch(
    conn: &mut PgConnection,
    keys: &Keys,
    crew: Uuid,
    epoch: i32,
    record: &[u8],
    link: Option<&[u8]>,
) -> StoreResult<()> {
    let link_ok = match link {
        Some(link) => link.len() == LINK_LEN && epoch > 1,
        None => true,
    };
    if record.len() != EPOCH_LEN || !link_ok || epoch < 1 {
        return Err(InvalidValue("crew epoch").into());
    }
    let mut stored = record.to_vec();
    if let Some(link) = link {
        stored.extend_from_slice(link);
    }
    let dek = crew_key(keys, conn, crew).await?;
    let row = epoch_row(crew, epoch);
    let sealed = sealing::seal_bytes(
        &dek,
        Purpose::CREW_EPOCH,
        &Binding::new(EPOCH_TABLE, "record", &row, 0),
        &stored,
    )?;
    let inserted = sqlx::query(INSERT_EPOCH)
        .bind(crew)
        .bind(epoch)
        .bind(sealed)
        .execute(&mut *conn)
        .await;
    match inserted {
        Ok(_) => Ok(()),
        Err(error) if db::unique_violation(&error, &["crew_epochs_pkey"]) => {
            Err(refused(Refusal::EpochConflict))
        }
        Err(error) => Err(db::db(error)),
    }
}

pub(crate) async fn bootstrap(
    conn: &mut PgConnection,
    keys: &Keys,
    crew: Uuid,
    owner: UserId,
    bootstrap: &Bootstrap,
) -> StoreResult<()> {
    append_entry(conn, keys, crew, 0, &bootstrap.entry).await?;
    put_epoch(conn, keys, crew, 1, &bootstrap.epoch, None).await?;
    let membership: i64 = sqlx::query_scalar("SELECT membership_v FROM crews WHERE crew_id = $1")
        .bind(crew)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    let set = sqlx::query(SET_EPOCH)
        .bind(crew)
        .bind(1i32)
        .bind(0i32)
        .bind(membership)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?
        .rows_affected();
    if set != 1 {
        return Err(refused(Refusal::EpochConflict));
    }
    put_key(conn, keys, crew, 1, owner, &bootstrap.key).await
}

impl Crews<'_> {
    pub async fn log(&self, crew: Uuid, after: Option<i64>) -> StoreResult<Vec<(i64, Vec<u8>)>> {
        self.store()
            .timed("crews.log", async {
                let mut conn = self.store().acquire().await?;
                let rows: Vec<(i64, Vec<u8>)> = sqlx::query_as(LOG)
                    .bind(crew)
                    .bind(after.unwrap_or(-1))
                    .bind(LOG_PAGE)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                if rows.is_empty() {
                    return Ok(Vec::new());
                }
                let Some(dek) = self
                    .store()
                    .keys()
                    .object_key(&mut conn, Domain::CREW, &crew_ref(crew))
                    .await?
                else {
                    return Err(db::corrupt_row("crew key"));
                };
                rows.into_iter()
                    .map(|(seq, sealed)| {
                        let row = entry_row(crew, seq);
                        sealing::open_bytes(
                            &dek,
                            Purpose::CREW_LOG,
                            &Binding::new(LOG_TABLE, "entry", &row, 0),
                            &sealed,
                        )
                        .map(|entry| (seq, entry))
                    })
                    .collect()
            })
            .await
    }

    pub async fn epochs(&self, crew: Uuid) -> StoreResult<Vec<Epoch>> {
        self.store()
            .timed("crews.epochs", async {
                let mut conn = self.store().acquire().await?;
                let rows: Vec<(i32, Vec<u8>)> = sqlx::query_as(EPOCHS)
                    .bind(crew)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                if rows.is_empty() {
                    return Ok(Vec::new());
                }
                let Some(dek) = self
                    .store()
                    .keys()
                    .object_key(&mut conn, Domain::CREW, &crew_ref(crew))
                    .await?
                else {
                    return Err(db::corrupt_row("crew key"));
                };
                rows.into_iter()
                    .map(|(epoch, sealed)| {
                        let row = epoch_row(crew, epoch);
                        let mut opened = sealing::open_bytes(
                            &dek,
                            Purpose::CREW_EPOCH,
                            &Binding::new(EPOCH_TABLE, "record", &row, 0),
                            &sealed,
                        )?;
                        let link = (opened.len() == EPOCH_LEN + LINK_LEN)
                            .then(|| opened.split_off(EPOCH_LEN));
                        if opened.len() != EPOCH_LEN {
                            return Err(db::corrupt_row("crew epoch"));
                        }
                        Ok(Epoch {
                            epoch,
                            record: opened,
                            link,
                        })
                    })
                    .collect()
            })
            .await
    }

    pub async fn append(
        &self,
        crew: Uuid,
        actor: UserId,
        seq: i64,
        entry: &[u8],
        succession: bool,
    ) -> StoreResult<()> {
        self.store()
            .timed("crews.append", async {
                let mut tx = self.store().begin().await?;
                db::xact_lock_for(&mut tx, CREW_LOCK, crew).await?;
                let row = locked(&mut tx, crew).await?;
                let role = role_in(&mut tx, crew, actor).await?;
                if role.is_none() {
                    return Err(refused(Refusal::NotMember));
                }
                if succession && (role != Some(CrewRole::Owner) || !row.succession_due) {
                    return Err(refused(Refusal::Forbidden));
                }
                append_entry(&mut tx, self.store().keys(), crew, seq, entry).await?;
                if succession {
                    sqlx::query(SUCCEEDED)
                        .bind(crew)
                        .execute(&mut *tx)
                        .await
                        .map_err(db::db)?;
                    crate::groups::crew_chat::changed(&mut tx, crew, true).await?;
                }
                tx.commit().await.map_err(db::db)?;
                counted(if succession { "succeeded" } else { "log" });
                Ok(())
            })
            .await
    }

    pub async fn eligible(&self, crew: Uuid) -> StoreResult<(i64, Vec<UserId>)> {
        self.store()
            .timed("crews.eligible", async {
                let mut tx = self
                    .store()
                    .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
                    .await?;
                let membership: i64 =
                    sqlx::query_scalar("SELECT membership_v FROM crews WHERE crew_id = $1")
                        .bind(crew)
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db::db)?
                        .ok_or_else(|| refused(Refusal::NotFound))?;
                let users: Vec<Uuid> = sqlx::query_scalar(ELIGIBLE)
                    .bind(crew)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db::db)?;
                tx.commit().await.map_err(db::db)?;
                Ok((membership, users.into_iter().map(UserId).collect()))
            })
            .await
    }

    pub async fn rotate(&self, crew: Uuid, actor: UserId, rotation: &Rotation) -> StoreResult<()> {
        if rotation.grants.len() > usize::try_from(super::MEMBERS_MAX).unwrap_or(100) {
            return Err(InvalidValue("crew grants").into());
        }
        self.store()
            .timed("crews.rotate", async {
                let mut tx = self.store().begin().await?;
                db::xact_lock_for(&mut tx, CREW_LOCK, crew).await?;
                let row = locked(&mut tx, crew).await?;
                if role_in(&mut tx, crew, actor).await?.is_none() {
                    return Err(refused(Refusal::NotMember));
                }
                if rotation.epoch != row.key_epoch + 1 || rotation.membership_v != row.membership_v
                {
                    return Err(refused(Refusal::EpochConflict));
                }
                put_epoch(
                    &mut tx,
                    self.store().keys(),
                    crew,
                    rotation.epoch,
                    &rotation.record,
                    rotation.link.as_deref(),
                )
                .await?;
                let set = sqlx::query(SET_EPOCH)
                    .bind(crew)
                    .bind(rotation.epoch)
                    .bind(row.key_epoch)
                    .bind(row.membership_v)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                if set != 1 {
                    return Err(refused(Refusal::EpochConflict));
                }
                for (user, grant) in &rotation.grants {
                    put_grant(
                        &mut tx,
                        self.store().keys(),
                        crew,
                        rotation.epoch,
                        *user,
                        grant,
                    )
                    .await?;
                }
                put_key(
                    &mut tx,
                    self.store().keys(),
                    crew,
                    rotation.epoch,
                    actor,
                    &rotation.own,
                )
                .await?;
                tx.commit().await.map_err(db::db)?;
                counted("rotated");
                Ok(())
            })
            .await
    }

    pub async fn grant(
        &self,
        crew: Uuid,
        actor: UserId,
        user: UserId,
        epoch: i32,
        grant: &[u8],
    ) -> StoreResult<()> {
        self.store()
            .timed("crews.grant", async {
                let mut tx = self.store().begin().await?;
                let row = locked(&mut tx, crew).await?;
                if role_in(&mut tx, crew, actor).await?.is_none() {
                    return Err(refused(Refusal::NotMember));
                }
                let eligible: Vec<Uuid> = sqlx::query_scalar(ELIGIBLE)
                    .bind(crew)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if epoch != row.key_epoch || !eligible.contains(&user.0) {
                    return Err(refused(Refusal::Forbidden));
                }
                put_grant(&mut tx, self.store().keys(), crew, epoch, user, grant).await?;
                tx.commit().await.map_err(db::db)?;
                counted("granted");
                Ok(())
            })
            .await
    }

    pub async fn missing_keys(&self, crew: Uuid, epoch: i32) -> StoreResult<Vec<UserId>> {
        self.store()
            .timed("crews.missing_keys", async {
                let mut conn = self.store().acquire().await?;
                let users: Vec<Uuid> = sqlx::query_scalar(MISSING)
                    .bind(crew)
                    .bind(epoch)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                Ok(users.into_iter().map(UserId).collect())
            })
            .await
    }

    async fn mine(
        &self,
        crew: Uuid,
        user: UserId,
        sql: &'static str,
        purpose: doxland_seal::registry::Purpose,
        table: &'static str,
        column: &'static str,
    ) -> StoreResult<Vec<(i32, Vec<u8>)>> {
        let mut conn = self.store().acquire().await?;
        if role_in(&mut conn, crew, user).await?.is_none() {
            return Err(refused(Refusal::NotMember));
        }
        let rows: Vec<(i32, Vec<u8>)> = sqlx::query_as(sql)
            .bind(crew)
            .bind(user.0)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let Some(dek) = self
            .store()
            .keys()
            .object_key(&mut conn, Domain::CREW, &crew_ref(crew))
            .await?
        else {
            return Err(db::corrupt_row("crew key"));
        };
        rows.into_iter()
            .map(|(epoch, sealed)| {
                let row = member_row(crew, user, epoch);
                sealing::open_bytes(
                    &dek,
                    purpose,
                    &Binding::new(table, column, &row, 0),
                    &sealed,
                )
                .map(|bytes| (epoch, bytes))
            })
            .collect()
    }

    pub async fn grants_mine(&self, crew: Uuid, user: UserId) -> StoreResult<Vec<(i32, Vec<u8>)>> {
        self.store()
            .timed(
                "crews.grants_mine",
                self.mine(
                    crew,
                    user,
                    GRANTS,
                    Purpose::CREW_GRANT,
                    GRANT_TABLE,
                    "grant",
                ),
            )
            .await
    }

    pub async fn keys_mine(&self, crew: Uuid, user: UserId) -> StoreResult<Vec<(i32, Vec<u8>)>> {
        self.store()
            .timed(
                "crews.keys_mine",
                self.mine(crew, user, KEYS, Purpose::CREW_KEY, KEY_TABLE, "entry"),
            )
            .await
    }

    pub async fn put_mine(
        &self,
        crew: Uuid,
        user: UserId,
        epoch: i32,
        key: &[u8],
    ) -> StoreResult<()> {
        self.store()
            .timed("crews.put_key", async {
                let mut tx = self.store().begin().await?;
                let row = locked(&mut tx, crew).await?;
                if role_in(&mut tx, crew, user).await?.is_none() {
                    return Err(refused(Refusal::NotMember));
                }
                if epoch < 1 || epoch > row.key_epoch {
                    return Err(refused(Refusal::EpochConflict));
                }
                put_key(&mut tx, self.store().keys(), crew, epoch, user, key).await?;
                tx.commit().await.map_err(db::db)?;
                Ok(())
            })
            .await
    }

    pub async fn identities(
        &self,
        crew: Uuid,
        requester: UserId,
    ) -> StoreResult<Vec<CrewIdentity>> {
        self.store()
            .timed("crews.identities", async {
                let mut conn = self.store().acquire().await?;
                let role = role_in(&mut conn, crew, requester)
                    .await?
                    .ok_or_else(|| refused(Refusal::NotMember))?;
                let found: Vec<(Uuid, String)> = sqlx::query_as(VISIBLE_PEOPLE)
                    .bind(crew)
                    .bind(role >= CrewRole::Admin)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let mut people: Vec<Uuid> = found.iter().map(|(user, _)| *user).collect();
                people.sort_unstable();
                people.dedup();
                let rows: Vec<IdentityRow> = sqlx::query_as(IDENTITIES)
                    .bind(&people)
                    .bind(i16::from(Domain::ACCOUNT.id()))
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                drop(conn);
                let refs: Vec<String> = rows
                    .iter()
                    .map(|row| row.0.hyphenated().to_string())
                    .collect();
                let items: Vec<(Domain, &str, &[u8])> = rows
                    .iter()
                    .zip(&refs)
                    .map(|(row, name)| (Domain::ACCOUNT, name.as_str(), row.4.as_slice()))
                    .collect();
                let deks = self.store().keys().unwrap_many(&items).await?;
                let mut out = Vec::with_capacity(rows.len());
                for ((user, name, version, sealed, _), dek) in rows.iter().zip(&deks) {
                    let version = crate::dm::version(*version)?;
                    let identity = crate::dm::open_identity(dek, UserId(*user), version, sealed)?;
                    out.push(CrewIdentity {
                        user_id: UserId(*user),
                        username: Username::parse(name).map_err(|_| db::corrupt_row("username"))?,
                        aik_version: version,
                        dxid: identity
                            .get(..153)
                            .ok_or_else(|| db::corrupt_row("identity"))?
                            .to_vec(),
                        state: identity_state(&found, *user),
                    });
                }
                Ok(out)
            })
            .await
    }
}

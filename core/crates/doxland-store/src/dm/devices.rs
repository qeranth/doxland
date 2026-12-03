use doxland_seal::Domain;
use sqlx::PgConnection;
use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

use super::threads::{Access, Readiness, access};
use super::{
    DEVICES_MAX, Dm, IDENTITY_LEN, PREKEY_LEN, PREKEY_UPLOAD_MAX, PREKEYS_STORED_MAX,
    PREVIOUS_IDENTITY_DAYS, ROSTER_MAX_LEN, ROSTER_MIN_LEN, Refusal, open_identity, open_roster,
    refused, seal_identity, seal_roster, version,
};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::{Keys, TagSet};
use crate::types::{InvalidValue, UserId};

const IDENTITY: &str = "SELECT aik_version, roster_version, identity_sealed, roster_sealed, \
     previous_version, previous_sealed, previous_until FROM dm_identities WHERE user_id = $1";
const IDENTITY_LOCK: &str = "SELECT aik_version, roster_version FROM dm_identities \
     WHERE user_id = $1 FOR UPDATE";
const USER_ACTIVE: &str =
    "SELECT state = 'active' FROM user_directory WHERE user_id = $1 FOR SHARE";
const INSERT_IDENTITY: &str = "INSERT INTO dm_identities (user_id, aik_version, roster_version, \
     identity_sealed) VALUES ($1, 1, 0, $2)";
const RESET_IDENTITY: &str = "UPDATE dm_identities SET previous_version = aik_version, \
     previous_sealed = identity_sealed, previous_until = $4, aik_version = $2, roster_sealed = NULL, \
     identity_sealed = $3, updated_at = date_trunc('minute', now()) WHERE user_id = $1 \
     RETURNING roster_version";
const PUT_ROSTER: &str = "UPDATE dm_identities SET roster_version = $2, roster_sealed = $3, \
     updated_at = date_trunc('minute', now()) WHERE user_id = $1 AND roster_version = $4";
const DELETE_IDENTITY: &str = "DELETE FROM dm_identities WHERE user_id = $1";
const DEVICES: &str = "SELECT d.device_id, d.user_id, d.ik, d.sk, d.added_day, d.last_fetch_day, \
     d.fallback_day, (SELECT count(*) FROM dm_prekeys k WHERE k.device_id = d.device_id AND k.kind = 1) \
     AS one_time_keys FROM dm_devices d WHERE d.user_id = $1 ORDER BY d.device_id";
const DEVICE: &str = "SELECT d.device_id, d.user_id, d.ik, d.sk, d.added_day, d.last_fetch_day, \
     d.fallback_day, 0::int8 AS one_time_keys FROM dm_devices d \
     WHERE d.device_id = $1 AND d.user_id = $2 FOR UPDATE";
const INSERT_DEVICE: &str = "INSERT INTO dm_devices (device_id, user_id, ik, sk, added_day, fallback_day) \
     VALUES ($1, $2, $3, $4, $5, $5) ON CONFLICT (device_id) DO NOTHING RETURNING device_id";
const DELETE_DEVICE: &str = "DELETE FROM dm_devices WHERE device_id = $1 AND user_id = $2";
const FALLBACK_DAY: &str = "UPDATE dm_devices SET fallback_day = $2 WHERE device_id = $1";
const DELETE_DEVICES: &str = "DELETE FROM dm_devices WHERE user_id = $1 AND device_id <> ALL($2) \
     RETURNING device_id";
const DELETE_ALL_DEVICES: &str = "DELETE FROM dm_devices WHERE user_id = $1 RETURNING device_id";
const PREKEY_MAGIC: &[u8; 4] = b"DXOK";
const PREKEY_COUNTS: &str = "SELECT count(*) FILTER (WHERE kind = 1), count(*) FILTER (WHERE kind = 2), \
     COALESCE(max(key_id), 0) FROM dm_prekeys WHERE device_id = $1";
const INSERT_PREKEYS: &str = "INSERT INTO dm_prekeys (device_id, key_id, kind, dxok) \
     SELECT $1, $2 + v.n, 1, v.dxok FROM unnest($3::bytea[]) WITH ORDINALITY AS v(dxok, n) \
     ON CONFLICT DO NOTHING";
const REPLACE_FALLBACK: &str = "DELETE FROM dm_prekeys WHERE device_id = $1 AND kind = 2";
const INSERT_FALLBACK: &str =
    "INSERT INTO dm_prekeys (device_id, key_id, kind, dxok) VALUES ($1, $2, 2, $3)";
const TAKE_ONE_TIME: &str = "DELETE FROM dm_prekeys WHERE (device_id, key_id) = (SELECT device_id, key_id \
     FROM dm_prekeys WHERE device_id = $1 AND kind = 1 ORDER BY key_id LIMIT 1 FOR UPDATE SKIP LOCKED) \
     RETURNING dxok";
const FALLBACK: &str = "SELECT dxok FROM dm_prekeys WHERE device_id = $1 AND kind = 2";
const USERS_MAX: usize = 500;
const DEVICE_ANY: &str = "SELECT user_id, ik, sk FROM dm_devices WHERE device_id = $1";
const SERVED: &str = "INSERT INTO dm_served_keys (tag, expires_at, tag_v) VALUES ($1, $2, $3) \
     ON CONFLICT (tag) DO UPDATE SET expires_at = GREATEST(dm_served_keys.expires_at, EXCLUDED.expires_at)";
const WAS_SERVED: &str =
    "SELECT EXISTS (SELECT 1 FROM dm_served_keys WHERE tag = ANY($1) AND expires_at > now())";
const HELD_KEYS: &str = "SELECT substr(dxok, 7, 32) FROM dm_prekeys WHERE device_id = $1 \
     AND substr(dxok, 7, 32) = ANY($2)";
const USER_DEVICES: &str =
    "SELECT device_id FROM dm_devices WHERE user_id = ANY($1) ORDER BY device_id";
const MARK_CREWS: &str = "UPDATE crews SET rotation_due = true WHERE crew_id = \
     (SELECT crew_id FROM crew_members WHERE user_id = $1) AND NOT rotation_due";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityRow {
    pub aik_version: u32,
    pub roster_version: u32,
    pub identity: Vec<u8>,
    pub roster: Option<Vec<u8>>,
    pub previous: Option<(u32, Vec<u8>, OffsetDateTime)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDevice {
    pub device_id: Uuid,
    pub ik: [u8; 32],
    pub sk: [u8; 32],
    pub added_day: Date,
    pub one_time: Vec<Vec<u8>>,
    pub fallback: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewIdentity {
    pub user: UserId,
    pub aik_version: u32,
    pub identity: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct DeviceRow {
    pub device_id: Uuid,
    pub user_id: Uuid,
    pub ik: Vec<u8>,
    pub sk: Vec<u8>,
    pub added_day: Date,
    pub last_fetch_day: Option<Date>,
    pub fallback_day: Date,
    pub one_time_keys: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prekey {
    pub one_time: i64,
    pub fallback: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub device: DeviceRow,
    pub prekey: Vec<u8>,
    pub one_time: bool,
}

type IdentityColumns = (
    i32,
    i32,
    Vec<u8>,
    Option<Vec<u8>>,
    Option<i32>,
    Option<Vec<u8>>,
    Option<OffsetDateTime>,
);

fn check_device(device: &NewDevice) -> StoreResult<()> {
    let keys_ok = device.one_time.len() <= PREKEY_UPLOAD_MAX
        && device.one_time.iter().all(|key| prekey_shaped(key, 1))
        && prekey_shaped(&device.fallback, 2);
    if device.device_id.is_nil() || !keys_ok {
        return Err(InvalidValue("device").into());
    }
    Ok(())
}

fn check_identity(new: &NewIdentity) -> StoreResult<()> {
    if new.identity.len() == IDENTITY_LEN && new.aik_version >= 1 {
        Ok(())
    } else {
        Err(InvalidValue("identity").into())
    }
}

pub(crate) async fn active(conn: &mut PgConnection, user: UserId) -> StoreResult<bool> {
    let state: Option<bool> = sqlx::query_scalar(USER_ACTIVE)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(state.unwrap_or(false))
}

async fn account_key(
    keys: &Keys,
    conn: &mut PgConnection,
    user: UserId,
) -> StoreResult<doxland_seal::DataKey> {
    keys.object_key_or_create(conn, Domain::ACCOUNT, &user.0.hyphenated().to_string())
        .await
}

async fn insert_device(
    conn: &mut PgConnection,
    user: UserId,
    device: &NewDevice,
) -> StoreResult<()> {
    let inserted: Option<Uuid> = sqlx::query_scalar(INSERT_DEVICE)
        .bind(device.device_id)
        .bind(user.0)
        .bind(device.ik.as_slice())
        .bind(device.sk.as_slice())
        .bind(device.added_day)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    if inserted.is_none() {
        return Err(refused(Refusal::DeviceConflict));
    }
    store_one_time(conn, device.device_id, &device.one_time).await?;
    sqlx::query(INSERT_FALLBACK)
        .bind(device.device_id)
        .bind(0i32)
        .bind(device.fallback.as_slice())
        .execute(&mut *conn)
        .await
        .map_err(prekey_error)?;
    Ok(())
}

fn prekey_shaped(key: &[u8], kind: u8) -> bool {
    key.len() == PREKEY_LEN && key.starts_with(PREKEY_MAGIC) && key.get(5) == Some(&kind)
}

fn prekey_error(error: sqlx::Error) -> StoreError {
    if db::unique_violation(&error, &["dm_prekeys_key", "dm_prekeys_pkey"]) {
        InvalidValue("prekey").into()
    } else {
        db::db(error)
    }
}

async fn store_one_time(
    conn: &mut PgConnection,
    device: Uuid,
    keys: &[Vec<u8>],
) -> StoreResult<u64> {
    if keys.is_empty() {
        return Ok(0);
    }
    let (one_time, _, top): (i64, i64, i32) = sqlx::query_as(PREKEY_COUNTS)
        .bind(device)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    let wanted = i64::try_from(keys.len()).unwrap_or(i64::MAX);
    if one_time.saturating_add(wanted) > PREKEYS_STORED_MAX {
        return Err(refused(Refusal::KeysFull));
    }
    let next = top
        .checked_add(1)
        .ok_or_else(|| db::corrupt_row("prekey id"))?;
    let stored = sqlx::query(INSERT_PREKEYS)
        .bind(device)
        .bind(next - 1)
        .bind(keys)
        .execute(&mut *conn)
        .await
        .map_err(prekey_error)?
        .rows_affected();
    Ok(stored)
}

async fn devices_on(conn: &mut PgConnection, user: UserId) -> StoreResult<Vec<DeviceRow>> {
    sqlx::query_as(DEVICES)
        .bind(user.0)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)
}

async fn mark_crews(conn: &mut PgConnection, user: UserId) -> StoreResult<()> {
    sqlx::query(MARK_CREWS)
        .bind(user.0)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

impl Dm<'_> {
    pub async fn identity(&self, user: UserId) -> StoreResult<Option<IdentityRow>> {
        self.store()
            .timed("dm.identity", async {
                let mut conn = self.store().acquire().await?;
                let row: Option<IdentityColumns> = sqlx::query_as(IDENTITY)
                    .bind(user.0)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let Some((aik, roster_v, identity, roster, previous_v, previous, until)) = row
                else {
                    return Ok(None);
                };
                let dek = account_key(self.store().keys(), &mut conn, user).await?;
                let aik_version = version(aik)?;
                let roster_version = version(roster_v)?;
                let previous = match (previous_v, previous, until) {
                    (Some(v), Some(sealed), Some(until)) if until > OffsetDateTime::now_utc() => {
                        let v = version(v)?;
                        Some((v, open_identity(&dek, user, v, &sealed)?, until))
                    }
                    _ => None,
                };
                Ok(Some(IdentityRow {
                    aik_version,
                    roster_version,
                    identity: open_identity(&dek, user, aik_version, &identity)?,
                    roster: roster
                        .map(|sealed| open_roster(&dek, user, roster_version, &sealed))
                        .transpose()?,
                    previous,
                }))
            })
            .await
    }

    pub async fn devices(&self, user: UserId) -> StoreResult<Vec<DeviceRow>> {
        self.store()
            .timed("dm.devices", async {
                let mut conn = self.store().acquire().await?;
                devices_on(&mut conn, user).await
            })
            .await
    }

    pub async fn devices_of_users(&self, users: &[UserId]) -> StoreResult<Vec<Uuid>> {
        if users.len() > USERS_MAX {
            return Err(InvalidValue("users").into());
        }
        let ids: Vec<Uuid> = users.iter().map(|user| user.0).collect();
        self.store()
            .timed("dm.devices_of_users", async {
                let mut conn = self.store().acquire().await?;
                sqlx::query_scalar(USER_DEVICES)
                    .bind(&ids)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)
            })
            .await
    }

    pub async fn create_identity(&self, new: &NewIdentity, reset: bool) -> StoreResult<(u32, u32)> {
        check_identity(new)?;
        self.store()
            .timed("dm.identity_write", async {
                let mut tx = self.store().begin().await?;
                if !active(&mut tx, new.user).await? {
                    return Err(refused(Refusal::NotAllowed));
                }
                let current: Option<(i32, i32)> = sqlx::query_as(IDENTITY_LOCK)
                    .bind(new.user.0)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let aik = i32::try_from(new.aik_version).map_err(|_| InvalidValue("version"))?;
                match (current, reset) {
                    (None, false) if aik == 1 => {}
                    (Some((old_aik, _)), true) if aik == old_aik + 1 => {}
                    (Some(_), false) => return Err(refused(Refusal::IdentityExists)),
                    (None, true) => return Err(refused(Refusal::NoIdentity)),
                    _ => return Err(refused(Refusal::VersionConflict)),
                }
                let dek = account_key(self.store().keys(), &mut tx, new.user).await?;
                let identity = seal_identity(&dek, new.user, new.aik_version, &new.identity)?;
                let roster_version = if reset {
                    let until = OffsetDateTime::now_utc() + Duration::days(PREVIOUS_IDENTITY_DAYS);
                    let roster: i32 = sqlx::query_scalar(RESET_IDENTITY)
                        .bind(new.user.0)
                        .bind(aik)
                        .bind(&identity)
                        .bind(until)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(db::db)?;
                    let removed: Vec<Uuid> = sqlx::query_scalar(DELETE_ALL_DEVICES)
                        .bind(new.user.0)
                        .fetch_all(&mut *tx)
                        .await
                        .map_err(db::db)?;
                    metrics::counter!("doxland_store_dm_devices_total", "outcome" => "reset")
                        .increment(u64::try_from(removed.len()).unwrap_or(0));
                    mark_crews(&mut tx, new.user).await?;
                    crate::groups::devices_changed(self.store(), &mut tx, new.user, &removed)
                        .await?;
                    version(roster)?
                } else {
                    sqlx::query(INSERT_IDENTITY)
                        .bind(new.user.0)
                        .bind(&identity)
                        .execute(&mut *tx)
                        .await
                        .map_err(db::db)?;
                    0
                };
                tx.commit().await.map_err(db::db)?;
                metrics::counter!(
                    "doxland_store_dm_identities_total",
                    "outcome" => if reset { "reset" } else { "created" }
                )
                .increment(1);
                Ok((new.aik_version, roster_version))
            })
            .await
    }

    pub async fn remove_identity(&self, user: UserId) -> StoreResult<bool> {
        self.store()
            .timed("dm.identity_remove", async {
                let mut tx = self.store().begin().await?;
                let removed = sqlx::query(DELETE_IDENTITY)
                    .bind(user.0)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                let devices: Vec<Uuid> = sqlx::query_scalar(DELETE_ALL_DEVICES)
                    .bind(user.0)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if removed > 0 {
                    mark_crews(&mut tx, user).await?;
                    crate::groups::devices_changed(self.store(), &mut tx, user, &devices).await?;
                }
                tx.commit().await.map_err(db::db)?;
                Ok(removed > 0)
            })
            .await
    }

    pub async fn add_device(
        &self,
        user: UserId,
        expected_roster: u32,
        roster_version: u32,
        roster: &[u8],
        device: &NewDevice,
    ) -> StoreResult<u32> {
        check_device(device)?;
        if !(ROSTER_MIN_LEN..=ROSTER_MAX_LEN).contains(&roster.len())
            || roster_version != expected_roster.saturating_add(1)
        {
            return Err(InvalidValue("roster").into());
        }
        self.store()
            .timed("dm.device_add", async {
                let mut tx = self.store().begin().await?;
                if !active(&mut tx, user).await? {
                    return Err(refused(Refusal::NotAllowed));
                }
                let current: Option<(i32, i32)> = sqlx::query_as(IDENTITY_LOCK)
                    .bind(user.0)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let Some((_, current_roster)) = current else {
                    return Err(refused(Refusal::NoIdentity));
                };
                if version(current_roster)? != expected_roster {
                    return Err(refused(Refusal::VersionConflict));
                }
                if devices_on(&mut tx, user).await?.len() >= DEVICES_MAX {
                    return Err(refused(Refusal::DevicesFull));
                }
                let dek = account_key(self.store().keys(), &mut tx, user).await?;
                let sealed = seal_roster(&dek, user, roster_version, roster)?;
                let updated = sqlx::query(PUT_ROSTER)
                    .bind(user.0)
                    .bind(i32::try_from(roster_version).map_err(|_| InvalidValue("version"))?)
                    .bind(&sealed)
                    .bind(current_roster)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                if updated != 1 {
                    return Err(refused(Refusal::VersionConflict));
                }
                insert_device(&mut tx, user, device).await?;
                tx.commit().await.map_err(db::db)?;
                metrics::counter!("doxland_store_dm_devices_total", "outcome" => "added")
                    .increment(1);
                Ok(roster_version)
            })
            .await
    }

    pub async fn put_roster(
        &self,
        user: UserId,
        expected_roster: u32,
        roster_version: u32,
        roster: &[u8],
        keep: &[Uuid],
    ) -> StoreResult<Vec<Uuid>> {
        if !(ROSTER_MIN_LEN..=ROSTER_MAX_LEN).contains(&roster.len())
            || roster_version != expected_roster.saturating_add(1)
            || keep.is_empty()
            || keep.len() > DEVICES_MAX
        {
            return Err(InvalidValue("roster").into());
        }
        self.store()
            .timed("dm.roster_put", async {
                let mut tx = self.store().begin().await?;
                let current: Option<(i32, i32)> = sqlx::query_as(IDENTITY_LOCK)
                    .bind(user.0)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let Some((_, current_roster)) = current else {
                    return Err(refused(Refusal::NoIdentity));
                };
                if version(current_roster)? != expected_roster {
                    return Err(refused(Refusal::VersionConflict));
                }
                let listed: Vec<Uuid> = devices_on(&mut tx, user)
                    .await?
                    .into_iter()
                    .map(|row| row.device_id)
                    .collect();
                if !keep.iter().all(|device| listed.contains(device)) {
                    return Err(refused(Refusal::DevicesChanged));
                }
                let dek = account_key(self.store().keys(), &mut tx, user).await?;
                let sealed = seal_roster(&dek, user, roster_version, roster)?;
                sqlx::query(PUT_ROSTER)
                    .bind(user.0)
                    .bind(i32::try_from(roster_version).map_err(|_| InvalidValue("version"))?)
                    .bind(&sealed)
                    .bind(current_roster)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let removed: Vec<Uuid> = sqlx::query_scalar(DELETE_DEVICES)
                    .bind(user.0)
                    .bind(keep)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if !removed.is_empty() {
                    crate::groups::devices_changed(self.store(), &mut tx, user, &removed).await?;
                }
                tx.commit().await.map_err(db::db)?;
                metrics::counter!("doxland_store_dm_devices_total", "outcome" => "removed")
                    .increment(u64::try_from(removed.len()).unwrap_or(0));
                Ok(removed)
            })
            .await
    }

    pub async fn remove_device(&self, user: UserId, device: Uuid) -> StoreResult<bool> {
        self.store()
            .timed("dm.device_remove", async {
                let mut tx = self.store().begin().await?;
                let removed = sqlx::query(DELETE_DEVICE)
                    .bind(device)
                    .bind(user.0)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                if removed > 0 {
                    crate::groups::devices_changed(self.store(), &mut tx, user, &[device]).await?;
                }
                tx.commit().await.map_err(db::db)?;
                metrics::counter!("doxland_store_dm_devices_total", "outcome" => "removed")
                    .increment(removed);
                Ok(removed > 0)
            })
            .await
    }

    pub async fn upload_prekeys(
        &self,
        user: UserId,
        device: Uuid,
        keys: &[Vec<u8>],
    ) -> StoreResult<Prekey> {
        if keys.is_empty()
            || keys.len() > PREKEY_UPLOAD_MAX
            || keys.iter().any(|key| !prekey_shaped(key, 1))
        {
            return Err(InvalidValue("prekeys").into());
        }
        self.store()
            .timed("dm.prekeys_upload", async {
                let tags = self.store().keys().tag_set().await?;
                let mut tx = self.store().begin().await?;
                own_device(&mut tx, user, device).await?;
                let mut served = Vec::with_capacity(keys.len() * 2);
                let mut public: Vec<Vec<u8>> = Vec::with_capacity(keys.len());
                for key in keys {
                    let raw = served_key(key)?;
                    if public.iter().any(|seen| seen.as_slice() == raw) {
                        return Err(InvalidValue("prekeys").into());
                    }
                    served.extend(tags.every(|ids| ids.otk_served(device.as_bytes(), &raw)));
                    public.push(raw.to_vec());
                }
                let was_served: bool = sqlx::query_scalar(WAS_SERVED)
                    .bind(&served)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if was_served {
                    return Err(refused(Refusal::PrekeyServed));
                }
                let held: Vec<Vec<u8>> = sqlx::query_scalar(HELD_KEYS)
                    .bind(device)
                    .bind(&public)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let fresh: Vec<Vec<u8>> = keys
                    .iter()
                    .zip(&public)
                    .filter(|(_, raw)| !held.contains(raw))
                    .map(|(key, _)| key.clone())
                    .collect();
                store_one_time(&mut tx, device, &fresh).await?;
                let counts = counts(&mut tx, device).await?;
                tx.commit().await.map_err(db::db)?;
                metrics::counter!("doxland_store_dm_prekeys_total", "outcome" => "uploaded")
                    .increment(u64::try_from(fresh.len()).unwrap_or(0));
                metrics::counter!("doxland_store_dm_prekeys_total", "outcome" => "repeated")
                    .increment(u64::try_from(keys.len() - fresh.len()).unwrap_or(0));
                Ok(counts)
            })
            .await
    }

    pub async fn rotate_fallback(
        &self,
        user: UserId,
        device: Uuid,
        fallback: &[u8],
    ) -> StoreResult<()> {
        if !prekey_shaped(fallback, 2) {
            return Err(InvalidValue("fallback").into());
        }
        self.store()
            .timed("dm.fallback_rotate", async {
                let mut tx = self.store().begin().await?;
                own_device(&mut tx, user, device).await?;
                sqlx::query(REPLACE_FALLBACK)
                    .bind(device)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                sqlx::query(INSERT_FALLBACK)
                    .bind(device)
                    .bind(0i32)
                    .bind(fallback)
                    .execute(&mut *tx)
                    .await
                    .map_err(prekey_error)?;
                sqlx::query(FALLBACK_DAY)
                    .bind(device)
                    .bind(OffsetDateTime::now_utc().date())
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                tx.commit().await.map_err(db::db)?;
                Ok(())
            })
            .await
    }

    pub async fn prekeys(&self, user: UserId, device: Uuid) -> StoreResult<Prekey> {
        self.store()
            .timed("dm.prekeys", async {
                let mut tx = self.store().begin().await?;
                own_device(&mut tx, user, device).await?;
                let counts = counts(&mut tx, device).await?;
                tx.commit().await.map_err(db::db)?;
                Ok(counts)
            })
            .await
    }

    pub async fn access(&self, requester: UserId, owner: UserId) -> StoreResult<Access> {
        self.store()
            .timed("dm.access", async {
                let tags = self.store().keys().tag_set().await?;
                let social = self.store().social_keys().await?;
                let mut conn = self.store().acquire().await?;
                access(&mut conn, &social, &tags, requester, owner).await
            })
            .await
    }

    pub async fn bundle(
        &self,
        requester: UserId,
        owner: UserId,
        device: Uuid,
    ) -> StoreResult<Bundle> {
        self.store()
            .timed("dm.bundle", async {
                let tags = self.store().keys().tag_set().await?;
                let social = self.store().social_keys().await?;
                let mut tx = self.store().begin().await?;
                if requester != owner {
                    let allowed = access(&mut tx, &social, &tags, requester, owner).await?;
                    if !allowed.keys || allowed.readiness != Readiness::Ready {
                        return Err(refused(Refusal::NotAllowed));
                    }
                }
                let bundle = take_prekey(&mut tx, &tags, owner, device, true)
                    .await?
                    .ok_or_else(|| refused(Refusal::DevicesChanged))?;
                tx.commit().await.map_err(db::db)?;
                Ok(bundle)
            })
            .await
    }

    pub async fn bundles(
        &self,
        targets: &[BundleTarget],
        pair_v: i16,
    ) -> StoreResult<Vec<Option<Bundle>>> {
        let mut seen = std::collections::HashSet::with_capacity(targets.len());
        let shaped = (1..=BUNDLES_MAX).contains(&targets.len())
            && pair_v >= 1
            && targets
                .iter()
                .all(|target| !target.device.is_nil() && seen.insert(target.device));
        if !shaped {
            return Err(InvalidValue("bundles").into());
        }
        self.store()
            .timed("dm.bundles", async {
                let tags = self.store().keys().tag_set().await?;
                let mut tx = self.store().begin().await?;
                let expires = OffsetDateTime::now_utc() + Duration::hours(PAIR_HOURS);
                let mut out = Vec::with_capacity(targets.len());
                for target in targets {
                    let fresh: Option<Vec<u8>> = sqlx::query_scalar(PAIR_SEEN)
                        .bind(target.pair.as_slice())
                        .bind(expires)
                        .bind(pair_v)
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db::db)?;
                    out.push(
                        take_prekey(&mut tx, &tags, target.owner, target.device, fresh.is_some())
                            .await?,
                    );
                }
                tx.commit().await.map_err(db::db)?;
                Ok(out)
            })
            .await
    }

    pub async fn repeat_device(
        &self,
        user: UserId,
        device: Uuid,
        keys: (&[u8; 32], &[u8; 32]),
        roster: &[u8],
    ) -> StoreResult<Option<u32>> {
        self.store()
            .timed("dm.device_repeat", async {
                let mut conn = self.store().acquire().await?;
                let found: Option<(Uuid, Vec<u8>, Vec<u8>)> = sqlx::query_as(DEVICE_ANY)
                    .bind(device)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let Some((owner, ik, sk)) = found else {
                    return Ok(None);
                };
                let same_keys =
                    owner == user.0 && ik.as_slice() == keys.0 && sk.as_slice() == keys.1;
                if !same_keys {
                    return Err(refused(Refusal::DeviceConflict));
                }
                let row: Option<IdentityColumns> = sqlx::query_as(IDENTITY)
                    .bind(user.0)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let Some((_, roster_v, _, Some(sealed), ..)) = row else {
                    return Err(refused(Refusal::DeviceConflict));
                };
                let dek = account_key(self.store().keys(), &mut conn, user).await?;
                let roster_version = version(roster_v)?;
                let stored = open_roster(&dek, user, roster_version, &sealed)?;
                if stored.as_slice() != roster {
                    return Err(refused(Refusal::DeviceConflict));
                }
                metrics::counter!("doxland_store_dm_devices_total", "outcome" => "repeated")
                    .increment(1);
                Ok(Some(roster_version))
            })
            .await
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BundleTarget {
    pub owner: UserId,
    pub device: Uuid,
    pub pair: [u8; 32],
}

pub const BUNDLES_MAX: usize = 100;
pub const PAIR_HOURS: i64 = 24;
const PAIR_SEEN: &str = "INSERT INTO dm_bundle_pairs AS p (pair_tag, expires_at, tag_v) VALUES ($1, $2, $3) \
     ON CONFLICT (pair_tag) DO UPDATE SET expires_at = EXCLUDED.expires_at, tag_v = EXCLUDED.tag_v \
     WHERE p.expires_at <= now() RETURNING p.pair_tag";
pub const SERVED_KEEP_DAYS: i64 = 30;

pub(crate) fn served_key(dxok: &[u8]) -> StoreResult<[u8; 32]> {
    dxok.get(6..38)
        .and_then(|key| <[u8; 32]>::try_from(key).ok())
        .filter(|_| dxok.len() == PREKEY_LEN)
        .ok_or_else(|| db::corrupt_row("prekey"))
}

async fn take_prekey(
    conn: &mut PgConnection,
    tags: &TagSet,
    owner: UserId,
    device: Uuid,
    one_time: bool,
) -> StoreResult<Option<Bundle>> {
    let row: Option<DeviceRow> = sqlx::query_as(DEVICE)
        .bind(device)
        .bind(owner.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let taken: Option<Vec<u8>> = if one_time {
        sqlx::query_scalar(TAKE_ONE_TIME)
            .bind(device)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db::db)?
    } else {
        None
    };
    let (prekey, one_time) = if let Some(key) = taken {
        let tag = tags
            .current()
            .otk_served(device.as_bytes(), &served_key(&key)?);
        sqlx::query(SERVED)
            .bind(tag.as_slice())
            .bind(OffsetDateTime::now_utc() + Duration::days(SERVED_KEEP_DAYS))
            .bind(tags.current_v())
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        (key, true)
    } else {
        let fallback: Option<Vec<u8>> = sqlx::query_scalar(FALLBACK)
            .bind(device)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db::db)?;
        let Some(fallback) = fallback else {
            return Ok(None);
        };
        (fallback, false)
    };
    metrics::counter!(
        "doxland_store_dm_bundles_total",
        "kind" => if one_time { "one_time" } else { "fallback" }
    )
    .increment(1);
    Ok(Some(Bundle {
        device: row,
        prekey,
        one_time,
    }))
}

pub(crate) async fn own_device(
    conn: &mut PgConnection,
    user: UserId,
    device: Uuid,
) -> StoreResult<DeviceRow> {
    let row: Option<DeviceRow> = sqlx::query_as(DEVICE)
        .bind(device)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    row.ok_or_else(|| refused(Refusal::DeviceRemoved))
}

async fn counts(conn: &mut PgConnection, device: Uuid) -> StoreResult<Prekey> {
    let (one_time, fallback, _): (i64, i64, i32) = sqlx::query_as(PREKEY_COUNTS)
        .bind(device)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(Prekey {
        one_time,
        fallback: fallback > 0,
    })
}

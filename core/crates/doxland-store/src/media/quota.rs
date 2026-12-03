use sqlx::PgConnection;
use time::{Date, OffsetDateTime, Time};

use super::{Error, MEDIA_LOCK, NEW_ACCOUNT_DAYS, Refusal, refused};
use crate::Store;
use crate::audit::{self, Entry};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::types::{ModActor, Tier, UserId};

const MIB: i64 = 1_048_576;
const TOTAL_DAY: Date = time::macros::date!(1970 - 01 - 01);
const KEEP_DAYS: i64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhotoLimits {
    pub tier: Tier,
    pub new_account: bool,
    pub per_paste: usize,
    pub per_message: usize,
    pub photos_day: i32,
    pub slots_day: i32,
    pub bytes_day: i64,
    pub bytes_total: i64,
}

impl PhotoLimits {
    pub const fn for_tier(tier: Tier, new_account: bool) -> PhotoLimits {
        let (per_paste, photos, bytes_day, bytes_total) = match tier {
            Tier::Guest => (0, 0, 0, 0),
            Tier::User => (8, 40, 400 * MIB, 2_048 * MIB),
            Tier::Rich => (16, 120, 1_024 * MIB, 10_240 * MIB),
            Tier::Elite => (24, 240, 2_048 * MIB, 25_600 * MIB),
        };
        let photos_day = if new_account && photos > 10 {
            10
        } else {
            photos
        };
        PhotoLimits {
            tier,
            new_account,
            per_paste,
            per_message: if per_paste == 0 { 0 } else { 4 },
            photos_day,
            slots_day: photos_day * 2,
            bytes_day,
            bytes_total,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhotoUse {
    pub photos_today: i32,
    pub slots_today: i32,
    pub bytes_today: i64,
    pub bytes_total: i64,
    pub photos_left: i32,
    pub slots_left: i32,
    pub resets: OffsetDateTime,
}

pub(crate) fn tomorrow(now: OffsetDateTime) -> OffsetDateTime {
    let next = now.date().next_day().unwrap_or(now.date());
    next.with_time(Time::MIDNIGHT).assume_utc()
}

fn today(now: OffsetDateTime) -> Date {
    now.to_offset(time::UtcOffset::UTC).date()
}

pub(crate) async fn limits(store: &Store, user: UserId, tier: Tier) -> StoreResult<PhotoLimits> {
    let mut conn = store.acquire().await?;
    let joined: Option<OffsetDateTime> = sqlx::query_scalar(
        "SELECT joined_at FROM user_directory WHERE user_id = $1 AND state = 'active'",
    )
    .bind(user.0)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db::db)?;
    let new_account = joined
        .is_none_or(|at| OffsetDateTime::now_utc() - at < time::Duration::days(NEW_ACCOUNT_DAYS));
    Ok(PhotoLimits::for_tier(tier, new_account))
}

async fn counts(conn: &mut PgConnection, user: UserId, day: Date) -> StoreResult<(i32, i32, i64)> {
    let row: Option<(i32, i32, i64)> = sqlx::query_as(
        "SELECT photos, slots, bytes FROM photo_quota WHERE user_id = $1 AND day = $2",
    )
    .bind(user.0)
    .bind(day)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db::db)?;
    Ok(row.unwrap_or((0, 0, 0)))
}

pub(crate) async fn usage(
    store: &Store,
    user: UserId,
    limits: &PhotoLimits,
) -> StoreResult<PhotoUse> {
    let now = OffsetDateTime::now_utc();
    let mut conn = store.acquire().await?;
    let (photos, slots, bytes) = counts(&mut conn, user, today(now)).await?;
    let (_, _, total) = counts(&mut conn, user, TOTAL_DAY).await?;
    Ok(PhotoUse {
        photos_today: photos,
        slots_today: slots,
        bytes_today: bytes,
        bytes_total: total,
        photos_left: (limits.photos_day - photos).max(0),
        slots_left: (limits.slots_day - slots).max(0),
        resets: tomorrow(now),
    })
}

pub(crate) async fn suspended(store: &Store, user: UserId) -> StoreResult<bool> {
    let mut conn = store.acquire().await?;
    is_suspended(&mut conn, user).await
}

pub(crate) async fn is_suspended(conn: &mut PgConnection, user: UserId) -> StoreResult<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM media_suspensions WHERE user_id = $1 AND lifted_at IS NULL)",
    )
    .bind(user.0)
    .fetch_one(&mut *conn)
    .await
    .map_err(db::db)
}

pub(crate) async fn suspend(conn: &mut PgConnection, user: UserId) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO media_suspensions (user_id) VALUES ($1) \
         ON CONFLICT (user_id) DO UPDATE SET since = now(), lifted_at = NULL, lifted_by = NULL",
    )
    .bind(user.0)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn lift(store: &Store, user: UserId, actor: &ModActor) -> StoreResult<bool> {
    crate::validate::admin(actor)?;
    let mut tx = store.begin().await?;
    let lifted = sqlx::query(
        "UPDATE media_suspensions SET lifted_at = now(), lifted_by = $2 WHERE user_id = $1 AND lifted_at IS NULL",
    )
    .bind(user.0)
    .bind(actor.id.0)
    .execute(&mut *tx)
    .await
    .map_err(db::db)?
    .rows_affected()
        == 1;
    if lifted {
        let target = user.0.hyphenated().to_string();
        audit::append(
            &store.keys,
            &mut tx,
            actor,
            Entry {
                action: "photo.unsuspend",
                target_type: "user",
                target_id: &target,
                reason: "",
                details: serde_json::json!({}),
            },
        )
        .await?;
    }
    tx.commit().await.map_err(db::db)?;
    Ok(lifted)
}

pub(crate) async fn lock_user(conn: &mut PgConnection, user: UserId) -> StoreResult<()> {
    db::xact_lock_for(conn, MEDIA_LOCK, user.0).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Charge {
    pub photos: i32,
    pub slots: i32,
    pub bytes: i64,
}

pub(crate) async fn charge(
    conn: &mut PgConnection,
    user: UserId,
    limits: &PhotoLimits,
    charge: Charge,
    now: OffsetDateTime,
) -> StoreResult<()> {
    if is_suspended(conn, user).await? {
        return Err(refused(Refusal::Suspended));
    }
    let day = today(now);
    let (photos, slots, bytes) = counts(conn, user, day).await?;
    let (_, _, total) = counts(conn, user, TOTAL_DAY).await?;
    if photos + charge.photos > limits.photos_day || slots + charge.slots > limits.slots_day {
        return Err(StoreError::from(Error::Limit {
            resets: tomorrow(now),
        }));
    }
    if bytes + charge.bytes > limits.bytes_day {
        return Err(StoreError::from(Error::Limit {
            resets: tomorrow(now),
        }));
    }
    if total + charge.bytes > limits.bytes_total {
        return Err(StoreError::from(Error::Full {
            used: total,
            max: limits.bytes_total,
        }));
    }
    sqlx::query(
        "INSERT INTO photo_quota (user_id, day, photos, slots, bytes) VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT (user_id, day) DO UPDATE SET photos = photo_quota.photos + EXCLUDED.photos, \
         slots = photo_quota.slots + EXCLUDED.slots, bytes = photo_quota.bytes + EXCLUDED.bytes",
    )
    .bind(user.0)
    .bind(day)
    .bind(charge.photos)
    .bind(charge.slots)
    .bind(charge.bytes)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn add_total(
    conn: &mut PgConnection,
    user: UserId,
    bytes: i64,
) -> StoreResult<()> {
    if bytes == 0 {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO photo_quota (user_id, day, bytes) VALUES ($1, $2, GREATEST($3, 0)) \
         ON CONFLICT (user_id, day) DO UPDATE SET bytes = GREATEST(photo_quota.bytes + $3, 0)",
    )
    .bind(user.0)
    .bind(TOTAL_DAY)
    .bind(bytes)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn prune(store: &Store, today: Date) -> StoreResult<u64> {
    let cutoff = today - time::Duration::days(KEEP_DAYS);
    let mut conn = store.acquire().await?;
    let done = sqlx::query("DELETE FROM photo_quota WHERE day < $1 AND day <> $2")
        .bind(cutoff)
        .bind(TOTAL_DAY)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(done.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_follow_the_tiers_and_new_accounts() {
        let user = PhotoLimits::for_tier(Tier::User, false);
        assert_eq!(
            (user.per_paste, user.photos_day, user.slots_day),
            (8, 40, 80)
        );
        assert_eq!(user.bytes_day, 400 * MIB);
        assert_eq!(user.bytes_total, 2 * 1024 * MIB);
        let rich = PhotoLimits::for_tier(Tier::Rich, false);
        assert_eq!(
            (rich.per_paste, rich.photos_day, rich.slots_day),
            (16, 120, 240)
        );
        let elite = PhotoLimits::for_tier(Tier::Elite, false);
        assert_eq!(
            (elite.per_paste, elite.photos_day, elite.slots_day),
            (24, 240, 480)
        );
        assert_eq!(elite.bytes_total, 25 * 1024 * MIB);
        for tier in [Tier::User, Tier::Rich, Tier::Elite] {
            let fresh = PhotoLimits::for_tier(tier, true);
            assert_eq!((fresh.photos_day, fresh.slots_day), (10, 20));
            assert_eq!(fresh.per_message, 4);
        }
        let guest = PhotoLimits::for_tier(Tier::Guest, false);
        assert_eq!(
            (guest.per_paste, guest.photos_day, guest.per_message),
            (0, 0, 0)
        );
    }

    #[test]
    fn the_day_resets_at_utc_midnight() {
        let now = time::macros::datetime!(2026-11-08 23:59:59 UTC);
        assert_eq!(
            tomorrow(now),
            time::macros::datetime!(2026-11-09 00:00:00 UTC)
        );
        assert_eq!(TOTAL_DAY, time::macros::date!(1970 - 01 - 01));
    }
}

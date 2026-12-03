use uuid::Uuid;

use super::threads::{PAIR_LOCK, Readiness, access};
use super::{Dm, Refusal, WAIT_DAYS, WAIT_NOTICES_PER_DAY, pair, refused};
use crate::db;
use crate::error::StoreResult;
use crate::social::NotificationType;
use crate::social::notifications::notify_sealed;
use crate::types::UserId;

const RECENT: &str = "SELECT EXISTS (SELECT 1 FROM dm_waits WHERE pair_tag = ANY($1) \
     AND notified_at > now() - make_interval(days => $2))";
const DAILY: &str = "INSERT INTO dm_wait_daily AS d (user_id, day, notices) VALUES ($1, CURRENT_DATE, 1) \
     ON CONFLICT (user_id, day) DO UPDATE SET notices = d.notices + 1 WHERE d.notices < $2 \
     RETURNING notices";
const PUT: &str = "INSERT INTO dm_waits AS w (pair_tag, notified_at, tag_v) VALUES ($1, now(), $2) \
     ON CONFLICT (pair_tag) DO UPDATE SET notified_at = EXCLUDED.notified_at, tag_v = EXCLUDED.tag_v";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitNotice {
    Sent,
    Recent,
    DailyLimit,
}

impl WaitNotice {
    pub const fn as_str(self) -> &'static str {
        match self {
            WaitNotice::Sent => "sent",
            WaitNotice::Recent => "recent",
            WaitNotice::DailyLimit => "daily_limit",
        }
    }
}

impl Dm<'_> {
    pub async fn notify_waiting(
        &self,
        sender: UserId,
        recipient: UserId,
    ) -> StoreResult<WaitNotice> {
        if sender == recipient {
            return Err(refused(Refusal::NotAllowed));
        }
        let result = self
            .store()
            .timed("dm.notify_waiting", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let social = store.social_keys().await?;
                let mut tx = store.begin().await?;
                let (lo, hi) = pair(sender, recipient);
                db::xact_lock_for(
                    &mut tx,
                    PAIR_LOCK,
                    Uuid::from_u128(lo.as_u128() ^ hi.as_u128()),
                )
                .await?;
                let allowed = access(&mut tx, &social, &tags, sender, recipient).await?;
                if !allowed.keys || allowed.readiness != Readiness::Waiting {
                    return Err(refused(Refusal::NotAllowed));
                }
                let wanted =
                    tags.every(|ids| ids.dm_wait(sender.0.as_bytes(), recipient.0.as_bytes()));
                let recent: bool = sqlx::query_scalar(RECENT)
                    .bind(&wanted)
                    .bind(i32::try_from(WAIT_DAYS).unwrap_or(7))
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if recent {
                    tx.commit().await.map_err(db::db)?;
                    return Ok(WaitNotice::Recent);
                }
                let counted: Option<i16> = sqlx::query_scalar(DAILY)
                    .bind(recipient.0)
                    .bind(WAIT_NOTICES_PER_DAY)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if counted.is_none() {
                    tx.commit().await.map_err(db::db)?;
                    return Ok(WaitNotice::DailyLimit);
                }
                let tag = tags
                    .current()
                    .dm_wait(sender.0.as_bytes(), recipient.0.as_bytes());
                sqlx::query(PUT)
                    .bind(tag.as_slice())
                    .bind(tags.current_v())
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                notify_sealed(
                    store,
                    &mut tx,
                    recipient,
                    NotificationType::MessageWaiting,
                    sender,
                    None,
                )
                .await?;
                tx.commit().await.map_err(db::db)?;
                Ok(WaitNotice::Sent)
            })
            .await;
        if let Ok(outcome) = &result {
            metrics::counter!("doxland_store_dm_wait_notices_total", "outcome" => outcome.as_str())
                .increment(1);
        }
        result
    }
}

use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::Store;
use crate::audit::{self, Entry};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::social::notifications::{Notice, notify};
use crate::social::{BADGE_LOCK, Badge, NotificationType};
use crate::types::{ModActor, UserId};
use crate::validate;

pub const PROFILE_BADGES: usize = 8;
pub const AWARD_BATCH: i64 = 200;

pub(crate) const AWARD: &str = "INSERT INTO user_badges AS b (user_id, badge) \
     SELECT d.user_id, $2 FROM user_directory d WHERE d.user_id = $1 \
     ON CONFLICT (user_id, badge) DO UPDATE SET times = LEAST(b.times + 1, 10000), earned_at = now() \
     WHERE b.revoked_at IS NULL AND $3 RETURNING b.times";
pub(crate) const REVOKE: &str = "UPDATE user_badges SET revoked_at = now() WHERE user_id = $1 \
     AND badge = $2 AND revoked_at IS NULL";
pub(crate) const LIST: &str = "SELECT badge, times, earned_at FROM user_badges WHERE user_id = $1 \
     AND revoked_at IS NULL";
pub(crate) const CURSOR: &str = "SELECT at FROM social_cursors WHERE name = 'badges' FOR UPDATE";
pub(crate) const ADVANCE: &str = "UPDATE social_cursors SET at = $1 WHERE name = 'badges'";
pub(crate) const CHANGED: &str = "SELECT user_id, computed_at FROM user_stats WHERE computed_at > $1 \
     AND NOT dirty ORDER BY computed_at, user_id LIMIT $2";
pub(crate) const FACTS: &str = "SELECT \
     (SELECT count(*) FROM discovery d WHERE d.owner_id = $1), \
     EXISTS (SELECT 1 FROM discovery d JOIN paste_milestones m ON m.paste_id = d.paste_id \
             WHERE d.owner_id = $1 AND m.threshold >= 100), \
     EXISTS (SELECT 1 FROM discovery d JOIN paste_milestones m ON m.paste_id = d.paste_id \
             WHERE d.owner_id = $1 AND m.threshold >= 1000), \
     EXISTS (SELECT 1 FROM discovery d WHERE d.owner_id = $1 AND (SELECT count(DISTINCT r.reactor_tag) \
             FROM paste_reactions r WHERE r.paste_id = d.paste_id AND r.weight > 0) >= 25), \
     (SELECT count(*) FROM discovery d WHERE d.owner_id = $1 AND d.kind = 'art' \
      AND (SELECT count(DISTINCT r.reactor_tag) FROM paste_reactions r \
           WHERE r.paste_id = d.paste_id AND r.weight > 0) >= 3) >= 3, \
     EXISTS (SELECT 1 FROM pastes p WHERE p.owner_id = $1 AND p.status = 'active' \
             AND p.purpose IS NULL AND p.comment_count >= 10 AND (SELECT count(DISTINCT c.author_id) \
             FROM comments c WHERE c.paste_id = p.id AND c.status = 'visible' \
             AND c.author_id <> $1) >= 10), \
     (SELECT count(DISTINCT r.author_tag) FROM comment_reactions r JOIN comments c ON c.id = r.comment_id \
      WHERE c.author_id = $1 AND r.reaction IN ('plus', 'thanks') AND r.weight > 0) >= 20";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadgeAward {
    pub badge: Badge,
    pub times: i32,
    pub earned_at: OffsetDateTime,
}

pub(crate) async fn award(
    conn: &mut PgConnection,
    user: UserId,
    badge: Badge,
) -> StoreResult<bool> {
    db::xact_lock_for(conn, BADGE_LOCK, user.0).await?;
    let repeat = badge == Badge::ContestWinner;
    let times: Option<i32> = sqlx::query_scalar(AWARD)
        .bind(user.0)
        .bind(badge.as_str())
        .bind(repeat)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    if times.is_some() {
        let mut notice = Notice::new(user, NotificationType::Badge);
        notice.badge = Some(badge);
        notify(conn, notice).await?;
    }
    Ok(times.is_some())
}

pub(crate) async fn revoke_on(
    conn: &mut PgConnection,
    user: UserId,
    badge: Badge,
) -> StoreResult<u64> {
    db::xact_lock_for(conn, BADGE_LOCK, user.0).await?;
    Ok(sqlx::query(REVOKE)
        .bind(user.0)
        .bind(badge.as_str())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?
        .rows_affected())
}

pub(crate) fn earned(facts: (i64, bool, bool, bool, bool, bool, bool)) -> Vec<Badge> {
    let (pastes, views_100, views_1000, well_liked, artist, conversation, helpful) = facts;
    [
        (pastes >= 1, Badge::FirstPaste),
        (pastes >= 10, Badge::TenPastes),
        (views_100, Badge::Views100),
        (views_1000, Badge::Views1000),
        (well_liked, Badge::WellLiked),
        (artist, Badge::AsciiArtist),
        (conversation, Badge::Conversation),
        (helpful, Badge::Helpful),
    ]
    .into_iter()
    .filter_map(|(ok, badge)| ok.then_some(badge))
    .collect()
}

pub(crate) fn profile_order(mut badges: Vec<BadgeAward>) -> Vec<BadgeAward> {
    let rank = |badge: Badge| match badge {
        Badge::ContestWinner => 0,
        Badge::ContestPodium => 1,
        Badge::WeeklyBest => 2,
        _ => 3,
    };
    badges.sort_by_key(|b| (rank(b.badge), std::cmp::Reverse(b.earned_at), b.badge));
    badges
}

impl Store {
    pub async fn award_badges(&self, limit: i64) -> StoreResult<u64> {
        self.timed("award_badges", async {
            let mut tx = self.begin().await?;
            let at: OffsetDateTime = sqlx::query_scalar(CURSOR)
                .fetch_one(&mut *tx)
                .await
                .map_err(db::db)?;
            let changed: Vec<(Uuid, OffsetDateTime)> = sqlx::query_as(CHANGED)
                .bind(at)
                .bind(limit.clamp(1, AWARD_BATCH))
                .fetch_all(&mut *tx)
                .await
                .map_err(db::db)?;
            let mut awarded = 0;
            for (user, _) in &changed {
                let facts: (i64, bool, bool, bool, bool, bool, bool) = sqlx::query_as(FACTS)
                    .bind(user)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                for badge in earned(facts) {
                    if award(&mut tx, UserId(*user), badge).await? {
                        awarded += 1;
                    }
                }
            }
            if let Some((_, last)) = changed.last() {
                sqlx::query(ADVANCE)
                    .bind(last)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
            }
            tx.commit().await.map_err(db::db)?;
            Ok(awarded)
        })
        .await
    }

    pub async fn user_badges(&self, user: UserId, profile: bool) -> StoreResult<Vec<BadgeAward>> {
        self.timed("user_badges", async {
            let mut conn = self.acquire().await?;
            let rows: Vec<(String, i32, OffsetDateTime)> = sqlx::query_as(LIST)
                .bind(user.0)
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            let mut out = Vec::with_capacity(rows.len());
            for (badge, times, earned_at) in rows {
                out.push(BadgeAward {
                    badge: Badge::parse(&badge).map_err(|_| db::corrupt_row("badge"))?,
                    times,
                    earned_at,
                });
            }
            let mut ordered = profile_order(out);
            if profile {
                ordered.truncate(PROFILE_BADGES);
            }
            Ok(ordered)
        })
        .await
    }

    pub async fn revoke_badge(
        &self,
        user: UserId,
        badge: Badge,
        actor: &ModActor,
        reason: &str,
    ) -> StoreResult<()> {
        self.timed("revoke_badge", async {
            validate::admin(actor)?;
            let reason = validate::reason(reason)?;
            let mut tx = self.begin().await?;
            if revoke_on(&mut tx, user, badge).await? == 0 {
                return Err(StoreError::NotFound);
            }
            let target = format!("{}/{}", user.0.hyphenated(), badge.as_str());
            audit::append(
                &self.keys,
                &mut tx,
                actor,
                Entry {
                    action: "badge.revoke",
                    target_type: "badge",
                    target_id: &target,
                    reason,
                    details: json!({"contest": badge.contest()}),
                },
            )
            .await?;
            tx.commit().await.map_err(db::db)?;
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_map_facts_to_badges() {
        assert!(earned((0, false, false, false, false, false, false)).is_empty());
        assert_eq!(
            earned((1, false, false, false, false, false, false)),
            [Badge::FirstPaste]
        );
        assert_eq!(
            earned((10, true, true, true, true, true, true)),
            [
                Badge::FirstPaste,
                Badge::TenPastes,
                Badge::Views100,
                Badge::Views1000,
                Badge::WellLiked,
                Badge::AsciiArtist,
                Badge::Conversation,
                Badge::Helpful
            ]
        );
    }

    #[test]
    fn profile_order_puts_contest_and_weekly_first() {
        let at = OffsetDateTime::now_utc();
        let award = |badge, days| BadgeAward {
            badge,
            times: 1,
            earned_at: at - time::Duration::days(days),
        };
        let ordered = profile_order(vec![
            award(Badge::FirstPaste, 1),
            award(Badge::WeeklyBest, 9),
            award(Badge::ContestWinner, 20),
            award(Badge::Helpful, 0),
            award(Badge::ContestPodium, 3),
        ]);
        let badges: Vec<Badge> = ordered.iter().map(|b| b.badge).collect();
        assert_eq!(
            badges,
            [
                Badge::ContestWinner,
                Badge::ContestPodium,
                Badge::WeeklyBest,
                Badge::Helpful,
                Badge::FirstPaste
            ]
        );
    }
}

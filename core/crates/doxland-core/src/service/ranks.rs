use std::collections::BTreeMap;

use doxland_store::{Rank, RankApply, RankPush, UserId};
use serde::Serialize;
use time::Duration;

use crate::error::{ApiError, FieldErrors};
use crate::json::Obj;
use crate::principal::{Ctx, Principal};
use crate::ranks::{self, Ranks, TierOut};
use crate::ratelimit::Class;
use crate::service::{limit_actor, now, traced};
use crate::state::AppState;
use crate::timefmt;
use crate::validate::lowercase_uuid;

pub const LOOKUP_MAX: usize = 200;
const PUSH_SKEW: Duration = Duration::minutes(5);
const VERSION_MAX: i64 = 1 << 62;

pub fn parse_push(user: UserId, body: &[u8]) -> Result<RankPush, ApiError> {
    let mut obj = Obj::parse(body)?;
    let rank = obj.string("rank");
    let version = obj.integer("version");
    let changed_at = obj.string("changed_at");
    let mut problems = obj.finish();
    let rank = problems.parse(rank, "rank", "invalid", |s| Rank::parse(s).ok());
    let version = version.and_then(|n| {
        let ok = (1..=VERSION_MAX).contains(&n);
        if !ok {
            problems.add("version", "invalid");
        }
        ok.then_some(n)
    });
    let latest = now() + PUSH_SKEW;
    let changed_at = problems.parse(changed_at, "changed_at", "invalid", |s| {
        timefmt::parse(s).filter(|at| *at <= latest)
    });
    problems.check()?;
    match (rank, version, changed_at) {
        (Some(rank), Some(version), Some(changed_at)) => Ok(RankPush {
            user,
            rank,
            version,
            changed_at,
        }),
        _ => Err(ApiError::validation(FieldErrors::new())),
    }
}

pub async fn push(st: &AppState, user: UserId, body: &[u8]) -> Result<RankApply, ApiError> {
    let push = parse_push(user, body)?;
    let applied = traced(st).apply_rank_push(&push).await?;
    if applied.applied {
        st.ranks.invalidate(user).await;
    } else {
        tracing::info!(
            code = "rank_push_stale",
            version = push.version,
            stored = applied.version,
            "a rank push was not newer than the stored entitlement"
        );
    }
    metrics::counter!(
        "doxland_core_rank_pushes_total",
        "result" => if applied.applied { "applied" } else { "stale" }
    )
    .increment(1);
    Ok(applied)
}

fn parse_users(body: &[u8]) -> Result<Vec<UserId>, ApiError> {
    let mut obj = Obj::parse(body)?;
    let raw = obj.array("user_ids");
    let mut problems = obj.finish();
    let mut users: Vec<UserId> = Vec::new();
    if let Some(items) = raw {
        if items.is_empty() || items.len() > LOOKUP_MAX {
            problems.add("user_ids", "invalid");
        }
        for item in items.iter().take(LOOKUP_MAX) {
            match item.as_str().and_then(lowercase_uuid).map(UserId) {
                Some(user) if !users.contains(&user) => users.push(user),
                Some(_) => problems.add("user_ids", "duplicate"),
                None => problems.add("user_ids", "invalid"),
            }
        }
    }
    problems.check()?;
    Ok(users)
}

#[derive(Debug, Serialize)]
pub struct LookupOut {
    ranks: BTreeMap<String, Option<&'static str>>,
}

pub async fn lookup(st: &AppState, ctx: &Ctx, body: &[u8]) -> Result<LookupOut, ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let users = parse_users(body)?;
    let found = st.ranks.lookup(&traced(st), &users).await?;
    Ok(LookupOut {
        ranks: users
            .iter()
            .map(|user| (user.0.hyphenated().to_string(), found.of(Some(*user))))
            .collect(),
    })
}

pub async fn tiers(st: &AppState, ctx: &Ctx) -> Result<ranks::TiersOut, ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    Ok(ranks::tiers())
}

#[derive(Debug, Serialize)]
pub struct AccountLimitsOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    username: Option<String>,
    rank: Option<&'static str>,
    tier: TierOut,
}

pub async fn account_limits(st: &AppState, ctx: &Ctx) -> Result<AccountLimitsOut, ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let (user, username) = match &ctx.principal {
        Principal::User(user) => (user.id, None),
        Principal::Key(key) => (key.owner.id, Some(key.owner.name.as_str().to_owned())),
        Principal::Anon
        | Principal::Scanner
        | Principal::Pay
        | Principal::Announcer
        | Principal::Directory
        | Principal::Notifier
        | Principal::Cards => {
            return Err(ApiError::forbidden());
        }
    };
    let rank = st.ranks.exact(&traced(st), user).await?;
    Ok(AccountLimitsOut {
        username,
        rank: ranks::shown(rank),
        tier: TierOut::new(ranks::limits(rank.tier())),
    })
}

pub fn single(user: UserId, rank: Rank) -> Ranks {
    Ranks::from_pairs([(user, rank)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushes_are_validated() {
        let user = UserId(uuid::Uuid::nil());
        let ok = br#"{"rank":"elite","version":3,"changed_at":"2026-11-03T09:00:00Z"}"#;
        let push = parse_push(user, ok).unwrap();
        assert_eq!((push.rank, push.version), (Rank::Elite, 3));
        for bad in [
            r#"{"rank":"gold","version":3,"changed_at":"2026-11-03T09:00:00Z"}"#,
            r#"{"rank":"rich","version":0,"changed_at":"2026-11-03T09:00:00Z"}"#,
            r#"{"rank":"rich","version":4611686018427387905,"changed_at":"2026-11-03T09:00:00Z"}"#,
            r#"{"rank":"rich","version":"3","changed_at":"2026-11-03T09:00:00Z"}"#,
            r#"{"rank":"rich","version":3,"changed_at":"yesterday"}"#,
            r#"{"rank":"rich","version":3,"changed_at":"2999-01-01T00:00:00Z"}"#,
            r#"{"rank":"rich","version":3}"#,
            r#"{"rank":"rich","version":3,"changed_at":"2026-11-03T09:00:00Z","extra":1}"#,
            r#"{"rank":null,"version":3,"changed_at":"2026-11-03T09:00:00Z"}"#,
        ] {
            assert_eq!(
                parse_push(user, bad.as_bytes()).unwrap_err().code(),
                "validation_failed",
                "{bad}"
            );
        }
        let max =
            br#"{"rank":"none","version":4611686018427387904,"changed_at":"2026-11-03T09:00:00Z"}"#;
        assert_eq!(parse_push(user, max).unwrap().version, 1 << 62);
    }

    #[test]
    fn lookups_need_one_to_two_hundred_distinct_lowercase_ids() {
        let id = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b";
        assert_eq!(
            parse_users(format!(r#"{{"user_ids":["{id}"]}}"#).as_bytes())
                .unwrap()
                .len(),
            1
        );
        assert!(parse_users(br#"{"user_ids":[]}"#).is_err());
        assert!(parse_users(format!(r#"{{"user_ids":["{id}","{id}"]}}"#).as_bytes()).is_err());
        let upper = id.to_uppercase();
        assert!(parse_users(format!(r#"{{"user_ids":["{upper}"]}}"#).as_bytes()).is_err());
        let many: Vec<String> = (0..201)
            .map(|n| format!("\"{}\"", uuid::Uuid::from_u128(n)))
            .collect();
        let body = format!(r#"{{"user_ids":[{}]}}"#, many.join(","));
        assert!(parse_users(body.as_bytes()).is_err());
        let full: Vec<String> = (0..200)
            .map(|n| format!("\"{}\"", uuid::Uuid::from_u128(n)))
            .collect();
        let body = format!(r#"{{"user_ids":[{}]}}"#, full.join(","));
        assert_eq!(parse_users(body.as_bytes()).unwrap().len(), 200);
    }
}

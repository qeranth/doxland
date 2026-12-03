use doxland_store::{IpHash, PasteId, PasteMeta, TRENDING_MAX, TrendingPage, UNIQUES_ENTRIES_MAX};
use time::Date;

use crate::crypto::{ct_eq, sha256};
use crate::error::ApiError;
use crate::principal::Ctx;
use crate::ratelimit::Class;
use crate::service::{QueryParams, limit_actor, now, traced};
use crate::state::AppState;
use crate::valkey::{Tracked, TrendCaps, TrendKeys};

pub const PER_PASTE_DAY: u32 = 500;
pub const TRACKED_PER_DAY: u32 = 10_000;
pub const SUBJECT_PER_DAY: u32 = 500;
pub const TTL_SECS: u64 = 172_800;
pub const PENDING: &str = "trend:pending";
const CAPS: TrendCaps = TrendCaps {
    per_paste: PER_PASTE_DAY,
    per_day: TRACKED_PER_DAY,
    per_subject: SUBJECT_PER_DAY,
    ttl_secs: TTL_SECS,
};

pub fn day_key(day: Date) -> String {
    format!(
        "{:04}{:02}{:02}",
        day.year(),
        u8::from(day.month()),
        day.day()
    )
}

pub fn parse_day(text: &str) -> Option<Date> {
    if text.len() != 8 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year = text[..4].parse::<i32>().ok()?;
    let month = text[4..6].parse::<u8>().ok()?;
    let day = text[6..].parse::<u8>().ok()?;
    let month = time::Month::try_from(month).ok()?;
    let date = Date::from_calendar_date(year, month, day).ok()?;
    (day_key(date) == text).then_some(date)
}

pub fn viewer_tag(day: &str, ip: &IpHash) -> i64 {
    let mut input = Vec::with_capacity(60);
    input.extend_from_slice(b"doxland-trend-v1|");
    input.extend_from_slice(day.as_bytes());
    input.push(b'|');
    input.extend_from_slice(ip.to_hex().as_bytes());
    let digest = sha256(&input);
    let mut head = [0u8; 8];
    head.copy_from_slice(&digest[..8]);
    i64::from_be_bytes(head)
}

fn record(result: &'static str) {
    metrics::counter!("doxland_core_trending_tracked_total", "result" => result).increment(1);
}

fn countable(ctx: &Ctx, meta: &PasteMeta) -> bool {
    meta.listable() && !meta.ephemeral() && !ctx.is_owner(meta) && !ctx.is_staff()
}

async fn creator(st: &AppState, id: &PasteId) -> Result<Option<IpHash>, ApiError> {
    st.creators
        .try_get_with(id.as_str().to_owned(), async {
            traced(st)
                .get_paste_secrets(id)
                .await
                .map(|secrets| secrets.creator_ip_hash)
                .map_err(ApiError::from)
        })
        .await
        .map_err(|error| (*error).clone())
}

pub async fn track(st: &AppState, ctx: &Ctx, meta: &PasteMeta) {
    if !countable(ctx, meta) {
        record("excluded");
        return;
    }
    let Some(ip) = ctx.ip else {
        record("excluded");
        return;
    };
    match creator(st, &meta.id).await {
        Ok(Some(creator)) if ct_eq(&creator.0, &ip.0) => {
            record("excluded");
            return;
        }
        Ok(_) => {}
        Err(_) => {
            record("dropped");
            return;
        }
    }
    if !st.valkey.is_up() {
        record("dropped");
        return;
    }
    let day = day_key(now().date());
    let keys = TrendKeys {
        set: st.valkey.key(&format!("trend:u:{day}:{}", meta.id)),
        day_counter: st.valkey.key(&format!("trend:n:{day}")),
        pending: st.valkey.key(PENDING),
        field: format!("{day}|{}", meta.id),
        subject: st.valkey.key(&format!(
            "trend:s:{day}:{:016x}",
            viewer_tag(&day, &ip).cast_unsigned()
        )),
    };
    let tag = viewer_tag(&day, &ip);
    match st.valkey.track_unique(&keys, tag, CAPS).await {
        Ok(outcome) => {
            if matches!(
                outcome,
                Tracked::Capped | Tracked::GlobalCapped | Tracked::SubjectCapped
            ) {
                tracing::info!(
                    code = "trending_capped",
                    result = outcome.as_str(),
                    "trending cap reached"
                );
            }
            record(outcome.as_str());
        }
        Err(_) => record("dropped"),
    }
}

pub fn parse_pending(
    entries: Vec<(String, i64)>,
    today: Date,
) -> (Vec<(PasteId, Date, i32)>, usize) {
    let mut out = Vec::with_capacity(entries.len().min(UNIQUES_ENTRIES_MAX));
    let mut dropped = 0;
    for (field, count) in entries {
        let parsed = field.split_once('|').and_then(|(day, id)| {
            let day = parse_day(day)?;
            let recent = (day - today).whole_days().abs() <= 1;
            let count = i32::try_from(count).ok().filter(|n| *n > 0)?;
            recent
                .then(|| PasteId::parse(id).ok().map(|id| (id, day, count)))
                .flatten()
        });
        match parsed {
            Some(entry) if out.len() < UNIQUES_ENTRIES_MAX => out.push(entry),
            _ => dropped += 1,
        }
    }
    out.sort_by(|a, b| (a.1, a.0.as_str()).cmp(&(b.1, b.0.as_str())));
    (out, dropped)
}

pub fn parse_limit(query: &mut QueryParams, default: u32) -> Result<u32, ApiError> {
    match query.take("limit") {
        None => Ok(default),
        Some(value) => {
            let canonical = !value.is_empty()
                && value.len() <= 3
                && value.bytes().all(|b| b.is_ascii_digit())
                && !value.starts_with('0');
            canonical
                .then(|| value.parse::<u32>().ok())
                .flatten()
                .filter(|n| (1..=TRENDING_MAX).contains(n))
                .ok_or_else(ApiError::bad_request)
        }
    }
}

pub async fn list(
    st: &AppState,
    ctx: &Ctx,
    mut query: QueryParams,
) -> Result<TrendingPage, ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let limit = parse_limit(&mut query, 50)?;
    query.finish()?;
    Ok(traced(st).trending(limit).await?)
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    #[test]
    fn tags_change_with_the_day_and_never_equal_the_ip_hash() {
        let ip = IpHash([9; 16]);
        let monday = viewer_tag("20261102", &ip);
        let tuesday = viewer_tag("20261103", &ip);
        assert_ne!(monday, tuesday);
        assert_eq!(monday, viewer_tag("20261102", &ip));
        assert_ne!(monday, viewer_tag("20261102", &IpHash([8; 16])));
        let mut prefix = [0u8; 8];
        prefix.copy_from_slice(&ip.0[..8]);
        assert_ne!(monday, i64::from_be_bytes(prefix));
    }

    #[test]
    fn days_are_strict() {
        assert_eq!(parse_day("20261101"), Some(date!(2026 - 11 - 01)));
        assert_eq!(day_key(date!(2026 - 01 - 09)), "20260109");
        for bad in [
            "2026111",
            "20261301",
            "20260230",
            "2026-11-1",
            "+0261101",
            "202611011",
        ] {
            assert_eq!(parse_day(bad), None, "{bad}");
        }
    }

    #[test]
    fn pending_entries_are_filtered_sorted_and_bounded() {
        let today = date!(2026 - 11 - 01);
        let (entries, dropped) = parse_pending(
            vec![
                ("20261101|Zx8cV7bN6mQ2".to_owned(), 3),
                ("20261031|Ab3dE5gH9jK1".to_owned(), 2),
                ("20261020|Ab3dE5gH9jK1".to_owned(), 2),
                ("20261101|bad".to_owned(), 1),
                ("garbage".to_owned(), 1),
                ("20261101|Ab3dE5gH9jK1".to_owned(), 0),
                ("20261101|Ab3dE5gH9jK1".to_owned(), i64::MAX),
            ],
            today,
        );
        assert_eq!(dropped, 5);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].1, date!(2026 - 10 - 31));
        assert_eq!(entries[1].2, 3);
    }

    #[test]
    fn limits_are_canonical() {
        let mut query = QueryParams::default();
        assert_eq!(parse_limit(&mut query, 50).unwrap(), 50);
        for (value, ok) in [
            ("1", true),
            ("100", true),
            ("101", false),
            ("0", false),
            ("07", false),
        ] {
            let mut query = QueryParams::new([("limit".to_owned(), value.to_owned())].into());
            assert_eq!(parse_limit(&mut query, 50).is_ok(), ok, "{value}");
        }
    }
}

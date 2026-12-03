use doxland_store::social::{
    Contest, ContestSummary, ENTRY_LINES_MAX, EntryOutcome, ModContest, NewEntry, NewVote,
    VoteOutcome, Week, entry_closes_at, final_at, opens_at, voting_closes_at,
};
use doxland_store::{Page, PasteId, PasteMeta};
use serde::Serialize;
use time::OffsetDateTime;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
use uuid::Uuid;

use crate::error::ApiError;
use crate::json::Obj;
use crate::principal::Ctx;
use crate::ratelimit::Class;
use crate::service::discover::{Extras, head_lines};
use crate::service::{
    QueryParams, ensure_not_banned, limit_actor, next_cursor, now, page_request, traced,
};
use crate::state::AppState;
use crate::timefmt::ser;

pub const ENTRY_COLUMNS_MAX: usize = 80;
pub const GALLERY_LINES: usize = 12;
pub const GALLERY_LINE_CHARS: usize = 160;
pub const SEED_LEN: usize = 16;
pub const LIST_DEFAULT: u32 = 20;

pub fn columns(line: &str) -> usize {
    line.graphemes(true)
        .map(|cluster| if cluster.width() >= 2 { 2 } else { 1 })
        .sum()
}

pub fn fits(content: &str) -> bool {
    let lines: Vec<&str> = content.lines().collect();
    lines.len() <= ENTRY_LINES_MAX && lines.iter().all(|line| columns(line) <= ENTRY_COLUMNS_MAX)
}

pub fn week_path(raw: &str) -> Result<Week, ApiError> {
    Week::parse(raw).map_err(|_| ApiError::not_found())
}

fn seed(raw: Option<String>) -> Result<Vec<u8>, ApiError> {
    match raw {
        None => Ok(Vec::new()),
        Some(raw)
            if raw.len() == SEED_LEN
                && raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) =>
        {
            Ok(raw.into_bytes())
        }
        Some(_) => Err(ApiError::bad_request()),
    }
}

#[derive(Debug)]
pub struct Gallery {
    pub contest: Contest,
    pub heads: Vec<Vec<String>>,
    pub extras: Extras,
}

async fn heads(st: &AppState, contest: &Contest) -> Result<Vec<Vec<String>>, ApiError> {
    let store = traced(st);
    let mut out = Vec::with_capacity(contest.entries.len());
    for entry in &contest.entries {
        let lines = match store.read_paste_content(&entry.paste.id).await {
            Ok(read) => head_lines(&read.content, GALLERY_LINES, GALLERY_LINE_CHARS),
            Err(doxland_store::StoreError::NotFound | doxland_store::StoreError::Gone(_)) => {
                Vec::new()
            }
            Err(error) => return Err(error.into()),
        };
        out.push(lines);
    }
    Ok(out)
}

pub async fn gallery(
    st: &AppState,
    ctx: &Ctx,
    week: Option<Week>,
    mut query: QueryParams,
) -> Result<Gallery, ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let seed = seed(query.take("seed"))?;
    query.finish()?;
    let at = now();
    let week = week.unwrap_or_else(|| Week::containing(at));
    let keys = match ctx.user_id() {
        Some(_) => Some(traced(st).social_keys().await?),
        None => None,
    };
    let contest = traced(st)
        .contest(keys.as_ref(), week, ctx.user_id(), &seed, at)
        .await?;
    let heads = heads(st, &contest).await?;
    let extras = Extras::load(st, contest.entries.iter().map(|e| &e.paste)).await?;
    Ok(Gallery {
        contest,
        heads,
        extras,
    })
}

#[derive(Debug, Serialize)]
pub struct EntryOut<'a> {
    paste: crate::model::SocialPasteOut<'a>,
    state: &'static str,
    head: &'a [String],
    votes: Option<i32>,
    place: Option<i16>,
}

#[derive(Debug, Default, Serialize)]
pub struct MineOut<'a> {
    entry: Option<MyEntryOut<'a>>,
    vote: Option<&'a str>,
    can_enter: bool,
    can_vote: bool,
    reason: Option<&'static str>,
}

#[derive(Debug, Serialize)]
pub struct MyEntryOut<'a> {
    paste_id: &'a str,
    state: &'static str,
}

#[derive(Debug, Serialize)]
pub struct ContestOut<'a> {
    week: String,
    theme: &'a str,
    state: &'static str,
    #[serde(serialize_with = "ser")]
    opens_at: OffsetDateTime,
    #[serde(serialize_with = "ser")]
    entry_closes_at: OffsetDateTime,
    #[serde(serialize_with = "ser")]
    voting_closes_at: OffsetDateTime,
    #[serde(serialize_with = "ser")]
    final_at: OffsetDateTime,
    entries: Vec<EntryOut<'a>>,
    mine: MineOut<'a>,
    accepted: i64,
}

impl Gallery {
    pub fn out<'a>(&'a self, ctx: &Ctx) -> ContestOut<'a> {
        contest_out(&self.contest, &self.heads, &self.extras, ctx)
    }
}

fn contest_out<'a>(
    contest: &'a Contest,
    heads: &'a [Vec<String>],
    extras: &'a Extras,
    ctx: &Ctx,
) -> ContestOut<'a> {
    let week = contest.week;
    ContestOut {
        week: week.label(),
        theme: &contest.theme,
        state: contest.state.as_str(),
        opens_at: opens_at(week),
        entry_closes_at: entry_closes_at(week),
        voting_closes_at: voting_closes_at(week),
        final_at: final_at(week),
        entries: contest
            .entries
            .iter()
            .zip(heads)
            .map(|(entry, head)| EntryOut {
                paste: extras.out(&entry.paste, ctx),
                state: entry.state.as_str(),
                head,
                votes: entry.votes,
                place: entry.place,
            })
            .collect(),
        mine: contest
            .mine
            .as_ref()
            .map(|mine| MineOut {
                entry: mine.entry.as_ref().map(|(id, state)| MyEntryOut {
                    paste_id: id.as_str(),
                    state: state.as_str(),
                }),
                vote: mine.vote.as_ref().map(PasteId::as_str),
                can_enter: mine.can_enter,
                can_vote: mine.can_vote,
                reason: mine.reason.map(doxland_store::social::Eligibility::as_str),
            })
            .unwrap_or_default(),
        accepted: contest.accepted,
    }
}

#[derive(Debug, Serialize)]
pub struct SummaryOut {
    week: String,
    theme: String,
    state: &'static str,
    accepted: i64,
}

impl SummaryOut {
    pub fn new(summary: &ContestSummary) -> SummaryOut {
        SummaryOut {
            week: summary.week.label(),
            theme: summary.theme.clone(),
            state: summary.state.as_str(),
            accepted: summary.accepted,
        }
    }
}

pub async fn list(
    st: &AppState,
    ctx: &Ctx,
    mut query: QueryParams,
) -> Result<(Page<ContestSummary>, Option<String>), ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let page = page_request(st, &mut query, "contests", LIST_DEFAULT)?;
    query.finish()?;
    let result = traced(st).contests(now(), &page).await?;
    let next = next_cursor(st, "contests", result.next.as_ref())?;
    Ok((result, next))
}

fn paste_member(body: &[u8], nullable: bool) -> Result<Option<PasteId>, ApiError> {
    let mut obj = Obj::parse(body)?;
    let raw = if nullable {
        obj.nullable_string_member("paste_id", true)
    } else {
        obj.string("paste_id").map(Some)
    };
    let mut problems = obj.finish();
    let parsed = match raw {
        Some(Some(raw)) => {
            let id = PasteId::parse(&raw).ok();
            if id.is_none() {
                problems.add("paste_id", "invalid");
            }
            id
        }
        Some(None) => None,
        None => {
            if !problems.has("paste_id") {
                problems.add("paste_id", "required");
            }
            None
        }
    };
    problems.check()?;
    if !nullable && parsed.is_none() {
        return Err(ApiError::field("paste_id", "required"));
    }
    Ok(parsed)
}

pub async fn enter(
    st: &AppState,
    ctx: &Ctx,
    week: Week,
    body: &[u8],
) -> Result<EntryOutcome, ApiError> {
    let user = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    ensure_not_banned(st, ctx).await?;
    limit_actor(st, ctx, Class::ContestWrite).await?;
    let paste =
        paste_member(body, false)?.ok_or_else(|| ApiError::field("paste_id", "required"))?;
    let store = traced(st);
    let meta: PasteMeta = store.get_paste(&paste).await?;
    let fits = if meta.owner_id == Some(user) && meta.purpose.is_none() && !meta.encrypted {
        match store.read_paste_content(&paste).await {
            Ok(read) => fits(&read.content),
            Err(doxland_store::StoreError::Gone(_)) => false,
            Err(error) => return Err(error.into()),
        }
    } else {
        true
    };
    Ok(store
        .enter_contest(&NewEntry {
            now: now(),
            week,
            user,
            paste_id: &paste,
            fits,
        })
        .await?)
}

pub async fn withdraw(st: &AppState, ctx: &Ctx, week: Week) -> Result<(), ApiError> {
    let user = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    limit_actor(st, ctx, Class::ContestWrite).await?;
    traced(st).withdraw_entry(week, user, now()).await?;
    Ok(())
}

pub async fn vote(
    st: &AppState,
    ctx: &Ctx,
    week: Week,
    body: &[u8],
) -> Result<VoteOutcome, ApiError> {
    let user = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    ensure_not_banned(st, ctx).await?;
    limit_actor(st, ctx, Class::ContestWrite).await?;
    let paste = paste_member(body, true)?;
    let keys = traced(st).social_keys().await?;
    let sealer = traced(st).vote_sealer(week).await?;
    Ok(traced(st)
        .vote_contest(
            &keys,
            &sealer,
            &NewVote {
                now: now(),
                week,
                voter: user,
                paste_id: paste.as_ref(),
                ip_tag: ctx.ip,
            },
        )
        .await?)
}

#[derive(Debug)]
pub struct Review {
    pub review: ModContest,
    pub heads: Vec<Vec<String>>,
    pub extras: Extras,
}

#[derive(Debug, Serialize)]
pub struct HeldOut<'a> {
    id: Uuid,
    voter_id: Uuid,
    username: Option<&'a str>,
    paste_id: &'a str,
    group: u32,
    #[serde(serialize_with = "ser")]
    cast_at: OffsetDateTime,
}

#[derive(Debug, Serialize)]
pub struct ReviewOut<'a> {
    contest: ContestOut<'a>,
    held: Vec<HeldOut<'a>>,
}

impl Review {
    pub fn out<'a>(&'a self, ctx: &Ctx) -> ReviewOut<'a> {
        ReviewOut {
            contest: contest_out(&self.review.contest, &self.heads, &self.extras, ctx),
            held: self
                .review
                .held
                .iter()
                .map(|held| HeldOut {
                    id: held.id,
                    voter_id: held.voter_id.0,
                    username: held.username.as_ref().map(doxland_store::Username::as_str),
                    paste_id: held.paste_id.as_str(),
                    group: held.group,
                    cast_at: held.cast_at,
                })
                .collect(),
        }
    }
}

pub async fn review(st: &AppState, week: Week) -> Result<Review, ApiError> {
    let keys = traced(st).social_keys().await?;
    let sealer = traced(st).vote_sealer(week).await?;
    let review = traced(st).mod_contest(&keys, &sealer, week, now()).await?;
    let heads = heads(st, &review.contest).await?;
    let extras = Extras::load(st, review.contest.entries.iter().map(|e| &e.paste)).await?;
    Ok(Review {
        review,
        heads,
        extras,
    })
}

fn reason(obj: &mut Obj) -> Option<String> {
    obj.string("reason")
}

pub async fn set_theme(st: &AppState, ctx: &Ctx, week: Week, body: &[u8]) -> Result<(), ApiError> {
    let actor = ctx.mod_actor().ok_or_else(ApiError::forbidden)?;
    let mut obj = Obj::parse(body)?;
    let theme = obj.string("theme");
    let why = reason(&mut obj);
    obj.finish().check()?;
    let (Some(theme), Some(why)) = (theme, why) else {
        return Err(ApiError::field("theme", "required"));
    };
    traced(st)
        .set_contest_theme(week, &theme, &actor, &why, now())
        .await?;
    Ok(())
}

pub async fn judge(
    st: &AppState,
    ctx: &Ctx,
    week: Week,
    paste: &PasteId,
    disqualify: bool,
    body: &[u8],
) -> Result<(), ApiError> {
    let actor = ctx.mod_actor().ok_or_else(ApiError::forbidden)?;
    let mut obj = Obj::parse(body)?;
    let why = reason(&mut obj);
    obj.finish().check()?;
    let why = why.ok_or_else(|| ApiError::field("reason", "required"))?;
    traced(st)
        .judge_entry(week, paste, disqualify, &actor, &why)
        .await?;
    Ok(())
}

pub async fn review_votes(
    st: &AppState,
    ctx: &Ctx,
    week: Week,
    body: &[u8],
) -> Result<u64, ApiError> {
    let actor = ctx.mod_actor().ok_or_else(ApiError::forbidden)?;
    let mut obj = Obj::parse(body)?;
    let ids = obj.array("ids");
    let action = obj.string("action");
    let why = reason(&mut obj);
    let mut problems = obj.finish();
    let release = problems.parse(action, "action", "invalid", |raw| match raw {
        "release" => Some(true),
        "void" => Some(false),
        _ => None,
    });
    let ids: Option<Vec<Uuid>> = ids.and_then(|values| {
        let parsed: Option<Vec<Uuid>> = values
            .iter()
            .map(|v| v.as_str().and_then(crate::validate::lowercase_uuid))
            .collect();
        parsed.filter(|ids| (1..=doxland_store::social::VOTE_IDS_MAX).contains(&ids.len()))
    });
    if ids.is_none() && !problems.has("ids") {
        problems.add("ids", "invalid");
    }
    problems.check()?;
    let (Some(ids), Some(release), Some(why)) = (ids, release, why) else {
        return Err(ApiError::field("reason", "required"));
    };
    Ok(traced(st)
        .review_votes(week, &ids, release, &actor, &why)
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_count_graphemes_and_wide_characters() {
        assert_eq!(columns("abc"), 3);
        assert_eq!(columns("日本"), 4);
        assert_eq!(columns("e\u{301}"), 1);
        assert_eq!(columns("👍🏽"), 2);
        assert!(fits(&"x".repeat(80)));
        assert!(!fits(&"x".repeat(81)));
        assert!(fits(&"日".repeat(40)));
        assert!(!fits(&"日".repeat(41)));
        assert!(fits(&vec!["x"; 40].join("\n")));
        assert!(!fits(&vec!["x"; 41].join("\n")));
    }

    #[test]
    fn seeds_are_sixteen_lowercase_hex() {
        assert_eq!(seed(None).unwrap(), Vec::<u8>::new());
        assert_eq!(seed(Some("0123456789abcdef".to_owned())).unwrap().len(), 16);
        for bad in ["0123456789ABCDEF", "0123", "0123456789abcdeg"] {
            assert!(seed(Some(bad.to_owned())).is_err());
        }
    }

    #[test]
    fn paste_members_are_required_or_nullable() {
        assert!(
            paste_member(br#"{"paste_id":"Ab3dE5gH9jK1"}"#, false)
                .unwrap()
                .is_some()
        );
        assert!(
            paste_member(br#"{"paste_id":null}"#, true)
                .unwrap()
                .is_none()
        );
        assert!(paste_member(br#"{"paste_id":null}"#, false).is_err());
        assert!(paste_member(br"{}", true).is_err());
        assert!(paste_member(br#"{"paste_id":"bad"}"#, true).is_err());
    }
}

use std::collections::{HashMap, HashSet};

use doxland_store::social::{BestList, Counts, DiscoverHome, ReactionState, ReactionTarget, Week};
use doxland_store::{Page, PasteId, PasteMeta, Visibility};
use serde::Serialize;
use time::OffsetDateTime;

use crate::error::ApiError;
use crate::model::{CountsOut, PasteOut, SocialPasteOut};
use crate::principal::Ctx;
use crate::ranks::Ranks;
use crate::ratelimit::Class;
use crate::service::{
    QueryParams, limit_actor, next_cursor, now, page_request, ranks_for, ranks_of, traced,
};
use crate::state::AppState;
use crate::timefmt::{ser, ser_opt};

pub const RECENT_DEFAULT: u32 = 30;
pub const RECENT_MAX: u32 = 50;
pub const HOME_BEST: usize = 5;
pub const PEEK_LINES: usize = 6;
pub const PEEK_LINE_CHARS: usize = 80;

#[derive(Debug)]
pub struct Extras {
    ranks: Ranks,
    discoverable: HashSet<PasteId>,
    counts: HashMap<PasteId, Counts>,
}

static EMPTY: std::sync::LazyLock<Counts> = std::sync::LazyLock::new(Counts::default);

impl Extras {
    pub async fn load<'a>(
        st: &AppState,
        metas: impl IntoIterator<Item = &'a PasteMeta>,
    ) -> Result<Extras, ApiError> {
        let metas: Vec<&PasteMeta> = metas.into_iter().collect();
        let ids: Vec<PasteId> = metas.iter().map(|m| m.id.clone()).collect();
        let owners: Vec<doxland_store::UserId> = metas.iter().filter_map(|m| m.owner_id).collect();
        let ranks = ranks_for(st, owners).await;
        let store = traced(st);
        let mut discoverable = HashSet::new();
        let mut counts = HashMap::new();
        for chunk in ids.chunks(doxland_store::social::COUNTS_LOOKUP_MAX) {
            discoverable.extend(store.discoverable_set(chunk).await?);
            counts.extend(store.reaction_counts(chunk).await?);
        }
        Ok(Extras {
            ranks,
            discoverable,
            counts,
        })
    }

    pub fn out<'a>(&'a self, meta: &'a PasteMeta, ctx: &Ctx) -> SocialPasteOut<'a> {
        SocialPasteOut {
            paste: PasteOut::of(meta, ctx, &self.ranks),
            discoverable: self.discoverable.contains(&meta.id),
            reactions: CountsOut(self.counts.get(&meta.id).unwrap_or(&EMPTY)),
        }
    }

    pub fn list<'a>(&'a self, metas: &'a [PasteMeta], ctx: &Ctx) -> Vec<SocialPasteOut<'a>> {
        metas.iter().map(|meta| self.out(meta, ctx)).collect()
    }
}

#[derive(Debug)]
pub struct ViewExtras {
    pub extras: Extras,
    pub reactions: Option<ReactionState>,
    pub next: bool,
}

fn reactable(meta: &PasteMeta) -> bool {
    meta.visibility == Visibility::Public
        && meta.purpose.is_none()
        && !meta.encrypted
        && !meta.has_password
        && !meta.ephemeral()
}

pub async fn public_counts(st: &AppState, meta: &PasteMeta) -> Result<Option<Counts>, ApiError> {
    if !reactable(meta) {
        return Ok(None);
    }
    let mut counts = traced(st)
        .reaction_counts(std::slice::from_ref(&meta.id))
        .await?;
    Ok(Some(counts.remove(&meta.id).unwrap_or_default()))
}

pub async fn view_extras(
    st: &AppState,
    ctx: &Ctx,
    meta: &PasteMeta,
) -> Result<ViewExtras, ApiError> {
    let extras = Extras::load(st, [meta]).await?;
    if !reactable(meta) {
        return Ok(ViewExtras {
            extras,
            reactions: None,
            next: false,
        });
    }
    let store = traced(st);
    let keys = store.social_keys().await?;
    let reactions = store
        .reactions(
            &keys,
            &ReactionTarget::Paste(meta.id.clone()),
            ctx.user_id(),
        )
        .await?;
    let next = extras.discoverable.contains(&meta.id)
        && store.next_discoverable(&meta.id).await?.is_some();
    Ok(ViewExtras {
        extras,
        reactions: Some(reactions),
        next,
    })
}

#[derive(Debug, Serialize)]
pub struct HomeContestOut {
    week: String,
    theme: String,
    state: &'static str,
    #[serde(serialize_with = "ser_opt")]
    closes_at: Option<OffsetDateTime>,
}

#[derive(Debug)]
pub struct Home {
    pub home: DiscoverHome,
    pub best: Vec<PasteMeta>,
    pub extras: Extras,
}

impl Home {
    pub fn contest(&self) -> Option<HomeContestOut> {
        self.home.contest.as_ref().map(|c| HomeContestOut {
            week: c.week.label(),
            theme: c.theme.clone(),
            state: c.state.as_str(),
            closes_at: c.closes_at,
        })
    }
}

pub async fn recent(
    st: &AppState,
    ctx: &Ctx,
    mut query: QueryParams,
) -> Result<(Page<PasteMeta>, Option<String>), ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let page = page_request(st, &mut query, "discover:recent", RECENT_DEFAULT)?;
    query.finish()?;
    if page.limit > RECENT_MAX {
        return Err(ApiError::bad_request());
    }
    let result = traced(st).discover_recent(&page).await?;
    let next = next_cursor(st, "discover:recent", result.next.as_ref())?;
    Ok((result, next))
}

pub async fn following(
    st: &AppState,
    ctx: &Ctx,
    mut query: QueryParams,
) -> Result<(Page<PasteMeta>, Option<String>), ApiError> {
    let user = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    limit_actor(st, ctx, Class::List).await?;
    let purpose = format!("discover:following:{}", user.0);
    let page = page_request(st, &mut query, &purpose, RECENT_DEFAULT)?;
    query.finish()?;
    if page.limit > RECENT_MAX {
        return Err(ApiError::bad_request());
    }
    let result = traced(st).discover_following(user, &page).await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

pub async fn random(st: &AppState, ctx: &Ctx) -> Result<PasteId, ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    traced(st)
        .random_discoverable()
        .await?
        .ok_or_else(ApiError::not_found)
}

pub async fn next(st: &AppState, ctx: &Ctx, id: &PasteId) -> Result<PasteId, ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    traced(st)
        .next_discoverable(id)
        .await?
        .ok_or_else(ApiError::not_found)
}

pub async fn similar(st: &AppState, ctx: &Ctx, id: &PasteId) -> Result<Vec<PasteMeta>, ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let store = traced(st);
    store.get_paste(id).await?;
    if !store.is_discoverable(id).await? {
        return Ok(Vec::new());
    }
    let started = std::time::Instant::now();
    let items = store.similar_pastes(id).await?;
    metrics::histogram!("doxland_core_similar_query_seconds")
        .record(started.elapsed().as_secs_f64());
    Ok(items)
}

#[derive(Debug, Serialize)]
pub struct PeekOut {
    id: String,
    title: String,
    author: Option<String>,
    rank: Option<&'static str>,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
    lines: i32,
    head: Vec<String>,
}

pub fn head_lines(content: &str, lines: usize, chars: usize) -> Vec<String> {
    content
        .lines()
        .take(lines)
        .map(|line| line.chars().take(chars).collect())
        .collect()
}

pub async fn peek(st: &AppState, ctx: &Ctx, id: &PasteId) -> Result<PeekOut, ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let store = traced(st);
    if !store.is_discoverable(id).await? {
        return Err(ApiError::not_found());
    }
    let read = store.read_paste_content(id).await?;
    let ranks = ranks_of(st, [&read.meta]).await;
    Ok(PeekOut {
        id: read.meta.id.as_str().to_owned(),
        title: read.meta.title.clone(),
        author: read.meta.owner_name.as_ref().map(|n| n.as_str().to_owned()),
        rank: ranks.of(read.meta.owner_id),
        created_at: read.meta.created_at,
        lines: read.meta.line_count,
        head: head_lines(&read.content, PEEK_LINES, PEEK_LINE_CHARS),
    })
}

pub fn parse_week(raw: Option<String>) -> Result<Option<Week>, ApiError> {
    match raw {
        None => Ok(None),
        Some(raw) => Week::parse(&raw)
            .map(Some)
            .map_err(|_| ApiError::bad_request()),
    }
}

#[derive(Debug)]
pub struct Best {
    pub list: BestList,
    pub extras: Extras,
}

pub async fn best(st: &AppState, ctx: &Ctx, mut query: QueryParams) -> Result<Best, ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let week = parse_week(query.take("week"))?;
    query.finish()?;
    let at = now();
    let week = week.unwrap_or_else(|| Week::containing(at));
    let list = traced(st).best_of_week(week, at).await?;
    let extras = Extras::load(st, list.items.iter().map(|item| &item.paste)).await?;
    Ok(Best { list, extras })
}

#[derive(Debug, Serialize)]
pub struct BestItemOut<'a> {
    position: i16,
    paste: SocialPasteOut<'a>,
    reactions: CountsOut<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    score: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct BestOut<'a> {
    week: String,
    state: &'static str,
    #[serde(serialize_with = "ser")]
    computed_at: OffsetDateTime,
    items: Vec<BestItemOut<'a>>,
}

impl Best {
    pub fn out<'a>(&'a self, ctx: &Ctx) -> BestOut<'a> {
        BestOut {
            week: self.list.week.label(),
            state: if self.list.frozen { "final" } else { "so_far" },
            computed_at: self.list.computed_at,
            items: self
                .list
                .items
                .iter()
                .map(|item| BestItemOut {
                    position: item.position,
                    paste: self.extras.out(&item.paste, ctx),
                    reactions: CountsOut(&item.reactions),
                    score: ctx.is_staff().then_some(item.score),
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heads_keep_whole_lines_and_cap_characters() {
        assert_eq!(head_lines("a\nb\nc", 2, 10), ["a", "b"]);
        assert_eq!(head_lines("ççççç", 1, 3), ["ççç"]);
        assert!(head_lines("", 6, 10).is_empty());
    }

    #[test]
    fn weeks_parse_strictly() {
        assert_eq!(parse_week(None).unwrap(), None);
        assert!(parse_week(Some("2026-w45".to_owned())).unwrap().is_some());
        assert!(parse_week(Some("2026-45".to_owned())).is_err());
    }
}

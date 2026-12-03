pub mod jobs;

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post};
use doxland_store::live::{Error, LiveEvent, Pick, PickOutcome, PickState, Refusal};
use doxland_store::{Keyset, PasteMeta};
use http::StatusCode;
use serde::Serialize;
use time::{Date, OffsetDateTime};

use crate::error::{ApiError, json_response};
use crate::http::internal::{Need, guard};
use crate::model::PasteOut;
use crate::principal::Ctx;
use crate::ranks::Ranks;
use crate::ratelimit::Class;
use crate::service::{Call, QueryParams, limit_actor, now, ranks_for, traced};
use crate::state::AppState;
use crate::timefmt::ser;

pub const LIVE_DEFAULT: u32 = 50;
pub const DAYS_DEFAULT: u32 = 30;
pub const HEAD_LINES: usize = 20;
pub const HEAD_LINE_CHARS: usize = 200;
const LIVE_CURSOR: &str = "live";
const DAYS_CURSOR: &str = "days";

pub fn routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router| guard(state, need, router);
    Router::new()
        .route("/internal/v1/live", g(Need::AnonOrUser, get(live)))
        .route("/internal/v1/today", g(Need::AnonOrUser, get(today)))
        .route(
            "/internal/v1/today/{date}",
            g(Need::AnonOrUser, get(today_on)),
        )
        .route("/internal/v1/days", g(Need::AnonOrUser, get(days)))
        .route("/internal/v1/mod/today", g(Need::Staff, get(mod_today)))
        .route(
            "/internal/v1/mod/today/veto",
            g(Need::Staff, post(mod_veto)),
        )
}

pub fn api_error(error: &Error) -> ApiError {
    match error {
        Error::Refused(Refusal::VetoClosed) => ApiError::coded(
            StatusCode::CONFLICT,
            "today_veto_closed",
            "The paste of the day can no longer be changed today.",
        ),
        Error::Refused(Refusal::NoPick) => ApiError::not_found(),
    }
}

#[derive(Serialize)]
struct EventOut<'a> {
    seq: i64,
    kind: &'static str,
    #[serde(serialize_with = "ser")]
    at: OffsetDateTime,
    paste: Option<PasteOut<'a>>,
    week: Option<String>,
    theme: Option<&'a str>,
}

impl<'a> EventOut<'a> {
    fn new(event: &'a LiveEvent, ctx: &Ctx, ranks: &Ranks) -> EventOut<'a> {
        EventOut {
            seq: event.seq,
            kind: event.kind.as_str(),
            at: event.at,
            paste: event
                .paste
                .as_ref()
                .map(|meta| PasteOut::of(meta, ctx, ranks)),
            week: event.week.map(doxland_store::social::Week::label),
            theme: event.theme.as_deref(),
        }
    }
}

#[derive(Serialize)]
struct LiveOut<'a> {
    items: Vec<EventOut<'a>>,
    seq: i64,
    next: Option<String>,
}

fn owners<'a>(metas: impl IntoIterator<Item = &'a PasteMeta>) -> Vec<doxland_store::UserId> {
    metas.into_iter().filter_map(|meta| meta.owner_id).collect()
}

fn take_limit(query: &mut QueryParams, default: u32, max: u32) -> Result<u32, ApiError> {
    match query.take("limit") {
        None => Ok(default),
        Some(value) => {
            let digits =
                !value.is_empty() && value.len() <= 3 && value.bytes().all(|b| b.is_ascii_digit());
            value
                .parse::<u32>()
                .ok()
                .filter(|limit| digits && (1..=max).contains(limit))
                .ok_or_else(ApiError::bad_request)
        }
    }
}

async fn live(State(st): State<AppState>, mut call: Call) -> Result<Response, ApiError> {
    let after_seq = call.query.take("after_seq");
    let cursor = call.query.take("after");
    let limit = take_limit(&mut call.query, LIVE_DEFAULT, doxland_store::live::PAGE_MAX)?;
    call.query.finish()?;
    limit_actor(&st, &call.ctx, Class::List).await?;
    let store = traced(&st);
    let page = match (after_seq, cursor) {
        (Some(text), None) => {
            let seq = text
                .parse::<i64>()
                .ok()
                .filter(|seq| *seq >= 0 && seq.to_string() == text)
                .ok_or_else(ApiError::bad_request)?;
            store.live().after(seq, limit).await?
        }
        (None, Some(cursor)) => {
            let keyset = doxland_store::decode_cursor(&st.cursor_key, LIVE_CURSOR, &cursor)
                .map_err(|_| ApiError::bad_request())?;
            let before = keyset
                .id
                .parse::<i64>()
                .map_err(|_| ApiError::bad_request())?;
            store.live().page(Some(before), limit).await?
        }
        (None, None) => store.live().page(None, limit).await?,
        (Some(_), Some(_)) => return Err(ApiError::bad_request()),
    };
    let ranks = ranks_for(
        &st,
        owners(page.items.iter().filter_map(|e| e.paste.as_ref())),
    )
    .await;
    let next = match (page.next_before, page.items.last()) {
        (Some(before), Some(last)) => Some(
            doxland_store::encode_cursor(
                &st.cursor_key,
                LIVE_CURSOR,
                &Keyset {
                    at: last.at,
                    id: before.to_string(),
                },
            )
            .map_err(|_| ApiError::internal())?,
        ),
        _ => None,
    };
    let out = LiveOut {
        items: page
            .items
            .iter()
            .map(|event| EventOut::new(event, &call.ctx, &ranks))
            .collect(),
        seq: page.head,
        next,
    };
    Ok(json_response(StatusCode::OK, &out))
}

#[derive(Serialize)]
struct PickOut<'a> {
    day: String,
    state: &'static str,
    paste: Option<PasteOut<'a>>,
    score: Option<f64>,
    head: Vec<String>,
    photo: Option<serde_json::Value>,
}

fn head(content: &str) -> Vec<String> {
    content
        .lines()
        .take(HEAD_LINES)
        .map(|line| line.chars().take(HEAD_LINE_CHARS).collect())
        .collect()
}

async fn pick_head(st: &AppState, pick: &Pick) -> Vec<String> {
    let Some(meta) = &pick.paste else {
        return Vec::new();
    };
    match traced(st).read_paste_content(&meta.id).await {
        Ok(content) => head(&content.content),
        Err(error) => {
            metrics::counter!("doxland_core_degraded_total", "part" => "today_head").increment(1);
            tracing::warn!(
                code = "today_head_failed",
                kind = error.kind(),
                "the pick is shown without lines"
            );
            Vec::new()
        }
    }
}

fn pick_out<'a>(pick: &'a Pick, head: Vec<String>, ctx: &Ctx, ranks: &Ranks) -> PickOut<'a> {
    let state = match (pick.state, &pick.paste) {
        (PickState::Picked, None) => PickState::Removed,
        (state, _) => state,
    };
    PickOut {
        day: pick.day.to_string(),
        state: state.as_str(),
        paste: pick
            .paste
            .as_ref()
            .map(|meta| PasteOut::of(meta, ctx, ranks)),
        score: pick.score,
        head,
        photo: None,
    }
}

#[derive(Serialize)]
struct TodayOut<'a> {
    pick: Option<PickOut<'a>>,
}

async fn answer_pick(st: &AppState, ctx: &Ctx, pick: Option<Pick>) -> Result<Response, ApiError> {
    let ranks = ranks_for(st, owners(pick.iter().filter_map(|p| p.paste.as_ref()))).await;
    let lines = match &pick {
        Some(found) => pick_head(st, found).await,
        None => Vec::new(),
    };
    Ok(json_response(
        StatusCode::OK,
        &TodayOut {
            pick: pick
                .as_ref()
                .map(|found| pick_out(found, lines, ctx, &ranks)),
        },
    ))
}

async fn today(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.finish()?;
    limit_actor(&st, &call.ctx, Class::List).await?;
    let day = now().date();
    let pick = traced(&st).live().pick_of(day).await?;
    answer_pick(&st, &call.ctx, pick).await
}

fn parse_day(text: &str) -> Option<Date> {
    let shaped = text.len() == 10
        && text.as_bytes()[4] == b'-'
        && text.as_bytes()[7] == b'-'
        && text
            .bytes()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit());
    if !shaped {
        return None;
    }
    let format = time::macros::format_description!("[year]-[month]-[day]");
    Date::parse(text, format).ok()
}

async fn today_on(
    State(st): State<AppState>,
    Path(date): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let day = parse_day(&date).ok_or_else(ApiError::not_found)?;
    if day > now().date() {
        return Err(ApiError::not_found());
    }
    limit_actor(&st, &call.ctx, Class::List).await?;
    let pick = traced(&st)
        .live()
        .pick_of(day)
        .await?
        .ok_or_else(ApiError::not_found)?;
    answer_pick(&st, &call.ctx, Some(pick)).await
}

#[derive(Serialize)]
struct DaysOut<'a> {
    items: Vec<PickOut<'a>>,
    next: Option<String>,
}

async fn days(State(st): State<AppState>, mut call: Call) -> Result<Response, ApiError> {
    let cursor = call.query.take("after");
    let limit = take_limit(
        &mut call.query,
        DAYS_DEFAULT,
        doxland_store::live::DAYS_PAGE_MAX,
    )?;
    call.query.finish()?;
    limit_actor(&st, &call.ctx, Class::List).await?;
    let before = match cursor.filter(|value| !value.is_empty()) {
        Some(cursor) => {
            let keyset = doxland_store::decode_cursor(&st.cursor_key, DAYS_CURSOR, &cursor)
                .map_err(|_| ApiError::bad_request())?;
            Some(parse_day(&keyset.id).ok_or_else(ApiError::bad_request)?)
        }
        None => None,
    };
    let (picks, next) = traced(&st).live().days(before, limit).await?;
    let ranks = ranks_for(&st, owners(picks.iter().filter_map(|p| p.paste.as_ref()))).await;
    let next = next
        .map(|day| {
            doxland_store::encode_cursor(
                &st.cursor_key,
                DAYS_CURSOR,
                &Keyset {
                    at: day.midnight().assume_utc(),
                    id: day.to_string(),
                },
            )
            .map_err(|_| ApiError::internal())
        })
        .transpose()?;
    let out = DaysOut {
        items: picks
            .iter()
            .map(|pick| pick_out(pick, Vec::new(), &call.ctx, &ranks))
            .collect(),
        next,
    };
    Ok(json_response(StatusCode::OK, &out))
}

#[derive(Serialize)]
struct CandidateOut<'a> {
    paste: PasteOut<'a>,
    score: f64,
}

#[derive(Serialize)]
struct ModTodayOut<'a> {
    day: String,
    pick: Option<PickOut<'a>>,
    candidates: Vec<CandidateOut<'a>>,
}

async fn mod_today(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.finish()?;
    let day = now().date();
    let store = traced(&st);
    let pick = store.live().pick_of(day).await?;
    let candidates = store.live().candidates(day).await?;
    let ranks = ranks_for(
        &st,
        owners(
            pick.iter()
                .filter_map(|p| p.paste.as_ref())
                .chain(candidates.iter().map(|c| &c.paste)),
        ),
    )
    .await;
    let lines = match &pick {
        Some(found) => pick_head(&st, found).await,
        None => Vec::new(),
    };
    let out = ModTodayOut {
        day: day.to_string(),
        pick: pick
            .as_ref()
            .map(|found| pick_out(found, lines, &call.ctx, &ranks)),
        candidates: candidates
            .iter()
            .map(|candidate| CandidateOut {
                paste: PasteOut::of(&candidate.paste, &call.ctx, &ranks),
                score: candidate.score,
            })
            .collect(),
    };
    Ok(json_response(StatusCode::OK, &out))
}

async fn mod_veto(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.finish()?;
    let actor = call.ctx.mod_actor().ok_or_else(ApiError::forbidden)?;
    let reason = crate::service::moderation::reason_body(&call.body)?;
    let outcome = traced(&st).live().veto(&actor, &reason, now()).await?;
    let pick = match outcome {
        PickOutcome::Picked(pick) => Some(*pick),
        PickOutcome::Nothing | PickOutcome::Exists | PickOutcome::Early => None,
    };
    answer_pick(&st, &call.ctx, pick).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_parse_strictly() {
        assert_eq!(
            parse_day("2026-11-08"),
            Some(time::macros::date!(2026 - 11 - 08))
        );
        for bad in [
            "2026-1-08",
            "2026-13-01",
            "2026-02-30",
            "20261108",
            "2026-11-08 ",
            "+026-11-08",
        ] {
            assert_eq!(parse_day(bad), None, "{bad}");
        }
    }

    #[test]
    fn heads_keep_twenty_short_lines() {
        let text = (0..30).fold(String::new(), |mut text, i| {
            text.push_str(&"x".repeat(i * 10));
            text.push('\n');
            text
        });
        let lines = head(&text);
        assert_eq!(lines.len(), HEAD_LINES);
        assert!(
            lines
                .iter()
                .all(|line| line.chars().count() <= HEAD_LINE_CHARS)
        );
    }
}

use axum::extract::State;
use axum::response::Response;
use doxland_store::PasteStatus;
use http::{HeaderMap, StatusCode};
use serde::Serialize;

use super::{RawShape, Result, shaped_raw_response};
use crate::error::{ApiError, json_response};
use crate::http::internal::library::collection_ranks;
use crate::http::{CollectionPath, DiffPath, PastePath, RevisionPath, json_text};
use crate::model::{
    CollectionItemOut, CollectionOut, DetectionOut, PageOut, PublicPasteOut, PublicStatsOut,
    RevisionOut, TrendingItemOut,
};
use crate::principal::{Ctx, Principal};
use crate::service::{Call, collections, forks, ranks_of, revisions, stats, trending};
use crate::state::AppState;
use crate::timefmt::ser_opt;

fn keyed(ctx: &Ctx) -> Result<()> {
    match ctx.principal {
        Principal::Key(_) | Principal::User(_) => Ok(()),
        _ => Err(ApiError::unauthorized_key()),
    }
}

pub(crate) async fn raw_revision(
    State(st): State<AppState>,
    RevisionPath(id, n): RevisionPath,
    headers: HeaderMap,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let read = revisions::read(&st, &call.ctx, &id, n).await?;
    if read.meta.status != PasteStatus::Active {
        return Err(ApiError::not_found());
    }
    let raw = revisions::as_raw(&read, &call.ctx);
    let shape = if read.revision.current {
        RawShape::current(&raw)
    } else {
        RawShape {
            revision: Some(n),
            modified: read.revision.created_at,
            edited: false,
        }
    };
    shaped_raw_response(&raw, &headers, shape).await
}

#[derive(Serialize)]
struct HistoryBody<'a> {
    paste: PublicPasteOut<'a>,
    items: Vec<RevisionOut<'a>>,
}

pub(crate) async fn history(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let (meta, items) = revisions::history(&st, &call.ctx, &id).await?;
    let ranks = ranks_of(&st, [&meta]).await;
    Ok(json_response(
        StatusCode::OK,
        &HistoryBody {
            paste: PublicPasteOut::of(&meta, st.base_url(&call.ctx), &call.ctx, &ranks),
            items: items
                .iter()
                .map(|revision| RevisionOut::new(revision, false))
                .collect(),
        },
    ))
}

#[derive(Serialize)]
struct EditedBody<'a> {
    paste: PublicPasteOut<'a>,
    revision: RevisionOut<'a>,
    detection: Option<DetectionOut>,
}

pub(crate) async fn edit(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    keyed(&call.ctx)?;
    let edited = revisions::edit(&st, &call.ctx, &id, &call.body).await?;
    let ranks = ranks_of(&st, [&edited.meta]).await;
    Ok(json_response(
        StatusCode::CREATED,
        &EditedBody {
            paste: PublicPasteOut::of(&edited.meta, st.base_url(&call.ctx), &call.ctx, &ranks),
            revision: RevisionOut::new(&edited.revision, false),
            detection: edited.detection.as_ref().map(DetectionOut::new),
        },
    ))
}

#[derive(Serialize)]
struct RevisionBody<'a> {
    paste: PublicPasteOut<'a>,
    revision: RevisionOut<'a>,
    content: &'a str,
}

pub(crate) async fn revision(
    State(st): State<AppState>,
    RevisionPath(id, n): RevisionPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let read = revisions::read(&st, &call.ctx, &id, n).await?;
    let ranks = ranks_of(&st, [&read.meta]).await;
    Ok(json_response(
        StatusCode::OK,
        &RevisionBody {
            paste: PublicPasteOut::of(&read.meta, st.base_url(&call.ctx), &call.ctx, &ranks),
            revision: RevisionOut::new(&read.revision, false),
            content: &read.content,
        },
    ))
}

#[derive(Serialize)]
struct RemovedBody<'a> {
    revision: RevisionOut<'a>,
}

pub(crate) async fn revision_remove(
    State(st): State<AppState>,
    RevisionPath(id, n): RevisionPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    keyed(&call.ctx)?;
    let removed = revisions::remove_own(&st, &call.ctx, &id, n).await?;
    Ok(json_response(
        StatusCode::OK,
        &RemovedBody {
            revision: RevisionOut::new(&removed, false),
        },
    ))
}

pub(crate) async fn diff(
    State(st): State<AppState>,
    DiffPath(id, a, b): DiffPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let body = revisions::diff(&st, &call.ctx, &id, (a, b)).await?;
    Ok(json_text(StatusCode::OK, body))
}

pub(crate) async fn fork_list(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    let (page, next) = forks::list(&st, &call.ctx, &id, call.query).await?;
    let ranks = ranks_of(&st, &page.items).await;
    Ok(json_response(
        StatusCode::OK,
        &PageOut {
            items: page
                .items
                .iter()
                .map(|meta| PublicPasteOut::of(meta, st.base_url(&call.ctx), &call.ctx, &ranks))
                .collect(),
            next,
        },
    ))
}

#[derive(Serialize)]
struct CollectionBody<'a> {
    collection: CollectionOut<'a>,
    items: Vec<CollectionItemOut<'a, PublicPasteOut<'a>>>,
    page: u32,
    pages: u32,
}

pub(crate) async fn collection(
    State(st): State<AppState>,
    CollectionPath(id): CollectionPath,
    call: Call,
) -> Result<Response> {
    let shown = collections::show(&st, &call.ctx, &id, call.query).await?;
    let ranks = collection_ranks(&st, [&shown.page.collection], &shown.page.entries).await;
    Ok(json_response(
        StatusCode::OK,
        &CollectionBody {
            collection: CollectionOut::new(&shown.page.collection, &ranks),
            items: shown
                .page
                .entries
                .iter()
                .map(|entry| CollectionItemOut {
                    position: entry.position,
                    paste_id: entry.paste.id.as_str(),
                    note: &entry.note,
                    added_at: entry.added_at,
                    paste: collections::available(entry, &call.ctx, shown.owner || shown.staff)
                        .then(|| {
                            PublicPasteOut::of(
                                &entry.paste,
                                st.base_url(&call.ctx),
                                &call.ctx,
                                &ranks,
                            )
                        }),
                })
                .collect(),
            page: shown.page.page,
            pages: shown.page.pages,
        },
    ))
}

#[derive(Serialize)]
struct TrendingBody<'a> {
    #[serde(serialize_with = "ser_opt")]
    computed_at: Option<time::OffsetDateTime>,
    items: Vec<TrendingItemOut<PublicPasteOut<'a>>>,
}

pub(crate) async fn trending_list(State(st): State<AppState>, call: Call) -> Result<Response> {
    let page = trending::list(&st, &call.ctx, call.query).await?;
    let ranks = ranks_of(&st, page.items.iter().map(|item| &item.paste)).await;
    Ok(json_response(
        StatusCode::OK,
        &TrendingBody {
            computed_at: page.computed_at,
            items: page
                .items
                .iter()
                .map(|item| TrendingItemOut {
                    rank: item.rank,
                    score: item.score,
                    uniques: item.uniques,
                    paste: PublicPasteOut::of(
                        &item.paste,
                        st.base_url(&call.ctx),
                        &call.ctx,
                        &ranks,
                    ),
                })
                .collect(),
        },
    ))
}

pub(crate) async fn public_stats(State(st): State<AppState>, call: Call) -> Result<Response> {
    let found = stats::public(&st, &call.ctx, call.query).await?;
    Ok(json_response(StatusCode::OK, &PublicStatsOut::new(&found)))
}

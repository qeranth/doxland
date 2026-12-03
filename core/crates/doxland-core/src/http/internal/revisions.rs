use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{MethodRouter, get, post};
use http::StatusCode;
use serde::Serialize;

use super::{Need, Result, created, guard, ok, paste_page};
use crate::error::no_content;
use crate::http::PastePath;
use crate::http::conditional::download_tag;
use crate::http::{DiffPath, RevisionPath, json_text};
use crate::model::{AppealOut, DetectionOut, PasteOut, RevisionOut, ViewContent};
use crate::principal::Viewer;
use crate::service::revisions;
use crate::service::{Call, appeals, bookmarks, embed, forks, pastes, ranks_of};
use crate::state::AppState;

pub fn routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router: MethodRouter<AppState>| guard(state, need, router);
    Router::new()
        .route(
            "/internal/v1/pastes/{id}/revisions",
            g(Need::AnonOrUser, get(history)).merge(g(Need::User, post(edit))),
        )
        .route(
            "/internal/v1/pastes/{id}/revisions/{n}/view",
            g(Need::AnonOrUser, get(revision_view)),
        )
        .route(
            "/internal/v1/pastes/{id}/revisions/{n}/content",
            g(Need::AnonOrUser, get(revision_content)),
        )
        .route(
            "/internal/v1/pastes/{id}/revisions/{n}/remove",
            g(Need::User, post(revision_remove)),
        )
        .route(
            "/internal/v1/pastes/{id}/diff/{a}/{b}",
            g(Need::AnonOrUser, get(diff)),
        )
        .route(
            "/internal/v1/pastes/{id}/forks",
            g(Need::AnonOrUser, get(fork_list)),
        )
        .route(
            "/internal/v1/pastes/{id}/embed",
            g(Need::Anon, get(embed_paste)),
        )
        .route(
            "/internal/v1/pastes/{id}/bookmark",
            g(Need::User, post(bookmark)),
        )
        .route(
            "/internal/v1/pastes/{id}/unbookmark",
            g(Need::User, post(unbookmark)),
        )
        .route(
            "/internal/v1/pastes/{id}/appeal",
            g(Need::User, get(paste_appeal).post(create_appeal)),
        )
}

#[derive(Serialize)]
struct HistoryBody<'a> {
    paste: PasteOut<'a>,
    viewer: Viewer,
    items: Vec<RevisionOut<'a>>,
}

async fn history(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let (meta, items) = revisions::history(&st, &call.ctx, &id).await?;
    let viewer = pastes::viewer_for(&st, &call.ctx, &meta).await?;
    let staff = call.ctx.is_staff();
    Ok(ok(&HistoryBody {
        paste: PasteOut::of(&meta, &call.ctx, &ranks_of(&st, [&meta]).await),
        viewer,
        items: items
            .iter()
            .map(|revision| RevisionOut::new(revision, staff))
            .collect(),
    }))
}

#[derive(Serialize)]
struct EditedBody<'a> {
    paste: PasteOut<'a>,
    revision: RevisionOut<'a>,
    detection: Option<DetectionOut>,
}

async fn edit(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let edited = revisions::edit(&st, &call.ctx, &id, &call.body).await?;
    Ok(created(&EditedBody {
        paste: PasteOut::of(
            &edited.meta,
            &call.ctx,
            &ranks_of(&st, [&edited.meta]).await,
        ),
        revision: RevisionOut::new(&edited.revision, call.ctx.is_staff()),
        detection: edited.detection.as_ref().map(DetectionOut::new),
    }))
}

#[derive(Serialize)]
struct RevisionViewBody<'a> {
    paste: PasteOut<'a>,
    viewer: Viewer,
    revision: RevisionOut<'a>,
    content: &'a ViewContent,
}

async fn revision_view(
    State(st): State<AppState>,
    RevisionPath(id, n): RevisionPath,
    mut call: Call,
) -> Result<Response> {
    let view = pastes::view_param(call.query.take("as").as_deref())?;
    call.query.finish()?;
    let (read, content) = revisions::view(&st, &call.ctx, &id, n, view).await?;
    let viewer = pastes::viewer_for(&st, &call.ctx, &read.meta).await?;
    Ok(ok(&RevisionViewBody {
        paste: PasteOut::of(&read.meta, &call.ctx, &ranks_of(&st, [&read.meta]).await),
        viewer,
        revision: RevisionOut::new(&read.revision, call.ctx.is_staff()),
        content: &content,
    }))
}

#[derive(Serialize)]
struct RevisionContentBody<'a> {
    paste: PasteOut<'a>,
    revision: RevisionOut<'a>,
    content: &'a str,
    etag: Option<String>,
}

async fn revision_content(
    State(st): State<AppState>,
    RevisionPath(id, n): RevisionPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let read = revisions::read(&st, &call.ctx, &id, n).await?;
    let etag = read
        .revision
        .blob_hash
        .filter(|_| read.cacheable())
        .map(|hash| download_tag(read.meta.id.as_str(), &hash.to_hex()));
    Ok(ok(&RevisionContentBody {
        paste: PasteOut::of(&read.meta, &call.ctx, &ranks_of(&st, [&read.meta]).await),
        revision: RevisionOut::new(&read.revision, call.ctx.is_staff()),
        content: &read.content,
        etag,
    }))
}

#[derive(Serialize)]
pub(crate) struct RevisionBody<'a> {
    pub(crate) revision: RevisionOut<'a>,
}

async fn revision_remove(
    State(st): State<AppState>,
    RevisionPath(id, n): RevisionPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let removed = revisions::remove_own(&st, &call.ctx, &id, n).await?;
    Ok(ok(&RevisionBody {
        revision: RevisionOut::new(&removed, false),
    }))
}

async fn diff(
    State(st): State<AppState>,
    DiffPath(id, a, b): DiffPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let body = revisions::diff(&st, &call.ctx, &id, (a, b)).await?;
    Ok(json_text(StatusCode::OK, body))
}

async fn fork_list(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    let (page, next) = forks::list(&st, &call.ctx, &id, call.query).await?;
    let ranks = ranks_of(&st, &page.items).await;
    Ok(ok(&paste_page(&page.items, next, &call.ctx, &ranks)))
}

#[derive(Serialize)]
struct EmbedBody<'a> {
    paste: PasteOut<'a>,
    content: &'a ViewContent,
    truncated: bool,
}

async fn embed_paste(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let embedded = embed::embed(&st, &call.ctx, &id).await?;
    Ok(ok(&EmbedBody {
        paste: PasteOut::of(
            &embedded.meta,
            &call.ctx,
            &ranks_of(&st, [&embedded.meta]).await,
        ),
        content: &embedded.content,
        truncated: embedded.truncated,
    }))
}

async fn bookmark(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    bookmarks::add(&st, &call.ctx, &id).await?;
    Ok(no_content())
}

async fn unbookmark(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    bookmarks::remove(&st, &call.ctx, &id).await?;
    Ok(no_content())
}

#[derive(Serialize)]
struct AppealBody<'a> {
    appeal: AppealOut<'a>,
}

async fn create_appeal(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let appeal = appeals::create(&st, &call.ctx, &id, &call.body).await?;
    Ok(created(&AppealBody {
        appeal: AppealOut::new(&appeal, false),
    }))
}

#[derive(Serialize)]
struct PasteAppealBody<'a> {
    appeal: Option<AppealOut<'a>>,
    appealable: bool,
    against: Option<&'static str>,
}

async fn paste_appeal(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let found = appeals::of_paste(&st, &call.ctx, &id).await?;
    let staff = call.ctx.is_staff();
    Ok(ok(&PasteAppealBody {
        appeal: found
            .appeal
            .as_ref()
            .map(|appeal| AppealOut::new(appeal, staff)),
        appealable: found.appealable,
        against: found.against.map(doxland_store::PasteStatus::as_str),
    }))
}

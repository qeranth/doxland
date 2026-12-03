use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{MethodRouter, get, post};
use doxland_store::CollectionModAction;
use serde::Serialize;

use super::library::{collection_ranks, item};
use super::revisions::RevisionBody;
use super::{Need, Result, created, flag_detail, guard, ok, staff_out};
use crate::error::no_content;
use crate::http::UuidPath;
use crate::http::{CollectionPath, RevisionPath};
use crate::model::{
    AppealOut, CollectionItemOut, CollectionOut, NoteOut, PageOut, PasteOut, ReportOut, RevisionOut,
};
use crate::service::{Call, appeals, bulk, collections, moderation, notes, ranks_of, revisions};
use crate::state::AppState;

pub fn routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router: MethodRouter<AppState>| guard(state, need, router);
    Router::new()
        .route("/internal/v1/mod/appeals", g(Need::Staff, get(appeal_list)))
        .route(
            "/internal/v1/mod/appeals/{id}",
            g(Need::Staff, get(appeal_detail)),
        )
        .route(
            "/internal/v1/mod/appeals/{id}/decide",
            g(Need::Staff, post(appeal_decide)),
        )
        .route(
            "/internal/v1/mod/notes",
            g(Need::Staff, get(note_list).post(note_add)),
        )
        .route(
            "/internal/v1/mod/notes/{id}/delete",
            g(Need::Staff, post(note_delete)),
        )
        .route("/internal/v1/mod/bulk", g(Need::Staff, post(bulk_run)))
        .route(
            "/internal/v1/mod/pastes/{id}/revisions/{n}/remove",
            g(Need::Staff, post(revision_remove)),
        )
        .route(
            "/internal/v1/mod/collections",
            g(Need::Staff, get(collection_list)),
        )
        .route(
            "/internal/v1/mod/collections/{collection}",
            g(Need::Staff, get(collection_detail)),
        )
        .route(
            "/internal/v1/mod/collections/{collection}/hide",
            g(Need::Staff, post(collection_hide)),
        )
        .route(
            "/internal/v1/mod/collections/{collection}/restore",
            g(Need::Staff, post(collection_restore)),
        )
        .route(
            "/internal/v1/mod/collections/{collection}/remove",
            g(Need::Staff, post(collection_remove)),
        )
}

async fn appeal_list(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = appeals::staff_list(&st, call.query).await?;
    Ok(ok(&PageOut {
        items: page
            .items
            .iter()
            .map(|appeal| AppealOut::new(appeal, true))
            .collect(),
        next,
    }))
}

#[derive(Serialize)]
struct AppealDetailBody<'a> {
    appeal: AppealOut<'a>,
    paste: Option<PasteOut<'a>>,
    reports: Vec<ReportOut<'a>>,
    flags: Vec<super::FlagDetailOut<'a>>,
}

async fn appeal_detail(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let detail = appeals::staff_detail(&st, id).await?;
    let ranks = super::staff_ranks(&st, detail.paste.iter()).await;
    Ok(ok(&AppealDetailBody {
        appeal: AppealOut::new(&detail.appeal, true),
        paste: detail.paste.as_ref().map(|paste| staff_out(paste, &ranks)),
        reports: detail.reports.iter().map(ReportOut::new).collect(),
        flags: detail.flags.iter().map(flag_detail).collect(),
    }))
}

#[derive(Serialize)]
struct DecidedBody<'a> {
    appeal: AppealOut<'a>,
    paste: PasteOut<'a>,
}

async fn appeal_decide(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let (appeal, paste) = appeals::decide(&st, &call.ctx, id, &call.body).await?;
    let ranks = ranks_of(&st, [&paste]).await;
    Ok(ok(&DecidedBody {
        appeal: AppealOut::new(&appeal, true),
        paste: PasteOut::staff(&paste, false, &ranks),
    }))
}

async fn note_list(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = notes::list(&st, call.query).await?;
    Ok(ok(&PageOut {
        items: page.items.iter().map(NoteOut::new).collect(),
        next,
    }))
}

#[derive(Serialize)]
struct NoteBody<'a> {
    note: NoteOut<'a>,
}

async fn note_add(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let note = notes::add(&st, &call.ctx, &call.body).await?;
    Ok(created(&NoteBody {
        note: NoteOut::new(&note),
    }))
}

async fn note_delete(
    State(st): State<AppState>,
    UuidPath(id): UuidPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    notes::delete(&st, &call.ctx, id, &call.body).await?;
    Ok(no_content())
}

async fn bulk_run(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let result = bulk::run(&st, &call.ctx, &call.body).await?;
    Ok(ok(&result))
}

async fn revision_remove(
    State(st): State<AppState>,
    RevisionPath(id, n): RevisionPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let reason = moderation::reason_body(&call.body)?;
    let removed = revisions::remove_as_staff(&st, &call.ctx, &id, n, &reason).await?;
    Ok(ok(&RevisionBody {
        revision: RevisionOut::new(&removed, true),
    }))
}

async fn collection_list(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = collections::staff_list(&st, call.query).await?;
    let ranks = collection_ranks(&st, &page.items, &[]).await;
    Ok(ok(&PageOut {
        items: page
            .items
            .iter()
            .map(|collection| CollectionOut::new(collection, &ranks))
            .collect(),
        next,
    }))
}

#[derive(Serialize)]
struct CollectionDetailBody<'a> {
    collection: CollectionOut<'a>,
    items: Vec<CollectionItemOut<'a, PasteOut<'a>>>,
    page: u32,
    pages: u32,
    reports: Vec<ReportOut<'a>>,
    notes: Vec<NoteOut<'a>>,
}

async fn collection_detail(
    State(st): State<AppState>,
    CollectionPath(id): CollectionPath,
    call: Call,
) -> Result<Response> {
    let detail = collections::staff_detail(&st, &id, call.query).await?;
    let ranks = collection_ranks(&st, [&detail.page.collection], &detail.page.entries).await;
    Ok(ok(&CollectionDetailBody {
        collection: CollectionOut::new(&detail.page.collection, &ranks),
        items: detail
            .page
            .entries
            .iter()
            .map(|entry| item(entry, &call.ctx, true, &ranks))
            .collect(),
        page: detail.page.page,
        pages: detail.page.pages,
        reports: detail.reports.iter().map(ReportOut::new).collect(),
        notes: detail.notes.iter().map(NoteOut::new).collect(),
    }))
}

#[derive(Serialize)]
struct ModeratedBody<'a> {
    collection: Option<CollectionOut<'a>>,
}

async fn moderate(
    st: &AppState,
    id: &doxland_store::CollectionId,
    call: &Call,
    action: CollectionModAction,
) -> Result<Response> {
    let collection = collections::moderate(st, &call.ctx, id, action, &call.body).await?;
    let ranks = collection_ranks(st, collection.iter(), &[]).await;
    Ok(ok(&ModeratedBody {
        collection: collection
            .as_ref()
            .map(|collection| CollectionOut::new(collection, &ranks)),
    }))
}

async fn collection_hide(
    State(st): State<AppState>,
    CollectionPath(id): CollectionPath,
    call: Call,
) -> Result<Response> {
    call.query.clone().finish()?;
    moderate(&st, &id, &call, CollectionModAction::Hide).await
}

async fn collection_restore(
    State(st): State<AppState>,
    CollectionPath(id): CollectionPath,
    call: Call,
) -> Result<Response> {
    call.query.clone().finish()?;
    moderate(&st, &id, &call, CollectionModAction::Restore).await
}

async fn collection_remove(
    State(st): State<AppState>,
    CollectionPath(id): CollectionPath,
    call: Call,
) -> Result<Response> {
    call.query.clone().finish()?;
    moderate(&st, &id, &call, CollectionModAction::Remove).await
}

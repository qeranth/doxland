use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{MethodRouter, get, post};
use doxland_store::{Collection, CollectionEntry, PasteMeta, UserId};
use serde::Serialize;

use super::{Need, OwnPasteOut, Result, created, guard, ok};
use crate::e2e::Keyring;
use crate::error::no_content;
use crate::http::UuidPath;
use crate::http::{CollectionPath, ItemPath};
use crate::model::{
    AppealOut, BookmarkOut, CollectionItemOut, CollectionOut, PageOut, PasteOut, PublicStatsOut,
    TrendingItemOut,
};
use crate::principal::Ctx;
use crate::ranks::Ranks;
use crate::service::{
    Call, account, appeals, bookmarks, collections, ranks_for, ranks_of, stats, trending,
};
use crate::state::AppState;
use crate::timefmt::ser_opt;

pub fn routes(state: &AppState) -> Router<AppState> {
    let g = |need: Need, router: MethodRouter<AppState>| guard(state, need, router);
    Router::new()
        .route("/internal/v1/collections", g(Need::User, post(create)))
        .route(
            "/internal/v1/collections/{collection}",
            g(Need::AnonOrUser, get(show)),
        )
        .route(
            "/internal/v1/collections/{collection}/update",
            g(Need::User, post(update)),
        )
        .route(
            "/internal/v1/collections/{collection}/delete",
            g(Need::User, post(delete)),
        )
        .route(
            "/internal/v1/collections/{collection}/items",
            g(Need::User, post(add_item)),
        )
        .route(
            "/internal/v1/collections/{collection}/items/{paste}/move",
            g(Need::User, post(move_item)),
        )
        .route(
            "/internal/v1/collections/{collection}/items/{paste}/remove",
            g(Need::User, post(remove_item)),
        )
        .route(
            "/internal/v1/account/collections",
            g(Need::User, get(my_collections)),
        )
        .route(
            "/internal/v1/users/{id}/collections",
            g(Need::AnonOrUser, get(user_collections)),
        )
        .route(
            "/internal/v1/account/bookmarks",
            g(Need::User, get(my_bookmarks)),
        )
        .route(
            "/internal/v1/account/appeals",
            g(Need::User, get(my_appeals)),
        )
        .route("/internal/v1/account/erase", g(Need::User, post(erase)))
        .route(
            "/internal/v1/account/summary",
            g(Need::User, get(my_summary)),
        )
        .route(
            "/internal/v1/trending",
            g(Need::AnonOrUser, get(trending_list)),
        )
        .route(
            "/internal/v1/stats/public",
            g(Need::AnonOrUser, get(public_stats)),
        )
}

#[derive(Serialize)]
struct CollectionBody<'a> {
    collection: CollectionOut<'a>,
}

async fn create(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let collection = collections::create(&st, &call.ctx, &call.body).await?;
    let ranks = collection_ranks(&st, [&collection], &[]).await;
    Ok(created(&CollectionBody {
        collection: CollectionOut::new(&collection, &ranks),
    }))
}

#[derive(Serialize)]
struct CollectionViewer {
    is_owner: bool,
    is_staff: bool,
    can_report: bool,
}

#[derive(Serialize)]
struct ShowBody<'a> {
    collection: CollectionOut<'a>,
    viewer: CollectionViewer,
    items: Vec<CollectionItemOut<'a, OwnPasteOut<'a>>>,
    page: u32,
    pages: u32,
}

pub(crate) fn collection_ranks<'a>(
    st: &'a AppState,
    collections: impl IntoIterator<Item = &'a Collection>,
    entries: &[CollectionEntry],
) -> impl std::future::Future<Output = Ranks> + Send + 'a {
    ranks_for(
        st,
        collections
            .into_iter()
            .map(|collection| collection.owner_id)
            .chain(entries.iter().filter_map(|entry| entry.paste.owner_id))
            .collect(),
    )
}

pub(crate) fn item<'a>(
    entry: &'a CollectionEntry,
    ctx: &Ctx,
    managed: bool,
    ranks: &Ranks,
) -> CollectionItemOut<'a, PasteOut<'a>> {
    CollectionItemOut {
        position: entry.position,
        paste_id: entry.paste.id.as_str(),
        note: &entry.note,
        added_at: entry.added_at,
        paste: collections::available(entry, ctx, managed).then(|| {
            if ctx.is_staff() {
                PasteOut::staff(&entry.paste, false, ranks)
            } else {
                PasteOut::of(&entry.paste, ctx, ranks)
            }
        }),
    }
}

fn owned_item<'a>(
    entry: &'a CollectionEntry,
    ctx: &Ctx,
    managed: bool,
    ranks: &Ranks,
    keyring: &'a Keyring,
) -> CollectionItemOut<'a, OwnPasteOut<'a>> {
    let CollectionItemOut {
        position,
        paste_id,
        note,
        added_at,
        paste,
    } = item(entry, ctx, managed, ranks);
    CollectionItemOut {
        position,
        paste_id,
        note,
        added_at,
        paste: paste.map(|paste| OwnPasteOut {
            paste,
            keyring: keyring.of(&entry.paste.id),
        }),
    }
}

async fn show(
    State(st): State<AppState>,
    CollectionPath(id): CollectionPath,
    call: Call,
) -> Result<Response> {
    let shown = collections::show(&st, &call.ctx, &id, call.query).await?;
    let collection = &shown.page.collection;
    let owned: Vec<&PasteMeta> = if shown.owner {
        shown
            .page
            .entries
            .iter()
            .map(|entry| &entry.paste)
            .collect()
    } else {
        Vec::new()
    };
    let (ranks, keyring) = tokio::join!(
        collection_ranks(&st, [collection], &shown.page.entries),
        crate::e2e::keyring(&st, &call.ctx, &owned),
    );
    let managed = shown.owner || shown.staff;
    Ok(ok(&ShowBody {
        collection: CollectionOut::new(collection, &ranks),
        viewer: CollectionViewer {
            is_owner: shown.owner,
            is_staff: shown.staff,
            can_report: !shown.owner
                && collection.status == doxland_store::CollectionStatus::Active,
        },
        items: shown
            .page
            .entries
            .iter()
            .map(|entry| owned_item(entry, &call.ctx, managed, &ranks, &keyring))
            .collect(),
        page: shown.page.page,
        pages: shown.page.pages,
    }))
}

async fn update(
    State(st): State<AppState>,
    CollectionPath(id): CollectionPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let collection = collections::update(&st, &call.ctx, &id, &call.body).await?;
    let ranks = collection_ranks(&st, [&collection], &[]).await;
    Ok(ok(&CollectionBody {
        collection: CollectionOut::new(&collection, &ranks),
    }))
}

async fn delete(
    State(st): State<AppState>,
    CollectionPath(id): CollectionPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    collections::delete(&st, &call.ctx, &id).await?;
    Ok(no_content())
}

#[derive(Serialize)]
struct ItemBody<'a> {
    item: CollectionItemOut<'a, PasteOut<'a>>,
}

async fn add_item(
    State(st): State<AppState>,
    CollectionPath(id): CollectionPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    let entry = collections::add_item(&st, &call.ctx, &id, &call.body).await?;
    let ranks = ranks_of(&st, [&entry.paste]).await;
    Ok(created(&ItemBody {
        item: item(&entry, &call.ctx, true, &ranks),
    }))
}

async fn move_item(
    State(st): State<AppState>,
    ItemPath(id, paste): ItemPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    collections::move_item(&st, &call.ctx, &id, &paste, &call.body).await?;
    Ok(no_content())
}

async fn remove_item(
    State(st): State<AppState>,
    ItemPath(id, paste): ItemPath,
    call: Call,
) -> Result<Response> {
    call.query.finish()?;
    collections::remove_item(&st, &call.ctx, &id, &paste).await?;
    Ok(no_content())
}

fn collection_page<'a>(
    items: &'a [(Collection, Option<bool>)],
    next: Option<String>,
    ranks: &Ranks,
) -> PageOut<CollectionOut<'a>> {
    PageOut {
        items: items
            .iter()
            .map(|(collection, contains)| CollectionOut::containing(collection, *contains, ranks))
            .collect(),
        next,
    }
}

async fn my_collections(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = collections::mine(&st, &call.ctx, call.query).await?;
    let ranks = collection_ranks(&st, page.items.iter().map(|(c, _)| c), &[]).await;
    Ok(ok(&collection_page(&page.items, next, &ranks)))
}

async fn user_collections(
    State(st): State<AppState>,
    UuidPath(owner): UuidPath,
    call: Call,
) -> Result<Response> {
    let (page, next) = collections::of_user(&st, &call.ctx, UserId(owner), call.query).await?;
    let ranks = collection_ranks(&st, page.items.iter().map(|(c, _)| c), &[]).await;
    Ok(ok(&collection_page(&page.items, next, &ranks)))
}

async fn my_bookmarks(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = bookmarks::list(&st, &call.ctx, call.query).await?;
    let ranks = ranks_of(&st, page.items.iter().map(|bookmark| &bookmark.paste)).await;
    Ok(ok(&PageOut {
        items: page
            .items
            .iter()
            .map(|bookmark| BookmarkOut {
                paste_id: bookmark.paste.id.as_str(),
                created_at: bookmark.created_at,
                paste: bookmarks::still_readable(bookmark, &call.ctx)
                    .then(|| PasteOut::of(&bookmark.paste, &call.ctx, &ranks)),
            })
            .collect(),
        next,
    }))
}

#[derive(Serialize)]
struct MyAppealOut<'a> {
    #[serde(flatten)]
    appeal: AppealOut<'a>,
    paste: Option<PasteOut<'a>>,
}

async fn my_appeals(State(st): State<AppState>, call: Call) -> Result<Response> {
    let (page, next) = appeals::mine(&st, &call.ctx, call.query).await?;
    let ranks = ranks_of(
        &st,
        page.items.iter().filter_map(|(_, paste)| paste.as_ref()),
    )
    .await;
    Ok(ok(&PageOut {
        items: page
            .items
            .iter()
            .map(|(appeal, paste)| MyAppealOut {
                appeal: AppealOut::new(appeal, false),
                paste: paste
                    .as_ref()
                    .map(|meta| PasteOut::of(meta, &call.ctx, &ranks)),
            })
            .collect(),
        next,
    }))
}

#[derive(Serialize)]
struct EraseBody {
    #[serde(flatten)]
    report: EraseOut,
    done: bool,
}

#[derive(Serialize)]
struct EraseOut {
    pastes_deleted: u64,
    pastes_left: u64,
    comments_deleted: u64,
    collections_deleted: u64,
    bookmarks_deleted: u64,
    appeals_closed: u64,
    api_keys_revoked: u64,
}

async fn erase(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let report = account::erase(&st, &call.ctx, &call.body).await?;
    Ok(ok(&EraseBody {
        done: report.pastes_left == 0,
        report: EraseOut {
            pastes_deleted: report.pastes_deleted,
            pastes_left: report.pastes_left,
            comments_deleted: report.comments_deleted,
            collections_deleted: report.collections_deleted,
            bookmarks_deleted: report.bookmarks_deleted,
            appeals_closed: report.appeals_closed,
            api_keys_revoked: report.api_keys_revoked,
        },
    }))
}

#[derive(Serialize)]
struct SummaryBody {
    pastes: i64,
    saved: i64,
    collections: i64,
}

async fn my_summary(State(st): State<AppState>, call: Call) -> Result<Response> {
    call.query.finish()?;
    let summary = account::summary(&st, &call.ctx).await?;
    Ok(ok(&SummaryBody {
        pastes: summary.pastes,
        saved: summary.saved,
        collections: summary.collections,
    }))
}

#[derive(Serialize)]
struct TrendingBody<'a> {
    #[serde(serialize_with = "ser_opt")]
    computed_at: Option<time::OffsetDateTime>,
    items: Vec<TrendingItemOut<PasteOut<'a>>>,
}

async fn trending_list(State(st): State<AppState>, call: Call) -> Result<Response> {
    let page = trending::list(&st, &call.ctx, call.query).await?;
    let ranks = ranks_of(&st, page.items.iter().map(|item| &item.paste)).await;
    Ok(ok(&TrendingBody {
        computed_at: page.computed_at,
        items: page
            .items
            .iter()
            .map(|item| TrendingItemOut {
                rank: item.rank,
                score: item.score,
                uniques: item.uniques,
                paste: PasteOut::of(&item.paste, &call.ctx, &ranks),
            })
            .collect(),
    }))
}

async fn public_stats(State(st): State<AppState>, call: Call) -> Result<Response> {
    let found = stats::public(&st, &call.ctx, call.query).await?;
    Ok(ok(&PublicStatsOut::new(&found)))
}

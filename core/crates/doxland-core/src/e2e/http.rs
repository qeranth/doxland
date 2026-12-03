use std::sync::Arc;

use axum::Router;
use axum::extract::{FromRequestParts, Path, State};
use axum::response::Response;
use axum::routing::{get, put};
use doxland_e2e::{Id, dearmor, envelope_id, parse_paste};
use doxland_store::{PasteId, PasteMeta, RevisionMeta};
use http::StatusCode;
use http::request::Parts;
use serde::Serialize;

use super::{parse_envelope_id, stored};
use crate::error::{ApiError, json_response};
use crate::http::internal::{Need, guard};
use crate::model::{PasteOut, PublicPasteOut};
use crate::principal::Ctx;
use crate::service::{Call, member_access, pastes, ranks_of, traced};
use crate::state::AppState;

pub const INTERNAL_PATH: &str = "/internal/v1/pastes/{id}/e2e/{envelope_id}";
pub const PUBLIC_PATH: &str = "/api/v1/pastes/{id}/e2e/{envelope_id}";

const ATTESTATION_READS_MAX: usize = 4;

pub fn internal_routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .route(
            INTERNAL_PATH,
            guard(state, Need::AnonOrUser, get(internal_envelope)),
        )
        .route(
            super::VAULT_PATH,
            guard(state, Need::User, put(super::vault::put_entry)),
        )
}

pub fn public_routes(_state: &AppState) -> Router<AppState> {
    Router::new().route(PUBLIC_PATH, get(public_envelope))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EnvelopePath {
    id: PasteId,
    envelope: Id,
}

impl<S: Send + Sync> FromRequestParts<S> for EnvelopePath {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let Path((id, envelope)) = Path::<(String, String)>::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::not_found())?;
        let id = PasteId::parse(&id).map_err(|_| ApiError::not_found())?;
        let envelope = parse_envelope_id(&envelope).ok_or_else(ApiError::not_found)?;
        Ok(Self { id, envelope })
    }
}

#[derive(Serialize)]
struct EnvelopeBody<'a, P: Serialize> {
    paste: P,
    revision: i32,
    content: &'a str,
}

struct Found {
    meta: PasteMeta,
    revision: i32,
    content: Arc<str>,
}

async fn internal_envelope(
    State(st): State<AppState>,
    path: EnvelopePath,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let found = find(&st, &call.ctx, &path).await?;
    Ok(json_response(
        StatusCode::OK,
        &EnvelopeBody {
            paste: PasteOut::new(&found.meta, &ranks_of(&st, [&found.meta]).await),
            revision: found.revision,
            content: &found.content,
        },
    ))
}

async fn public_envelope(
    State(st): State<AppState>,
    path: EnvelopePath,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let found = find(&st, &call.ctx, &path).await?;
    Ok(json_response(
        StatusCode::OK,
        &EnvelopeBody {
            paste: PublicPasteOut::new(
                &found.meta,
                st.base_url(&call.ctx),
                &ranks_of(&st, [&found.meta]).await,
            ),
            revision: found.revision,
            content: &found.content,
        },
    ))
}

fn holds(content: &str, wanted: &Id) -> bool {
    dearmor(content).is_ok_and(|bytes| envelope_id(&bytes) == *wanted)
}

fn parent_of(content: &str) -> Option<Id> {
    let bytes = dearmor(content).ok()?;
    parse_paste(&bytes)
        .ok()
        .map(|envelope| envelope.header.parent)
}

fn verified(found: Found, wanted: &Id) -> Result<Found, ApiError> {
    if holds(&found.content, wanted) {
        Ok(found)
    } else {
        tracing::error!(
            kind = "e2e_envelope_mismatch",
            revision = found.revision,
            "stored envelope does not match its recorded id"
        );
        Err(ApiError::internal())
    }
}

async fn find(st: &AppState, ctx: &Ctx, path: &EnvelopePath) -> Result<Found, ApiError> {
    let current = pastes::content(st, ctx, &path.id).await?;
    let recorded = super::current(&current.meta)
        .flatten()
        .filter(|_| current.meta.encrypted)
        .ok_or_else(ApiError::not_found)?;
    let wanted = path.envelope;
    if recorded.id == wanted {
        return verified(
            Found {
                revision: current.meta.revision,
                content: current.content,
                meta: current.meta,
            },
            &wanted,
        );
    }
    let store = traced(st);
    let (_, revisions) = store.list_revisions(&path.id).await?;
    let live = revisions.iter().find(|revision| {
        !revision.current
            && revision.removed.is_none()
            && revision
                .e2e
                .as_ref()
                .and_then(stored)
                .is_some_and(|object| object.id == wanted)
    });
    if let Some(revision) = live {
        let read = store.read_revision(&path.id, revision.rev).await?;
        member_access(st, ctx, &read.paste).await?;
        return verified(
            Found {
                meta: read.paste,
                revision: revision.rev,
                content: read.content,
            },
            &wanted,
        );
    }
    let attested = attested_removed(
        st,
        &path.id,
        &revisions,
        (current.meta.revision, &current.content),
        &wanted,
    )
    .await?;
    if attested {
        Err(ApiError::gone("revision_removed"))
    } else {
        Err(ApiError::not_found())
    }
}

async fn attested_removed(
    st: &AppState,
    id: &PasteId,
    revisions: &[RevisionMeta],
    current: (i32, &str),
    wanted: &Id,
) -> Result<bool, ApiError> {
    let mut removed: Vec<i32> = revisions
        .iter()
        .filter(|revision| revision.removed.is_some())
        .map(|revision| revision.rev)
        .collect();
    removed.sort_unstable_by(|a, b| b.cmp(a));
    let mut reads = 0;
    for rev in removed {
        let successor = rev.saturating_add(1);
        if successor == current.0 {
            if parent_of(current.1) == Some(*wanted) {
                return Ok(true);
            }
            continue;
        }
        let readable = revisions
            .iter()
            .any(|revision| revision.rev == successor && revision.removed.is_none());
        if !readable || reads == ATTESTATION_READS_MAX {
            continue;
        }
        reads += 1;
        let read = traced(st).read_revision(id, successor).await?;
        if parent_of(&read.content) == Some(*wanted) {
            return Ok(true);
        }
    }
    Ok(false)
}

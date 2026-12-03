use axum::extract::State;
use axum::response::Response;
use axum::routing::{MethodRouter, get, post};
use doxland_store::CollectionId;
use doxland_store::social::ReactionTarget;
use http::StatusCode;

use super::V1;
use super::op::Op;
use crate::error::{ApiError, json_response};
use crate::http::public::{self as public, round3};
use crate::http::{CollectionPath, PastePath};
use crate::model::ReactionsOut;
use crate::service::{Call, discover, pastes, traced};
use crate::state::AppState;

pub enum Native {
    Route(Box<MethodRouter<AppState>>),
    Covered,
}

impl std::fmt::Debug for Native {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Native::Route(_) => "Native::Route",
            Native::Covered => "Native::Covered",
        })
    }
}

pub fn route(id: &str) -> Option<Native> {
    let found = match id {
        "health" => get(public::health),
        "openapi" => get(public::openapi),
        "listLanguages" => get(public::languages),
        "listRanks" => get(public::rank_tiers),
        "getStats" => get(round3::public_stats),
        "powChallenge" => get(public::pow_challenge),
        "getMe" => get(public::me),
        "listMyPastes" => get(public::my_pastes),
        "listPastes" => get(public::list_pastes),
        "createPaste" => post(public::create_paste),
        "getPaste" => get(public::get_paste),
        "deletePaste" => axum::routing::delete(public::delete_paste),
        "consumePaste" => post(public::consume_paste),
        "listRevisions" => get(round3::history),
        "editPaste" => post(round3::edit),
        "getRevision" => get(round3::revision),
        "removeRevision" => post(round3::revision_remove),
        "diffRevisions" => get(round3::diff),
        "listForks" => get(round3::fork_list),
        "getCollection" => get(round3::collection),
        "getTrending" => get(round3::trending_list),
        "startUpload" => post(crate::media::start_upload),
        "rawPaste" => get(public::raw),
        "rawRevision" => get(round3::raw_revision),
        "getReactions" => get(reactions),
        "streamEvents" => get(super::events::stream::stream),
        "headPaste" | "rawPasteHead" | "rawRevisionHead" | "getEnvelopeRevision" => {
            return Some(Native::Covered);
        }
        _ => return None,
    };
    Some(Native::Route(Box::new(found)))
}

pub async fn reactions(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let meta = pastes::readable(&st, &call.ctx, &id).await?;
    if discover::public_counts(&st, &meta).await?.is_none() {
        return Err(ApiError::conflict("reactions_closed"));
    }
    let keys = traced(&st).social_keys().await?;
    let state = traced(&st)
        .reactions(&keys, &ReactionTarget::Paste(id), call.ctx.user_id())
        .await?;
    Ok(json_response(StatusCode::OK, &ReactionsOut::new(&state)))
}

fn param<'a>(params: &'a [(String, String)], name: &str) -> Result<&'a str, ApiError> {
    params
        .iter()
        .find(|(known, _)| known == name)
        .map(|(_, value)| value.as_str())
        .ok_or_else(ApiError::internal)
}

pub async fn read(
    v1: &V1,
    op: &Op,
    call: Call,
    params: &[(String, String)],
) -> Result<Response, ApiError> {
    let st = State(v1.app.clone());
    match op.id {
        "getCollection" => {
            let id = CollectionId::parse(param(params, "collection")?)
                .map_err(|_| ApiError::not_found())?;
            round3::collection(st, CollectionPath(id), call).await
        }
        _ => Err(ApiError::internal()),
    }
}

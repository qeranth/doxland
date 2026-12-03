use std::collections::HashMap;

use axum::extract::State;
use axum::response::Response;
use doxland_e2e::account::{armor_entry, dearmor_entry};
use doxland_store::{PasteId, PasteMeta, UserId};
use http::StatusCode;
use serde::Serialize;
use serde_json::{Value, json};

use crate::crypto::b64url;
use crate::error::{ApiError, json_response};
use crate::http::PastePath;
use crate::json::Obj;
use crate::principal::Ctx;
use crate::ratelimit::Class;
use crate::service::{Call, limit_actor, traced};
use crate::state::AppState;

pub const VAULT_PATH: &str = "/internal/v1/pastes/{id}/vault-entry";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyringOut {
    pub vault_entry: Option<String>,
    pub e2e_root: Option<String>,
    pub vault_version: i32,
}

#[derive(Debug, Default)]
pub struct Keyring(HashMap<PasteId, KeyringOut>);

impl Keyring {
    pub fn of(&self, id: &PasteId) -> Option<&KeyringOut> {
        self.0.get(id)
    }
}

pub async fn keyring(st: &AppState, ctx: &Ctx, metas: &[&PasteMeta]) -> Keyring {
    let Some(user) = ctx.user_id() else {
        return Keyring::default();
    };
    let owned: Vec<(PasteId, [u8; 32])> = metas
        .iter()
        .filter(|meta| meta.owner_id == Some(user) && meta.encrypted)
        .filter_map(|meta| meta.e2e_root.map(|root| (meta.id.clone(), root)))
        .collect();
    keyring_of(st, user, &owned).await
}

pub async fn keyring_of(st: &AppState, user: UserId, owned: &[(PasteId, [u8; 32])]) -> Keyring {
    if owned.is_empty() {
        return Keyring::default();
    }
    let ids: Vec<PasteId> = owned.iter().map(|(id, _)| id.clone()).collect();
    let entries = match traced(st).vault_entries(user, &ids).await {
        Ok(found) => found.into_iter().collect::<HashMap<_, _>>(),
        Err(error) => {
            metrics::counter!("doxland_core_degraded_total", "part" => "keyring").increment(1);
            tracing::warn!(
                code = "vault_entries_unavailable",
                kind = error.kind(),
                "keyring entries could not be read"
            );
            HashMap::new()
        }
    };
    let mut out = HashMap::with_capacity(owned.len());
    for (id, root) in owned {
        let entry = entries.get(id);
        out.insert(
            id.clone(),
            KeyringOut {
                vault_entry: entry.and_then(|found| armor_entry(&found.entry).ok()),
                e2e_root: Some(b64url(root)),
                vault_version: entry.map_or(0, |found| found.version),
            },
        );
    }
    Keyring(out)
}

pub async fn put_entry(
    State(st): State<AppState>,
    PastePath(id): PastePath,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let user = call.ctx.user_id().ok_or_else(ApiError::forbidden)?;
    let mut obj = Obj::parse(&call.body)?;
    let entry = obj.string("entry").map(|text| {
        dearmor_entry(&text)
            .ok()
            .filter(|bytes| &bytes[..4] == b"AKE1" && bytes[4] == 1)
    });
    let version = obj
        .integer("version")
        .map(|value| i32::try_from(value).ok().filter(|value| *value >= 1));
    let mut problems = obj.finish();
    if matches!(entry, Some(None)) {
        problems.add("entry", super::INVALID);
    }
    if matches!(version, Some(None)) {
        problems.add("version", super::INVALID);
    }
    problems.check()?;
    let (Some(Some(entry)), Some(Some(version))) = (entry, version) else {
        return Err(ApiError::bad_request());
    };
    limit_actor(&st, &call.ctx, Class::PasteEdit).await?;
    let saved = traced(&st)
        .put_vault_entry(user, &id, entry.as_slice(), version)
        .await?;
    Ok(json_response(
        StatusCode::OK,
        &json!({"version": Value::from(saved)}),
    ))
}

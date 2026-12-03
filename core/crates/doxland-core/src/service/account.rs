use doxland_store::{API_KEY_NAME_MAX_CHARS, AccountSummary, ApiKey, BanSubject, NewApiKey, Owner};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::error::ApiError;
use crate::json::Obj;
use crate::principal::{Ctx, KeyPrincipal, Principal};
use crate::ratelimit::Class;
use crate::service::{ensure_not_banned, limit_actor, now, traced};
use crate::state::AppState;
use crate::tokens;
use crate::validate;

const TOUCH_INTERVAL_SECS: u64 = 60;

fn owner(ctx: &Ctx) -> Result<Owner, ApiError> {
    match &ctx.principal {
        Principal::User(user) => Ok(Owner {
            id: user.id,
            name: user.name.clone(),
        }),
        _ => Err(ApiError::forbidden()),
    }
}

pub async fn list(st: &AppState, ctx: &Ctx) -> Result<Vec<ApiKey>, ApiError> {
    let owner = owner(ctx)?;
    Ok(traced(st).list_api_keys(owner.id).await?)
}

pub async fn summary(st: &AppState, ctx: &Ctx) -> Result<AccountSummary, ApiError> {
    let owner = owner(ctx)?;
    limit_actor(st, ctx, Class::List).await?;
    Ok(traced(st).account_summary(owner.id).await?)
}

pub async fn create(
    st: &AppState,
    ctx: &Ctx,
    body: &[u8],
) -> Result<(ApiKey, Zeroizing<String>), ApiError> {
    let owner = owner(ctx)?;
    ensure_not_banned(st, ctx).await?;
    limit_actor(st, ctx, Class::ApiKeyCreate).await?;
    let mut obj = Obj::parse(body)?;
    let name = obj.string("name");
    let mut problems = obj.finish();
    let name = problems.clean(name, "name", |raw| {
        validate::text(raw, 1, API_KEY_NAME_MAX_CHARS, false)
    });
    problems.check()?;
    let name = name.ok_or_else(|| ApiError::field("name", "required"))?;
    let key = Zeroizing::new(tokens::new_api_key());
    let created = traced(st)
        .create_api_key(&NewApiKey {
            owner,
            name,
            key_hash: tokens::hash_token(&st.secrets.api_key_pepper, &key),
            prefix: tokens::api_key_prefix(&key),
        })
        .await?;
    Ok((created, key))
}

pub async fn revoke(st: &AppState, ctx: &Ctx, id: Uuid) -> Result<(), ApiError> {
    let owner = owner(ctx)?;
    traced(st).revoke_api_key(owner.id, id).await?;
    Ok(())
}

pub async fn authenticate(st: &AppState, key: &str) -> Result<Principal, ApiError> {
    if !tokens::api_key_well_formed(key) {
        return Err(ApiError::unauthorized_key());
    }
    let hash = tokens::hash_token(&st.secrets.api_key_pepper, key);
    let found = traced(st)
        .find_api_key(&hash)
        .await?
        .filter(|found| found.revoked_at.is_none())
        .ok_or_else(ApiError::unauthorized_key)?;
    let at = now();
    if traced(st)
        .active_ban(&[BanSubject::User(found.owner_id)], at)
        .await?
        .is_some()
    {
        return Err(ApiError::unauthorized_key());
    }
    let touch_key = st.valkey.key(&format!("apikey:touch:{}", found.id));
    if st
        .valkey
        .set_nx_ex("apikey_touch", &touch_key, TOUCH_INTERVAL_SECS)
        .await
        .unwrap_or(false)
        && traced(st).touch_api_key(found.id, at).await.is_err()
    {
        tracing::warn!(kind = "api_key_touch", "api key last use not recorded");
    }
    Ok(Principal::Key(KeyPrincipal {
        key_id: found.id,
        owner: Owner {
            id: found.owner_id,
            name: found.owner_name,
        },
    }))
}

pub async fn erase(
    st: &AppState,
    ctx: &Ctx,
    body: &[u8],
) -> Result<doxland_store::EraseReport, ApiError> {
    let owner = owner(ctx)?;
    if ctx.is_staff() {
        return Err(ApiError::forbidden());
    }
    limit_actor(st, ctx, Class::AccountErase).await?;
    let mut obj = Obj::parse(body)?;
    let batch = obj.integer("batch");
    let mut problems = obj.finish();
    let batch = batch.and_then(|value| {
        let parsed = u32::try_from(value)
            .ok()
            .filter(|n| (1..=doxland_store::ERASE_BATCH_MAX).contains(n));
        if parsed.is_none() {
            problems.add("batch", "invalid");
        }
        parsed
    });
    problems.check()?;
    let batch = batch.ok_or_else(|| ApiError::field("batch", "required"))?;
    let report = traced(st).erase_account(owner.id, batch).await?;
    let done = report.pastes_left == 0;
    metrics::counter!(
        "doxland_core_account_erase_total",
        "result" => if done { "done" } else { "partial" }
    )
    .increment(1);
    tracing::info!(
        code = "account_erase",
        pastes_deleted = report.pastes_deleted,
        pastes_left = report.pastes_left,
        comments_deleted = report.comments_deleted,
        collections_deleted = report.collections_deleted,
        bookmarks_deleted = report.bookmarks_deleted,
        appeals_closed = report.appeals_closed,
        api_keys_revoked = report.api_keys_revoked,
        "account erase step"
    );
    Ok(report)
}

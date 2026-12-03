use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use axum::body::{Body, HttpBody};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use doxland_store::{DbKind, StoreError, Tier, TierRule};
use http::{HeaderMap, HeaderValue, StatusCode, header};
use hyper::body::{Frame, SizeHint};
use serde::Serialize;

use crate::valkey::ValkeyError;

pub type FieldErrors = BTreeMap<String, Vec<&'static str>>;

pub const CATALOGUE: &[(&str, u16)] = &[
    ("bad_request", 400),
    ("invalid_json", 400),
    ("invalid_cursor", 400),
    ("invalid_idempotency_key", 400),
    ("credentials_conflict", 400),
    ("unauthorized", 401),
    ("forbidden", 403),
    ("banned", 403),
    ("blocked", 403),
    ("own_content", 403),
    ("not_eligible", 403),
    ("delete_token_invalid", 403),
    ("session_required", 403),
    ("topic_forbidden", 403),
    ("not_found", 404),
    ("method_not_allowed", 405),
    ("burn_confirmation_required", 409),
    ("view_confirmation_required", 409),
    ("revision_conflict", 409),
    ("idempotency_in_progress", 409),
    ("not_burn_after_read", 409),
    ("no_change", 409),
    ("not_editable", 409),
    ("not_forkable", 409),
    ("not_diffable", 409),
    ("not_embeddable", 409),
    ("not_collectable", 409),
    ("appeal_exists", 409),
    ("not_appealable", 409),
    ("envelope_revision", 409),
    ("comments_disabled", 409),
    ("duplicate_report", 409),
    ("duplicate", 409),
    ("limit_reached", 409),
    ("invalid_transition", 409),
    ("not_pinnable", 409),
    ("no_creator_ip", 409),
    ("not_scannable", 409),
    ("stale_blob", 409),
    ("reactions_closed", 409),
    ("follow_limit", 409),
    ("block_limit", 409),
    ("contest_closed", 409),
    ("contest_started", 409),
    ("contest_final", 409),
    ("entry_exists", 409),
    ("entry_limit", 409),
    ("vote_closed", 409),
    ("vote_limit", 409),
    ("not_protected", 409),
    ("version_conflict", 409),
    ("gone", 410),
    ("precondition_failed", 412),
    ("payload_too_large", 413),
    ("unsupported_media_type", 415),
    ("range_not_satisfiable", 416),
    ("validation_failed", 422),
    ("pow_invalid", 422),
    ("idempotency_key_mismatch", 422),
    ("precondition_required", 428),
    ("rate_limited", 429),
    ("idempotency_quota", 429),
    ("too_many_streams", 429),
    ("blocked_content", 451),
    ("internal", 500),
    ("service_unavailable", 503),
    ("keys_unavailable", 503),
    ("overloaded", 503),
    ("timeout", 504),
    ("photo_unavailable", 503),
    ("photo_busy", 503),
    ("media_suspended", 403),
    ("photo_storage_full", 422),
    ("upload_expired", 410),
    ("upload_range", 409),
    ("photo_limit", 429),
    ("dm_not_allowed", 403),
    ("dm_request_pending", 409),
    ("dm_devices_changed", 409),
    ("dm_state_reused", 409),
    ("dm_device_removed", 410),
    ("dm_devices_full", 409),
    ("dm_limit", 429),
    ("dm_too_long", 413),
    ("dm_no_identity", 409),
    ("dm_identity_exists", 409),
    ("dm_keys_full", 409),
    ("crew_reserved", 422),
    ("crew_tag_taken", 409),
    ("crew_tag_held", 409),
    ("crew_name_invalid", 422),
    ("crew_already_member", 409),
    ("crew_not_member", 403),
    ("crew_forbidden", 403),
    ("crew_full", 409),
    ("crew_cannot_invite", 403),
    ("crew_request_held", 409),
    ("crew_owner_must_transfer", 409),
    ("crew_create_limit", 429),
    ("crew_too_new", 403),
    ("crew_rotation_due", 409),
    ("crew_epoch_conflict", 409),
    ("crew_log_conflict", 409),
    ("crew_tag_locked", 409),
    ("crew_limit", 429),
    ("style_not_allowed", 422),
    ("today_veto_closed", 409),
    ("friend_cannot_request", 403),
    ("dm_device_conflict", 409),
    ("dm_prekey_served", 422),
    ("group_cannot_add", 403),
    ("group_rotation_due", 409),
    ("group_epoch_conflict", 409),
    ("group_devices_changed", 409),
    ("group_state_reused", 409),
    ("group_log_conflict", 409),
    ("group_state_conflict", 409),
    ("group_full", 409),
    ("group_limit", 429),
    ("groups_suspended", 403),
    ("messages_off", 503),
    ("prefetch_refused", 409),
];

pub fn catalogued(code: &str, status: StatusCode) -> bool {
    CATALOGUE
        .iter()
        .any(|(known, expected)| *known == code && *expected == status.as_u16())
}

pub const JSON_CSP: &str = "default-src 'none'; frame-ancestors 'none'";
pub const UNAVAILABLE_RETRY_SECS: u64 = 5;
pub const SEALED_RETRY_SECS: u64 = 30;
pub const OVERLOAD_RETRY_SECS: u64 = 2;
pub const MESSAGES_OFF_RETRY_SECS: u64 = 3600;

#[derive(Debug, Clone)]
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: &'static str,
    fields: Option<FieldErrors>,
    reason: Option<&'static str>,
    retry_after: Option<u32>,
    paste: Option<Box<serde_json::Value>>,
    fields_meta: Option<Box<serde_json::Value>>,
    request_id: Option<Arc<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ErrorCode(pub &'static str);

#[derive(Serialize)]
struct Envelope<'a> {
    error: ErrorBody<'a>,
}

#[derive(Serialize)]
struct ErrorBody<'a> {
    code: &'a str,
    message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    fields: Option<&'a FieldErrors>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fields_meta: Option<&'a serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    retry_after: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    paste: Option<&'a serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_id: Option<&'a str>,
}

impl ApiError {
    const fn new(status: StatusCode, code: &'static str, message: &'static str) -> ApiError {
        ApiError {
            status,
            code,
            message,
            fields: None,
            reason: None,
            retry_after: None,
            paste: None,
            fields_meta: None,
            request_id: None,
        }
    }

    pub fn coded(status: StatusCode, code: &'static str, message: &'static str) -> ApiError {
        if !catalogued(code, status) {
            metrics::counter!("doxland_core_uncatalogued_errors_total").increment(1);
            tracing::error!(
                code,
                status = status.as_u16(),
                "error code outside the catalogue"
            );
        }
        ApiError::new(status, code, message)
    }

    #[must_use]
    pub fn with_retry_after(self, seconds: u64) -> ApiError {
        self.retrying(seconds)
    }

    #[must_use]
    pub fn with_reason(mut self, reason: &'static str) -> ApiError {
        self.reason = Some(reason);
        self
    }

    #[must_use]
    pub fn with_request_id(mut self, id: &str) -> ApiError {
        self.request_id = Some(Arc::new(id.to_owned()));
        self
    }

    pub fn reason(&self) -> Option<&'static str> {
        self.reason
    }

    pub fn status(&self) -> StatusCode {
        self.status
    }

    pub fn retry_after(&self) -> Option<u64> {
        self.retry_after.map(u64::from)
    }

    fn retrying(mut self, seconds: u64) -> ApiError {
        self.retry_after = Some(u32::try_from(seconds.max(1)).unwrap_or(u32::MAX));
        self
    }

    pub fn code(&self) -> &'static str {
        self.code
    }

    pub const fn bad_request() -> ApiError {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "The request is invalid.",
        )
    }

    pub const fn invalid_json() -> ApiError {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            "The request body is not valid JSON.",
        )
    }

    pub const fn invalid_idempotency_key() -> ApiError {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_idempotency_key",
            "The idempotency key is invalid.",
        )
    }

    pub fn idempotency_in_progress() -> ApiError {
        ApiError::new(
            StatusCode::CONFLICT,
            "idempotency_in_progress",
            "A request with this idempotency key is in progress.",
        )
        .retrying(1)
    }

    pub const fn idempotency_key_mismatch() -> ApiError {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "idempotency_key_mismatch",
            "The idempotency key was used for another request.",
        )
    }

    pub const fn credentials_conflict() -> ApiError {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "credentials_conflict",
            "The request carries more than one kind of credentials.",
        )
    }

    pub const fn session_required() -> ApiError {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "session_required",
            "This operation needs a signed-in session.",
        )
    }

    pub const fn unauthorized() -> ApiError {
        ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "This operation needs credentials.",
        )
    }

    pub const fn topic_forbidden() -> ApiError {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "topic_forbidden",
            "The token does not cover this topic.",
        )
    }

    pub const fn precondition_failed() -> ApiError {
        ApiError::new(
            StatusCode::PRECONDITION_FAILED,
            "precondition_failed",
            "The resource changed since it was read.",
        )
    }

    pub const fn precondition_required() -> ApiError {
        ApiError::new(
            StatusCode::PRECONDITION_REQUIRED,
            "precondition_required",
            "This change needs If-Match with the current ETag.",
        )
    }

    pub fn idempotency_quota() -> ApiError {
        ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "idempotency_quota",
            "Too many idempotency keys are in use.",
        )
        .retrying(60)
    }

    pub fn too_many_streams(retry_after: u64) -> ApiError {
        ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_streams",
            "Too many event streams are open.",
        )
        .retrying(retry_after)
    }

    pub const fn range_not_satisfiable() -> ApiError {
        ApiError::new(
            StatusCode::RANGE_NOT_SATISFIABLE,
            "range_not_satisfiable",
            "The requested range is not satisfiable.",
        )
    }

    pub const fn invalid_cursor() -> ApiError {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_cursor",
            "The cursor is invalid.",
        )
    }

    pub const fn unauthorized_signature() -> ApiError {
        ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Request signature is invalid.",
        )
    }

    pub const fn unauthorized_key() -> ApiError {
        ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "The API key is invalid.",
        )
    }

    pub const fn forbidden() -> ApiError {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "This action is not allowed.",
        )
    }

    pub const fn banned() -> ApiError {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "banned",
            "This account or address is banned.",
        )
    }

    pub const fn delete_token_invalid() -> ApiError {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "delete_token_invalid",
            "The delete token is wrong.",
        )
    }

    pub const fn not_found() -> ApiError {
        ApiError::new(StatusCode::NOT_FOUND, "not_found", "Not found.")
    }

    pub const fn method_not_allowed() -> ApiError {
        ApiError::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "This method is not allowed here.",
        )
    }

    pub fn burn_confirmation_required(paste: serde_json::Value) -> ApiError {
        let mut error = ApiError::new(
            StatusCode::CONFLICT,
            "burn_confirmation_required",
            "This paste is destroyed when read; confirm to read it.",
        );
        error.paste = Some(Box::new(paste));
        error
    }

    pub fn view_confirmation_required(paste: serde_json::Value) -> ApiError {
        let mut error = ApiError::new(
            StatusCode::CONFLICT,
            "view_confirmation_required",
            "Opening this paste uses one of its limited views; confirm to read it.",
        );
        error.paste = Some(Box::new(paste));
        error
    }

    pub fn revision_conflict(paste: serde_json::Value) -> ApiError {
        let mut error = ApiError::new(
            StatusCode::CONFLICT,
            "revision_conflict",
            "The paste changed since this edit started.",
        );
        error.paste = Some(Box::new(paste));
        error
    }

    pub fn limit_reached(field: &str) -> ApiError {
        let mut error = ApiError::conflict("limit_reached");
        let mut fields = FieldErrors::new();
        fields.insert(field.to_owned(), vec!["too_many"]);
        error.fields = Some(fields);
        error
    }

    #[must_use]
    pub fn with_fields_meta(mut self, meta: serde_json::Value) -> ApiError {
        self.fields_meta = Some(Box::new(meta));
        self
    }

    pub fn rank_limit(field: &str) -> ApiError {
        let mut error = ApiError::conflict("limit_reached");
        let mut fields = FieldErrors::new();
        fields.insert(field.to_owned(), vec!["rank_limit"]);
        error.fields = Some(fields);
        error
    }

    pub fn refused(code: &'static str) -> ApiError {
        match code {
            "blocked" => ApiError::new(StatusCode::FORBIDDEN, "blocked", "You can't do that here."),
            "own_content" => ApiError::new(
                StatusCode::FORBIDDEN,
                "own_content",
                "You can't react to your own content.",
            ),
            "rank_required" => ApiError::rank_required(),
            "banned" => ApiError::banned(),
            _ => {
                tracing::error!(code, "unknown refusal code");
                ApiError::internal()
            }
        }
    }

    pub fn not_eligible(reason: &'static str) -> ApiError {
        let mut error = ApiError::new(
            StatusCode::FORBIDDEN,
            "not_eligible",
            "This account can't take part yet.",
        );
        error.reason = Some(reason);
        error
    }

    pub fn rank_required() -> ApiError {
        let mut error = ApiError::forbidden();
        error.reason = Some("rank_required");
        error
    }

    pub fn content_limit(limit: usize) -> ApiError {
        let mut error = ApiError::field("content", "too_long");
        error.fields_meta = Some(Box::new(serde_json::json!({"content": {"limit": limit}})));
        error
    }

    pub fn expiry_rank(tier: Tier) -> ApiError {
        let allowed: Vec<&str> = tier
            .caps()
            .expiries
            .iter()
            .map(|expiry| expiry.as_str())
            .collect();
        let mut error = ApiError::field("expiry", "rank_required");
        error.fields_meta = Some(Box::new(
            serde_json::json!({"expiry": {"allowed": allowed}}),
        ));
        error
    }

    pub fn tier_refusal(rule: TierRule, tier: Tier, content_limit: usize) -> ApiError {
        crate::ranks::refused(rule);
        match rule {
            TierRule::Content => ApiError::content_limit(content_limit),
            TierRule::Expiry => ApiError::expiry_rank(tier),
            TierRule::Revisions => ApiError::rank_limit("revisions"),
            TierRule::Collections => ApiError::rank_limit("collections"),
            TierRule::Items => ApiError::rank_limit("items"),
            TierRule::Bio | TierRule::Pins => ApiError::rank_required(),
        }
    }

    pub fn conflict(code: &'static str) -> ApiError {
        let message = match code {
            "not_burn_after_read" => "This paste is not burn after read or view limited.",
            "no_change" => "The edit changes nothing.",
            "not_editable" => "This paste cannot be edited.",
            "not_forkable" => "This paste cannot be forked.",
            "not_diffable" => "This paste cannot be compared on the server.",
            "not_embeddable" => "This paste cannot be embedded.",
            "not_collectable" => "This paste cannot be added to a collection.",
            "appeal_exists" => "This decision was already appealed.",
            "not_appealable" => "This paste has no moderation decision to appeal.",
            "revision_conflict" => "The paste changed since this edit started.",
            "envelope_revision" => "The comment is bound to another revision.",
            "comments_disabled" => "Comments are disabled for this paste.",
            "duplicate_report" => "You already reported this.",
            "duplicate" => "This entry already exists.",
            "limit_reached" => "The limit has been reached.",
            "invalid_transition" => "This change is not possible in the current state.",
            "not_pinnable" => "Only active public pastes can be pinned.",
            "no_creator_ip" => "The creator address is no longer stored.",
            "not_scannable" => "This paste cannot be scanned.",
            "stale_blob" => "The paste content has changed.",
            "reactions_closed" => "Reactions are not possible here.",
            "follow_limit" => "You follow as many accounts as allowed.",
            "block_limit" => "You blocked as many accounts as allowed.",
            "contest_closed" => "This contest is not taking entries now.",
            "contest_started" => "This contest has already started.",
            "contest_final" => "This contest is already decided.",
            "entry_exists" => "You already have an entry in this contest.",
            "entry_limit" => "You changed your entry as often as allowed.",
            "vote_closed" => "Voting is not open now.",
            "vote_limit" => "You changed your vote as often as allowed.",
            "not_protected" => "This paste is not end-to-end encrypted.",
            "version_conflict" => "This entry changed since it was read.",
            _ => {
                tracing::error!(code, "unknown conflict code");
                return ApiError::internal();
            }
        };
        ApiError::new(StatusCode::CONFLICT, code, message)
    }

    pub fn gone(reason: &'static str) -> ApiError {
        let message = if reason == "revision_removed" {
            "This revision was removed."
        } else {
            "This paste is gone."
        };
        let mut error = ApiError::new(StatusCode::GONE, "gone", message);
        error.reason = Some(reason);
        error
    }

    pub const fn payload_too_large() -> ApiError {
        ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            "The request body is too large.",
        )
    }

    pub const fn unsupported_media_type() -> ApiError {
        ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
            "The request body must be JSON.",
        )
    }

    pub fn validation(fields: FieldErrors) -> ApiError {
        let mut error = ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation_failed",
            "The request is invalid.",
        );
        if !fields.is_empty() {
            error.fields = Some(fields);
        }
        error
    }

    pub fn field(name: &str, code: &'static str) -> ApiError {
        let mut fields = FieldErrors::new();
        fields.insert(name.to_owned(), vec![code]);
        ApiError::validation(fields)
    }

    pub const fn pow_invalid() -> ApiError {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "pow_invalid",
            "The proof of work is invalid.",
        )
    }

    pub fn rate_limited(retry_after: u64) -> ApiError {
        ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "Too many requests.",
        )
        .retrying(retry_after)
    }

    pub const fn blocked_content() -> ApiError {
        ApiError::new(
            StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
            "blocked_content",
            "This content is blocked.",
        )
    }

    pub const fn internal() -> ApiError {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "An internal error occurred.",
        )
    }

    pub fn service_unavailable() -> ApiError {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "service_unavailable",
            "The service is temporarily unavailable.",
        )
        .retrying(UNAVAILABLE_RETRY_SECS)
    }

    pub fn sealed() -> ApiError {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "keys_unavailable",
            "The key service is unavailable.",
        )
        .retrying(SEALED_RETRY_SECS)
    }

    pub fn overloaded() -> ApiError {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "overloaded",
            "The service is overloaded.",
        )
        .retrying(OVERLOAD_RETRY_SECS)
    }

    pub const fn prefetch_refused() -> ApiError {
        ApiError::new(
            StatusCode::CONFLICT,
            "prefetch_refused",
            "This page can't be loaded ahead of time.",
        )
    }

    pub fn messages_off() -> ApiError {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "messages_off",
            "Messages are switched off right now.",
        )
        .retrying(MESSAGES_OFF_RETRY_SECS)
    }

    pub const fn timeout() -> ApiError {
        ApiError::new(
            StatusCode::GATEWAY_TIMEOUT,
            "timeout",
            "The request took too long.",
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let request_id = self
            .request_id
            .map(|id| Arc::from(id.as_str()))
            .or_else(crate::scope::request_id);
        let envelope = Envelope {
            error: ErrorBody {
                code: self.code,
                message: self.message,
                fields: self.fields.as_ref(),
                fields_meta: self.fields_meta.as_deref(),
                reason: self.reason,
                retry_after: self.retry_after.map(u64::from),
                paste: self.paste.as_deref(),
                request_id: request_id.as_deref(),
            },
        };
        let mut response = json_response(self.status, &envelope);
        if let Some(seconds) = self.retry_after {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        }
        response.extensions_mut().insert(ErrorCode(self.code));
        response
    }
}

fn database_error(op: &'static str, kind: DbKind, inner: &sqlx::Error) -> ApiError {
    let sqlstate = inner
        .as_database_error()
        .and_then(sqlx::error::DatabaseError::code)
        .map(|code| code.chars().take(5).collect::<String>());
    match kind {
        DbKind::Deadline => {
            metrics::counter!("doxland_core_store_deadline_total").increment(1);
            tracing::warn!(
                code = "store_statement_timeout",
                op,
                "a statement ran past its budget"
            );
            ApiError::timeout()
        }
        DbKind::Serialization | DbKind::Lock => {
            tracing::warn!(
                kind = "database",
                op,
                db_error = kind.label(),
                sqlstate = sqlstate.as_deref(),
                "transient store error"
            );
            ApiError::service_unavailable()
        }
        DbKind::Connection => {
            tracing::error!(
                kind = "database",
                op,
                db_error = kind.label(),
                sqlstate = sqlstate.as_deref(),
                "store connection error"
            );
            ApiError::service_unavailable()
        }
        DbKind::Unique | DbKind::ForeignKey | DbKind::Check | DbKind::Other => {
            tracing::error!(
                kind = "database",
                op,
                db_error = kind.label(),
                sqlstate = sqlstate.as_deref(),
                "store error"
            );
            ApiError::internal()
        }
    }
}

impl From<StoreError> for ApiError {
    fn from(error: StoreError) -> ApiError {
        match error {
            StoreError::NotFound => ApiError::not_found(),
            StoreError::Gone(reason) => ApiError::gone(reason.as_str()),
            StoreError::Conflict("id") => {
                tracing::error!(kind = "id_conflict", "store error");
                ApiError::internal()
            }
            StoreError::Conflict("idempotency_in_progress") => ApiError::idempotency_in_progress(),
            StoreError::Conflict(code) => ApiError::conflict(code),
            StoreError::BlockedContent => ApiError::blocked_content(),
            StoreError::LimitExceeded(name) => ApiError::limit_reached(name),
            StoreError::TierLimit { rule, tier } => {
                ApiError::tier_refusal(rule, tier, tier.caps().content_bytes)
            }
            StoreError::Invalid(value) => {
                tracing::warn!(
                    kind = "store_invalid",
                    value = value.0,
                    "store refused a value core accepted"
                );
                ApiError::validation(FieldErrors::new())
            }
            StoreError::RevisionRemoved => ApiError::gone("revision_removed"),
            StoreError::Refused(code) => ApiError::refused(code),
            StoreError::NotEligible(reason) => ApiError::not_eligible(reason),
            StoreError::Field { field, code } => ApiError::field(field, code),
            StoreError::Dm(error) => crate::dm::api_error(&error),
            StoreError::Crew(error) => crate::crews::api_error(&error),
            StoreError::Live(error) => crate::live::api_error(&error),
            StoreError::Style(error) => crate::styles::api_error(&error),
            StoreError::Friend(error) => crate::friends::api_error(&error),
            StoreError::Group(error) => crate::groups::api_error(&error),
            StoreError::Deadline => {
                metrics::counter!("doxland_core_store_deadline_total").increment(1);
                tracing::warn!(
                    code = "store_deadline",
                    "a store call was cut by the request deadline"
                );
                ApiError::timeout()
            }
            StoreError::CorruptBlob => {
                tracing::error!(kind = "corrupt_blob", "store error");
                ApiError::internal()
            }
            StoreError::Keys => {
                metrics::counter!("doxland_core_keys_unavailable_total").increment(1);
                ApiError::sealed()
            }
            StoreError::Database { op, kind, source } => database_error(op, kind, &source),
            StoreError::Migrate(_) => {
                tracing::error!(kind = "migrate", "store error");
                ApiError::internal()
            }
            StoreError::Blob(inner) => {
                tracing::error!(kind = "blob", io = ?inner.kind(), "store error");
                ApiError::internal()
            }
            StoreError::Media(error) => media_error(&error),
        }
    }
}

fn media_error(error: &doxland_store::media::Error) -> ApiError {
    use doxland_store::media::{Error, Refusal};
    match error {
        Error::Limit { resets } => ApiError::coded(
            StatusCode::TOO_MANY_REQUESTS,
            "photo_limit",
            "The daily photo limit is reached.",
        )
        .with_fields_meta(serde_json::json!({"resets": crate::timefmt::seconds(*resets)})),
        Error::Full { .. } | Error::Refused(Refusal::StorageFull) => ApiError::coded(
            StatusCode::UNPROCESSABLE_ENTITY,
            "photo_storage_full",
            "The photo storage of this account is full.",
        ),
        Error::Refused(Refusal::PhotoLimit) => ApiError::coded(
            StatusCode::TOO_MANY_REQUESTS,
            "photo_limit",
            "The daily photo limit is reached.",
        ),
        Error::Refused(Refusal::Suspended) => ApiError::coded(
            StatusCode::FORBIDDEN,
            "media_suspended",
            "Adding photos is suspended for this account.",
        ),
        Error::Refused(Refusal::UploadExpired) => ApiError::coded(
            StatusCode::GONE,
            "upload_expired",
            "This upload has expired.",
        ),
        Error::Refused(Refusal::UploadRange) => ApiError::coded(
            StatusCode::CONFLICT,
            "upload_range",
            "This part of the upload overlaps differently.",
        ),
        Error::Refused(Refusal::Unavailable) => ApiError::coded(
            StatusCode::SERVICE_UNAVAILABLE,
            "photo_unavailable",
            "Photos are unavailable right now.",
        )
        .with_retry_after(SEALED_RETRY_SECS),
        Error::Refused(Refusal::Stale) => ApiError::conflict("version_conflict"),
        Error::Refused(Refusal::Gone) => ApiError::not_found(),
    }
}

impl From<ValkeyError> for ApiError {
    fn from(_: ValkeyError) -> ApiError {
        ApiError::service_unavailable()
    }
}

pub fn json_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(JSON_CSP),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        http::HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
}

pub fn json_response<T: Serialize>(status: StatusCode, value: &T) -> Response {
    let (status, body) = if let Ok(body) = serde_json::to_vec(value) {
        (status, body)
    } else {
        tracing::error!(kind = "serialize", "response serialization failed");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            br#"{"error":{"code":"internal","message":"An internal error occurred."}}"#.to_vec(),
        )
    };
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    json_headers(response.headers_mut());
    response
}

#[derive(Debug, Clone, Copy, Default)]
struct Bodiless;

impl HttpBody for Bodiless {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        Poll::Ready(None)
    }

    fn is_end_stream(&self) -> bool {
        true
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::default()
    }
}

pub fn bodiless() -> Body {
    Body::new(Bodiless)
}

pub fn no_content() -> Response {
    let mut response = Response::new(bodiless());
    *response.status_mut() = StatusCode::NO_CONTENT;
    json_headers(response.headers_mut());
    response.headers_mut().remove(header::CONTENT_TYPE);
    response
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt;

    use super::*;

    async fn body_of(error: ApiError) -> (StatusCode, HeaderMap, serde_json::Value) {
        let response = error.into_response();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, headers, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn envelope_has_the_spec_shape() {
        let (status, headers, body) = body_of(ApiError::field("title", "too_long")).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            body,
            serde_json::json!({"error":{"code":"validation_failed","message":"The request is invalid.","fields":{"title":["too_long"]}}})
        );
        assert_eq!(headers[header::CONTENT_TYPE], "application/json");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(headers[header::CONTENT_SECURITY_POLICY], JSON_CSP);
        assert_eq!(headers["cross-origin-resource-policy"], "same-origin");
    }

    #[tokio::test]
    async fn dependency_failures_ask_clients_to_retry_later() {
        let (status, headers, body) = body_of(ApiError::service_unavailable()).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(headers[header::RETRY_AFTER], "5");
        assert_eq!(body["error"]["retry_after"], 5);
        let (status, headers, body) = body_of(ApiError::from(StoreError::Conflict(
            "idempotency_in_progress",
        )))
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(headers[header::RETRY_AFTER], "1");
        assert_eq!(body["error"]["code"], "idempotency_in_progress");
        let (status, _, body) = body_of(ApiError::range_not_satisfiable()).await;
        assert_eq!(status, StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(
            body,
            serde_json::json!({"error":{"code":"range_not_satisfiable","message":"The requested range is not satisfiable."}})
        );
        let response = ApiError::idempotency_key_mismatch().into_response();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            response.extensions().get::<ErrorCode>(),
            Some(&ErrorCode("idempotency_key_mismatch"))
        );
        assert_eq!(
            ApiError::invalid_idempotency_key().status(),
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn every_code_core_can_answer_is_in_the_catalogue_once() {
        let mut seen = std::collections::BTreeSet::new();
        for (code, status) in CATALOGUE {
            assert!(seen.insert(*code), "{code}");
            assert!(StatusCode::from_u16(*status).is_ok(), "{code}");
            assert!(
                code.bytes()
                    .all(|b| b.is_ascii_lowercase() || b == b'_' || b.is_ascii_digit())
            );
        }
        let constructed = [
            ApiError::bad_request(),
            ApiError::invalid_json(),
            ApiError::invalid_idempotency_key(),
            ApiError::idempotency_in_progress(),
            ApiError::idempotency_key_mismatch(),
            ApiError::range_not_satisfiable(),
            ApiError::invalid_cursor(),
            ApiError::unauthorized_signature(),
            ApiError::unauthorized_key(),
            ApiError::forbidden(),
            ApiError::banned(),
            ApiError::delete_token_invalid(),
            ApiError::not_found(),
            ApiError::method_not_allowed(),
            ApiError::burn_confirmation_required(serde_json::json!({})),
            ApiError::view_confirmation_required(serde_json::json!({})),
            ApiError::revision_conflict(serde_json::json!({})),
            ApiError::limit_reached("items"),
            ApiError::rank_limit("items"),
            ApiError::not_eligible("age"),
            ApiError::rank_required(),
            ApiError::content_limit(10),
            ApiError::gone("expired"),
            ApiError::payload_too_large(),
            ApiError::unsupported_media_type(),
            ApiError::field("title", "too_long"),
            ApiError::pow_invalid(),
            ApiError::rate_limited(1),
            ApiError::blocked_content(),
            ApiError::internal(),
            ApiError::service_unavailable(),
            ApiError::sealed(),
            ApiError::overloaded(),
            ApiError::timeout(),
            ApiError::refused("blocked"),
            ApiError::refused("own_content"),
            ApiError::prefetch_refused(),
            ApiError::messages_off(),
        ];
        for error in constructed {
            assert!(catalogued(error.code(), error.status()), "{}", error.code());
        }
        for code in [
            "not_burn_after_read",
            "no_change",
            "not_editable",
            "not_forkable",
            "not_diffable",
            "not_embeddable",
            "not_collectable",
            "appeal_exists",
            "not_appealable",
            "revision_conflict",
            "envelope_revision",
            "comments_disabled",
            "duplicate_report",
            "duplicate",
            "limit_reached",
            "invalid_transition",
            "not_pinnable",
            "no_creator_ip",
            "not_scannable",
            "stale_blob",
            "reactions_closed",
            "follow_limit",
            "block_limit",
            "contest_closed",
            "contest_started",
            "contest_final",
            "entry_exists",
            "entry_limit",
            "vote_closed",
            "vote_limit",
            "not_protected",
            "version_conflict",
        ] {
            let error = ApiError::conflict(code);
            assert_eq!(error.code(), code);
            assert!(catalogued(code, error.status()), "{code}");
        }
        assert_eq!(ApiError::conflict("unknown_code").code(), "internal");
        let coded = ApiError::coded(StatusCode::CONFLICT, "crew_full", "The crew is full.");
        assert_eq!(
            (coded.code(), coded.status()),
            ("crew_full", StatusCode::CONFLICT)
        );
        assert!(!catalogued("crew_full", StatusCode::FORBIDDEN));
    }

    #[test]
    fn round_ten_codes_are_catalogued() {
        for error in [
            ApiError::credentials_conflict(),
            ApiError::session_required(),
            ApiError::unauthorized(),
            ApiError::topic_forbidden(),
            ApiError::precondition_failed(),
            ApiError::precondition_required(),
            ApiError::idempotency_quota(),
            ApiError::too_many_streams(3),
        ] {
            assert!(catalogued(error.code(), error.status()), "{}", error.code());
        }
    }

    #[tokio::test]
    async fn envelopes_carry_the_request_id_of_their_scope() {
        let (_, _, body) = body_of(ApiError::not_found().with_request_id("req-0001-abcd")).await;
        assert_eq!(body["error"]["request_id"], "req-0001-abcd");
        let scope = crate::scope::Scope::new(
            std::time::Duration::from_secs(1),
            crate::trace::SpanContext::root(false),
            &http::Method::GET,
        )
        .with_request_id("scoped-request-1");
        let body =
            crate::scope::enter(scope, async { body_of(ApiError::forbidden()).await.2 }).await;
        assert_eq!(body["error"]["request_id"], "scoped-request-1");
        let (_, headers, body) = body_of(ApiError::too_many_streams(4)).await;
        assert_eq!(headers[header::RETRY_AFTER], "4");
        assert_eq!(body["error"]["code"], "too_many_streams");
        let (status, _, body) = body_of(ApiError::precondition_required()).await;
        assert_eq!(status, StatusCode::PRECONDITION_REQUIRED);
        assert_eq!(body["error"]["code"], "precondition_required");
    }

    #[tokio::test]
    async fn back_pressure_tells_clients_when_to_retry() {
        let (status, headers, body) = body_of(ApiError::overloaded()).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(headers[header::RETRY_AFTER], "2");
        assert_eq!(body["error"]["retry_after"], 2);
    }

    #[tokio::test]
    async fn a_sealed_key_service_has_its_own_code() {
        let (status, headers, body) = body_of(ApiError::sealed()).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["error"]["code"], "keys_unavailable");
        assert_eq!(headers[header::RETRY_AFTER], "30");
    }

    #[tokio::test]
    async fn bodiless_responses_never_claim_a_length() {
        let response = no_content();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(response.body().size_hint().exact(), None);
        assert!(response.headers().get(header::CONTENT_TYPE).is_none());
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert!(bytes.is_empty());
    }

    #[tokio::test]
    async fn rate_limited_carries_retry_after() {
        let (status, headers, body) = body_of(ApiError::rate_limited(7)).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(headers[header::RETRY_AFTER], "7");
        assert_eq!(body["error"]["retry_after"], 7);
    }

    #[tokio::test]
    async fn store_errors_never_leak_details() {
        let (status, _, body) = body_of(ApiError::from(StoreError::Blob(std::io::Error::other(
            "/secret/path/abc.zst",
        ))))
        .await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(!body.to_string().contains("secret"));
        let (status, _, body) = body_of(ApiError::from(StoreError::Gone(
            doxland_store::TombstoneReason::Burned,
        )))
        .await;
        assert_eq!(status, StatusCode::GONE);
        assert_eq!(body["error"]["reason"], "burned");
        let (status, _, _) = body_of(ApiError::from(StoreError::Conflict("id"))).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[tokio::test]
    async fn round_three_store_errors_have_their_api_codes() {
        let (status, _, body) = body_of(ApiError::from(StoreError::Deadline)).await;
        assert_eq!(status, StatusCode::GATEWAY_TIMEOUT);
        assert_eq!(body["error"]["code"], "timeout");
        let (status, _, body) = body_of(ApiError::from(StoreError::RevisionRemoved)).await;
        assert_eq!(status, StatusCode::GONE);
        assert_eq!(body["error"]["reason"], "revision_removed");
        for name in ["revisions", "collections", "collection_items", "bookmarks"] {
            let (status, _, body) = body_of(ApiError::from(StoreError::LimitExceeded(name))).await;
            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(body["error"]["code"], "limit_reached");
            assert_eq!(
                body["error"]["fields"][name],
                serde_json::json!(["too_many"])
            );
        }
        for code in [
            "no_change",
            "not_editable",
            "not_forkable",
            "not_diffable",
            "not_embeddable",
            "not_collectable",
            "appeal_exists",
            "not_appealable",
        ] {
            assert_eq!(ApiError::conflict(code).code(), code);
            assert_eq!(ApiError::conflict(code).status(), StatusCode::CONFLICT);
        }
        let (status, _, body) = body_of(ApiError::revision_conflict(
            serde_json::json!({"revision": 4}),
        ))
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["paste"]["revision"], 4);
        let (_, _, body) =
            body_of(ApiError::view_confirmation_required(serde_json::json!({}))).await;
        assert_eq!(body["error"]["code"], "view_confirmation_required");
    }

    #[tokio::test]
    async fn media_refusals_have_their_catalogued_answers() {
        use doxland_store::media::{Error, Refusal};
        let resets = time::macros::datetime!(2026-11-09 00:00 UTC);
        let cases = [
            (
                Error::Limit { resets },
                StatusCode::TOO_MANY_REQUESTS,
                "photo_limit",
            ),
            (
                Error::Full { used: 9, max: 8 },
                StatusCode::UNPROCESSABLE_ENTITY,
                "photo_storage_full",
            ),
            (
                Error::Refused(Refusal::Suspended),
                StatusCode::FORBIDDEN,
                "media_suspended",
            ),
            (
                Error::Refused(Refusal::PhotoLimit),
                StatusCode::TOO_MANY_REQUESTS,
                "photo_limit",
            ),
            (
                Error::Refused(Refusal::StorageFull),
                StatusCode::UNPROCESSABLE_ENTITY,
                "photo_storage_full",
            ),
            (
                Error::Refused(Refusal::UploadExpired),
                StatusCode::GONE,
                "upload_expired",
            ),
            (
                Error::Refused(Refusal::UploadRange),
                StatusCode::CONFLICT,
                "upload_range",
            ),
            (
                Error::Refused(Refusal::Unavailable),
                StatusCode::SERVICE_UNAVAILABLE,
                "photo_unavailable",
            ),
            (
                Error::Refused(Refusal::Stale),
                StatusCode::CONFLICT,
                "version_conflict",
            ),
            (
                Error::Refused(Refusal::Gone),
                StatusCode::NOT_FOUND,
                "not_found",
            ),
        ];
        for (error, status, code) in cases {
            let (got, _, body) = body_of(ApiError::from(StoreError::Media(error))).await;
            assert_eq!((got, body["error"]["code"].as_str()), (status, Some(code)));
            assert!(catalogued(code, status), "{code}");
        }
        let (_, headers, body) =
            body_of(ApiError::from(StoreError::Media(Error::Limit { resets }))).await;
        assert_eq!(
            body["error"]["fields_meta"]["resets"],
            "2026-11-09T00:00:00Z"
        );
        assert!(headers.get(header::RETRY_AFTER).is_none());
    }
}

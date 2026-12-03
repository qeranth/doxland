use std::collections::BTreeSet;
use std::time::Duration;

use doxland_store::{
    CommentModAction, CommentStatus, FlagStatus, ModActor, PasteId, PasteModAction, PasteStatus,
    REASON_MAX_CHARS, ReportStatus, StoreError,
};
use serde::Serialize;
use uuid::Uuid;

use crate::error::{ApiError, FieldErrors};
use crate::json::Obj;
use crate::principal::Ctx;
use crate::ratelimit::{self, Class};
use crate::scope;
use crate::service::moderation;
use crate::service::{changed, is_expired, now, subject, traced};
use crate::state::AppState;
use crate::validate;

pub const TARGETS_MAX: usize = 100;
pub const DEADLINE_RESERVE: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    PasteHide,
    PasteRemove,
    PasteRestore,
    PastePurge,
    CommentHide,
    ReportResolve,
    ReportDismiss,
    FlagConfirm,
    FlagDismiss,
}

const ACTIONS: [(&str, Action); 9] = [
    ("paste.hide", Action::PasteHide),
    ("paste.remove", Action::PasteRemove),
    ("paste.restore", Action::PasteRestore),
    ("paste.purge", Action::PastePurge),
    ("comment.hide", Action::CommentHide),
    ("report.resolve", Action::ReportResolve),
    ("report.dismiss", Action::ReportDismiss),
    ("flag.confirm", Action::FlagConfirm),
    ("flag.dismiss", Action::FlagDismiss),
];

impl Action {
    pub fn parse(raw: &str) -> Option<Action> {
        ACTIONS
            .iter()
            .find(|(name, _)| *name == raw)
            .map(|(_, action)| *action)
    }

    pub fn as_str(self) -> &'static str {
        ACTIONS
            .iter()
            .find(|(_, action)| *action == self)
            .map_or("unknown", |(name, _)| name)
    }

    fn on_pastes(self) -> bool {
        matches!(
            self,
            Action::PasteHide | Action::PasteRemove | Action::PasteRestore | Action::PastePurge
        )
    }

    fn takes_reason(self) -> bool {
        self.on_pastes() || self == Action::CommentHide
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Paste(PasteId),
    Row(Uuid),
}

impl Target {
    pub fn text(&self) -> String {
        match self {
            Target::Paste(id) => id.as_str().to_owned(),
            Target::Row(id) => id.hyphenated().to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Applied,
    WouldApply,
    Skipped,
}

#[derive(Debug, Serialize)]
pub struct TargetResult {
    pub target: String,
    pub outcome: Outcome,
    pub code: Option<&'static str>,
}

#[derive(Debug, Serialize)]
pub struct BulkResult {
    pub bulk_id: Uuid,
    pub action: &'static str,
    pub dry_run: bool,
    pub results: Vec<TargetResult>,
    pub applied: usize,
    pub skipped: usize,
}

#[derive(Debug)]
struct Request {
    action: Action,
    targets: Vec<Target>,
    text: String,
    dry_run: bool,
}

fn parse_targets(action: Action, raw: Vec<serde_json::Value>) -> Option<Vec<Target>> {
    if raw.is_empty() || raw.len() > TARGETS_MAX {
        return None;
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(raw.len());
    for value in raw {
        let text = value.as_str()?;
        if !seen.insert(text.to_owned()) {
            return None;
        }
        out.push(if action.on_pastes() {
            Target::Paste(PasteId::parse(text).ok()?)
        } else {
            Target::Row(validate::lowercase_uuid(text)?)
        });
    }
    Some(out)
}

fn parse(body: &[u8]) -> Result<Request, ApiError> {
    let mut obj = Obj::parse(body)?;
    let action = obj.string("action");
    let targets = obj.array("targets");
    let reason = obj.nullable_string("reason");
    let note = obj.nullable_string("note");
    let dry_run = obj.boolean("dry_run");
    let mut problems = obj.finish();
    let action = problems.parse(action, "action", "invalid", Action::parse);
    let targets = match (action, targets) {
        (Some(action), Some(raw)) => {
            let parsed = parse_targets(action, raw);
            if parsed.is_none() {
                problems.add("targets", "invalid");
            }
            parsed
        }
        _ => None,
    };
    let text = match (action, reason, note) {
        (Some(action), Some(reason), Some(note)) if action.takes_reason() => match (reason, note) {
            (Some(reason), None) => problems.clean(Some(reason), "reason", |raw| {
                validate::text(raw, 1, REASON_MAX_CHARS, true)
            }),
            (None, _) => {
                problems.add("reason", "required");
                None
            }
            (Some(_), Some(_)) => {
                problems.add("note", "invalid");
                None
            }
        },
        (Some(_), Some(reason), Some(note)) => {
            if reason.is_some() {
                problems.add("reason", "invalid");
                None
            } else {
                problems.clean(Some(note.unwrap_or_default()), "note", |raw| {
                    validate::text(raw, 0, REASON_MAX_CHARS, true)
                })
            }
        }
        _ => None,
    };
    problems.check()?;
    match (action, targets, text, dry_run) {
        (Some(action), Some(targets), Some(text), Some(dry_run)) => Ok(Request {
            action,
            targets,
            text,
            dry_run,
        }),
        _ => Err(ApiError::validation(FieldErrors::new())),
    }
}

fn paste_action(action: Action) -> Option<PasteModAction> {
    match action {
        Action::PasteHide => Some(PasteModAction::Hide),
        Action::PasteRemove => Some(PasteModAction::Remove),
        Action::PasteRestore => Some(PasteModAction::Restore),
        Action::PastePurge => Some(PasteModAction::Purge),
        _ => None,
    }
}

fn paste_allows(action: PasteModAction, status: PasteStatus) -> bool {
    matches!(
        (action, status),
        (PasteModAction::Hide, PasteStatus::Active)
            | (
                PasteModAction::Remove,
                PasteStatus::Active | PasteStatus::Hidden
            )
            | (
                PasteModAction::Restore,
                PasteStatus::Hidden | PasteStatus::Removed
            )
            | (
                PasteModAction::Purge,
                PasteStatus::Active | PasteStatus::Hidden | PasteStatus::Removed
            )
    )
}

fn store_code(error: &StoreError) -> Option<&'static str> {
    match error {
        StoreError::NotFound => Some("not_found"),
        StoreError::Gone(_) => Some("gone"),
        StoreError::Conflict("invalid_transition") => Some("invalid_transition"),
        StoreError::Deadline => Some("deadline"),
        _ => None,
    }
}

fn settled(result: Result<(), StoreError>) -> Result<Option<&'static str>, ApiError> {
    match result {
        Ok(()) => Ok(None),
        Err(error) => match store_code(&error) {
            Some(code) => Ok(Some(code)),
            None => Err(error.into()),
        },
    }
}

async fn predict(
    st: &AppState,
    action: Action,
    target: &Target,
) -> Result<Option<&'static str>, ApiError> {
    let store = traced(st);
    let allowed = match (target, paste_action(action)) {
        (Target::Paste(id), Some(paste)) => match store.get_paste(id).await {
            Ok(meta) if meta.status == PasteStatus::Deleted => return Ok(Some("gone")),
            Ok(meta) => {
                let expired_restore = paste == PasteModAction::Restore && is_expired(&meta, now());
                paste_allows(paste, meta.status) && !expired_restore
            }
            Err(error) => return settled(Err(error)),
        },
        (Target::Row(id), None) => match action {
            Action::CommentHide => match store.get_comment(*id).await {
                Ok(comment) => comment.status == CommentStatus::Visible,
                Err(error) => return settled(Err(error)),
            },
            Action::ReportResolve | Action::ReportDismiss => match store.get_report(*id).await {
                Ok(report) => report.status == ReportStatus::Open,
                Err(error) => return settled(Err(error)),
            },
            Action::FlagConfirm | Action::FlagDismiss => match store.get_scan_flag(*id).await {
                Ok(flag) => flag.status == FlagStatus::Open,
                Err(error) => return settled(Err(error)),
            },
            _ => false,
        },
        _ => false,
    };
    Ok((!allowed).then_some("invalid_transition"))
}

async fn apply_one(
    st: &AppState,
    actor: &ModActor,
    action: Action,
    target: &Target,
    text: &str,
) -> Result<Option<&'static str>, ApiError> {
    let store = traced(st);
    match (target, paste_action(action)) {
        (Target::Paste(id), Some(paste)) => {
            if paste == PasteModAction::Restore
                && let Ok(meta) = store.get_paste(id).await
                && is_expired(&meta, now())
            {
                return Ok(Some("invalid_transition"));
            }
            let result = store.moderate_paste(id, paste, actor, text).await;
            changed(st, id).await;
            settled(result.map(|_| ()))
        }
        (Target::Row(id), None) => {
            let result = match action {
                Action::CommentHide => store
                    .moderate_comment(*id, CommentModAction::Hide, actor, text)
                    .await
                    .map(|_| ()),
                Action::ReportResolve => store
                    .resolve_report(*id, ReportStatus::Resolved, text, actor)
                    .await
                    .map(|_| ()),
                Action::ReportDismiss => store
                    .resolve_report(*id, ReportStatus::Dismissed, text, actor)
                    .await
                    .map(|_| ()),
                Action::FlagConfirm => store
                    .resolve_scan_flag(*id, FlagStatus::Confirmed, text, actor)
                    .await
                    .map(|_| ()),
                Action::FlagDismiss => store
                    .resolve_scan_flag(*id, FlagStatus::Dismissed, text, actor)
                    .await
                    .map(|_| ()),
                _ => return Ok(Some("invalid_transition")),
            };
            settled(result)
        }
        _ => Ok(Some("invalid_transition")),
    }
}

fn near_deadline() -> bool {
    scope::remaining().is_some_and(|left| left < DEADLINE_RESERVE)
}

pub async fn run(st: &AppState, ctx: &Ctx, body: &[u8]) -> Result<BulkResult, ApiError> {
    let request = parse(body)?;
    let mut actor = if request.action == Action::PastePurge {
        moderation::admin(ctx)?
    } else {
        moderation::actor(ctx)?
    };
    let extra = u32::try_from(request.targets.len().saturating_sub(1)).unwrap_or(u32::MAX);
    if extra > 0 {
        let charged = ratelimit::check_cost(
            crate::service::limiter(st, ctx, Class::Mod, &subject(ctx)?).await,
            Class::Mod,
            &subject(ctx)?,
            extra,
        )
        .await;
        match charged {
            Ok(state) => ctx.rate.record(state),
            Err((error, state)) => {
                ctx.rate.record(state);
                return Err(error);
            }
        }
    }
    let bulk_id = Uuid::now_v7();
    actor.bulk_id = Some(bulk_id);
    let mut results = Vec::with_capacity(request.targets.len());
    for target in &request.targets {
        let code = if near_deadline() {
            Some("deadline")
        } else if request.dry_run {
            predict(st, request.action, target).await?
        } else {
            apply_one(st, &actor, request.action, target, &request.text).await?
        };
        let outcome = match (code, request.dry_run) {
            (Some(_), _) => Outcome::Skipped,
            (None, true) => Outcome::WouldApply,
            (None, false) => Outcome::Applied,
        };
        metrics::counter!(
            "doxland_core_bulk_targets_total",
            "action" => request.action.as_str(),
            "outcome" => match outcome {
                Outcome::Applied => "applied",
                Outcome::WouldApply => "would_apply",
                Outcome::Skipped => "skipped",
            }
        )
        .increment(1);
        results.push(TargetResult {
            target: target.text(),
            outcome,
            code,
        });
    }
    let skipped = results
        .iter()
        .filter(|result| result.outcome == Outcome::Skipped)
        .count();
    let applied = results.len() - skipped;
    if !request.dry_run {
        tracing::info!(
            code = "bulk_apply",
            bulk_id = %bulk_id,
            action = request.action.as_str(),
            applied,
            skipped,
            "bulk action applied"
        );
    }
    Ok(BulkResult {
        bulk_id,
        action: request.action.as_str(),
        dry_run: request.dry_run,
        results,
        applied,
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(action: &str, targets: &str, reason: &str, note: &str) -> String {
        format!(
            r#"{{"action":"{action}","targets":{targets},"reason":{reason},"note":{note},"dry_run":true}}"#
        )
    }

    #[test]
    fn actions_round_trip() {
        for (name, action) in ACTIONS {
            assert_eq!(Action::parse(name), Some(action));
            assert_eq!(action.as_str(), name);
        }
        assert_eq!(Action::parse("paste.delete"), None);
    }

    #[test]
    fn bodies_are_validated_per_action_kind() {
        let ok = parse(body("paste.hide", r#"["Ab3dE5gH9jK1"]"#, r#""spam""#, "null").as_bytes())
            .unwrap();
        assert_eq!(ok.targets.len(), 1);
        let note = parse(
            body(
                "report.resolve",
                r#"["0192f000-0000-7000-8000-000000000000"]"#,
                "null",
                r#""done""#,
            )
            .as_bytes(),
        )
        .unwrap();
        assert_eq!(note.text, "done");
        let ids: Vec<String> = (0..101).map(|i| format!("\"Ab3dE5gH9j{i:02}\"")).collect();
        for bad in [
            body("paste.hide", "[]", r#""x""#, "null"),
            body(
                "paste.hide",
                &format!("[{}]", ids.join(",")),
                r#""x""#,
                "null",
            ),
            body(
                "paste.hide",
                r#"["Ab3dE5gH9jK1","Ab3dE5gH9jK1"]"#,
                r#""x""#,
                "null",
            ),
            body(
                "paste.hide",
                r#"["0192f000-0000-7000-8000-000000000000"]"#,
                r#""x""#,
                "null",
            ),
            body("comment.hide", r#"["Ab3dE5gH9jK1"]"#, r#""x""#, "null"),
            body("paste.hide", r#"["Ab3dE5gH9jK1"]"#, "null", "null"),
            body("paste.hide", r#"["Ab3dE5gH9jK1"]"#, r#""x""#, r#""y""#),
            body(
                "report.resolve",
                r#"["0192f000-0000-7000-8000-000000000000"]"#,
                r#""x""#,
                "null",
            ),
            body("paste.nuke", r#"["Ab3dE5gH9jK1"]"#, r#""x""#, "null"),
        ] {
            assert!(parse(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn predicted_transitions_match_the_store() {
        assert!(paste_allows(PasteModAction::Hide, PasteStatus::Active));
        assert!(!paste_allows(PasteModAction::Hide, PasteStatus::Hidden));
        assert!(paste_allows(PasteModAction::Remove, PasteStatus::Hidden));
        assert!(paste_allows(PasteModAction::Restore, PasteStatus::Removed));
        assert!(!paste_allows(PasteModAction::Restore, PasteStatus::Active));
        assert!(!paste_allows(PasteModAction::Purge, PasteStatus::Deleted));
    }
}

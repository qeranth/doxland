use doxland_store::{Job, JobState, Page};

use crate::error::ApiError;
use crate::principal::Ctx;
use crate::service::moderation::admin;
use crate::service::{QueryParams, next_cursor, page_request, traced};
use crate::state::AppState;

pub const LISTED: [JobState; 3] = [JobState::Dead, JobState::Queued, JobState::Running];

pub fn listed_state(raw: Option<&str>) -> Result<JobState, ApiError> {
    match raw {
        None => Ok(JobState::Dead),
        Some(value) => JobState::parse(value)
            .ok()
            .filter(|state| LISTED.contains(state))
            .ok_or_else(ApiError::bad_request),
    }
}

pub fn purpose(state: JobState) -> String {
    format!("jobs:{}", state.as_str())
}

pub async fn list(
    st: &AppState,
    ctx: &Ctx,
    mut query: QueryParams,
) -> Result<(Page<Job>, Option<String>), ApiError> {
    admin(ctx)?;
    let state = listed_state(query.take("state").as_deref())?;
    let purpose = purpose(state);
    let page = page_request(st, &mut query, &purpose, 50)?;
    query.finish()?;
    let result = traced(st).list_jobs(state, &page).await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

pub async fn retry(st: &AppState, ctx: &Ctx, id: i64) -> Result<Job, ApiError> {
    let actor = admin(ctx)?;
    let job = traced(st).retry_job(id, &actor).await?;
    metrics::counter!("doxland_core_job_retries_total").increment(1);
    tracing::info!(
        kind = "job_retry_requested",
        job_id = id,
        job = job.kind.as_str(),
        "dead job queued again by an admin"
    );
    Ok(job)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_states_are_accepted() {
        assert_eq!(listed_state(None).unwrap(), JobState::Dead);
        assert_eq!(listed_state(Some("queued")).unwrap(), JobState::Queued);
        assert_eq!(listed_state(Some("running")).unwrap(), JobState::Running);
        assert_eq!(listed_state(Some("dead")).unwrap(), JobState::Dead);
        for bad in ["done", "", "DEAD", "all"] {
            assert!(listed_state(Some(bad)).is_err(), "{bad}");
        }
        assert_eq!(purpose(JobState::Dead), "jobs:dead");
    }
}

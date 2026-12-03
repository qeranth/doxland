use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use axum::body::{Body, HttpBody};
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use hyper::body::{Frame, SizeHint};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::error::ApiError;
use crate::http::LogInfo;
use crate::state::AppState;

pub const UNIT_BYTES: u64 = 64 * 1024;
pub const TOTAL_UNITS: u32 = 8192;
pub const SUBJECT_UNITS: u32 = 1024;
const SHARED_SUBJECT: &str = "-";

#[derive(Debug)]
pub struct ResponseBudget {
    total: Arc<Semaphore>,
    subjects: Mutex<HashMap<String, u32>>,
    subject_units: u32,
}

impl Default for ResponseBudget {
    fn default() -> ResponseBudget {
        ResponseBudget::new(TOTAL_UNITS, SUBJECT_UNITS)
    }
}

impl ResponseBudget {
    pub fn new(total_units: u32, subject_units: u32) -> ResponseBudget {
        ResponseBudget {
            total: Arc::new(Semaphore::new(
                usize::try_from(total_units).unwrap_or(usize::MAX),
            )),
            subjects: Mutex::new(HashMap::new()),
            subject_units,
        }
    }

    pub fn available_units(&self) -> usize {
        self.total.available_permits()
    }

    pub fn subject_units(&self, subject: &str) -> u32 {
        self.subjects
            .lock()
            .map_or(0, |subjects| subjects.get(subject).copied().unwrap_or(0))
    }

    pub fn units_for(bytes: u64) -> u32 {
        u32::try_from(bytes.div_ceil(UNIT_BYTES)).unwrap_or(u32::MAX)
    }

    pub fn reserve(self: &Arc<Self>, subject: &str, units: u32) -> Option<Reservation> {
        let mut subjects = self.subjects.lock().ok()?;
        let held = subjects.get(subject).copied().unwrap_or(0);
        let after = held
            .checked_add(units)
            .filter(|n| *n <= self.subject_units)?;
        let permit = Arc::clone(&self.total).try_acquire_many_owned(units).ok()?;
        subjects.insert(subject.to_owned(), after);
        Some(Reservation {
            budget: Arc::clone(self),
            subject: subject.to_owned(),
            units,
            _permit: permit,
        })
    }
}

#[derive(Debug)]
pub struct Reservation {
    budget: Arc<ResponseBudget>,
    subject: String,
    units: u32,
    _permit: OwnedSemaphorePermit,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Ok(mut subjects) = self.budget.subjects.lock()
            && let Some(held) = subjects.get_mut(&self.subject)
        {
            *held = held.saturating_sub(self.units);
            if *held == 0 {
                subjects.remove(&self.subject);
            }
        }
    }
}

struct Budgeted {
    body: Body,
    _reservation: Reservation,
}

impl HttpBody for Budgeted {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        Pin::new(&mut self.get_mut().body).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

fn subject(response: &Response) -> &str {
    response
        .extensions()
        .get::<LogInfo>()
        .map_or(SHARED_SUBJECT, |info| {
            info.user_id
                .as_deref()
                .or(info.ip.as_deref())
                .unwrap_or(info.actor)
        })
}

pub async fn budget(State(st): State<AppState>, request: Request, next: Next) -> Response {
    let response = next.run(request).await;
    let Some(size) = response.body().size_hint().exact() else {
        return response;
    };
    if size <= UNIT_BYTES {
        return response;
    }
    let units = ResponseBudget::units_for(size);
    let Some(reservation) = st.response_budget.reserve(subject(&response), units) else {
        tracing::warn!(
            kind = "response_budget",
            "response refused, in-flight response budget exhausted"
        );
        return ApiError::overloaded().into_response();
    };
    let (parts, body) = response.into_parts();
    Response::from_parts(
        parts,
        Body::new(Budgeted {
            body,
            _reservation: reservation,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reservations_are_bounded_per_subject_and_in_total() {
        let budget = Arc::new(ResponseBudget::new(10, 6));
        let first = budget.reserve("a", 4).unwrap();
        assert!(budget.reserve("a", 3).is_none());
        let second = budget.reserve("a", 2).unwrap();
        assert_eq!(budget.subject_units("a"), 6);
        let other = budget.reserve("b", 4).unwrap();
        assert_eq!(budget.available_units(), 0);
        assert!(budget.reserve("c", 1).is_none());
        drop(first);
        assert_eq!(budget.subject_units("a"), 2);
        assert_eq!(budget.available_units(), 4);
        assert!(budget.reserve("c", 4).is_some());
        drop(second);
        drop(other);
        assert_eq!(budget.subject_units("a"), 0);
        assert_eq!(budget.subject_units("b"), 0);
        assert_eq!(budget.available_units(), 10);
        assert!(budget.reserve("a", 7).is_none());
        assert!(budget.reserve("a", u32::MAX).is_none());
    }

    #[test]
    fn units_round_up() {
        assert_eq!(ResponseBudget::units_for(1), 1);
        assert_eq!(ResponseBudget::units_for(UNIT_BYTES), 1);
        assert_eq!(ResponseBudget::units_for(UNIT_BYTES + 1), 2);
        assert_eq!(ResponseBudget::units_for(u64::MAX), u32::MAX);
    }

    #[test]
    fn default_budget_holds_the_largest_responses() {
        let budget = ResponseBudget::default();
        let largest = ResponseBudget::units_for(26 * 1024 * 1024);
        assert!(largest <= budget.subject_units);
        assert!(budget.subject_units <= TOTAL_UNITS);
    }
}

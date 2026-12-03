use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use http::{HeaderMap, Method};

use crate::trace::SpanContext;

pub const DEADLINE_HEADER: &str = "x-doxland-deadline";
pub const DEFAULT_BUDGET: Duration = Duration::from_secs(30);
pub const MIN_BUDGET_MS: u64 = 50;
pub const MAX_BUDGET_MS: u64 = 30_000;
const DEADLINE_MAX_DIGITS: usize = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Expired;

pub fn unix_millis(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH).map_or(0, |elapsed| {
        u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
    })
}

pub fn parse_deadline(value: &str) -> Option<u64> {
    let canonical = !value.is_empty()
        && value.len() <= DEADLINE_MAX_DIGITS
        && value.bytes().all(|b| b.is_ascii_digit())
        && !value.starts_with('0');
    canonical.then(|| value.parse::<u64>().ok()).flatten()
}

pub fn budget(headers: &HeaderMap, trusted: bool, now_ms: u64) -> Result<Duration, Expired> {
    if !trusted {
        return Ok(DEFAULT_BUDGET);
    }
    let mut values = headers.get_all(DEADLINE_HEADER).iter();
    let (Some(first), None) = (values.next(), values.next()) else {
        return Ok(DEFAULT_BUDGET);
    };
    let Some(deadline) = first.to_str().ok().and_then(parse_deadline) else {
        return Ok(DEFAULT_BUDGET);
    };
    if deadline < now_ms {
        return Err(Expired);
    }
    Ok(Duration::from_millis(
        (deadline - now_ms).clamp(MIN_BUDGET_MS, MAX_BUDGET_MS),
    ))
}

#[derive(Debug, Clone)]
pub struct Scope {
    pub deadline: Instant,
    pub trace: SpanContext,
    pub read_only: bool,
    pub request_id: Option<Arc<str>>,
}

impl Scope {
    pub fn new(budget: Duration, trace: SpanContext, method: &Method) -> Scope {
        Scope {
            deadline: Instant::now() + budget,
            trace,
            read_only: matches!(*method, Method::GET | Method::HEAD),
            request_id: None,
        }
    }

    #[must_use]
    pub fn with_request_id(mut self, id: &str) -> Scope {
        self.request_id = Some(Arc::from(id));
        self
    }

    pub fn background(budget: Duration, trace: SpanContext) -> Scope {
        Scope {
            deadline: Instant::now() + budget,
            trace,
            read_only: false,
            request_id: None,
        }
    }
}

tokio::task_local! {
    static SCOPE: Scope;
}

pub async fn enter<F: Future>(scope: Scope, work: F) -> F::Output {
    SCOPE.scope(scope, work).await
}

pub fn remaining() -> Option<Duration> {
    SCOPE
        .try_with(|scope| scope.deadline.saturating_duration_since(Instant::now()))
        .ok()
}

pub fn bounded(cap: Duration) -> Duration {
    remaining().map_or(cap, |left| left.min(cap))
}

pub fn deadline() -> Option<Instant> {
    SCOPE.try_with(|scope| scope.deadline).ok()
}

pub fn traceparent() -> Option<String> {
    SCOPE.try_with(|scope| scope.trace.traceparent()).ok()
}

pub fn read_only() -> bool {
    SCOPE.try_with(|scope| scope.read_only).unwrap_or(false)
}

pub fn request_id() -> Option<Arc<str>> {
    SCOPE
        .try_with(|scope| scope.request_id.clone())
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use http::HeaderValue;

    use super::*;

    const NOW: u64 = 1_793_426_600_000;

    fn with(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(DEADLINE_HEADER, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn deadlines_are_clamped_into_the_budget_window() {
        let ms = |value: u64| Ok(Duration::from_millis(value));
        assert_eq!(
            budget(&with(&(NOW + 5000).to_string()), true, NOW),
            ms(5000)
        );
        assert_eq!(budget(&with(&(NOW + 10).to_string()), true, NOW), ms(50));
        assert_eq!(budget(&with(&NOW.to_string()), true, NOW), ms(50));
        assert_eq!(
            budget(&with(&(NOW + 600_000).to_string()), true, NOW),
            ms(30_000)
        );
        assert_eq!(
            budget(&with(&(NOW - 1).to_string()), true, NOW),
            Err(Expired)
        );
    }

    #[test]
    fn untrusted_missing_or_malformed_deadlines_get_the_default() {
        let far = (NOW + 1000).to_string();
        assert_eq!(budget(&with(&far), false, NOW), Ok(DEFAULT_BUDGET));
        assert_eq!(budget(&with("1"), false, NOW), Ok(DEFAULT_BUDGET));
        assert_eq!(budget(&HeaderMap::new(), true, NOW), Ok(DEFAULT_BUDGET));
        for bad in [
            "",
            "-5",
            "+1793426601000",
            "01793426601000",
            "1793426601000.5",
            "9999999999999999",
            "abc",
        ] {
            assert_eq!(budget(&with(bad), true, NOW), Ok(DEFAULT_BUDGET), "{bad}");
        }
        let mut twice = with(&far);
        twice.append(DEADLINE_HEADER, HeaderValue::from_str(&far).unwrap());
        assert_eq!(budget(&twice, true, NOW), Ok(DEFAULT_BUDGET));
    }

    #[tokio::test]
    async fn scope_exposes_the_remaining_budget_and_method_class() {
        assert_eq!(remaining(), None);
        assert!(!read_only());
        assert_eq!(
            bounded(Duration::from_millis(500)),
            Duration::from_millis(500)
        );
        let scope = Scope::new(
            Duration::from_millis(200),
            SpanContext::root(false),
            &Method::GET,
        );
        let expected = scope.trace.traceparent();
        enter(scope, async move {
            assert!(read_only());
            assert!(bounded(Duration::from_millis(500)) <= Duration::from_millis(200));
            assert!(remaining().unwrap() > Duration::from_millis(100));
            assert_eq!(traceparent().unwrap(), expected);
            assert_eq!(request_id(), None);
        })
        .await;
        let scope = Scope::new(
            Duration::from_secs(1),
            SpanContext::root(false),
            &Method::GET,
        )
        .with_request_id("abcd1234");
        enter(scope, async {
            assert_eq!(request_id().as_deref(), Some("abcd1234"));
        })
        .await;
        assert_eq!(request_id(), None);
        let scope = Scope::new(Duration::ZERO, SpanContext::root(false), &Method::POST);
        enter(scope, async {
            assert!(!read_only());
            assert_eq!(remaining(), Some(Duration::ZERO));
        })
        .await;
    }
}

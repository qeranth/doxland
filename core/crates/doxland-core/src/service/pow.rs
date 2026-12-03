use crate::error::ApiError;
use crate::json::{Obj, Problems};
use crate::pow::{self, Challenge, Scope};
use crate::principal::{Ctx, Principal};
use crate::ratelimit::{Class, Subject};
use crate::service::{limit, now};
use crate::state::AppState;

const ISSUE_WINDOW_SECS: u64 = 600;
const GLOBAL_WINDOW_SECS: u64 = 120;
const MAX_NONCE_LEN: usize = 20;
const MAX_CHALLENGE_LEN: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Solution {
    pub challenge: String,
    pub nonce: String,
}

impl Solution {
    pub fn from_obj(mut obj: Obj) -> Option<Solution> {
        let challenge = obj.string("challenge");
        let nonce = obj.string("nonce");
        if !obj.finish().is_empty() {
            return None;
        }
        let (challenge, nonce) = (challenge?, nonce?);
        (challenge.len() <= MAX_CHALLENGE_LEN && nonce.len() <= MAX_NONCE_LEN)
            .then_some(Solution { challenge, nonce })
    }
}

pub fn field(value: Option<Option<Obj>>, problems: &mut Problems) -> Option<Option<Solution>> {
    value.map(|inner| {
        inner.and_then(|obj| {
            let solution = Solution::from_obj(obj);
            if solution.is_none() {
                problems.add("pow", "invalid");
            }
            solution
        })
    })
}

pub async fn challenge(st: &AppState, ctx: &Ctx, scope: Scope) -> Result<Challenge, ApiError> {
    let ip = ctx.ip.ok_or_else(ApiError::internal)?;
    let subject = match &ctx.principal {
        Principal::User(user) => Subject::User(user.id),
        _ => Subject::Ip(ip),
    };
    limit(st, ctx, Class::PowChallenge, subject).await?;
    let tag = ip.to_hex();
    let issued = st
        .valkey
        .incr_with_expiry(
            "pow_counter",
            &st.valkey.key(&format!("powctr:{tag}")),
            ISSUE_WINDOW_SECS,
        )
        .await?;
    let at = now().unix_timestamp();
    let minute = at.div_euclid(60);
    let keys = [
        st.valkey.key(&format!("powglobal:{minute}")),
        st.valkey.key(&format!("powglobal:{}", minute - 1)),
    ];
    let anon_creates = st.valkey.sum_counters("pow_global", &keys).await?;
    let bits = pow::difficulty(issued.saturating_sub(1), anon_creates);
    let challenge = pow::issue(&st.secrets.pow, scope, bits, at, &tag);
    metrics::counter!(
        "doxland_core_pow_challenges_total",
        "scope" => scope.as_str(),
        "bits" => bits_label(challenge.bits)
    )
    .increment(1);
    Ok(challenge)
}

pub async fn consume(
    st: &AppState,
    ctx: &Ctx,
    scope: Scope,
    solution: &Solution,
) -> Result<(), ApiError> {
    let ip = ctx.ip.ok_or_else(ApiError::internal)?;
    let verified = match pow::verify(
        &st.secrets.pow,
        scope,
        &solution.challenge,
        &solution.nonce,
        &ip.to_hex(),
        now().unix_timestamp(),
    ) {
        Ok(verified) => verified,
        Err(failure) => {
            record(scope, failure.as_str());
            return Err(ApiError::pow_invalid());
        }
    };
    let key = st.valkey.key(&format!("pow:{}", verified.challenge_hash));
    if st
        .valkey
        .set_nx_exat("pow_single_use", &key, verified.exp)
        .await?
    {
        record(scope, "ok");
        Ok(())
    } else {
        record(scope, "reused");
        Err(ApiError::pow_invalid())
    }
}

pub async fn note_anonymous_create(st: &AppState) {
    let minute = now().unix_timestamp().div_euclid(60);
    let key = st.valkey.key(&format!("powglobal:{minute}"));
    if st
        .valkey
        .incr_with_expiry("pow_global_incr", &key, GLOBAL_WINDOW_SECS)
        .await
        .is_err()
    {
        tracing::warn!(kind = "pow_global", "anonymous create counter not updated");
    }
}

fn bits_label(bits: u8) -> &'static str {
    const LABELS: [&str; 9] = ["16", "17", "18", "19", "20", "21", "22", "23", "24"];
    LABELS
        .get(usize::from(bits.saturating_sub(pow::MIN_BITS)))
        .copied()
        .unwrap_or("other")
}

fn record(scope: Scope, result: &'static str) {
    metrics::counter!("doxland_core_pow_verifications_total", "scope" => scope.as_str(), "result" => result)
        .increment(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn difficulty_labels_cover_the_whole_range() {
        for bits in pow::MIN_BITS..=pow::MAX_BITS {
            assert_eq!(bits_label(bits), bits.to_string());
        }
        assert_eq!(bits_label(pow::MAX_BITS + 1), "other");
    }

    #[test]
    fn solutions_are_bounded_before_verification() {
        let ok = Obj::parse(br#"{"challenge":"v1.paste.16.1.a.b","nonce":"12"}"#).unwrap();
        assert!(Solution::from_obj(ok).is_some());
        let long = format!(r#"{{"challenge":"{}","nonce":"1"}}"#, "c".repeat(129));
        assert!(Solution::from_obj(Obj::parse(long.as_bytes()).unwrap()).is_none());
        let nonce = format!(r#"{{"challenge":"c","nonce":"{}"}}"#, "1".repeat(21));
        assert!(Solution::from_obj(Obj::parse(nonce.as_bytes()).unwrap()).is_none());
        let extra = Obj::parse(br#"{"challenge":"c","nonce":"1","x":1}"#).unwrap();
        assert!(Solution::from_obj(extra).is_none());
        let mut problems = Problems::default();
        let bad = Obj::parse(br#"{"challenge":5,"nonce":"1"}"#).unwrap();
        assert_eq!(field(Some(Some(bad)), &mut problems), Some(None));
        assert!(problems.has("pow"));
        let mut clean = Problems::default();
        assert_eq!(field(Some(None), &mut clean), Some(None));
        assert_eq!(field(None, &mut clean), None);
        assert!(clean.is_empty());
    }
}

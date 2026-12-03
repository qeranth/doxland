use doxland_store::social::{DirectoryApply, DirectoryPush, DirectoryState};
use doxland_store::{Role, UserId, Username};

use crate::error::ApiError;
use crate::json::Obj;
use crate::service::traced;
use crate::state::AppState;
use crate::timefmt;
use crate::validate;

pub fn parse(body: &[u8]) -> Result<DirectoryPush, ApiError> {
    let mut obj = Obj::parse(body)?;
    let user_id = obj.string("user_id");
    let username = obj.string("username");
    let state = obj.string("state");
    let joined_at = obj.string("joined_at");
    let version = obj.integer("version");
    let role = obj
        .present("role")
        .then(|| obj.string("role").map(|raw| Role::parse(&raw).ok()));
    let mut problems = obj.finish();
    let role = match role {
        Some(Some(Some(role))) => Some(role),
        Some(Some(None)) => {
            problems.add("role", "invalid");
            None
        }
        None | Some(None) => None,
    };
    let user_id = problems.parse(user_id, "user_id", "invalid", validate::lowercase_uuid);
    let username = problems.parse(username, "username", "invalid", |raw| {
        Username::parse(raw).ok()
    });
    let state = problems.parse(state, "state", "invalid", |raw| {
        DirectoryState::parse(raw).ok()
    });
    let joined_at = problems.parse(joined_at, "joined_at", "invalid", timefmt::parse);
    let version = match version {
        Some(version) if (1..=doxland_store::social::DIRECTORY_VERSION_MAX).contains(&version) => {
            Some(version)
        }
        Some(_) => {
            problems.add("version", "invalid");
            None
        }
        None => None,
    };
    problems.check()?;
    match (user_id, username, state, joined_at, version) {
        (Some(user_id), Some(username), Some(state), Some(joined_at), Some(version)) => {
            Ok(DirectoryPush {
                user_id: UserId(user_id),
                username,
                state,
                joined_at,
                version,
                role,
            })
        }
        _ => Err(ApiError::validation(crate::error::FieldErrors::new())),
    }
}

pub async fn push(st: &AppState, body: &[u8]) -> Result<DirectoryApply, ApiError> {
    let push = parse(body)?;
    Ok(traced(st).directory_push(&push).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushes_are_validated_member_by_member() {
        let ok = parse(
            br#"{"user_id":"0192f000-0000-7000-8000-000000000001","username":"ayla_dev","state":"active","joined_at":"2026-10-01T00:00:00Z","version":3}"#,
        )
        .unwrap();
        assert_eq!(ok.version, 3);
        assert_eq!(ok.state, DirectoryState::Active);
        assert_eq!(ok.role, None);
        let staff = parse(
            br#"{"user_id":"0192f000-0000-7000-8000-000000000001","username":"qa_admin","role":"admin","state":"active","joined_at":"2026-10-01T00:00:00Z","version":4}"#,
        )
        .unwrap();
        assert_eq!(staff.role, Some(Role::Admin));
        for bad in [
            &br#"{"user_id":"0192F000-0000-7000-8000-000000000001","username":"ayla_dev","state":"active","joined_at":"2026-10-01T00:00:00Z","version":3}"#[..],
            br#"{"user_id":"0192f000-0000-7000-8000-000000000001","username":"Ayla","state":"active","joined_at":"2026-10-01T00:00:00Z","version":3}"#,
            br#"{"user_id":"0192f000-0000-7000-8000-000000000001","username":"ayla_dev","state":"gone","joined_at":"2026-10-01T00:00:00Z","version":3}"#,
            br#"{"user_id":"0192f000-0000-7000-8000-000000000001","username":"ayla_dev","state":"active","joined_at":"yesterday","version":3}"#,
            br#"{"user_id":"0192f000-0000-7000-8000-000000000001","username":"ayla_dev","state":"active","joined_at":"2026-10-01T00:00:00Z","version":0}"#,
            br#"{"user_id":"0192f000-0000-7000-8000-000000000001","username":"ayla_dev","state":"active","joined_at":"2026-10-01T00:00:00Z"}"#,
            br#"{"user_id":"0192f000-0000-7000-8000-000000000001","username":"ayla_dev","role":"root","state":"active","joined_at":"2026-10-01T00:00:00Z","version":3}"#,
            br#"{"user_id":"0192f000-0000-7000-8000-000000000001","username":"ayla_dev","role":7,"state":"active","joined_at":"2026-10-01T00:00:00Z","version":3}"#,
        ] {
            assert!(parse(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
    }
}

use std::collections::HashMap;

use sqlx::PgConnection;
use uuid::Uuid;

use crate::db;
use crate::error::StoreResult;
use crate::social::active_ban;
use crate::types::{UserId, Username};

pub const NOTIFIED_PER_COMMENT: usize = 5;
pub const PARSED_MAX: usize = 64;
pub const DAILY_MAX: i64 = 50;

pub(crate) const RESOLVE: &str = concat!(
    "SELECT d.user_id, d.username FROM user_directory d WHERE d.username = ANY($1) \
     AND d.state = 'active' AND NOT ",
    active_ban!("d.user_id")
);

fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

pub fn parse(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut previous: Option<char> = None;
    let mut chars = body.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let boundary = previous.is_none_or(|p| !(name_char(p) || p == '@'));
        previous = Some(c);
        if c != '@' || !boundary {
            continue;
        }
        let start = at + 1;
        let mut end = start;
        while let Some(&(next_at, next)) = chars.peek() {
            if !name_char(next) {
                break;
            }
            end = next_at + next.len_utf8();
            previous = Some(next);
            chars.next();
        }
        let name = &body[start..end];
        if (3..=24).contains(&name.len()) {
            let lower = name.to_ascii_lowercase();
            if !out.contains(&lower) {
                out.push(lower);
                if out.len() == PARSED_MAX {
                    break;
                }
            }
        }
    }
    out
}

pub(crate) async fn resolve(
    conn: &mut PgConnection,
    names: &[String],
) -> StoreResult<Vec<(UserId, Username)>> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<(Uuid, String)> = sqlx::query_as(RESOLVE)
        .bind(names)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut found: HashMap<String, (UserId, Username)> = HashMap::with_capacity(rows.len());
    for (user, name) in rows {
        let username = Username::parse(&name).map_err(|_| db::corrupt_row("username"))?;
        found.insert(name, (UserId(user), username));
    }
    Ok(names.iter().filter_map(|name| found.remove(name)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn mentions_follow_the_spec_pattern() {
        assert_eq!(parse("hi @Alice and @bob_2!"), ["alice", "bob_2"]);
        assert_eq!(parse("@ab @abc"), ["abc"]);
        assert_eq!(parse("mail me@example.com"), Vec::<String>::new());
        assert_eq!(parse("@@alice"), Vec::<String>::new());
        assert_eq!(parse("x@alice"), Vec::<String>::new());
        assert_eq!(parse("_@alice"), Vec::<String>::new());
        assert_eq!(parse("é@alice"), ["alice"]);
        assert_eq!(parse("(@alice)"), ["alice"]);
        assert_eq!(parse("@alice@bob"), ["alice"]);
        assert_eq!(parse("@ALICE @alice"), ["alice"]);
        assert_eq!(parse(&format!("@{}", "a".repeat(24))), ["a".repeat(24)]);
        assert!(parse(&format!("@{}", "a".repeat(25))).is_empty());
        assert_eq!(parse("@alicé"), ["alic"]);
        assert_eq!(parse("@ali-ce"), ["ali"]);
    }

    #[test]
    fn parsing_is_capped() {
        let body = (0..200)
            .map(|n| format!("@user{n:04}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(parse(&body).len(), PARSED_MAX);
    }

    fn reference(body: &str) -> Vec<String> {
        let chars: Vec<char> = body.chars().collect();
        let mut out: Vec<String> = Vec::new();
        for at in 0..chars.len() {
            if chars[at] != '@' {
                continue;
            }
            if at > 0 && (name_char(chars[at - 1]) || chars[at - 1] == '@') {
                continue;
            }
            let run: String = chars[at + 1..]
                .iter()
                .take_while(|c| name_char(**c))
                .collect();
            if (3..=24).contains(&run.len()) {
                let lower = run.to_ascii_lowercase();
                if !out.contains(&lower) && out.len() < PARSED_MAX {
                    out.push(lower);
                }
            }
        }
        out
    }

    proptest! {
        #[test]
        fn parse_matches_a_direct_reading_of_the_pattern(body in "[a-zA-Z0-9_@ .é!-]{0,200}") {
            prop_assert_eq!(parse(&body), reference(&body));
        }

        #[test]
        fn every_parsed_name_is_a_valid_username(body in "\\PC{0,300}") {
            for name in parse(&body) {
                prop_assert!(Username::parse(&name).is_ok());
            }
        }
    }
}

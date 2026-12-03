use serde_json::Value;
use sqlx::postgres::PgArguments;
use sqlx::{Arguments, AssertSqlSafe, PgPool, Row};
use time::OffsetDateTime;

use super::{crew_chat, messages, moderation, retention};
use crate::{Keys, Store, crews, dm, friends};

const SEED: &str = r"
INSERT INTO user_directory (user_id, username, state, joined_at, version)
SELECT ('00000000-0000-7000-8000-' || lpad(to_hex(n), 12, '0'))::uuid, 'plan_user_' || n, 'active',
       now() - interval '90 days', 1
  FROM generate_series(1, 20000) AS n;

INSERT INTO dm_devices (device_id, user_id, ik, sk, added_day, fallback_day)
SELECT ('00000000-0000-7000-9000-' || lpad(to_hex(n), 12, '0'))::uuid,
       ('00000000-0000-7000-8000-' || lpad(to_hex(n), 12, '0'))::uuid,
       sha256(('ik' || n)::bytea), sha256(('sk' || n)::bytea), CURRENT_DATE, CURRENT_DATE
  FROM generate_series(1, 20000) AS n;

INSERT INTO crews (tag, name_sealed, text_state, state, owner_id, members, created_at)
SELECT 'c' || to_hex(n), '\x44585331'::bytea || decode(repeat('00', 120), 'hex'),
       CASE WHEN n % 50 = 0 THEN 'held' ELSE 'clear' END,
       CASE WHEN n % 97 = 0 THEN 'hidden' ELSE 'active' END,
       ('00000000-0000-7000-8000-' || lpad(to_hex(n), 12, '0'))::uuid, 1, now() - make_interval(mins => n)
  FROM generate_series(1, 20000) AS n;

INSERT INTO groups (group_id, family, state, epoch, members, admins, next_seq, created_day, activity_min)
SELECT ('00000000-0000-7000-a000-' || lpad(to_hex(n), 12, '0'))::uuid, 1, 'active', 1 + n % 5, 2 + n % 50, 1, 21,
       CURRENT_DATE - (n % 400), date_trunc('minute', now() - make_interval(mins => n))
  FROM generate_series(1, 20000) AS n;

INSERT INTO groups (group_id, family, crew_id, state, created_day, activity_min)
SELECT ('00000000-0000-7000-b000-' || lpad(to_hex(c.n), 12, '0'))::uuid, 2, c.crew_id, 'active', CURRENT_DATE,
       date_trunc('minute', now())
  FROM (SELECT crew_id, row_number() OVER (ORDER BY crew_id) AS n FROM crews) AS c WHERE c.n <= 5000;

INSERT INTO groups (group_id, family, state, ended_at, tags_left, created_day, activity_min)
SELECT ('00000000-0000-7000-c000-' || lpad(to_hex(n), 12, '0'))::uuid, 1, 'deleted', now() - interval '1 day',
       n % 4 = 0, CURRENT_DATE - 30, date_trunc('minute', now() - interval '30 days')
  FROM generate_series(1, 2000) AS n;

INSERT INTO group_messages (group_id, seq, envelope, meta, photos, minute, expires_at)
SELECT ('00000000-0000-7000-a000-' || lpad(to_hex(1 + n % 5000), 12, '0'))::uuid, 1 + n / 5000,
       '\x44585331'::bytea || decode(repeat('00', 130), 'hex'),
       '\x44585331'::bytea || decode(repeat('00', 110), 'hex'), 0,
       date_trunc('minute', now() - make_interval(mins => n % 10000)),
       now() + interval '30 days' - make_interval(mins => n % 44000)
  FROM generate_series(0, 99999) AS n;

INSERT INTO group_key_copies (recipient_device, group_tag, e, carries_state, envelope, acked_at, expires_at)
SELECT ('00000000-0000-7000-9000-' || lpad(to_hex(1 + n % 20000), 12, '0'))::uuid, sha256(('g' || n % 5000)::bytea),
       1, n % 3 = 0, '\x44585331'::bytea || decode(repeat('00', 100), 'hex'),
       CASE WHEN n % 50 = 0 THEN now() - make_interval(mins => 5 + n % 60) END,
       now() + interval '30 days' - make_interval(mins => n % 44000)
  FROM generate_series(0, 99999) AS n;

INSERT INTO friends (owner_id, pair_tag, friend_sealed, since_day, tag_v)
SELECT ('00000000-0000-7000-8000-' || lpad(to_hex(1 + n % 20000), 12, '0'))::uuid, sha256(('f' || n)::bytea),
       '\x44585331'::bytea || decode(repeat('00', 63), 'hex'), CURRENT_DATE - n % 300, 1
  FROM generate_series(0, 99999) AS n;

INSERT INTO friend_requests (owner_id, pair_tag, party_sealed, direction, created_day, expires_day, tag_v)
SELECT ('00000000-0000-7000-8000-' || lpad(to_hex(1 + n % 20000), 12, '0'))::uuid, sha256(('r' || n)::bytea),
       '\x44585331'::bytea || decode(repeat('00', 63), 'hex'), CASE WHEN n % 2 = 0 THEN 'in' ELSE 'out' END,
       CURRENT_DATE - n % 20, CURRENT_DATE + 10, 1
  FROM generate_series(0, 49999) AS n;

INSERT INTO reports (paste_id, reason, status, created_at, resolved_at, resolved_by)
SELECT lpad(to_hex(n), 12, '0'), 'spam', CASE WHEN n % 5 = 0 THEN 'open' ELSE 'resolved' END,
       now() - make_interval(mins => n),
       CASE WHEN n % 5 <> 0 THEN now() END,
       CASE WHEN n % 5 <> 0 THEN '00000000-0000-7000-8000-000000000001'::uuid END
  FROM generate_series(1, 30000) AS n;

INSERT INTO reports (paste_id, group_id, group_evidence, reason, reporter_id, status, created_at, resolved_at, resolved_by)
SELECT NULL, ('00000000-0000-7000-a000-' || lpad(to_hex(1 + n % 5000), 12, '0'))::uuid,
       '\x44585331'::bytea || decode(repeat('00', 120), 'hex'), 'harassment',
       ('00000000-0000-7000-8000-' || lpad(to_hex(1 + n), 12, '0'))::uuid,
       CASE WHEN n % 3 = 0 THEN 'open' ELSE 'resolved' END, now() - make_interval(mins => n),
       CASE WHEN n % 3 <> 0 THEN now() END,
       CASE WHEN n % 3 <> 0 THEN '00000000-0000-7000-8000-000000000001'::uuid END
  FROM generate_series(1, 3000) AS n;

INSERT INTO dm_bundle_pairs (pair_tag, expires_at, tag_v)
SELECT sha256(('b' || n)::bytea), now() - interval '30 minutes' + make_interval(mins => n % 1440), 1
  FROM generate_series(0, 49999) AS n;
";

const LARGE: [&str; 8] = [
    "groups",
    "group_messages",
    "group_key_copies",
    "friends",
    "friend_requests",
    "crews",
    "reports",
    "dm_bundle_pairs",
];

#[derive(Clone, Copy)]
enum Bind {
    Ago(i64),
    Text(&'static str),
    Int8(i64),
}

struct Case {
    name: &'static str,
    sql: &'static str,
    indexes: &'static [&'static str],
    binds: Option<&'static [Bind]>,
}

const fn case(name: &'static str, sql: &'static str, indexes: &'static [&'static str]) -> Case {
    Case {
        name,
        sql,
        indexes,
        binds: None,
    }
}

const fn batch(
    name: &'static str,
    sql: &'static str,
    indexes: &'static [&'static str],
    binds: &'static [Bind],
) -> Case {
    Case {
        name,
        sql,
        indexes,
        binds: Some(binds),
    }
}

const CASES: &[Case] = &[
    case(
        "group messages after a cursor",
        messages::FETCH,
        &["group_messages_pkey"],
    ),
    case(
        "pending key copies of a device",
        messages::COPIES,
        &["group_key_copies_pending"],
    ),
    batch(
        "expired group messages",
        retention::EXPIRED_MESSAGES,
        &["group_messages_expiry"],
        &[Bind::Ago(0), Bind::Int8(retention::PRUNE_BATCH)],
    ),
    batch(
        "acknowledged key copies",
        retention::ACKED,
        &["group_key_copies_acked"],
        &[Bind::Ago(600), Bind::Int8(retention::PRUNE_BATCH)],
    ),
    batch(
        "expired key copies",
        retention::COPIES,
        &["group_key_copies_expiry"],
        &[Bind::Ago(0), Bind::Int8(retention::PRUNE_BATCH)],
    ),
    case(
        "busy groups",
        retention::BUSY,
        &["groups_activity", "group_messages_pkey"],
    ),
    case("staff group list", moderation::NEWEST, &["groups_created"]),
    case(
        "reported groups",
        moderation::REPORTED,
        &["reports_open_group_user"],
    ),
    case(
        "crew chat of a crew",
        crew_chat::CHAT,
        &["groups_crew_id_key"],
    ),
    case(
        "chats whose crew is gone",
        crew_chat::TAGS_LEFT,
        &["groups_tags_left"],
    ),
    case(
        "friends list",
        friends::graph::LIST_FRIENDS,
        &["friends_since"],
    ),
    case(
        "friend requests",
        friends::graph::LIST_REQUESTS,
        &["friend_requests_owner"],
    ),
    case(
        "pending friend and crew requests",
        crate::inbox::PENDING,
        &["friend_requests_owner"],
    ),
    case(
        "staff crew list",
        crews::moderation::STAFF_ALL,
        &["crews_created"],
    ),
    case(
        "staff crews with held names",
        crews::moderation::STAFF_HELD,
        &["crews_created"],
    ),
    Case {
        name: "staff crew prefix search",
        sql: crews::moderation::STAFF_PREFIX,
        indexes: &["crews_tag_prefix|crews_tag"],
        binds: Some(&[Bind::Text("c1%"), Bind::Int8(50)]),
    },
    batch(
        "expired bundle pairs",
        dm::retention::PAIRS,
        &["dm_bundle_pairs_expiry"],
        &[Bind::Int8(1_000)],
    ),
];

fn arguments(binds: &[Bind]) -> PgArguments {
    let now = OffsetDateTime::now_utc();
    let mut arguments = PgArguments::default();
    for bind in binds {
        match *bind {
            Bind::Ago(seconds) => arguments.add(now - time::Duration::seconds(seconds)),
            Bind::Text(value) => arguments.add(value),
            Bind::Int8(value) => arguments.add(value),
        }
        .unwrap();
    }
    arguments
}

async fn explain(pool: &PgPool, case: &Case) -> Value {
    match case.binds {
        Some(binds) => {
            sqlx::query_scalar_with(
                AssertSqlSafe(format!("EXPLAIN (FORMAT JSON) {}", case.sql)),
                arguments(binds),
            )
            .fetch_one(pool)
            .await
        }
        None => sqlx::raw_sql(AssertSqlSafe(format!(
            "EXPLAIN (GENERIC_PLAN, FORMAT JSON) {}",
            case.sql
        )))
        .fetch_one(pool)
        .await
        .and_then(|row| row.try_get::<Value, _>(0)),
    }
    .unwrap_or_else(|error| panic!("{}: {error}", case.name))
}

fn collect(value: &Value, out: &mut Vec<(String, String, String)>) {
    match value {
        Value::Object(map) => {
            if let Some(kind) = map.get("Node Type").and_then(Value::as_str) {
                let text = |key: &str| {
                    map.get(key)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                out.push((kind.to_owned(), text("Relation Name"), text("Index Name")));
            }
            for child in map.values() {
                collect(child, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect(item, out);
            }
        }
        _ => {}
    }
}

#[sqlx::test(migrations = false)]
async fn round_eight_statements_use_their_indexes_on_a_large_dataset(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::from_pool(
        pool.clone(),
        dir.path(),
        Keys::new(crate::testkeyd::keyd().await),
    );
    sqlx::query("CREATE SCHEMA core")
        .execute(&pool)
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let mut session = pool.acquire().await.unwrap();
    sqlx::raw_sql(SEED).execute(&mut *session).await.unwrap();
    let seeded: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM group_messages) + (SELECT count(*) FROM group_key_copies)",
    )
    .fetch_one(&mut *session)
    .await
    .unwrap();
    assert_eq!(seeded, 200_000);
    sqlx::raw_sql("VACUUM (ANALYZE)")
        .execute(&mut *session)
        .await
        .unwrap();
    drop(session);
    let mut problems = Vec::new();
    for case in CASES {
        let plan = explain(&pool, case).await;
        let mut nodes = Vec::new();
        collect(&plan, &mut nodes);
        for (kind, relation, _) in &nodes {
            if kind == "Seq Scan" && LARGE.contains(&relation.as_str()) {
                problems.push(format!("{}: sequential scan on {relation}", case.name));
            }
        }
        for index in case.indexes {
            if !index
                .split('|')
                .any(|choice| nodes.iter().any(|(_, _, used)| used == choice))
            {
                problems.push(format!("{}: index {index} unused in {nodes:?}", case.name));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

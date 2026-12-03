use serde_json::Value;
use sqlx::postgres::PgArguments;
use sqlx::{Arguments, AssertSqlSafe, PgPool, Row};
use time::OffsetDateTime;

use super::{blocklist, files, photos, process, shred, uploads};
use crate::{Keys, Store};

const SEED: &str = include_str!("../../tests/fixtures/plan_seed.sql");
const ROUND_SEEDS: [&str; 4] = [
    include_str!("../../tests/fixtures/plan_seed_round3.sql"),
    include_str!("../../tests/fixtures/plan_seed_round4.sql"),
    include_str!("../../tests/fixtures/plan_seed_round5.sql"),
    include_str!("../../tests/fixtures/plan_seed_round6.sql"),
];

const MEDIA_SEED: &str = r"
CREATE TEMP TABLE media_seed AS
SELECT p.id, p.encrypted, row_number() OVER (ORDER BY p.id)::int AS rn
  FROM pastes p WHERE p.status <> 'deleted' ORDER BY p.id LIMIT 120000;

INSERT INTO photos (paste_id, att_id, position, world, state, hold_reason, block_reason, exact_tag, phash,
                    phash_sealed, content_type, width, height, serve_tag, hold_until, event_at, events, created_at)
SELECT s.id,
       decode(md5('att' || s.id || n), 'hex'),
       n,
       CASE WHEN s.encrypted THEN 'e2e' ELSE 'public' END,
       CASE WHEN s.encrypted THEN 'public'
            WHEN m.k < 4 THEN 'pending' WHEN m.k < 6 THEN 'review' WHEN m.k < 8 THEN 'blocked'
            WHEN m.k = 8 THEN 'removed' ELSE 'public' END,
       CASE WHEN NOT s.encrypted AND m.k BETWEEN 3 AND 5 THEN 'document' END,
       CASE WHEN NOT s.encrypted AND m.k = 6 THEN 'hash' WHEN NOT s.encrypted AND m.k = 7 THEN 'child_safety' END,
       CASE WHEN NOT s.encrypted THEN decode(md5('x' || s.id || n) || md5('y' || s.id || n), 'hex') END,
       CASE WHEN NOT s.encrypted AND m.k > 8 THEN ('x' || substr(md5('p' || s.id || n), 1, 16))::bit(64)::bigint END,
       CASE WHEN NOT s.encrypted AND m.k < 6 THEN '\x44585331'::bytea || decode(md5('h' || s.id || n), 'hex') END,
       CASE WHEN NOT s.encrypted THEN 1 END,
       CASE WHEN NOT s.encrypted THEN 1600 END,
       CASE WHEN NOT s.encrypted THEN 1200 END,
       CASE WHEN NOT s.encrypted THEN decode(md5('s' || s.id || n), 'hex') END,
       CASE WHEN NOT s.encrypted AND m.k = 7 THEN now() + interval '30 days' END,
       CASE WHEN NOT s.encrypted AND m.k < 4 THEN now() - (s.rn % 600) * interval '1 minute' END,
       CASE WHEN NOT s.encrypted AND m.k < 4 THEN 1 ELSE 0 END,
       now() - (s.rn % 1000) * interval '1 hour'
  FROM media_seed s
 CROSS JOIN LATERAL generate_series(0, s.rn % 3) AS n
 CROSS JOIN LATERAL (SELECT (s.rn + n) % 200 AS k) AS m;

INSERT INTO photo_variants (paste_id, att_id, variant, stored_bytes, body_len, width, height, file_tag)
SELECT ph.paste_id, ph.att_id, v, 100000,
       CASE WHEN ph.world = 'e2e' THEN 99000 END,
       CASE WHEN ph.world = 'public' THEN 800 END,
       CASE WHEN ph.world = 'public' THEN 600 END,
       decode(md5('f' || ph.paste_id || encode(ph.att_id, 'hex') || v)
              || md5('g' || ph.paste_id || encode(ph.att_id, 'hex') || v), 'hex')
  FROM photos ph CROSS JOIN generate_series(1, 4) AS v
 WHERE ph.state NOT IN ('blocked', 'removed');

INSERT INTO photo_manifests (paste_id, revision, manifest_sealed)
SELECT DISTINCT ph.paste_id, 1, '\x44585331'::bytea || decode(repeat('ab', 600), 'hex')
  FROM photos ph WHERE ph.world = 'e2e';

INSERT INTO staged_uploads (id, user_id, purpose, mode, declared_bytes, att_id, variant, orientation, token_tag, ids_v,
                            state, failure, attempts, retry_at, content_type, width, height, exact_tag, phash_sealed,
                            hold_document, created_at, expires_at)
SELECT md5('u' || g)::uuid,
       ('00000000-0000-7000-8000-' || lpad(to_hex(g % 5000 + 1), 12, '0'))::uuid,
       'paste_photo',
       CASE WHEN k % 2 = 0 THEN 'public' ELSE 'e2e' END,
       2000000,
       CASE WHEN k % 2 = 1 THEN decode(md5('a' || g), 'hex') END,
       CASE WHEN k % 2 = 1 THEN 3 END,
       CASE WHEN k % 2 = 0 THEN 1 END,
       decode(md5('t' || g) || md5('v' || g), 'hex'),
       1,
       CASE k WHEN 0 THEN 'complete' WHEN 2 THEN 'processing' WHEN 4 THEN 'ready' WHEN 1 THEN 'open'
              WHEN 3 THEN 'complete' WHEN 5 THEN 'failed' WHEN 7 THEN 'expired' WHEN 9 THEN 'discarded'
              ELSE 'bound' END,
       CASE WHEN k = 5 THEN 'format' END,
       CASE WHEN k = 2 THEN 1 ELSE 0 END,
       CASE WHEN k = 2 THEN now() + interval '2 minutes' END,
       CASE WHEN k = 4 THEN 1 END,
       CASE WHEN k = 4 THEN 1600 END,
       CASE WHEN k = 4 THEN 1200 END,
       CASE WHEN k = 4 THEN decode(md5('e' || g) || md5('r' || g), 'hex') END,
       CASE WHEN k = 4 THEN '\x44585331'::bytea || decode(md5('q' || g), 'hex') END,
       CASE WHEN k = 4 THEN false END,
       now() - (g % 2000) * interval '1 minute',
       now() - (g % 2000) * interval '1 minute' + interval '24 hours'
  FROM generate_series(1, 60000) AS g
 CROSS JOIN LATERAL (SELECT g % 100 AS k) AS m;

INSERT INTO staged_variants (upload_id, variant, width, height, stored_bytes, file_tag)
SELECT u.id, v, 800, 600, 100000, decode(md5('sv' || u.id || v) || md5('sw' || u.id || v), 'hex')
  FROM staged_uploads u CROSS JOIN generate_series(1, 4) AS v WHERE u.state = 'ready';

INSERT INTO media_sweep (file_tag, kind, due_at)
SELECT decode(md5('w' || g) || md5('z' || g), 'hex'),
       CASE WHEN g % 2 = 0 THEN 'media' ELSE 'chunk' END,
       now() + (g % 1000 - 10) * interval '1 hour'
  FROM generate_series(1, 100000) AS g;

INSERT INTO photo_blocklist (id, kind, exact_tag, phash, reason_sealed, created_by)
SELECT md5('b' || g)::uuid,
       CASE WHEN g % 2 = 0 THEN 'exact' ELSE 'perceptual' END,
       CASE WHEN g % 2 = 0 THEN decode(md5('c' || g) || md5('d' || g), 'hex') END,
       CASE WHEN g % 2 = 1 THEN ('x' || substr(md5('k' || g), 1, 16))::bit(64)::bigint END,
       '\x44585331'::bytea || decode(md5('r' || g), 'hex'),
       '00000000-0000-7000-8000-000000000001'::uuid
  FROM generate_series(1, 2000) AS g;
";

#[derive(Clone, Copy)]
enum Bind {
    Ago(i64),
    Int8(i64),
    Int2(i16),
    Seconds(f64),
}

const NOW: Bind = Bind::Ago(0);

const LARGE: [&str; 8] = [
    "pastes",
    "reports",
    "photos",
    "photo_variants",
    "photo_manifests",
    "staged_uploads",
    "staged_variants",
    "media_sweep",
];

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
        "photos of a paste",
        photos::PHOTOS_OF,
        &["photos_position|photos_pkey"],
    ),
    case(
        "photo at a position",
        photos::PHOTO_AT,
        &["photos_position"],
    ),
    case(
        "photo at a position, locked",
        photos::PHOTO_AT_LOCK,
        &["photos_position"],
    ),
    case("review queue", photos::QUEUE, &["photos_queue"]),
    case(
        "variants of a photo",
        photos::VARIANTS_OF,
        &["photo_variants_pkey"],
    ),
    case(
        "variants of a paste",
        photos::VARIANTS_OF_PASTE,
        &["photo_variants_pkey"],
    ),
    case(
        "variant file",
        photos::VARIANT_FILE,
        &["photo_variants_pkey"],
    ),
    case(
        "protected manifest",
        photos::MANIFEST_AT,
        &["photo_manifests_pkey"],
    ),
    case(
        "serve public",
        photos::SERVE_PUBLIC,
        &["photos_serve", "photo_variants_pkey", "pastes_pkey"],
    ),
    case(
        "serve protected",
        photos::SERVE_PROTECTED,
        &["photo_variants_pkey", "pastes_pkey"],
    ),
    batch(
        "re-emit pending",
        photos::REEMIT,
        &["photos_pending"],
        &[NOW, Bind::Ago(600), Bind::Ago(86_400), Bind::Int8(200)],
    ),
    case(
        "open photo reports",
        photos::OPEN_REPORTS,
        &["reports_paste|reports_att"],
    ),
    batch(
        "expire uploads",
        shred::EXPIRE_UPLOADS,
        &["staged_uploads_expiry"],
        &[NOW, Bind::Int8(200)],
    ),
    batch(
        "prune settled uploads",
        shred::PRUNE_UPLOADS,
        &["staged_uploads_settled"],
        &[Bind::Ago(86_400), Bind::Int8(200)],
    ),
    case(
        "owner uploads",
        shred::OWNER_UPLOADS,
        &["staged_uploads_user"],
    ),
    case("release variants", shred::RELEASE, &["photo_variants_pkey"]),
    case(
        "photos of pastes",
        shred::PASTE_PHOTOS,
        &["photos_pkey|photos_position"],
    ),
    case(
        "owner photo pastes",
        shred::OWNER_PASTES,
        &["pastes_owner_feed"],
    ),
    batch(
        "holds ended",
        shred::HOLDS_ENDED,
        &["photos_hold_until"],
        &[NOW, Bind::Int8(200)],
    ),
    case(
        "claim processing",
        process::CLAIM,
        &["staged_uploads_queue"],
    ),
    batch(
        "claim processing",
        process::CLAIM,
        &["staged_uploads_queue"],
        &[Bind::Int8(4), Bind::Seconds(120.0), Bind::Int2(3)],
    ),
    case(
        "exhausted processing",
        process::EXHAUSTED,
        &["staged_uploads_stuck"],
    ),
    batch(
        "sweep files",
        files::SWEEP,
        &["media_sweep_due", "media_sweep_pkey"],
        &[NOW, Bind::Int8(1000)],
    ),
    case(
        "blocklist match",
        blocklist::MATCHES,
        &["photo_blocklist_exact"],
    ),
    case(
        "blocklist exact hits",
        blocklist::EXACT_HITS,
        &["photos_exact"],
    ),
    case(
        "select upload",
        uploads::SELECT_UPLOAD,
        &["staged_uploads_pkey"],
    ),
    case(
        "lock upload",
        uploads::LOCK_UPLOAD,
        &["staged_uploads_pkey"],
    ),
];

fn arguments(binds: &[Bind]) -> PgArguments {
    let now = OffsetDateTime::now_utc();
    let mut arguments = PgArguments::default();
    for bind in binds {
        match *bind {
            Bind::Ago(seconds) => arguments.add(now - time::Duration::seconds(seconds)),
            Bind::Int8(value) => arguments.add(value),
            Bind::Int2(value) => arguments.add(value),
            Bind::Seconds(value) => arguments.add(value),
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
async fn media_statements_use_their_indexes_on_a_large_dataset(pool: PgPool) {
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
    sqlx::migrate!("../../migrations")
        .run_to(6, &pool)
        .await
        .unwrap();
    let mut session = pool.acquire().await.unwrap();
    sqlx::raw_sql(SEED).execute(&mut *session).await.unwrap();
    sqlx::migrate!("../../migrations")
        .run_to(crate::plans::LAST_BEFORE_FRESH_START, &pool)
        .await
        .unwrap();
    sqlx::raw_sql(crate::plans::FRESH_START)
        .execute(&mut *session)
        .await
        .unwrap();
    store.migrate().await.unwrap();
    for seed in ROUND_SEEDS.into_iter().chain([MEDIA_SEED]) {
        sqlx::raw_sql(seed).execute(&mut *session).await.unwrap();
    }
    let photos_seeded: i64 = sqlx::query_scalar("SELECT count(*) FROM photos")
        .fetch_one(&mut *session)
        .await
        .unwrap();
    assert!(photos_seeded > 200_000, "{photos_seeded}");
    sqlx::raw_sql(crate::plans::EXACT_STATISTICS)
        .execute(&mut *session)
        .await
        .unwrap();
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

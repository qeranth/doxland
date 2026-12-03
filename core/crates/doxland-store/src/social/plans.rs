use serde_json::Value;
use sqlx::{AssertSqlSafe, PgPool};

use crate::comments;
use crate::social::{
    badges, banners, blocks, cards, contests, directory, discovery, follows, mentions, milestones,
    notifications, reactions, retention, similar, user_stats, weekly,
};
use crate::{Keys, Store};

const ROUND_SEEDS: [&str; 3] = [
    include_str!("../../tests/fixtures/plan_seed_round3.sql"),
    include_str!("../../tests/fixtures/plan_seed_round4.sql"),
    include_str!("../../tests/fixtures/plan_seed_round5.sql"),
];
const SEED: &str = include_str!("../../tests/fixtures/plan_seed.sql");
const SOCIAL_SEED: &str = include_str!("../../tests/fixtures/social_plan_seed.sql");

const LARGE: [&str; 14] = [
    "pastes",
    "comments",
    "discovery",
    "follows",
    "paste_reactions",
    "comment_reactions",
    "notifications",
    "notify_deliveries",
    "blocks",
    "paste_similarity",
    "contest_votes",
    "contest_entries",
    "paste_milestones",
    "follow_notices",
];

struct Case {
    name: &'static str,
    sql: &'static str,
    indexes: &'static [&'static str],
}

const fn case(name: &'static str, sql: &'static str, indexes: &'static [&'static str]) -> Case {
    Case { name, sql, indexes }
}

const CASES: &[Case] = &[
    case("comments thread", comments::LIST, &["comments_thread"]),
    case("comment by id", comments::SELECT_BY_ID, &["comments_pkey"]),
    case("comment share", comments::SHARE_BY_ID, &["comments_pkey"]),
    case("discovery recent", discovery::RECENT, &["discovery_recent"]),
    case(
        "discovery following",
        discovery::FOLLOWING,
        &["discovery_owner", "follows_pkey"],
    ),
    case(
        "discovery next",
        discovery::NEXT_OLDER,
        &["discovery_recent"],
    ),
    case("discovery newest", discovery::NEWEST, &["discovery_recent"]),
    case("discovery present", discovery::PRESENT, &["discovery_pkey"]),
    case(
        "discovery set",
        discovery::DISCOVERABLE_SET,
        &["discovery_pkey"],
    ),
    case(
        "discovery owner pastes",
        discovery::OWNER_PASTES,
        &["pastes_owner_feed", "discovery_owner"],
    ),
    case("discovery walk", discovery::WALK, &["pastes_public_feed"]),
    case(
        "discovery trending",
        discovery::TRENDING,
        &["trending_pkey|trending_rank"],
    ),
    case(
        "directory entries",
        directory::ENTRIES,
        &["user_directory_pkey"],
    ),
    case(
        "directory by name",
        directory::BY_NAME,
        &["user_directory_username"],
    ),
    case("mentions", mentions::RESOLVE, &["user_directory_username"]),
    case("follow exists", follows::EXISTS, &["follows_pkey"]),
    case("followers", follows::LIST_FOLLOWERS, &["follows_followed"]),
    case("following", follows::LIST_FOLLOWING, &["follows_pkey"]),
    case("follower count", follows::FOLLOWERS, &["follows_followed"]),
    case(
        "fanout followers",
        follows::FANOUT_FOLLOWERS,
        &["follows_followed"],
    ),
    case(
        "fanout today",
        follows::FANOUT_TODAY,
        &["notifications_following"],
    ),
    case(
        "fanout pending",
        follows::FANOUT_PENDING,
        &["social_fanout_pending"],
    ),
    case("block tags", blocks::ANY_TAG, &["blocks_pkey"]),
    case("block list", blocks::LIST, &["blocks_blocker"]),
    case("block count", blocks::COUNT, &["blocks_blocker"]),
    case(
        "reaction counts",
        reactions::PASTE_COUNTS,
        &["paste_reactions_pkey|paste_reactions_reactor"],
    ),
    case(
        "reaction mine",
        reactions::PASTE_MINE,
        &["paste_reactions_reactor|paste_reactions_pkey"],
    ),
    case(
        "reaction ring",
        reactions::RING,
        &["paste_reactions_author"],
    ),
    case(
        "reaction reciprocal",
        reactions::RECIPROCAL,
        &["paste_reactions_author"],
    ),
    case(
        "comment reaction counts",
        reactions::COMMENT_COUNTS,
        &["comment_reactions_pkey"],
    ),
    case(
        "comment reaction tags",
        reactions::COMMENT_TAGS,
        &["comment_reactions_pkey"],
    ),
    case("inbox", notifications::LIST, &["notifications_user"]),
    case(
        "inbox unread",
        notifications::UNREAD,
        &["notifications_unread"],
    ),
    case("inbox trim", notifications::TRIM, &["notifications_user"]),
    case(
        "mentions today",
        notifications::MENTIONS_TODAY,
        &["notifications_mentions"],
    ),
    case(
        "telegram",
        notifications::TELEGRAM,
        &["notify_deliveries_pkey"],
    ),
    case(
        "telegram ack",
        notifications::ACK,
        &["notify_deliveries_pkey"],
    ),
    case("prune read", retention::STEPS[0].1, &["notifications_read"]),
    case("prune old", retention::STEPS[1].1, &["notifications_age"]),
    case(
        "prune deliveries",
        retention::STEPS[2].1,
        &["notify_deliveries_age"],
    ),
    case(
        "prune notices",
        retention::STEPS[3].1,
        &["follow_notices_age"],
    ),
    case(
        "similar candidates",
        similar::CANDIDATES_OF,
        &["paste_similarity_bands"],
    ),
    case(
        "similar pending",
        similar::PENDING,
        &["discovery_since|discovery_pkey|discovery_recent"],
    ),
    case("milestones", milestones::REACHED, &["pastes_pkey"]),
    case("stats dirty", user_stats::DIRTY, &["user_stats_dirty"]),
    case("stats top", user_stats::TOP, &["pastes_pkey"]),
    case(
        "weekly candidates",
        weekly::CANDIDATES,
        &["discovery_recent"],
    ),
    case("badge facts", badges::FACTS, &["discovery_owner"]),
    case(
        "contest gallery",
        contests::GALLERY,
        &["contest_entries_pkey"],
    ),
    case(
        "contest vote by tag",
        contests::VOTE_BY_TAG,
        &["contest_votes_week_vote_tag_key"],
    ),
    case(
        "contest same tag",
        contests::SAME_TAG,
        &["contest_votes_tag"],
    ),
    case("contest held", contests::HELD, &["contest_votes_held"]),
    case("contest tally", contests::TALLY, &["contest_votes_entry"]),
    case("contest voter", contests::VOTER, &["user_directory_pkey"]),
    case("banner", banners::BANNER, &["profile_banners_pkey"]),
    case("card user", cards::USER, &["user_directory_username"]),
    case(
        "forget reactions",
        crate::social::FORGET_REACTIONS,
        &["paste_reactions_pkey|paste_reactions_reactor"],
    ),
    case(
        "forget comment reactions",
        crate::social::FORGET_COMMENT_REACTIONS,
        &["comment_reactions_paste"],
    ),
    case(
        "forget notifications",
        crate::social::FORGET_NOTIFICATIONS,
        &["notifications_paste"],
    ),
    case(
        "forget entries",
        crate::social::FORGET_ENTRIES,
        &["contest_entries_paste|contest_entries_pkey"],
    ),
];

fn collect(value: &Value, out: &mut Vec<(String, String, String)>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(kind)) = map.get("Node Type") {
                let relation = map
                    .get("Relation Name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let index = map
                    .get("Index Name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                out.push((kind.clone(), relation, index));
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
async fn social_statements_use_their_indexes_on_a_large_dataset(pool: PgPool) {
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
    for seed in ROUND_SEEDS.into_iter().chain([SOCIAL_SEED]) {
        sqlx::raw_sql(seed).execute(&mut *session).await.unwrap();
    }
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
        let plan: Value = sqlx::raw_sql(AssertSqlSafe(format!(
            "EXPLAIN (GENERIC_PLAN, FORMAT JSON) {}",
            case.sql
        )))
        .fetch_one(&pool)
        .await
        .and_then(|row| sqlx::Row::try_get::<Value, _>(&row, 0))
        .unwrap_or_else(|error| panic!("{}: {error}", case.name));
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

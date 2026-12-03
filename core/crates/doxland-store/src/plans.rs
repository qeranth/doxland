use serde_json::Value;
use sqlx::postgres::PgArguments;
use sqlx::{Arguments, AssertSqlSafe, PgPool, Row};
use time::OffsetDateTime;

use crate::{
    Store, api_keys, appeals, audit, bans, blocklist, bookmarks, channel, collections, comments,
    counters, erase, flags, idempotency, intel, jobs, migrate, notes, outbox, pastes, profile,
    reports, retention, revisions, search, search_index, stats, trending,
};

const SEED: &str = include_str!("../tests/fixtures/plan_seed.sql");
const SEED_ROUND3: &str = include_str!("../tests/fixtures/plan_seed_round3.sql");
const SEED_ROUND4: &str = include_str!("../tests/fixtures/plan_seed_round4.sql");
const SEED_ROUND5: &str = include_str!("../tests/fixtures/plan_seed_round5.sql");
const SEED_ROUND6: &str = include_str!("../tests/fixtures/plan_seed_round6.sql");
pub(crate) const FRESH_START: &str = include_str!("../tests/fixtures/plan_fresh_start.sql");
pub(crate) const LAST_BEFORE_FRESH_START: i64 = 89;
pub(crate) const EXACT_STATISTICS: &str = "DO $$ DECLARE t regclass; BEGIN \
     FOR t IN SELECT c.oid FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = 'core' AND c.relkind = 'r' LOOP \
     EXECUTE format('ALTER TABLE %s SET (autovacuum_enabled = false)', t); END LOOP; END $$; \
     SET default_statistics_target = 10000";

const LARGE: [&str; 28] = [
    "paste_revisions",
    "collections",
    "collection_items",
    "bookmarks",
    "paste_uniques",
    "appeals",
    "mod_notes",
    "pastes",
    "blobs",
    "comments",
    "reports",
    "scan_flags",
    "outbox",
    "paste_views",
    "idempotency_keys",
    "mod_audit",
    "banned_actors",
    "api_keys",
    "blocked_hashes",
    "jobs",
    "blob_intel",
    "user_ranks",
    "channel_feed",
    "scan_verdicts",
    "profile_bios",
    "profile_pins",
    "channel_restrictions",
    "channel_suppressions",
];

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    sql: &'static str,
    indexes: &'static [&'static str],
    seq_ok: &'static [&'static str],
    custom_only: bool,
}

const fn case(name: &'static str, sql: &'static str, indexes: &'static [&'static str]) -> Case {
    Case {
        name,
        sql,
        indexes,
        seq_ok: &[],
        custom_only: false,
    }
}

const fn one_shot(name: &'static str, sql: &'static str, indexes: &'static [&'static str]) -> Case {
    Case {
        custom_only: true,
        ..case(name, sql, indexes)
    }
}

const CASES: &[Case] = &[
    case("paste by id", pastes::SELECT_BY_ID, &["pastes_pkey"]),
    case("paste lock", pastes::LOCK_BY_ID, &["pastes_pkey"]),
    case(
        "paste content",
        pastes::CONTENT_BY_ID,
        &["pastes_pkey", "blobs_pkey"],
    ),
    case(
        "recent public",
        pastes::RECENT_PUBLIC,
        &["pastes_public_feed|pastes_status_feed"],
    ),
    case("pinned", pastes::PINNED, &["pastes_pkey"]),
    case(
        "archive",
        pastes::ARCHIVE,
        &["pastes_public_feed|pastes_status_feed"],
    ),
    case("user public", pastes::USER_PUBLIC, &["pastes_owner_feed"]),
    case("user all", pastes::USER_ALL, &["pastes_owner_feed"]),
    case(
        "account summary",
        pastes::ACCOUNT_SUMMARY,
        &[
            "pastes_owner_feed",
            "bookmarks_pkey|bookmarks_user",
            "collections_owner|collections_public",
        ],
    ),
    case("mod any", pastes::MOD_ANY, &["pastes_created"]),
    case("mod active", pastes::MOD_ACTIVE, &["pastes_status_feed"]),
    case("mod hidden", pastes::MOD_HIDDEN, &["pastes_status_feed"]),
    case("mod removed", pastes::MOD_REMOVED, &["pastes_status_feed"]),
    case("mod deleted", pastes::MOD_DELETED, &["pastes_status_feed"]),
    case(
        "create precheck",
        pastes::PRECHECK,
        &["pastes_pkey", "blocked_hashes_kind_hash_key"],
    ),
    case("blob by hash", pastes::BLOB_BY_HASH, &["blobs_pkey"]),
    case("tombstone", pastes::TOMBSTONE, &["pastes_pkey"]),
    case("lock blobs", pastes::LOCK_BLOBS, &["blobs_pkey"]),
    case("release blobs", pastes::RELEASE_BLOBS, &["blobs_pkey"]),
    one_shot(
        "search fts",
        search_index::CANDIDATES_FTS,
        &["search_index_body", "search_index_title", "pastes_pkey"],
    ),
    one_shot(
        "search fuzzy",
        search_index::CANDIDATES_FUZZY,
        &["search_index_grams", "pastes_pkey"],
    ),
    case("search rows", search::RANKED_ROWS, &["pastes_pkey"]),
    case(
        "public stats",
        stats::PUBLIC,
        &[
            "pastes_status_expiry",
            "pastes_consumed",
            "pastes_public_feed",
        ],
    ),
    Case {
        name: "moderation stats",
        sql: stats::MODERATION,
        indexes: &[
            "pastes_status_expiry",
            "reports_queue",
            "scan_flags_queue",
            "appeals_queue|appeals_open",
            "collections_status",
        ],
        seq_ok: &["banned_actors", "blocked_hashes"],
        custom_only: false,
    },
    case(
        "add views",
        counters::ADD_VIEWS,
        &["pastes_pkey", "paste_views_pkey"],
    ),
    case("lock pastes", counters::LOCK_PASTES_FROM, &["pastes_pkey"]),
    case(
        "lock pastes wrapped",
        counters::LOCK_PASTES_BEFORE,
        &["pastes_pkey"],
    ),
    case(
        "fix comment counts",
        counters::FIX_COMMENT_COUNTS,
        &["pastes_pkey", "comments_thread|comments_paste"],
    ),
    case(
        "lock blobs from",
        counters::LOCK_BLOBS_FROM,
        &["blobs_pkey"],
    ),
    case(
        "lock blobs wrapped",
        counters::LOCK_BLOBS_BEFORE,
        &["blobs_pkey"],
    ),
    case(
        "fix refcounts",
        counters::FIX_REFCOUNTS,
        &["blobs_pkey", "pastes_blob", "paste_revisions_blob"],
    ),
    case(
        "gc blobs",
        retention::GC_BLOBS,
        &["blobs_gc", "pastes_blob", "paste_revisions_blob"],
    ),
    case("known blobs", retention::KNOWN_BLOBS, &["blobs_pkey"]),
    case(
        "comments list",
        comments::LIST,
        &["comments_thread|comments_paste"],
    ),
    case("comment by id", comments::SELECT_BY_ID, &["comments_pkey"]),
    case("reports any", reports::LIST_ANY, &["reports_created"]),
    case("reports open", reports::LIST_OPEN, &["reports_queue"]),
    case(
        "reports resolved",
        reports::LIST_RESOLVED,
        &["reports_queue|reports_created"],
    ),
    case(
        "reports dismissed",
        reports::LIST_DISMISSED,
        &["reports_queue|reports_created"],
    ),
    case("reports for paste", reports::FOR_PASTE, &["reports_paste"]),
    case("flags any", flags::LIST_ANY, &["scan_flags_created"]),
    case("flags open", flags::LIST_OPEN, &["scan_flags_queue"]),
    case(
        "flags confirmed",
        flags::LIST_CONFIRMED,
        &["scan_flags_queue|scan_flags_created"],
    ),
    case(
        "flags dismissed",
        flags::LIST_DISMISSED,
        &["scan_flags_queue|scan_flags_created"],
    ),
    case("flags for paste", flags::FOR_PASTE, &["scan_flags_paste"]),
    case(
        "flag by key",
        flags::SELECT_BY_KEY,
        &["scan_flags_paste_id_blob_hash_detector_key|scan_flags_paste"],
    ),
    case("blocklist", blocklist::LIST, &["blocked_hashes_list"]),
    case(
        "blocked lookup",
        blocklist::IS_BLOCKED,
        &["blocked_hashes_kind_hash_key"],
    ),
    case(
        "blob blocked",
        blocklist::BLOB_BLOCKED,
        &["blobs_pkey|blobs_block_tag", "blocked_hashes_kind_hash_key"],
    ),
    case("api keys of owner", api_keys::LIST, &["api_keys_owner"]),
    case(
        "api key by hash",
        api_keys::FIND,
        &["api_keys_key_hash_key"],
    ),
    case("active ban", bans::ACTIVE, &["banned_actors_open"]),
    case("bans", bans::LIST_ALL, &["banned_actors_list"]),
    case("active bans", bans::LIST_ACTIVE, &["banned_actors_list"]),
    case("outbox claim", outbox::CLAIM, &["outbox_pending"]),
    case(
        "outbox mark",
        outbox::MARK_PUBLISHED,
        &["outbox_pkey|outbox_pending"],
    ),
    case("audit page", audit::LIST, &["mod_audit_pkey"]),
    case(
        "idempotency lookup",
        idempotency::EXISTING,
        &["idempotency_keys_pkey"],
    ),
    case("job claim", jobs::CLAIM, &["jobs_ready", "jobs_pkey"]),
    case("job heartbeat", jobs::HEARTBEAT, &["jobs_pkey"]),
    case("job complete", jobs::COMPLETE, &["jobs_pkey"]),
    case("job fail", jobs::FAIL, &["jobs_pkey"]),
    case("job reap", jobs::REAP, &["jobs_leases", "jobs_pkey"]),
    case("job by id", jobs::SELECT_BY_ID, &["jobs_pkey"]),
    case("jobs queued", jobs::LIST_QUEUED, &["jobs_list|jobs_ready"]),
    case(
        "jobs running",
        jobs::LIST_RUNNING,
        &["jobs_list|jobs_leases"],
    ),
    case("jobs dead", jobs::LIST_DEAD, &["jobs_list|jobs_finished"]),
    case("jobs done", jobs::LIST_DONE, &["jobs_list|jobs_finished"]),
    case("job retry", jobs::RETRY, &["jobs_pkey"]),
    case("job wake", jobs::WAKE, &["jobs_dedupe"]),
    Case {
        name: "job counts",
        sql: jobs::COUNTS,
        indexes: &[],
        seq_ok: &["jobs"],
        custom_only: false,
    },
    case("forks public", pastes::FORKS_PUBLIC, &["pastes_forks"]),
    case("forks self", pastes::FORKS_SELF, &["pastes_forks"]),
    case("forks staff", pastes::FORKS_STAFF, &["pastes_forks"]),
    case("consume", pastes::CONSUME, &["pastes_pkey"]),
    case(
        "revision state",
        pastes::REVISION_STATE,
        &["paste_revisions_pkey"],
    ),
    case(
        "drop revisions",
        pastes::DROP_REVISIONS,
        &["paste_revisions_pkey"],
    ),
    case("drop pins", pastes::DROP_EXTRAS[0], &[]),
    case(
        "drop bookmarks",
        pastes::DROP_EXTRAS[1],
        &["bookmarks_paste"],
    ),
    case(
        "drop collection items",
        pastes::DROP_EXTRAS[2],
        &["collection_items_paste"],
    ),
    case("drop trending", pastes::DROP_EXTRAS[3], &[]),
    case(
        "drop uniques",
        pastes::DROP_EXTRAS[4],
        &["paste_uniques_pkey"],
    ),
    case(
        "clear review tokens",
        pastes::CLEAR_REVIEW_TOKENS,
        &["reports_paste"],
    ),
    case("close appeals", pastes::CLOSE_APPEALS, &["appeals_open"]),
    case(
        "edit lock",
        revisions::LOCK_EDIT,
        &["pastes_pkey", "blobs_pkey"],
    ),
    case("supersede", revisions::SUPERSEDE, &["pastes_pkey"]),
    case("apply edit", revisions::APPLY_EDIT, &["pastes_pkey"]),
    case("add reference", revisions::ADD_REFERENCE, &["blobs_pkey"]),
    case("revisions", revisions::REVISIONS, &["paste_revisions_pkey"]),
    case("revision", revisions::REVISION, &["paste_revisions_pkey"]),
    case(
        "remove revision",
        revisions::REMOVE,
        &["paste_revisions_pkey"],
    ),
    case(
        "revisions of blob",
        revisions::OF_BLOB,
        &["paste_revisions_pkey|paste_revisions_blob", "pastes_pkey"],
    ),
    case(
        "revision by envelope",
        revisions::ENVELOPE_CANDIDATES,
        &["paste_revisions_pkey"],
    ),
    case("fork source", revisions::FORK_SOURCE, &["pastes_pkey"]),
    case(
        "collection",
        collections::SELECT_BY_ID,
        &[
            "collections_pkey",
            "collection_items_pkey|collection_items_position",
        ],
    ),
    case(
        "collection lock",
        collections::LOCK_BY_ID,
        &[
            "collections_pkey",
            "collection_items_pkey|collection_items_position",
        ],
    ),
    case(
        "collection update",
        collections::UPDATE,
        &["collections_pkey"],
    ),
    case(
        "collection touch",
        collections::TOUCH,
        &["collections_pkey"],
    ),
    case(
        "collections owned",
        collections::COUNT_OWNED,
        &["collections_owner|collections_public"],
    ),
    case(
        "collection item state",
        collections::ITEM_STATE,
        &["collection_items_pkey|collection_items_position"],
    ),
    case(
        "collection renumber",
        collections::RENUMBER,
        &["collection_items_pkey|collection_items_position"],
    ),
    case(
        "collection move",
        collections::MOVE_ITEM,
        &["collection_items_pkey|collection_items_position"],
    ),
    case(
        "collection item remove",
        collections::REMOVE_ITEM,
        &["collection_items_pkey|collection_items_paste"],
    ),
    case(
        "collection manage items",
        collections::MANAGE_ITEMS,
        &[
            "collection_items_pkey|collection_items_position",
            "pastes_pkey",
        ],
    ),
    case(
        "collection public items",
        collections::PUBLIC_ITEMS,
        &[
            "collection_items_pkey|collection_items_position",
            "pastes_pkey",
        ],
    ),
    case(
        "collection public count",
        collections::PUBLIC_COUNT,
        &[
            "collection_items_pkey|collection_items_position",
            "pastes_pkey",
        ],
    ),
    case(
        "user collections",
        collections::USER_ALL,
        &["collections_owner"],
    ),
    case(
        "user public collections",
        collections::USER_PUBLIC,
        &["collections_public"],
    ),
    case(
        "staff collections",
        collections::STAFF_ANY,
        &["collections_created"],
    ),
    case(
        "staff active collections",
        collections::STAFF_ACTIVE,
        &["collections_status"],
    ),
    case(
        "staff hidden collections",
        collections::STAFF_HIDDEN,
        &["collections_status"],
    ),
    case(
        "collection status",
        collections::SET_STATUS,
        &["collections_pkey"],
    ),
    case("bookmark exists", bookmarks::EXISTS, &["bookmarks_pkey"]),
    case(
        "bookmark count",
        bookmarks::COUNT,
        &["bookmarks_pkey|bookmarks_user"],
    ),
    case(
        "bookmark delete",
        bookmarks::DELETE,
        &["bookmarks_pkey|bookmarks_paste"],
    ),
    case(
        "bookmarks",
        bookmarks::LIST,
        &["bookmarks_user", "pastes_pkey"],
    ),
    case(
        "add uniques",
        trending::ADD_UNIQUES,
        &["pastes_pkey", "paste_uniques_pkey"],
    ),
    Case {
        name: "compute trending",
        sql: trending::COMPUTE,
        indexes: &[
            "paste_uniques_day",
            "pastes_pkey",
            "reports_paste",
            "scan_flags_paste",
        ],
        seq_ok: &["paste_uniques"],
        custom_only: false,
    },
    case(
        "trending",
        trending::READ,
        &["pastes_pkey", "reports_paste", "scan_flags_paste"],
    ),
    case(
        "rollup day",
        stats::ROLLUP_DAY,
        &["pastes_created|pastes_status_feed"],
    ),
    case(
        "rollup syntax day",
        stats::ROLLUP_SYNTAX_DAY,
        &["pastes_created|pastes_status_feed"],
    ),
    case("missing days", stats::MISSING_DAYS, &[]),
    case("stats days", stats::DAYS, &[]),
    case("stats syntaxes", stats::SYNTAXES, &[]),
    case(
        "stats totals",
        stats::TOTALS,
        &[
            "pastes_status_expiry",
            "pastes_consumed",
            "pastes_public_feed",
            "collections_public",
        ],
    ),
    case("appeal", appeals::SELECT_BY_ID, &["appeals_pkey"]),
    case("appeal lock", appeals::LOCK_APPEAL, &["appeals_pkey"]),
    case(
        "latest appeal",
        appeals::LATEST,
        &["appeals_paste_id_against_changed_at_key|appeals_open"],
    ),
    case(
        "user appeals",
        appeals::OF_USER,
        &["appeals_owner", "pastes_pkey"],
    ),
    case("appeals", appeals::LIST_ANY, &["appeals_created"]),
    case("open appeals", appeals::LIST_OPEN, &["appeals_queue"]),
    case(
        "granted appeals",
        appeals::LIST_GRANTED,
        &["appeals_queue|appeals_created"],
    ),
    case(
        "denied appeals",
        appeals::LIST_DENIED,
        &["appeals_queue|appeals_created"],
    ),
    case(
        "closed appeals",
        appeals::LIST_CLOSED,
        &["appeals_queue|appeals_created"],
    ),
    case("decide appeal", appeals::DECIDE, &["appeals_pkey"]),
    case("notes", notes::LIST, &["mod_notes_target"]),
    case("note delete", notes::DELETE, &["mod_notes_pkey"]),
    case(
        "collection reports",
        reports::FOR_COLLECTION,
        &["reports_collection"],
    ),
    case("review token", reports::REVIEW_TOKEN, &["reports_pkey"]),
    case("erase remaining", erase::REMAINING, &["pastes_owner_feed"]),
    case("erase batch", erase::LOCK_BATCH, &["pastes_owner_feed"]),
    case(
        "erase collections",
        erase::DELETE_COLLECTIONS,
        &["collections_owner|collections_public"],
    ),
    case(
        "erase bookmarks",
        erase::DELETE_BOOKMARKS,
        &["bookmarks_pkey|bookmarks_user"],
    ),
    case(
        "erase commented",
        erase::LOCK_COMMENTED,
        &["comments_author", "pastes_pkey"],
    ),
    case(
        "erase comments",
        erase::DELETE_COMMENTS,
        &["comments_author", "pastes_pkey"],
    ),
    case("erase appeals", erase::CLOSE_APPEALS, &["appeals_owner"]),
    case(
        "comment cap",
        comments::COUNT_CAPPED,
        &["comments_thread|comments_paste"],
    ),
    case(
        "live revision blob",
        flags::LIVE_BLOB,
        &["paste_revisions_pkey|paste_revisions_blob"],
    ),
    case(
        "blocklist by key",
        blocklist::BY_KEY,
        &["blocked_hashes_kind_hash_key"],
    ),
    case(
        "blocklist keep",
        blocklist::INSERT_OR_KEEP,
        &["blocked_hashes_kind_hash_key"],
    ),
    case(
        "blocklist match flags",
        blocklist::OPEN_MATCH_FLAGS,
        &["blobs_block_tag", "pastes_blob", "paste_revisions_blob"],
    ),
    case(
        "blocklist content",
        blocklist::SHARE_CONTENT,
        &["pastes_pkey", "blobs_pkey"],
    ),
    case("invalid indexes", migrate::INVALID_INDEXES, &[]),
    case(
        "archive text",
        pastes::ARCHIVE_TEXT,
        &["pastes_public_kind"],
    ),
    case(
        "archive code",
        pastes::ARCHIVE_CODE,
        &["pastes_public_kind"],
    ),
    case(
        "archive mixed",
        pastes::ARCHIVE_MIXED,
        &["pastes_public_kind"],
    ),
    case(
        "archive data",
        pastes::ARCHIVE_DATA,
        &["pastes_public_kind"],
    ),
    case("archive log", pastes::ARCHIVE_LOG, &["pastes_public_kind"]),
    case(
        "archive diff",
        pastes::ARCHIVE_DIFF,
        &["pastes_public_kind"],
    ),
    case(
        "archive markdown",
        pastes::ARCHIVE_MARKDOWN,
        &["pastes_public_kind"],
    ),
    case("archive art", pastes::ARCHIVE_ART, &["pastes_public_kind"]),
    case(
        "insert blob intel",
        pastes::INSERT_BLOB_INTEL,
        &["blob_intel_pkey"],
    ),
    case("blob intel", intel::BLOB_INTEL, &["blob_intel_pkey"]),
    case(
        "intel backlog",
        intel::BACKLOG_FIRST,
        &["pastes_intel_backlog"],
    ),
    case(
        "intel backlog after",
        intel::BACKLOG_AFTER,
        &["pastes_intel_backlog"],
    ),
    one_shot(
        "intel backlog count",
        intel::BACKLOG_COUNT,
        &["pastes_intel_backlog"],
    ),
    case("intel apply lock", intel::APPLY_LOCK, &["pastes_pkey"]),
    case("intel apply", intel::APPLY, &["pastes_pkey"]),
    case("stats kinds", stats::KINDS, &["pastes_public_feed"]),
    case("rank share", channel::RANK_SHARE, &["user_ranks_pkey"]),
    case("rank version", channel::RANK_VERSION, &["user_ranks_pkey"]),
    case("rank push", channel::RANK_PUSH, &["user_ranks_pkey"]),
    case("ranks", channel::RANKS, &["user_ranks_pkey"]),
    case("feed", channel::FEED, &["channel_feed_pkey"]),
    case("feed state", channel::FEED_STATE, &[]),
    case("append pastes", channel::APPEND_PASTES, &[]),
    case("append user", channel::APPEND_USER, &[]),
    case(
        "verdict upsert",
        channel::UPSERT_VERDICT,
        &["scan_verdicts_pkey"],
    ),
    case(
        "revision of",
        channel::REVISION_OF,
        &["paste_revisions_pkey"],
    ),
    Case {
        name: "facts",
        sql: channel::FACTS,
        indexes: &[
            "pastes_pkey",
            "scan_verdicts_pkey",
            "scan_flags_paste",
            "reports_paste",
            "user_ranks_pkey",
            "banned_actors_open",
            "channel_restrictions_open",
        ],
        seq_ok: &["channel_suppressions"],
        custom_only: false,
    },
    case(
        "recent",
        channel::RECENT,
        &["pastes_public_feed|pastes_status_feed"],
    ),
    case(
        "suppress",
        channel::SUPPRESS,
        &["channel_suppressions_pkey"],
    ),
    case(
        "unsuppress",
        channel::UNSUPPRESS,
        &["channel_suppressions_pkey"],
    ),
    case(
        "open restriction lock",
        channel::OPEN_RESTRICTION_LOCK,
        &["channel_restrictions_open"],
    ),
    case(
        "lift expired",
        channel::LIFT_EXPIRED,
        &["channel_restrictions_pkey"],
    ),
    case("insert restriction", channel::INSERT_RESTRICTION, &[]),
    case(
        "lock restriction",
        channel::LOCK_RESTRICTION,
        &["channel_restrictions_pkey"],
    ),
    case(
        "lift restriction",
        channel::LIFT_RESTRICTION,
        &["channel_restrictions_pkey"],
    ),
    case(
        "open restrictions",
        channel::OPEN_RESTRICTIONS,
        &["channel_restrictions_list|channel_restrictions_open"],
    ),
    case(
        "restriction of",
        channel::RESTRICTION_OF,
        &["channel_restrictions_open"],
    ),
    case("bio link", profile::BIO_LINK, &["profile_bios_pkey"]),
    case(
        "bio link lock",
        profile::BIO_LINK_LOCK,
        &["profile_bios_pkey"],
    ),
    case("link bio", profile::LINK_BIO, &["profile_bios_pkey"]),
    case("unlink bio", profile::UNLINK_BIO, &["profile_bios_pkey"]),
    case("touch bio", profile::TOUCH_BIO, &["profile_bios_pkey"]),
    case(
        "clear pins",
        profile::CLEAR_PINS,
        &["profile_pins_pkey|profile_pins_position"],
    ),
    case("insert pins", profile::INSERT_PINS, &[]),
    case(
        "profile pins",
        profile::PINS,
        &["profile_pins_pkey|profile_pins_position", "pastes_pkey"],
    ),
    case(
        "profile rank",
        profile::PROFILE_RANK,
        &["user_ranks_pkey", "banned_actors_open"],
    ),
    case(
        "profile bio",
        profile::BIO,
        &["profile_bios_pkey", "pastes_pkey", "scan_verdicts_pkey"],
    ),
    case(
        "drop profile pins",
        pastes::DROP_EXTRAS[5],
        &["profile_pins_paste"],
    ),
    case(
        "drop profile bio",
        pastes::DROP_EXTRAS[6],
        &["profile_bios_paste_id_key"],
    ),
    case(
        "drop vault entries",
        pastes::DROP_EXTRAS[7],
        &["vault_entries_paste"],
    ),
    case("prune feed state", retention::PRUNE_FEED, &[]),
    case("public of", blocklist::PUBLIC_OF, &["pastes_pkey"]),
    case(
        "paste visibility",
        flags::PASTE_VISIBILITY,
        &["pastes_pkey"],
    ),
    case(
        "erase pins",
        erase::DELETE_PINS,
        &["profile_pins_pkey|profile_pins_position"],
    ),
    case("erase bio", erase::DELETE_BIO, &["profile_bios_pkey"]),
];

const STEP_INDEXES: [(&str, &[&str]); 22] = [
    ("expire", &["pastes_expiry"]),
    ("consumed", &["pastes_consumed"]),
    ("purge_removed", &["pastes_state_age"]),
    ("drop_tombstones", &["pastes_state_age"]),
    ("creator_ips", &["pastes_creator_ip"]),
    ("comment_ips", &["comments_ip_age"]),
    ("reporter_ips", &["reports_resolved_age"]),
    ("ip_day_keys", &["object_keys_pkey"]),
    ("review_tokens", &["reports_review_token_age"]),
    ("outbox", &["outbox_published"]),
    ("reports", &["reports_resolved_age"]),
    ("flags", &["scan_flags_resolved_age"]),
    ("views", &["paste_views_day"]),
    ("uniques", &["paste_uniques_day"]),
    ("daily_stats", &["daily_stats_pkey"]),
    ("notes", &["mod_notes_deleted"]),
    ("idempotency_keys", &["idempotency_keys_expiry"]),
    ("done_jobs", &["jobs_finished"]),
    ("dead_jobs", &["jobs_finished"]),
    ("intel_stale", &["blob_intel_engine"]),
    ("channel_feed", &["channel_feed_age"]),
    ("scan_verdicts", &["scan_verdicts_age"]),
];

fn cases() -> Vec<Case> {
    let mut all = CASES.to_vec();
    for (step, (name, indexes)) in retention::STEPS.iter().zip(STEP_INDEXES) {
        assert_eq!(step.name(), name);
        all.push(case(name, step.sql(), indexes));
    }
    all
}

fn collect(node: &Value, out: &mut Vec<(String, String, String)>) {
    if let Some(plan) = node.get("Plan") {
        collect(plan, out);
    }
    if let Some(kind) = node.get("Node Type").and_then(Value::as_str) {
        let text = |key: &str| {
            node.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        out.push((kind.to_owned(), text("Relation Name"), text("Index Name")));
        for arbiter in node
            .get("Conflict Arbiter Indexes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            out.push((kind.to_owned(), text("Relation Name"), arbiter.to_owned()));
        }
    }
    for child in node
        .get("Plans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        collect(child, out);
    }
    if let Some(items) = node.as_array() {
        for item in items {
            collect(item, out);
        }
    }
}

fn check(case: &Case, label: &str, plan: &Value) -> Vec<String> {
    let mut nodes = Vec::new();
    collect(plan, &mut nodes);
    let mut problems = Vec::new();
    for (kind, relation, _) in &nodes {
        if kind == "Seq Scan"
            && LARGE.contains(&relation.as_str())
            && !case.seq_ok.contains(&relation.as_str())
        {
            problems.push(format!(
                "{} ({label}): sequential scan on {relation}",
                case.name
            ));
        }
    }
    for index in case.indexes {
        if !index
            .split('|')
            .any(|choice| nodes.iter().any(|(_, _, used)| used == choice))
        {
            problems.push(format!(
                "{} ({label}): index {index} unused in {nodes:?}",
                case.name
            ));
        }
    }
    if case.sql == search_index::CANDIDATES_FTS
        && !nodes.iter().any(|(kind, _, _)| kind == "BitmapOr")
    {
        problems.push(format!(
            "{} ({label}): the configuration branches are not one BitmapOr in {nodes:?}",
            case.name
        ));
    }
    problems
}

#[derive(Clone, Copy)]
enum Bind {
    Text(&'static str),
    NoText,
    Ago(i64),
    NoAt,
    Int8(i64),
    Int4(i32),
    MaxUuid,
    NoUuid,
    Owner,
    Tokens(&'static [i64]),
    Flag(bool),
    Day(i64),
    Pastes(u32),
    Owners(u32),
}

struct Custom {
    name: &'static str,
    sql: &'static str,
    binds: &'static [Bind],
}

const LISTING_AFTER: [Bind; 3] = [
    Bind::Ago(3 * 86_400),
    Bind::Text("P00000020000"),
    Bind::Int8(51),
];
const FIRST_PAGE: [Bind; 3] = [Bind::NoAt, Bind::NoText, Bind::Int8(51)];

const CUSTOM: &[Custom] = &[
    Custom {
        name: "archive",
        sql: pastes::ARCHIVE,
        binds: &LISTING_AFTER,
    },
    Custom {
        name: "archive",
        sql: pastes::ARCHIVE,
        binds: &FIRST_PAGE,
    },
    Custom {
        name: "user all",
        sql: pastes::USER_ALL,
        binds: &[Bind::Owner, Bind::NoAt, Bind::NoText, Bind::Int8(51)],
    },
    Custom {
        name: "mod hidden",
        sql: pastes::MOD_HIDDEN,
        binds: &LISTING_AFTER,
    },
    Custom {
        name: "search fts",
        sql: search_index::CANDIDATES_FTS,
        binds: &[
            Bind::Tokens(&[17, 4242, 31_337]),
            Bind::NoText,
            Bind::Int8(5_000),
        ],
    },
    Custom {
        name: "search fts",
        sql: search_index::CANDIDATES_FTS,
        binds: &[
            Bind::Tokens(&[17, 4242]),
            Bind::Text("log"),
            Bind::Int8(5_000),
        ],
    },
    Custom {
        name: "search fuzzy",
        sql: search_index::CANDIDATES_FUZZY,
        binds: &[
            Bind::Tokens(&[5, 77, 912, 4_001, 12_345]),
            Bind::Text("code"),
            Bind::Int8(5_000),
        ],
    },
    Custom {
        name: "archive text",
        sql: pastes::ARCHIVE_TEXT,
        binds: &LISTING_AFTER,
    },
    Custom {
        name: "archive art",
        sql: pastes::ARCHIVE_ART,
        binds: &FIRST_PAGE,
    },
    Custom {
        name: "intel backlog",
        sql: intel::BACKLOG_FIRST,
        binds: &[Bind::Int4(2), Bind::Int8(50)],
    },
    Custom {
        name: "intel backlog",
        sql: intel::BACKLOG_FIRST,
        binds: &[Bind::Int4(3), Bind::Int8(50)],
    },
    Custom {
        name: "intel backlog after",
        sql: intel::BACKLOG_AFTER,
        binds: &[
            Bind::Int4(3),
            Bind::Int4(1),
            Bind::Ago(3 * 86_400),
            Bind::Text("P00000020000"),
            Bind::Int8(50),
        ],
    },
    Custom {
        name: "intel backlog count",
        sql: intel::BACKLOG_COUNT,
        binds: &[Bind::Int4(1), Bind::Int8(100_000)],
    },
    Custom {
        name: "stats kinds",
        sql: stats::KINDS,
        binds: &[],
    },
    Custom {
        name: "comments list",
        sql: comments::LIST,
        binds: &[
            Bind::Text("P00000000007"),
            Bind::Flag(false),
            Bind::NoUuid,
            Bind::NoUuid,
            Bind::Int8(51),
        ],
    },
    Custom {
        name: "reports open",
        sql: reports::LIST_OPEN,
        binds: &[Bind::NoAt, Bind::NoUuid, Bind::Int8(51), Bind::NoText],
    },
    Custom {
        name: "flags open",
        sql: flags::LIST_OPEN,
        binds: &[Bind::Ago(3 * 86_400), Bind::MaxUuid, Bind::Int8(51)],
    },
    Custom {
        name: "public stats",
        sql: stats::PUBLIC,
        binds: &[],
    },
    Custom {
        name: "job claim",
        sql: jobs::CLAIM,
        binds: &[Bind::Text("host:1:00000000"), Bind::Int4(30)],
    },
    Custom {
        name: "outbox claim",
        sql: outbox::CLAIM,
        binds: &[Bind::Int8(100)],
    },
    Custom {
        name: "gc blobs",
        sql: retention::GC_BLOBS,
        binds: &[Bind::Ago(3600), Bind::Int8(500)],
    },
    Custom {
        name: "forks public",
        sql: pastes::FORKS_PUBLIC,
        binds: &[
            Bind::Text("P00000000010"),
            Bind::NoAt,
            Bind::NoText,
            Bind::Int8(51),
        ],
    },
    Custom {
        name: "forks self",
        sql: pastes::FORKS_SELF,
        binds: &[
            Bind::Text("P00000000010"),
            Bind::Owner,
            Bind::NoAt,
            Bind::NoText,
            Bind::Int8(51),
        ],
    },
    Custom {
        name: "user collections",
        sql: collections::USER_ALL,
        binds: &[
            Bind::Owner,
            Bind::NoText,
            Bind::NoAt,
            Bind::NoText,
            Bind::Int8(51),
        ],
    },
    Custom {
        name: "user public collections",
        sql: collections::USER_PUBLIC,
        binds: &[
            Bind::Owner,
            Bind::Text("P00000000040"),
            Bind::NoAt,
            Bind::NoText,
            Bind::Int8(51),
        ],
    },
    Custom {
        name: "collection public items",
        sql: collections::PUBLIC_ITEMS,
        binds: &[
            Bind::Text("C00000000003"),
            Bind::Flag(true),
            Bind::Owner,
            Bind::Int8(50),
            Bind::Int8(0),
        ],
    },
    Custom {
        name: "bookmarks",
        sql: bookmarks::LIST,
        binds: &[Bind::Owner, Bind::NoAt, Bind::NoText, Bind::Int8(51)],
    },
    Custom {
        name: "user appeals",
        sql: appeals::OF_USER,
        binds: &[Bind::Owner, Bind::NoAt, Bind::NoUuid, Bind::Int8(51)],
    },
    Custom {
        name: "open appeals",
        sql: appeals::LIST_OPEN,
        binds: &[Bind::NoAt, Bind::NoUuid, Bind::Int8(51)],
    },
    Custom {
        name: "notes",
        sql: notes::LIST,
        binds: &[
            Bind::Text("paste"),
            Bind::Text("P00000000013"),
            Bind::NoAt,
            Bind::NoUuid,
            Bind::Int8(51),
        ],
    },
    Custom {
        name: "rollup day",
        sql: stats::ROLLUP_DAY,
        binds: &[Bind::Day(1), Bind::Flag(true)],
    },
    Custom {
        name: "erase remaining",
        sql: erase::REMAINING,
        binds: &[Bind::Owner],
    },
    Custom {
        name: "stats totals",
        sql: stats::TOTALS,
        binds: &[],
    },
    Custom {
        name: "compute trending",
        sql: trending::COMPUTE,
        binds: &[],
    },
    Custom {
        name: "trending",
        sql: trending::READ,
        binds: &[Bind::Int8(100)],
    },
    Custom {
        name: "facts",
        sql: channel::FACTS,
        binds: &[Bind::Pastes(100)],
    },
    Custom {
        name: "ranks",
        sql: channel::RANKS,
        binds: &[Bind::Owners(200)],
    },
    Custom {
        name: "feed",
        sql: channel::FEED,
        binds: &[Bind::Int8(150_000), Bind::Int8(500)],
    },
    Custom {
        name: "recent",
        sql: channel::RECENT,
        binds: &[Bind::Ago(3600), Bind::NoAt, Bind::NoText, Bind::Int8(101)],
    },
    Custom {
        name: "recent",
        sql: channel::RECENT,
        binds: &[
            Bind::Ago(172_800),
            Bind::Ago(7200),
            Bind::Text("P00000000500"),
            Bind::Int8(101),
        ],
    },
    Custom {
        name: "open restrictions",
        sql: channel::OPEN_RESTRICTIONS,
        binds: &[Bind::NoAt, Bind::NoUuid, Bind::Int8(51)],
    },
    Custom {
        name: "profile pins",
        sql: profile::PINS,
        binds: &[Bind::Owner],
    },
    Custom {
        name: "profile bio",
        sql: profile::BIO,
        binds: &[Bind::Owner],
    },
    Custom {
        name: "profile rank",
        sql: profile::PROFILE_RANK,
        binds: &[Bind::Owner],
    },
    Custom {
        name: "restriction of",
        sql: channel::RESTRICTION_OF,
        binds: &[Bind::Owner],
    },
];

fn arguments(binds: &[Bind]) -> PgArguments {
    let now = OffsetDateTime::now_utc();
    let mut arguments = PgArguments::default();
    for bind in binds {
        let added = match *bind {
            Bind::Text(value) => arguments.add(value),
            Bind::NoText => arguments.add(None::<&str>),
            Bind::Ago(seconds) => arguments.add(now - time::Duration::seconds(seconds)),
            Bind::NoAt => arguments.add(None::<OffsetDateTime>),
            Bind::Int8(value) => arguments.add(value),
            Bind::Int4(value) => arguments.add(value),
            Bind::MaxUuid => arguments.add(uuid::Uuid::max()),
            Bind::NoUuid => arguments.add(None::<uuid::Uuid>),
            Bind::Owner => arguments.add(uuid::Uuid::from_u128(
                0x0000_0000_0000_7000_8000_0000_0000_0001,
            )),
            Bind::Tokens(values) => arguments.add(values.to_vec()),
            Bind::Flag(value) => arguments.add(value),
            Bind::Day(days) => arguments.add((now - time::Duration::days(days)).date()),
            Bind::Pastes(count) => arguments.add(
                (0..count)
                    .map(|n| format!("P{:011}", 1 + (u64::from(n) * 1999) % 200_000))
                    .collect::<Vec<String>>(),
            ),
            Bind::Owners(count) => arguments.add(
                (1..=count)
                    .map(|n| {
                        uuid::Uuid::from_u128(
                            0x0000_0000_0000_7000_8000_0000_0000_0000 | u128::from(n),
                        )
                    })
                    .collect::<Vec<uuid::Uuid>>(),
            ),
        };
        added.unwrap();
    }
    arguments
}

async fn explain(pool: &PgPool, sql: &str, arguments: Option<PgArguments>) -> Value {
    match arguments {
        Some(arguments) => {
            sqlx::query_scalar_with(
                AssertSqlSafe(format!("EXPLAIN (FORMAT JSON) {sql}")),
                arguments,
            )
            .fetch_one(pool)
            .await
        }
        None => sqlx::raw_sql(AssertSqlSafe(format!(
            "EXPLAIN (GENERIC_PLAN, FORMAT JSON) {sql}"
        )))
        .fetch_one(pool)
        .await
        .and_then(|row| row.try_get::<Value, _>(0)),
    }
    .unwrap_or_else(|error| panic!("{sql}: {error}"))
}

#[sqlx::test(migrations = false)]
async fn hot_queries_use_their_indexes_on_a_large_dataset(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::from_pool(
        pool.clone(),
        dir.path(),
        crate::Keys::new(crate::testkeyd::keyd().await),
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
        .run_to(LAST_BEFORE_FRESH_START, &pool)
        .await
        .unwrap();
    sqlx::raw_sql(FRESH_START)
        .execute(&mut *session)
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let unvalidated: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_constraint c JOIN pg_namespace n ON n.oid = c.connamespace \
         WHERE n.nspname = 'core' AND NOT c.convalidated",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(unvalidated, 0);
    sqlx::raw_sql(SEED_ROUND3)
        .execute(&mut *session)
        .await
        .unwrap();
    sqlx::raw_sql(SEED_ROUND4)
        .execute(&mut *session)
        .await
        .unwrap();
    sqlx::raw_sql(SEED_ROUND5)
        .execute(&mut *session)
        .await
        .unwrap();
    sqlx::raw_sql(SEED_ROUND6)
        .execute(&mut *session)
        .await
        .unwrap();
    sqlx::raw_sql(EXACT_STATISTICS)
        .execute(&mut *session)
        .await
        .unwrap();
    sqlx::raw_sql(
        "VACUUM (ANALYZE) blobs, pastes, pins, paste_views, comments, reports, scan_flags, \
         blocked_hashes, api_keys, banned_actors, outbox, mod_audit, idempotency_keys, jobs, \
         job_schedules, paste_revisions, collections, collection_items, bookmarks, paste_uniques, \
         trending, daily_stats, daily_syntax_stats, appeals, mod_notes, blob_intel, user_ranks, \
         channel_feed, scan_verdicts, profile_bios, profile_pins, channel_restrictions, \
         channel_suppressions, search_index",
    )
    .execute(&mut *session)
    .await
    .unwrap();
    drop(session);
    let pastes: i64 = sqlx::query_scalar("SELECT count(*) FROM pastes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(pastes, 202_000);
    let all = cases();
    let mut problems = Vec::new();
    for case in all.iter().filter(|case| !case.custom_only) {
        let plan = explain(&pool, case.sql, None).await;
        problems.extend(check(case, "generic", &plan));
    }
    for custom in CUSTOM {
        let case = all
            .iter()
            .find(|case| case.name == custom.name && case.sql == custom.sql)
            .unwrap_or_else(|| panic!("{}", custom.name));
        let plan = explain(&pool, custom.sql, Some(arguments(custom.binds))).await;
        problems.extend(check(case, "custom", &plan));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

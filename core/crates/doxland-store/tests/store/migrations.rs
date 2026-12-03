use std::time::Duration as StdDuration;

use doxland_store::{
    BlobHash, JobState, NewJob, PasteEdit, PasteId, PasteStatus, RevisionChange, SearchMode,
    SearchPageRequest, StoreError, TombstoneReason, UserId, Username,
};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::common::{admin, env, paste, unlisted};

const ROUND_SEVEN_FIRST: i64 = 60;
const ROUND_EIGHT_FIRST: i64 = 99;
const ROUND_EIGHT_LAST: i64 = 139;
const ROUND_EIGHT_KINDS: [(&str, i32, i32); 2] =
    [("friends.prune", 3600, 300), ("groups.prune", 600, 120)];
const ROUND_SEVEN_KINDS: [&str; 10] = [
    "crew.sweep",
    "dm.prune",
    "keys.rewrap",
    "live.prune",
    "media.expire",
    "media.process",
    "media.quota",
    "search.reindex",
    "today.pick",
    "tokens.reseal",
];

fn all_versions() -> Vec<i64> {
    sqlx::migrate!("../../migrations")
        .iter()
        .map(|migration| migration.version)
        .collect()
}

fn created_since_round_seven(table: &str) -> bool {
    sqlx::migrate!("../../migrations")
        .iter()
        .filter(|migration| migration.version >= ROUND_SEVEN_FIRST)
        .any(|migration| {
            let sql = migration.sql.as_str().to_ascii_lowercase();
            sql.contains(&format!("create table {table} "))
                || sql.contains(&format!("create table {table}("))
                || sql.contains(&format!("create table if not exists {table} "))
        })
}

const CHECKSUMS: [(i64, &str); 52] = [
    (
        1,
        "9a4e1c8f344896cce4934f37d213ba04a1c9f0be6aeb39cd51d6328829cd0f9aac73ab664adf289ae50d31953777006a",
    ),
    (
        2,
        "990927114bfedab43991f3bda7e7ad41a93d00b8bf7b537b5e67ad4636bfe796d656a0ac0e66e923ca811bd9d66f982e",
    ),
    (
        3,
        "20325622e0a40b8e43fd2236530f936f07e8d99ab75bf7b0688ea85761d002454880f26d855024004267fc3fb7106204",
    ),
    (
        4,
        "3aec0211c3f0d49cb13a02e2cc91ebeac68733da3a2719b28f9f89abc54e43e881e4ab7f3d7e8ed8134617f5fa04d86a",
    ),
    (
        5,
        "63a9f98c7334586cdc6e74742fa6b1c54cb64184c10b5f0104199c96cd43322ec81271843b3e48bfad4fad92b3e8ee1d",
    ),
    (
        6,
        "c378f8dd5785ed574904099e0acf9fba7bfa36c0f9882d0f910bdd877525abab33d6eb9fa0e27cc68a0148140bd695a4",
    ),
    (
        7,
        "0fb943f16ac7b2b70ceaf38532e8a9d7f00798629112e16a1f79670244393be10f25a1c3e948bf85287ce158557815fd",
    ),
    (
        8,
        "f2b4821f8ceea2779eacf8f3cbdaa4b310c9806e39067f1c4c4697f9c00a50bf3507c6b24eaa9cbf304dbf0f024e2d22",
    ),
    (
        9,
        "44b0069079563b4d8301162cd74bb898e7324dc7d2bc60a737c15e093cadeb54e0600c2a634c08a8091cc8518c309f23",
    ),
    (
        10,
        "df6a0e40b868e64de1ea6d35c8d49749609bc620a936f0b155fd8b3100c7540e26d3cfc9af43c1b020d3988240f5b9af",
    ),
    (
        11,
        "cfd0cbb8494116892f9197d5d88feda2f53fa64af760c7eccd46e5f43b56bd552a1ddce16e16e02627bd3fccb741e1f4",
    ),
    (
        12,
        "b50b8cf1782baef9c69b3e816dda8b53f9f853354c3a83083d0107b364dc89700d10fa25cff97f05566682d72c52d9b4",
    ),
    (
        13,
        "b3bfbbc9f591bb557886708084824a350c13cc4c27e3bcf9c7022b4387355fd9a0bf3924efc05c19d48a227ece304b32",
    ),
    (
        14,
        "e94ba34aa69290f604f5c6b6c5d0f17a110371271cc80867b4662bdeb42159843cea16a7169dbfc5584c822a6f223b01",
    ),
    (
        15,
        "11da927f926d229b4a860d03e68a2561814d0da20550a38cc25fbd1622b5a50d133527b9ec3d190ebbe29c449b776af6",
    ),
    (
        16,
        "6ade9a68b8ff3bbcbd2125eca845e410af85091c0c97facdd9480090dca2c2559a356a2f6538907c68474052168b1011",
    ),
    (
        17,
        "08512e7b008cf828566d2303d02e8bcc5e6628afe23cc1a4fad06cd2754b14165687dc0bfc053530ce040fd3f8a1add5",
    ),
    (
        18,
        "e2066c2a7c013e0738bfbb5d9eb4beede235938fcb1ce0d9e628b8fae98d149e40807000c0242e95f7913c6e3e3fbaba",
    ),
    (
        19,
        "62d206b9c46dfd55ad9b771a1c9d5ea33a9cc509f9b706be8f165a223c690f84130e782bfa9d6615de58029ef2dc2561",
    ),
    (
        20,
        "177ed2979077819665ce47baf40e1f94536443ab8351f22ed5fa26709471720ea213b0df309defce6f1eb51c01dccb36",
    ),
    (
        21,
        "8a9c0f3128d120b0f02abf6da6525b811ec7dbc57c68a314c9b1db461623df9d6ceabdf65ecd2efe35b68575e465ceb6",
    ),
    (
        22,
        "c02b3c42cadb29e751327af0efe1323ff30450938811a2d01294320fc01a89961ffab9b711f69d6a282df936b2b56f83",
    ),
    (
        23,
        "517e1836a07d86379269224225bd055af9a79f4a338681b658365973e79c1ececd9bdcbb2eccbbdeb93ede7d0dd7e788",
    ),
    (
        24,
        "ff6cc9cc30e2b867cd9b99ac0d46838a9da2a96b7239bab60830ce854f455c6e8e179283664a824e97e969602003accb",
    ),
    (
        25,
        "99843e52bbf9fa8566bd5a0adde43158196764c3fede0ceacb9fbec097410016b61bc97a102bb9f7407e4d1a326df8b3",
    ),
    (
        26,
        "326ae4475a37b6e0507586f344c1d6747a9f7ea0f00ec177e7280714457412962552abf5afb9baf220ad502db3148700",
    ),
    (
        27,
        "edd840ba3bd8627361fe6daa120032fc2e9dd7914327b417d56cbc6c65d5aa7ae62335215a2d288ed2a12a85c9a57486",
    ),
    (
        28,
        "cd8114235be8e61200fabcdf6c1f12015cc55ed11cd768db5006f1745373cf1fbd20bca57297f03691ba344d826b74cf",
    ),
    (
        29,
        "f7eb6adbd93e345b21a9bc26546bcc46bd6a0794a69bca6be9aea25d48fae316815ee5b92f3a80ad478063802c9d4499",
    ),
    (
        30,
        "576b5274ad27a567b3943e3f8994744a4fde940a54ed9f527a1dc8d3a4f740dfcb8bb7f0ab51b59f9a24898d918236b5",
    ),
    (
        31,
        "e935649da2699e01cc474ca7ffdcd98b92a000b84c494aaa65bf7397e7b64cb8ba61bad1cfaece7bd44def34fd8728a0",
    ),
    (
        32,
        "fc4518acce8c2cd78b57e060b81fe63ea881cedc4b763f896c699759b0ed01f78df5f50d879b47c61191ccc2eb8b5ebc",
    ),
    (
        40,
        "690cc3052ddcfa8491d5f6492c2457bf17e621d46b4d14279899c477fada0287301a80845da36b9779a2cc1725cc30b6",
    ),
    (
        41,
        "64eccc4e5a075248e9cf3573d76ac7ff85552ad68f3b399a643bf1ba8d55d4b6f0d5ba389f7aa292d588c15c5235bd52",
    ),
    (
        42,
        "d233657e807c9574eed077ad6dfbc4398c6c0c211cf0d76cf7cc1f3801683e2c0384f5d0d615e09d25448cb77b3f3c8a",
    ),
    (
        43,
        "d54d654efb865fa5131462164e1e24ffc2cc8e7d795c51ce4fa5e33a0a49aff0c9573d7f0b387d0328d57319682f0eff",
    ),
    (
        44,
        "e470c66c61d4d079aec87a4bfe803c79d6d7b2e2deefce4c99a6346a2bdd7f9245a9162478af71b531aedd28ced36a58",
    ),
    (
        45,
        "f3d8c5b66e97d6b92abfa943466ddfc90db046ad2a8132311a86ecdb2bcdf488a0e41f9e1e2ac8efe520d1e6aa6aba61",
    ),
    (
        46,
        "d0d171677379f81648019102f33c1514049afd95f58b6b6431c64315e35b16ce7f4b27aa872051c7aac0fd1eae6557e0",
    ),
    (
        47,
        "3ce83c69de94ed2f0a2c6b9b01fa469dbe42444f3bb3828e715fd39b503daa415eed46a02d31fdcd0e0706c274f16c2a",
    ),
    (
        48,
        "9dad6fa2abbbbcd1777be442e9f952f2419ceaefb056fd1ac6e03490a65eb596d9d7f67789eaeeb3808b49b0d20aa5c6",
    ),
    (
        49,
        "4078f056bc7e7d507e10de6c6a53e81095d23305f1ca5add41e3e6528a002c5429a30da4f01d72b44c1a48b40687c4fb",
    ),
    (
        50,
        "26da05dd61fac8bbb2fb7d7cfaca66580b61ec8730132648d6a2bf6fc4d0ddd8d3ab004c47b2f2cbabe1c3e608ac4792",
    ),
    (
        51,
        "c726fe21ef4d2bf0fd98ed9a645c7c6851ec52130d585fdae2cf6b8a18a749224452ab5e4fc908fb5558b7578030805f",
    ),
    (
        52,
        "c73df531b96afd9a54b9fdc8bebd49cf813ccecfcaccbd39a50bc718ab9786f982862a7ac8d688055503f2c3f1f64a68",
    ),
    (
        53,
        "df1e6d92bd9617a82b04c7377defc253254a09aef8d268d3993a19f824e65524e5400427de6543383ee7c4bc90cf722e",
    ),
    (
        54,
        "8650636ac28b3e9e7d533a3402f6be2a88024d610707d1b02847d2ec60968201ad0e8aad0e56d1f1e34a27d7623a93cd",
    ),
    (
        55,
        "8fb86ad90d3f23fda6872452a208161aba960bd16095906411f4c3746823f09dc51a0215ff8cf832e9c18f3b6398e76a",
    ),
    (
        56,
        "00ef74eab8c55747a523fa1ac2e7a4ef397e766bc1835cc58bd58fbea01cb236f2244dcef1ed11c2cee8c8287604368d",
    ),
    (
        57,
        "9ca806bcd4e2f53c6059c48ff541d25c28111ab5508288a4edef89dc7ba83c530ddadd32f495dbfbe978487be2bb7e02",
    ),
    (
        58,
        "edb23ba934ff51b76a6dc6dd49422b984f012e26098cd3a58ba7f5a9be6eaf536e8bfffddc43d2e2bfb5747372778c61",
    ),
    (
        59,
        "6fecbd0ae870956ca0e00e123bf18c217bfa7722125609ad33dbe726275b41f2cfaea4e2bbb24faa99639471dcba93bf",
    ),
];

const ROUND_SEVEN_CHECKSUMS: [(i64, &str); 29] = [
    (
        60,
        "6d437b3f66c4b05699b6ec9f1e94c69c7c29da874d50aeabe31e00e7fe74c519919b3fa3c33de3d745bcf0a9fab83e34",
    ),
    (
        61,
        "24f9d4ec1a8109412729506b75064dd274ff92b40770a4c32410185c0a8f1be0583be84f33cc9ec1f7181ce9f7880dcf",
    ),
    (
        70,
        "d4d8130b167bdd7138b6a1128f46b293e76b4bae830c1b32311ff4787f9347f4770e7095af4eed84d3197323d848b3b0",
    ),
    (
        72,
        "6eed7cf4cd51709bce1d3467d47b6488ac34429ea2ecbe137f420fda0bb344c00358d60e518a52e98c04f8148b28c5bb",
    ),
    (
        73,
        "fb8434a6e3f12ae9ca09ce5c0fd18047e380d6199c38fe20ed469e543b07e609d138b38a55c0429cb4f109a680bc2928",
    ),
    (
        74,
        "91a652d6b9cccbeff9e04c95e279e063ad7851ab303e47b5343145aef156d96e15fadcc140bb5eb5c2755d4c6d07bd37",
    ),
    (
        75,
        "3971dc911f2732eeffc878dcbe7f04ff239fc5e4202a3cea7337d48cea3e33508ee2b212075afe879f857b18bcaaae16",
    ),
    (
        76,
        "d445f7d9102664718660c14cad6ec10f45eab5e40bf8ffb009e88715042dbf1fa9c50b02c60a39d616438f2bb4204f3b",
    ),
    (
        77,
        "b57a54a9453b5cb6ec0d3a3d98a04d3bd733f382956cc8a24a03f570ec8defdfa2aa325be74b9edc5908f9407b331625",
    ),
    (
        78,
        "9be23b23feb8e392d555a496aa957c15e09f598a175da71a31e372159bd702784e12a9d372cddf83addd260241b50e77",
    ),
    (
        79,
        "453df15b79f14950b3acfa22e838ffff530c4afeea778fc17f6a384e1e391e2287a864feff2a411c93e93d79c2d34517",
    ),
    (
        80,
        "d202813720ea50eec4fe5703aadfc6f0fb18ff62a7aec6818fddd2c41cf9c79e4f0b883978d701fbb88877bdcfa043d5",
    ),
    (
        82,
        "ab3cf8abb113741a6acd7305efe5b062785eaa2c37b39a43b38363ffb72bb321a00d88a484573df42e90294a30b53475",
    ),
    (
        83,
        "8377ef4c0a0813b0c2616f1e2d9cbf9d24645ca5469e77a7394771b289b86b46a40cb4837ce8752b1f2708cb281ce850",
    ),
    (
        84,
        "78566f6a3a5cb639690c7803cca85b6c309b85216ae82c08b2c782d6fe618acb1dfdd26e74bbc9e23272249b4e4052a8",
    ),
    (
        85,
        "43d72d3c8adc5c8dbf1b06c8b5f5b18323a4ca4147d2f0dc749b5e98354ab6ced93044041af565c064fd25437099a28d",
    ),
    (
        86,
        "ee6be7cdcc11f984575671a4c15643353862b60a0270b71536af93a60abc824d6732593dce0f578fef2f282ebb80cbe5",
    ),
    (
        87,
        "2a93bc321f8515853c74619e88a122bd3438dca41138a1781510330051b6249f393bb381a43f2007b2d8185ff2e207fd",
    ),
    (
        88,
        "2a90187c34121702a5c4867264dd157d140f6ee79c39584d3b7f68cb2363d1bddb3cfac6d57fb84a4113a61dd6f92854",
    ),
    (
        89,
        "e3a642cf55ea782123919a848b1208fb93b6e436fee437d20173233f058b88c34c093d29b17f0880aac05c599619587a",
    ),
    (
        90,
        "d1f51b511ac78098705f8419a7ca9d3b11d29bb87f5798b7da9eeeca94752a2ffa2cdce82fd4116912f09205bc7bd2c9",
    ),
    (
        91,
        "427c209cdfc77aff444c559a8175cafba46c870ba8b7f0fac497354427635329a253fc80b48791a13c75dbbe66c57e19",
    ),
    (
        92,
        "ef6015a6ffa40db1f813ada6f837094ce012b47dc3e939f1bdbd00c0ba1a1983a3de8037a5164da68afa161b8ea6699e",
    ),
    (
        93,
        "c59a57e10d60cb9f639038c154884ec6f555a8227db1e30b8442e73f10cc32f75ddd2abcc06fcc27a11522909be0e83c",
    ),
    (
        94,
        "433d6854345a5898e0317791b224fb9567162c12b329ad4f8ee6ff9443b20a9bc1a74676e58c44e557104e28cac295ba",
    ),
    (
        95,
        "3b79b8f039627be905dc748986e749087f1efb7611cfd8f98ff307648153bbce80503d6131bb531e8339fce6846fc6ac",
    ),
    (
        96,
        "1162190017eb1c2411e06616f380c1854f90b73c69ee6cb5221ad6dc4174769a04c717b30032f22c973ae7b2afbaa8f4",
    ),
    (
        97,
        "c40fa6782909eca536b67d710ffdaa119f086073b6edc0adcaf5003b6bcca80248628a7961f28f0ef1ee96eed1a7446d",
    ),
    (
        98,
        "6524408c040f504db36144f3b5fcf1ca9ddfed8c593c800647035d2bb5c2a931b69be145241f53420958f7b217549d3d",
    ),
];

#[test]
fn applied_migrations_are_never_edited() {
    let migrator = sqlx::migrate!("../../migrations");
    let found: Vec<(i64, String)> = migrator
        .iter()
        .filter(|migration| migration.version < ROUND_EIGHT_FIRST)
        .map(|migration| (migration.version, hex::encode(&*migration.checksum)))
        .collect();
    let round_eight: Vec<i64> = migrator
        .iter()
        .map(|migration| migration.version)
        .filter(|version| *version >= ROUND_EIGHT_FIRST)
        .collect();
    assert!(
        round_eight
            .iter()
            .all(|version| (ROUND_EIGHT_FIRST..=ROUND_EIGHT_LAST).contains(version)),
        "{round_eight:?}"
    );
    assert!(round_eight.contains(&99) && round_eight.contains(&101));
    assert!(found.iter().any(|(version, _)| *version == 90));
    assert!(found.iter().any(|(version, _)| *version == 91));
    let pinned: Vec<(i64, String)> = CHECKSUMS
        .iter()
        .chain(ROUND_SEVEN_CHECKSUMS.iter())
        .map(|(version, sum)| (*version, (*sum).to_owned()))
        .collect();
    assert_eq!(found, pinned);
}

#[sqlx::test(migrations = false)]
async fn migrations_apply_to_an_empty_database(pool: PgPool) {
    let before: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_namespace WHERE nspname = 'core')")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!before);
    let env = env(pool).await;
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT tablename::text FROM pg_tables WHERE schemaname = 'core' ORDER BY tablename",
    )
    .fetch_all(&env.pool)
    .await
    .unwrap();
    let round_six = [
        "_sqlx_migrations",
        "api_keys",
        "appeals",
        "banned_actors",
        "blob_intel",
        "blobs",
        "blocked_hashes",
        "blocks",
        "bookmarks",
        "channel_feed",
        "channel_feed_state",
        "channel_restrictions",
        "channel_suppressions",
        "collection_items",
        "collections",
        "comment_reactions",
        "comments",
        "contest_entries",
        "contest_entry_changes",
        "contest_votes",
        "contests",
        "daily_stats",
        "daily_syntax_stats",
        "discovery",
        "follow_notices",
        "follows",
        "idempotency_keys",
        "job_schedules",
        "jobs",
        "mod_audit",
        "mod_notes",
        "notification_prefs",
        "notifications",
        "notify_deliveries",
        "object_keys",
        "outbox",
        "paste_milestones",
        "paste_reactions",
        "paste_revisions",
        "paste_similarity",
        "paste_uniques",
        "paste_views",
        "pastes",
        "pins",
        "profile_banners",
        "profile_bios",
        "profile_pins",
        "reports",
        "scan_flags",
        "scan_verdicts",
        "search_index",
        "social_cursors",
        "social_fanout",
        "trending",
        "user_badges",
        "user_directory",
        "user_ranks",
        "user_stats",
        "vault_entries",
        "weekly_best",
        "weekly_runs",
    ];
    for table in round_six {
        assert!(tables.iter().any(|found| found == table), "{table}");
    }
    for table in &tables {
        assert!(
            round_six.contains(&table.as_str()) || created_since_round_seven(table),
            "{table}"
        );
    }
    let extension: String = sqlx::query_scalar(
        "SELECT n.nspname::text FROM pg_extension e JOIN pg_namespace n ON n.oid = e.extnamespace \
         WHERE e.extname = 'pg_trgm'",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(extension, "core");
    let indexes: Vec<String> = sqlx::query_scalar(
        "SELECT indexname::text FROM pg_indexes WHERE schemaname = 'core' ORDER BY indexname",
    )
    .fetch_all(&env.pool)
    .await
    .unwrap();
    for wanted in [
        "idempotency_keys_expiry",
        "idempotency_keys_paste",
        "jobs_dedupe",
        "jobs_finished",
        "jobs_leases",
        "jobs_list",
        "jobs_ready",
        "pastes_status_expiry",
        "pastes_title_bigrams",
        "pastes_forks",
        "pastes_consumed",
        "reports_collection",
        "reports_open_collection_user",
        "reports_open_collection_ip",
        "reports_review_token_age",
        "paste_revisions_blob",
        "collections_owner",
        "collections_public",
        "collection_items_paste",
        "bookmarks_user",
        "paste_uniques_day",
        "appeals_open",
        "appeals_owner",
        "mod_notes_target",
        "mod_notes_deleted",
        "pastes_public_kind",
        "pastes_intel_backlog",
        "blob_intel_engine",
        "blob_intel_pkey",
        "user_ranks_paid",
        "profile_pins_paste",
        "profile_pins_position",
        "scan_verdicts_age",
        "channel_feed_age",
        "channel_restrictions_open",
        "channel_restrictions_list",
    ] {
        assert!(indexes.iter().any(|name| name == wanted), "{wanted}");
    }
    assert!(indexes.len() >= 80, "{}", indexes.len());
    let invalid: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = 'core' AND NOT i.indisvalid",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(invalid, 0);
    let unvalidated: Vec<String> = sqlx::query_scalar(
        "SELECT conname::text FROM pg_constraint c JOIN pg_namespace n ON n.oid = c.connamespace \
         WHERE n.nspname = 'core' AND NOT c.convalidated ORDER BY 1",
    )
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert!(unvalidated.is_empty(), "{unvalidated:?}");
    let schedules: Vec<(String, i32, i32)> = sqlx::query_as(
        "SELECT kind, every_seconds, lease_seconds FROM job_schedules ORDER BY kind",
    )
    .fetch_all(&env.pool)
    .await
    .unwrap();
    let round_six = [
        ("badges.award", 600, 300),
        ("best.compute", 900, 600),
        ("blobs.gc", 600, 540),
        ("contest.tick", 60, 120),
        ("discovery.sync", 300, 30),
        ("intel.backfill", 300, 30),
        ("notify.prune", 3600, 600),
        ("outbox.relay", 60, 5),
        ("retention.run", 60, 55),
        ("seal.migrate", 600, 55),
        ("similar.index", 300, 120),
        ("social.fanout", 300, 60),
        ("stats.rollup", 600, 300),
        ("stats.users", 600, 300),
        ("trending.compute", 300, 240),
        ("views.flush", 30, 25),
    ];
    for (kind, every, lease) in round_six {
        assert!(
            schedules
                .iter()
                .any(|(found, e, l)| found == kind && *e == every && *l == lease),
            "{kind}"
        );
    }
    for (kind, every, lease) in ROUND_EIGHT_KINDS {
        assert!(
            schedules
                .iter()
                .any(|(found, e, l)| found == kind && *e == every && *l == lease),
            "{kind}"
        );
    }
    for (kind, every, lease) in &schedules {
        assert!(
            round_six.iter().any(|(known, _, _)| known == kind)
                || ROUND_SEVEN_KINDS.contains(&kind.as_str())
                || ROUND_EIGHT_KINDS.iter().any(|(known, _, _)| known == kind),
            "{kind}"
        );
        assert!(*every >= 1 && *lease >= 1, "{kind}");
    }
    let bigrams: Vec<String> = sqlx::query_scalar("SELECT unnest(title_bigrams($1))")
        .bind("ab 世界の東京 x")
        .fetch_all(&env.pool)
        .await
        .unwrap();
    assert_eq!(bigrams, ["の東", "世界", "東京", "界の"]);
    let statistics: Vec<String> = sqlx::query_scalar(
        "SELECT s.stxname::text FROM pg_statistic_ext s JOIN pg_namespace n ON n.oid = s.stxnamespace \
         WHERE n.nspname = 'core' ORDER BY 1",
    )
    .fetch_all(&env.pool)
    .await
    .unwrap();
    assert_eq!(statistics, ["pastes_intel_backlog_stats"]);
}

#[sqlx::test(migrations = false)]
async fn a_database_holding_pre_encryption_pastes_is_refused(pool: PgPool) {
    sqlx::query("CREATE SCHEMA core")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::migrate!("../../migrations")
        .run_to(89, &pool)
        .await
        .unwrap();
    let content = "plaintext from before round 6";
    let hash = BlobHash::of(content.as_bytes());
    let frame = zstd::bulk::compress(content.as_bytes(), 3).unwrap();
    sqlx::query(
        "INSERT INTO blobs (hash, size_bytes, stored_bytes, storage, data, refcount) \
         VALUES ($1, $2, $3, 'inline', $4, 1)",
    )
    .bind(hash.0)
    .bind(i32::try_from(content.len()).unwrap())
    .bind(i32::try_from(frame.len()).unwrap())
    .bind(&frame)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pastes (id, visibility, burn_after_read, comments_enabled, blob_hash, \
         size_bytes, line_count, legacy_until) VALUES ('R6legacy0001', 'public', true, false, $1, \
         $2, 1, now() + interval '30 days')",
    )
    .bind(hash.0)
    .bind(i32::try_from(content.len()).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store =
        doxland_store::Store::from_pool(pool.clone(), dir.path(), crate::keyd::store_keys().await);
    let refused = store.migrate().await;
    assert!(
        matches!(&refused, Err(StoreError::Migrate(_))),
        "{refused:?}"
    );
    let applied: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success ORDER BY version")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert!(!applied.contains(&90), "{applied:?}");
    let still: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_schema = 'core' \
         AND table_name = 'pastes' AND column_name = 'legacy_until')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(still);
    sqlx::query("DELETE FROM pastes WHERE id = 'R6legacy0001'")
        .execute(&pool)
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let gone: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM information_schema.columns WHERE table_schema = 'core' \
         AND table_name = 'pastes' AND column_name IN ('legacy_until', 'password_hash')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(gone, 0);
}

#[sqlx::test(migrations = false)]
async fn migrate_is_idempotent(pool: PgPool) {
    let env = env(pool).await;
    env.store.migrate().await.unwrap();
    env.store.ping().await.unwrap();
    let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations WHERE success")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(applied, i64::try_from(all_versions().len()).unwrap());
    let concurrent = (0..4).map(|_| {
        let store = env.store.clone();
        tokio::spawn(async move { store.migrate().await })
    });
    for run in concurrent {
        run.await.unwrap().unwrap();
    }
}

#[sqlx::test(migrations = false)]
async fn a_database_from_a_newer_or_edited_schema_is_refused(pool: PgPool) {
    let env = env(pool).await;
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
         VALUES (999, 'future', true, '\\x00', 0)",
    )
    .execute(&env.pool)
    .await
    .unwrap();
    assert!(matches!(
        env.store.migrate().await,
        Err(StoreError::Migrate(_))
    ));
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version = 999")
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE _sqlx_migrations SET checksum = '\\x00' WHERE version = 1")
        .execute(&env.pool)
        .await
        .unwrap();
    assert!(matches!(
        env.store.migrate().await,
        Err(StoreError::Migrate(_))
    ));
}

#[sqlx::test(migrations = false)]
async fn the_round_two_migrations_upgrade_a_populated_round_one_schema(pool: PgPool) {
    sqlx::query("CREATE SCHEMA core")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::migrate!("../../migrations")
        .run_to(2, &pool)
        .await
        .unwrap();
    let has_traceparent: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_schema = 'core' \
         AND table_name = 'outbox' AND column_name = 'traceparent')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!has_traceparent);
    let mut ids = Vec::new();
    for (title, content) in [
        ("legacy rust notes", "kernel modules written in rust"),
        ("你好世界服务器", "旧数据"),
    ] {
        let hash = BlobHash::of(content.as_bytes());
        let frame = zstd::bulk::compress(content.as_bytes(), 3).unwrap();
        sqlx::query(
            "INSERT INTO blobs (hash, size_bytes, stored_bytes, storage, data, refcount) \
             VALUES ($1, $2, $3, 'inline', $4, 1)",
        )
        .bind(hash.0)
        .bind(i32::try_from(content.len()).unwrap())
        .bind(i32::try_from(frame.len()).unwrap())
        .bind(&frame)
        .execute(&pool)
        .await
        .unwrap();
        let id = PasteId::generate();
        sqlx::query(
            "INSERT INTO pastes (id, title, visibility, blob_hash, size_bytes, line_count, \
             delete_token_hash, search_tsv, created_at) \
             VALUES ($1, $2, 'public', $3, $4, 1, $5, setweight(to_tsvector('simple', $2), 'A') || \
             setweight(to_tsvector('simple', $6), 'B'), now() - interval '2 days')",
        )
        .bind(id.as_str())
        .bind(title)
        .bind(hash.0)
        .bind(i32::try_from(content.len()).unwrap())
        .bind([7u8; 32])
        .bind(content)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO outbox (event_type, paste_id, payload) \
             VALUES ('paste.created', $1, jsonb_build_object('paste_id', $1::text))",
        )
        .bind(id.as_str())
        .execute(&pool)
        .await
        .unwrap();
        ids.push(id);
    }
    let env = env(pool).await;
    let applied: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success ORDER BY version")
            .fetch_all(&env.pool)
            .await
            .unwrap();
    assert_eq!(applied, all_versions());
    sealed_everything(&env, 0).await;
    let legacy = env.store.read_paste_content(&ids[0]).await.unwrap();
    assert_eq!(legacy.content, "kernel modules written in rust");
    let events = env.store.claim_outbox(10).await.unwrap();
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(|event| event.traceparent.is_none()));
    let request = SearchPageRequest {
        after: None,
        limit: 10,
        as_of: OffsetDateTime::now_utc(),
    };
    let fts = env.store.search_v2("rust", &request, None).await.unwrap();
    assert_eq!(fts.mode, SearchMode::Fts);
    assert_eq!(fts.items[0].meta.id, ids[0]);
    let cjk = env.store.search_v2("世界", &request, None).await.unwrap();
    assert_eq!(cjk.mode, SearchMode::Fuzzy);
    assert_eq!(cjk.items[0].meta.id, ids[1]);
    let mut tx = env
        .store
        .begin_idempotent("ip:0123456789abcdef0123456789abcdef", &[1u8; 32])
        .await
        .unwrap();
    assert!(tx.existing().await.unwrap().is_none());
    let created = tx.create_paste(&paste("after the upgrade")).await.unwrap();
    tx.commit(&doxland_store::NewIdempotency {
        fingerprint: [2u8; 32],
        paste_id: created.id.clone(),
        response: serde_json::json!({"paste": {}}),
        token_box: Some([3u8; 32]),
    })
    .await
    .unwrap();
    sqlx::query("UPDATE job_schedules SET next_run_at = now() + interval '1 day'")
        .execute(&env.pool)
        .await
        .unwrap();
    let mut job = NewJob::new("mail.send");
    job.max_attempts = 1;
    let id = env.store.enqueue_job(&job).await.unwrap().unwrap();
    let owner = "upgrade:1:00000000";
    env.store
        .claim_job(owner, StdDuration::from_secs(10))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        env.store
            .fail_job(id, owner, "boom", StdDuration::ZERO)
            .await
            .unwrap(),
        Some(JobState::Dead)
    );
    env.store.retry_job(id, &admin()).await.unwrap();
    assert!(env.store.verify_audit_chain().await.unwrap().ok);
}

#[sqlx::test(migrations = false)]
async fn audit_rows_cannot_be_changed(pool: PgPool) {
    let env = env(pool).await;
    let meta = env.store.create_paste(&paste("audited")).await.unwrap();
    env.store
        .moderate_paste(
            &meta.id,
            doxland_store::PasteModAction::Hide,
            &admin(),
            "spam",
        )
        .await
        .unwrap();
    for sql in [
        "UPDATE mod_audit SET reason = 'changed'",
        "DELETE FROM mod_audit",
        "TRUNCATE mod_audit",
    ] {
        let error = sqlx::query(sql).execute(&env.pool).await.unwrap_err();
        assert!(error.to_string().contains("append-only"), "{sql}: {error}");
    }
}

#[sqlx::test(migrations = false)]
async fn constraints_reject_inconsistent_rows(pool: PgPool) {
    let env = env(pool).await;
    for sql in [
        "INSERT INTO pastes (id, visibility, size_bytes, line_count) VALUES ('bad', 'public', 1, 1)",
        "INSERT INTO pastes (id, visibility, size_bytes, line_count) VALUES ('AAAAAAAAAAAA', 'private', 1, 1)",
        "INSERT INTO blobs (hash, size_bytes, stored_bytes, storage, refcount) VALUES ('\\x00', 1, 1, 'file', 1)",
        "INSERT INTO banned_actors (kind, subject, reason, created_by) VALUES ('ip', 'not-a-hash', 'x', '00000000-0000-0000-0000-000000000000')",
        "INSERT INTO jobs (kind) VALUES ('Bad')",
        "INSERT INTO jobs (kind, state) VALUES ('mail.send', 'running')",
        "INSERT INTO jobs (kind, state) VALUES ('mail.send', 'done')",
        "INSERT INTO jobs (kind, last_error) VALUES ('mail.send', 'Not A Code')",
        "INSERT INTO jobs (kind, max_attempts) VALUES ('mail.send', 51)",
        "INSERT INTO jobs (kind, payload) VALUES ('mail.send', '[]')",
        "INSERT INTO job_schedules (kind, every_seconds, lease_seconds) VALUES ('x.y', 0, 1)",
        "INSERT INTO outbox (event_type, paste_id, payload, traceparent) VALUES ('paste.created', 'AAAAAAAAAAAA', '{}', 'nope')",
        "INSERT INTO idempotency_keys (scope, key_hash, fingerprint, paste_id, response, expires_at) VALUES ('x:y', '\\x00', '\\x00', 'AAAAAAAAAAAA', '{}', now() + interval '1 hour')",
        "INSERT INTO mod_audit (at, actor_id, actor_name, actor_role, action, target_type, target_id, prev_hash, hash) VALUES (now(), '00000000-0000-0000-0000-000000000000', 'abc', 'admin', 'x.y', 'nonsense', 'x', decode(repeat('00', 32), 'hex'), decode(repeat('01', 32), 'hex'))",
    ] {
        assert!(sqlx::query(sql).execute(&env.pool).await.is_err(), "{sql}");
    }
    let meta = env.store.create_paste(&paste("keyed")).await.unwrap();
    let too_long = sqlx::query(
        "INSERT INTO idempotency_keys (scope, key_hash, fingerprint, paste_id, response, expires_at) \
         VALUES ('ip:0123456789abcdef0123456789abcdef', decode(repeat('00', 32), 'hex'), \
         decode(repeat('00', 32), 'hex'), $1, '{}', now() + interval '26 hours')",
    )
    .bind(meta.id.as_str())
    .execute(&env.pool)
    .await;
    assert!(too_long.is_err());
}

#[test]
fn concurrent_index_migrations_are_one_statement_without_a_transaction() {
    let migrator = sqlx::migrate!("../../migrations");
    let no_tx: Vec<i64> = migrator
        .iter()
        .filter(|migration| migration.no_tx)
        .map(|migration| migration.version)
        .collect();
    let round_six = [11, 12, 13, 14, 15, 19, 22, 23, 29, 30, 31, 44];
    assert_eq!(&no_tx[..round_six.len()], round_six);
    assert!(no_tx.contains(&92) && no_tx.contains(&93));
    assert!(
        no_tx[round_six.len()..]
            .iter()
            .all(|version| *version >= ROUND_SEVEN_FIRST)
    );
    for migration in migrator.iter() {
        let sql = migration.sql.as_str();
        let comments: Vec<&str> = sql
            .lines()
            .filter(|line| line.trim_start().starts_with("--"))
            .collect();
        if migration.no_tx {
            let lines: Vec<&str> = sql.lines().collect();
            assert_eq!(lines.len(), 2, "{}", migration.version);
            assert_eq!(lines[0], "-- no-transaction");
            assert!(
                lines[1].starts_with("CREATE INDEX CONCURRENTLY ")
                    || lines[1].starts_with("CREATE UNIQUE INDEX CONCURRENTLY ")
                    || lines[1].starts_with("DROP INDEX CONCURRENTLY "),
                "{}",
                migration.version
            );
            assert!(lines[1].ends_with(';') && lines[1].matches(';').count() == 1);
            assert!(!lines[1].contains("IF NOT EXISTS"));
            assert_eq!(comments, ["-- no-transaction"]);
        } else {
            assert!(comments.is_empty(), "{}", migration.version);
            assert!(!sql.contains("CONCURRENTLY"), "{}", migration.version);
        }
        if [7, 10, 17, 18, 21].contains(&migration.version) {
            assert_eq!(
                sql.matches("ADD CONSTRAINT").count(),
                sql.matches("NOT VALID").count(),
                "{}",
                migration.version
            );
        }
    }
}

#[sqlx::test(migrations = false)]
async fn an_invalid_index_is_refused_before_and_after_migrating(pool: PgPool) {
    let env = env(pool).await;
    env.store.create_paste(&paste("twin")).await.unwrap();
    env.store.create_paste(&paste("twin")).await.unwrap();
    let failed =
        sqlx::raw_sql("CREATE UNIQUE INDEX CONCURRENTLY broken_titles ON core.pastes (title)")
            .execute(&env.pool)
            .await;
    assert!(failed.is_err());
    let valid: bool = sqlx::query_scalar(
        "SELECT i.indisvalid FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid \
         WHERE c.relname = 'broken_titles'",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert!(!valid);
    assert!(matches!(
        env.store.migrate().await,
        Err(StoreError::Migrate(_))
    ));
    sqlx::raw_sql("DROP INDEX CONCURRENTLY core.broken_titles")
        .execute(&env.pool)
        .await
        .unwrap();
    env.store.migrate().await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn the_round_three_migrations_upgrade_a_populated_round_two_schema(pool: PgPool) {
    sqlx::query("CREATE SCHEMA core")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::migrate!("../../migrations")
        .run_to(6, &pool)
        .await
        .unwrap();
    let owner = Uuid::now_v7();
    let mut ids = Vec::new();
    for (title, content, burn, status) in [
        ("legacy notes", "owned legacy content", false, "active"),
        ("legacy hidden", "under review", false, "hidden"),
    ] {
        let hash = BlobHash::of(content.as_bytes());
        let frame = zstd::bulk::compress(content.as_bytes(), 3).unwrap();
        sqlx::query(
            "INSERT INTO blobs (hash, size_bytes, stored_bytes, storage, data, refcount) \
             VALUES ($1, $2, $3, 'inline', $4, 1)",
        )
        .bind(hash.0)
        .bind(i32::try_from(content.len()).unwrap())
        .bind(i32::try_from(frame.len()).unwrap())
        .bind(&frame)
        .execute(&pool)
        .await
        .unwrap();
        let id = PasteId::generate();
        sqlx::query(
            "INSERT INTO pastes (id, owner_id, owner_name, title, visibility, status, \
             burn_after_read, comments_enabled, blob_hash, size_bytes, line_count, search_tsv, \
             created_at, status_changed_at) \
             VALUES ($1, $2, 'legacy_owner', $3, 'public', $4, $5, NOT $5, $6, $7, 1, \
             CASE WHEN NOT $5 THEN to_tsvector('simple', $3) END, now() - interval '3 days', \
             CASE WHEN $4 = 'hidden' THEN now() - interval '1 day' END)",
        )
        .bind(id.as_str())
        .bind(owner)
        .bind(title)
        .bind(status)
        .bind(burn)
        .bind(hash.0)
        .bind(i32::try_from(content.len()).unwrap())
        .execute(&pool)
        .await
        .unwrap();
        ids.push(id);
    }
    let tombstone = PasteId::generate();
    sqlx::query(
        "INSERT INTO pastes (id, visibility, status, tombstone_reason, size_bytes, line_count, \
         created_at, status_changed_at) VALUES ($1, 'public', 'deleted', 'burned', 0, 0, \
         now() - interval '2 days', now() - interval '1 day')",
    )
    .bind(tombstone.as_str())
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO comments (paste_id, author_id, author_name, body) \
         VALUES ($1, $2, 'legacy_owner', 'a round two comment')",
    )
    .bind(ids[0].as_str())
    .bind(owner)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO comments (paste_id, author_id, author_name, body) \
         VALUES ($1, $2, 'legacy_owner', 'said before the burn')",
    )
    .bind(tombstone.as_str())
    .bind(owner)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO reports (paste_id, reason, reporter_ip_hash) \
         VALUES ($1, 'spam', decode(repeat('ab', 16), 'hex'))",
    )
    .bind(ids[0].as_str())
    .execute(&pool)
    .await
    .unwrap();
    let env = env(pool).await;
    let applied: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success ORDER BY version")
            .fetch_all(&env.pool)
            .await
            .unwrap();
    assert_eq!(applied, all_versions());
    sealed_everything(&env, 0).await;
    let kept: Uuid = sqlx::query_scalar("SELECT id FROM comments WHERE paste_id = $1")
        .bind(ids[0].as_str())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(
        env.store.get_comment(kept).await.unwrap().body,
        "a round two comment"
    );
    let shredded: Uuid = sqlx::query_scalar("SELECT id FROM comments WHERE paste_id = $1")
        .bind(tombstone.as_str())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert!(env.store.get_comment(shredded).await.is_err());
    let tombstone_keys: i64 =
        sqlx::query_scalar("SELECT count(*) FROM object_keys WHERE domain = 1 AND ref = $1")
            .bind(tombstone.as_str())
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(tombstone_keys, 0);
    let legacy = env.store.get_paste(&ids[0]).await.unwrap();
    assert_eq!(legacy.revision, 1);
    assert_eq!(legacy.revision_changes, [RevisionChange::Created]);
    assert!(legacy.updated_at.is_none() && legacy.max_views.is_none());
    let old = env.store.get_paste(&tombstone).await.unwrap();
    assert_eq!(old.tombstone_reason, Some(TombstoneReason::Burned));
    let edited = env
        .store
        .edit_paste(&PasteEdit {
            paste_id: ids[0].clone(),
            owner: UserId(owner),
            base_revision: 1,
            title: None,
            content: Some("owned legacy content, edited".to_owned()),
            syntax: None,
            display: None,
            intel: doxland_store::IntelChange::Keep,
            search_config: doxland_store::SearchConfig::Simple,
            visibility: None,
            expires_at: None,
            message: "after the upgrade".to_owned(),
            e2e: None,
            photos: None,
            crew_entry: None,
        })
        .await
        .unwrap();
    assert_eq!(edited.revision, 2);
    let (_, history) = env.store.list_revisions(&ids[0]).await.unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(
        env.store
            .read_revision(&ids[0], 1)
            .await
            .unwrap()
            .content
            .as_ref(),
        "owned legacy content"
    );
    let appeal = env
        .store
        .create_appeal(
            &ids[1],
            UserId(owner),
            &Username::parse("legacy_owner").unwrap(),
            "please review this decision again",
        )
        .await
        .unwrap();
    assert_eq!(appeal.against_status, PasteStatus::Hidden);
    let reports = env.store.reports_for_paste(&ids[0]).await.unwrap();
    assert_eq!(reports.len(), 1);
    assert!(reports[0].collection_id.is_none() && !reports[0].has_review_token);
    let comments = env
        .store
        .list_comments(&ids[0], false, &crate::common::first_page(10))
        .await
        .unwrap();
    assert_eq!(comments.items[0].body, "a round two comment");
    assert!(comments.items[0].envelope.is_none());
    env.store
        .moderate_paste(
            &ids[0],
            doxland_store::PasteModAction::Hide,
            &admin(),
            "check",
        )
        .await
        .unwrap();
    assert!(env.store.verify_audit_chain().await.unwrap().ok);
}

#[sqlx::test(migrations = false)]
async fn round_three_constraints_refuse_inconsistent_rows(pool: PgPool) {
    let env = env(pool).await;
    let plain = env.store.create_paste(&paste("plain row")).await.unwrap();
    let mut burn = paste("burn row");
    burn.burn_after_read = true;
    burn.comments_enabled = false;
    burn.searchable = false;
    let burn = unlisted(burn);
    let burn = env.store.create_paste(&burn).await.unwrap();
    let gone = env.store.create_paste(&paste("gone row")).await.unwrap();
    env.store
        .delete_paste(&gone.id, TombstoneReason::Token)
        .await
        .unwrap();
    let report = env
        .store
        .create_report(&doxland_store::NewReport {
            target: doxland_store::ReportTarget::Paste(plain.id.clone()),
            reason: doxland_store::ReportReason::Spam,
            details: String::new(),
            reporter: doxland_store::Reporter::Anonymous(doxland_store::IpHash([3u8; 16])),
            review_token: None,
        })
        .await
        .unwrap();
    let paste_updates = [
        "UPDATE pastes SET revision = 0 WHERE id = $1",
        "UPDATE pastes SET revision = 101 WHERE id = $1",
        "UPDATE pastes SET revision = 2 WHERE id = $1",
        "UPDATE pastes SET revision_changes = ARRAY['bogus'] WHERE id = $1",
        "UPDATE pastes SET revision = 2, updated_at = now(), revision_changes = ARRAY['created'] WHERE id = $1",
        "UPDATE pastes SET revision_message = repeat('m', 201) WHERE id = $1",
        "UPDATE pastes SET revision_e2e = '{\"v\": 2}' WHERE id = $1",
        "UPDATE pastes SET forked_from = id, forked_from_rev = 1 WHERE id = $1",
        "UPDATE pastes SET forked_from = 'AAAAAAAAAAAA' WHERE id = $1",
        "UPDATE pastes SET forked_from = 'AAAAAAAAAAAA', forked_from_rev = 101 WHERE id = $1",
        "UPDATE pastes SET max_views = 0, comments_enabled = false, search_tsv = NULL WHERE id = $1",
        "UPDATE pastes SET max_views = 5 WHERE id = $1",
        "UPDATE pastes SET views_consumed = 1 WHERE id = $1",
        "UPDATE pastes SET consumed_at = now() WHERE id = $1",
        "UPDATE pastes SET updated_at = created_at - interval '1 second', revision = 2, revision_changes = ARRAY['title'] WHERE id = $1",
    ];
    for sql in paste_updates {
        let result = sqlx::query(sql)
            .bind(plain.id.as_str())
            .execute(&env.pool)
            .await;
        assert!(result.is_err(), "{sql}");
    }
    for (sql, id) in [
        (
            "UPDATE pastes SET revision = 2, updated_at = now(), revision_changes = ARRAY['title'] WHERE id = $1",
            &burn.id,
        ),
        (
            "UPDATE pastes SET revision_message = 'left over' WHERE id = $1",
            &gone.id,
        ),
        (
            "UPDATE pastes SET consumed_at = now() WHERE id = $1",
            &gone.id,
        ),
    ] {
        let result = sqlx::query(sql).bind(id.as_str()).execute(&env.pool).await;
        assert!(result.is_err(), "{sql}");
    }
    let blob = plain.blob_hash.unwrap();
    let revision_rows = [
        "INSERT INTO paste_revisions (paste_id, rev, blob_hash, syntax, visibility, size_bytes, line_count, changes, created_at, superseded_at) VALUES ($1, 100, $2, 'text', 'public', 1, 1, ARRAY['title'], now(), now())",
        "INSERT INTO paste_revisions (paste_id, rev, blob_hash, syntax, visibility, size_bytes, line_count, changes, created_at, superseded_at, removed_at, removed_by) VALUES ($1, 2, $2, 'text', 'public', 0, 0, ARRAY['title'], now(), now(), now(), 'owner')",
        "INSERT INTO paste_revisions (paste_id, rev, syntax, visibility, size_bytes, line_count, changes, created_at, superseded_at) VALUES ($1, 2, 'text', 'public', 0, 0, ARRAY['title'], now(), now())",
        "INSERT INTO paste_revisions (paste_id, rev, blob_hash, syntax, visibility, size_bytes, line_count, changes, created_at, superseded_at) VALUES ($1, 1, $2, 'text', 'public', 1, 1, ARRAY['title'], now(), now())",
        "INSERT INTO paste_revisions (paste_id, rev, blob_hash, syntax, visibility, size_bytes, line_count, changes, created_at, superseded_at) VALUES ($1, 2, $2, 'text', 'public', 1, 1, ARRAY['title'], now(), now() - interval '1 day')",
    ];
    for sql in revision_rows {
        let result = sqlx::query(sql)
            .bind(plain.id.as_str())
            .bind(blob.0)
            .execute(&env.pool)
            .await;
        assert!(result.is_err(), "{sql}");
    }
    let report_updates = [
        "UPDATE reports SET paste_id = NULL WHERE id = $1",
        "UPDATE reports SET collection_id = 'AAAAAAAAAAAA' WHERE id = $1",
        "UPDATE reports SET review_token_sealed = '\\x00' WHERE id = $1",
        "UPDATE reports SET status = 'dismissed', resolved_at = now(), resolved_by = gen_random_uuid(), review_token_sealed = decode(repeat('00', 97), 'hex') WHERE id = $1",
    ];
    for sql in report_updates {
        let result = sqlx::query(sql).bind(report.id).execute(&env.pool).await;
        assert!(result.is_err(), "{sql}");
    }
    for sql in [
        "INSERT INTO collections (id, owner_id, owner_name, title, visibility) VALUES ('bad', gen_random_uuid(), 'abc', 't', 'public')",
        "INSERT INTO collections (id, owner_id, owner_name, title, visibility) VALUES ('AAAAAAAAAAAA', gen_random_uuid(), 'abc', '', 'public')",
        "INSERT INTO collections (id, owner_id, owner_name, title, visibility, status) VALUES ('AAAAAAAAAAAB', gen_random_uuid(), 'abc', 't', 'public', 'hidden')",
        "INSERT INTO collections (id, owner_id, owner_name, title, visibility) VALUES ('AAAAAAAAAAAC', gen_random_uuid(), 'abc', 't', 'friends')",
        "INSERT INTO mod_notes (target_type, target_id, author_id, author_name, body) VALUES ('user', 'not-a-uuid', gen_random_uuid(), 'abc', 'x')",
        "INSERT INTO mod_notes (target_type, target_id, author_id, author_name, body) VALUES ('paste', 'AAAAAAAAAAAA', gen_random_uuid(), 'abc', '')",
        "INSERT INTO trending (rank, paste_id, score, uniques, computed_at) VALUES (1, 'AAAAAAAAAAAA', 0, 1, now())",
        "INSERT INTO daily_stats (day, pastes, public_pastes, computed_at) VALUES (current_date, 1, 2, now())",
        "INSERT INTO daily_syntax_stats (day, syntax, pastes) VALUES (current_date, 'text', 1)",
        "INSERT INTO mod_audit (at, actor_id, actor_name, actor_role, action, target_type, target_id, prev_hash, hash) VALUES (now(), gen_random_uuid(), 'abc', 'admin', 'x.y', 'nonsense', 'x', decode(repeat('00', 32), 'hex'), decode(repeat('02', 32), 'hex'))",
    ] {
        assert!(sqlx::query(sql).execute(&env.pool).await.is_err(), "{sql}");
    }
    for sql in [
        "INSERT INTO comments (paste_id, author_id, author_name, body, envelope) VALUES ($1, gen_random_uuid(), 'abc', 'clear', repeat('A', 600))",
        "INSERT INTO comments (paste_id, author_id, author_name, body, envelope) VALUES ($1, gen_random_uuid(), 'abc', '', repeat('A', 100))",
        "INSERT INTO comments (paste_id, author_id, author_name, body, envelope) VALUES ($1, gen_random_uuid(), 'abc', '', repeat('+', 600))",
        "INSERT INTO comments (paste_id, author_id, author_name, body) VALUES ($1, gen_random_uuid(), 'abc', '')",
        "INSERT INTO appeals (paste_id, owner_id, owner_name, against_status, against_changed_at, reason, status, decided_at, decided_by, decided_by_name) VALUES ($1, gen_random_uuid(), 'abc', 'hidden', now(), 'long enough reason', 'denied', now(), gen_random_uuid(), 'mod_one')",
        "INSERT INTO appeals (paste_id, owner_id, owner_name, against_status, against_changed_at, reason) VALUES ($1, gen_random_uuid(), 'abc', 'active', now(), 'long enough reason')",
        "INSERT INTO appeals (paste_id, owner_id, owner_name, against_status, against_changed_at, reason) VALUES ($1, gen_random_uuid(), 'abc', 'hidden', now(), 'short')",
        "INSERT INTO paste_uniques (paste_id, day, uniques) VALUES ($1, current_date, 501)",
        "INSERT INTO bookmarks (user_id, paste_id) VALUES (gen_random_uuid(), 'AAAAAAAAAAAA')",
    ] {
        let result = sqlx::query(sql)
            .bind(plain.id.as_str())
            .execute(&env.pool)
            .await;
        assert!(result.is_err(), "{sql}");
    }
}

#[sqlx::test(migrations = false)]
async fn the_round_four_migrations_upgrade_a_populated_round_three_schema(pool: PgPool) {
    sqlx::query("CREATE SCHEMA core")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::migrate!("../../migrations")
        .run_to(20, &pool)
        .await
        .unwrap();
    let owner = Uuid::now_v7();
    let mut ids = Vec::new();
    for (title, content, syntax, detected) in [
        ("legacy rust", "fn main() {}", "rust", false),
        (
            "legacy notes",
            "plain notes from round three",
            "text",
            false,
        ),
        (
            "detected python",
            "def f():\n    return 1\n",
            "python",
            true,
        ),
    ] {
        let hash = BlobHash::of(content.as_bytes());
        let frame = zstd::bulk::compress(content.as_bytes(), 3).unwrap();
        sqlx::query(
            "INSERT INTO blobs (hash, size_bytes, stored_bytes, storage, data, refcount) \
             VALUES ($1, $2, $3, 'inline', $4, 1)",
        )
        .bind(hash.0)
        .bind(i32::try_from(content.len()).unwrap())
        .bind(i32::try_from(frame.len()).unwrap())
        .bind(&frame)
        .execute(&pool)
        .await
        .unwrap();
        let id = PasteId::generate();
        sqlx::query(
            "INSERT INTO pastes (id, owner_id, owner_name, title, syntax, syntax_detected, \
             visibility, blob_hash, size_bytes, line_count, search_tsv, created_at) \
             VALUES ($1, $2, 'legacy_owner', $3, $4, $5, 'public', $6, $7, 1, \
             setweight(to_tsvector('simple', $3), 'A') || setweight(to_tsvector('simple', $8), 'B'), \
             now() - interval '3 days')",
        )
        .bind(id.as_str())
        .bind(owner)
        .bind(title)
        .bind(syntax)
        .bind(detected)
        .bind(hash.0)
        .bind(i32::try_from(content.len()).unwrap())
        .bind(content)
        .execute(&pool)
        .await
        .unwrap();
        ids.push(id);
    }
    sqlx::query(
        "INSERT INTO paste_revisions (paste_id, rev, blob_hash, title, syntax, visibility, \
         size_bytes, line_count, changes, created_at, superseded_at) \
         SELECT id, 1, blob_hash, title, syntax, visibility, size_bytes, line_count, \
         ARRAY['created'], created_at, created_at + interval '1 minute' FROM pastes WHERE id = $1",
    )
    .bind(ids[0].as_str())
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE pastes SET revision = 2, updated_at = created_at + interval '1 minute', \
         revision_changes = ARRAY['title', 'syntax', 'visibility', 'expiry', 'content'] WHERE id = $1",
    )
    .bind(ids[0].as_str())
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE blobs SET refcount = 2 WHERE hash = (SELECT blob_hash FROM pastes WHERE id = $1)",
    )
    .bind(ids[0].as_str())
    .execute(&pool)
    .await
    .unwrap();
    let env = env(pool).await;
    let applied: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success ORDER BY version")
            .fetch_all(&env.pool)
            .await
            .unwrap();
    assert_eq!(applied, all_versions());
    sealed_everything(&env, 0).await;
    let unvalidated: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_constraint c JOIN pg_namespace n ON n.oid = c.connamespace \
         WHERE n.nspname = 'core' AND NOT c.convalidated",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(unvalidated, 0);
    let displays: Vec<doxland_store::Display> = {
        let mut out = Vec::new();
        for id in &ids {
            let meta = env.store.get_paste(id).await.unwrap();
            assert_eq!((meta.kind, meta.lang, meta.dir), (None, None, None));
            out.push(meta.display);
        }
        out
    };
    assert_eq!(
        displays,
        [
            doxland_store::Display::Code,
            doxland_store::Display::Auto,
            doxland_store::Display::Auto
        ]
    );
    let old = env.store.read_revision(&ids[0], 1).await.unwrap();
    assert_eq!(old.revision.display, doxland_store::Display::Code);
    let configs: Vec<String> = sqlx::query_scalar("SELECT DISTINCT search_config FROM pastes")
        .fetch_all(&env.pool)
        .await
        .unwrap();
    assert_eq!(configs, ["simple"]);
    let request = SearchPageRequest {
        after: None,
        limit: 10,
        as_of: OffsetDateTime::now_utc(),
    };
    let found = env.store.search_v2("notes", &request, None).await.unwrap();
    assert_eq!(found.mode, SearchMode::Fts);
    assert_eq!(found.items[0].meta.id, ids[1]);
    let backlog = env.store.intel_backlog(1, None, 10).await.unwrap();
    assert_eq!(backlog.len(), 3);
    let edited = env
        .store
        .edit_paste(&PasteEdit {
            paste_id: ids[0].clone(),
            owner: UserId(owner),
            base_revision: 2,
            title: Some("renamed after round four".to_owned()),
            content: None,
            syntax: None,
            display: None,
            intel: doxland_store::IntelChange::Keep,
            search_config: doxland_store::SearchConfig::Simple,
            visibility: None,
            expires_at: None,
            message: String::new(),
            e2e: None,
            photos: None,
            crew_entry: None,
        })
        .await
        .unwrap();
    assert_eq!(edited.display, doxland_store::Display::Code);
    assert_eq!(edited.revision_changes, [RevisionChange::Title]);
}

#[sqlx::test(migrations = false)]
async fn round_four_constraints_refuse_inconsistent_rows(pool: PgPool) {
    let env = env(pool).await;
    let plain = env.store.create_paste(&paste("plain row")).await.unwrap();
    let sealed = env
        .store
        .create_paste(&crate::common::unlisted(paste("ENVELOPE")))
        .await
        .unwrap();
    let gone = env.store.create_paste(&paste("gone row")).await.unwrap();
    env.store
        .delete_paste(&gone.id, TombstoneReason::Token)
        .await
        .unwrap();
    let intel = "kind = 'text', lang = 'en', dir = 'ltr', intel_engine = 1";
    for (sql, id) in [
        ("UPDATE pastes SET display = 'text', syntax = 'python' WHERE id = $1".to_owned(), &plain.id),
        ("UPDATE pastes SET display = 'raw' WHERE id = $1".to_owned(), &plain.id),
        ("UPDATE pastes SET kind = 'person', lang = 'en', dir = 'ltr', intel_engine = 1 WHERE id = $1".to_owned(), &plain.id),
        ("UPDATE pastes SET kind = 'text', lang = 'xx', dir = 'ltr', intel_engine = 1 WHERE id = $1".to_owned(), &plain.id),
        ("UPDATE pastes SET kind = 'text', lang = 'en', dir = 'up', intel_engine = 1 WHERE id = $1".to_owned(), &plain.id),
        ("UPDATE pastes SET kind = 'text' WHERE id = $1".to_owned(), &plain.id),
        ("UPDATE pastes SET kind = 'text', lang = 'en', dir = 'ltr' WHERE id = $1".to_owned(), &plain.id),
        ("UPDATE pastes SET kind = 'text', lang = 'en', dir = 'ltr', intel_engine = 0 WHERE id = $1".to_owned(), &plain.id),
        ("UPDATE pastes SET kind = 'text', lang = 'en', dir = 'ltr', intel_engine = 65536 WHERE id = $1".to_owned(), &plain.id),
        ("UPDATE pastes SET search_config = 'klingon' WHERE id = $1".to_owned(), &plain.id),
        ("UPDATE pastes SET search_config = 'english; DROP TABLE pastes' WHERE id = $1".to_owned(), &plain.id),
        ("UPDATE pastes SET revision = 2, updated_at = now(), revision_changes = ARRAY['created', 'title', 'content', 'syntax', 'display', 'visibility', 'expiry'] WHERE id = $1".to_owned(), &plain.id),
        (format!("UPDATE pastes SET {intel} WHERE id = $1"), &sealed.id),
        ("UPDATE pastes SET display = 'code' WHERE id = $1".to_owned(), &sealed.id),
        ("UPDATE pastes SET search_config = 'english' WHERE id = $1".to_owned(), &sealed.id),
        (format!("UPDATE pastes SET {intel} WHERE id = $1"), &gone.id),
    ] {
        let result = sqlx::query(sqlx::AssertSqlSafe(sql.clone()))
            .bind(id.as_str())
            .execute(&env.pool)
            .await;
        assert!(result.is_err(), "{sql}");
    }
    for sql in [
        "UPDATE pastes SET display = 'code', syntax = 'python' WHERE id = $1",
        "UPDATE pastes SET search_config = 'english' WHERE id = $1",
        "UPDATE pastes SET kind = 'art', lang = 'und', dir = 'rtl', intel_engine = 65535 WHERE id = $1",
    ] {
        sqlx::query(sql)
            .bind(plain.id.as_str())
            .execute(&env.pool)
            .await
            .unwrap();
    }
    let blob = plain.blob_hash.unwrap();
    let revisions = [
        "INSERT INTO paste_revisions (paste_id, rev, blob_hash, syntax, display, visibility, size_bytes, line_count, changes, created_at, superseded_at) VALUES ($1, 1, $2, 'python', 'text', 'public', 1, 1, ARRAY['created'], now(), now())",
        "INSERT INTO paste_revisions (paste_id, rev, blob_hash, syntax, display, visibility, size_bytes, line_count, changes, created_at, superseded_at) VALUES ($1, 1, $2, 'text', 'plain', 'public', 1, 1, ARRAY['created'], now(), now())",
        "INSERT INTO paste_revisions (paste_id, rev, blob_hash, syntax, visibility, size_bytes, line_count, changes, created_at, superseded_at) VALUES ($1, 2, $2, 'text', 'public', 1, 1, ARRAY['title', 'content', 'syntax', 'display', 'visibility', 'expiry', 'created'], now(), now())",
    ];
    for sql in revisions {
        let result = sqlx::query(sql)
            .bind(plain.id.as_str())
            .bind(blob.0)
            .execute(&env.pool)
            .await;
        assert!(result.is_err(), "{sql}");
    }
    let base = "INSERT INTO blob_intel (blob_hash, engine, kind, confidence, lang, lang_confidence, script, dir, code_lang, stats, observations, degraded) VALUES ($1, ";
    for values in [
        "0, 'text', 1, 'en', 90, 'Latn', 'ltr', 'text', '{}', '{}', NULL)",
        "1, 'dox', 1, 'en', 90, 'Latn', 'ltr', 'text', '{}', '{}', NULL)",
        "1, 'text', 101, 'en', 90, 'Latn', 'ltr', 'text', '{}', '{}', NULL)",
        "1, 'text', 1, 'english', 90, 'Latn', 'ltr', 'text', '{}', '{}', NULL)",
        "1, 'text', 1, 'en', -1, 'Latn', 'ltr', 'text', '{}', '{}', NULL)",
        "1, 'text', 1, 'en', 90, 'latin', 'ltr', 'text', '{}', '{}', NULL)",
        "1, 'text', 1, 'en', 90, 'Latn', 'auto', 'text', '{}', '{}', NULL)",
        "1, 'text', 1, 'en', 90, 'Latn', 'ltr', 'Text', '{}', '{}', NULL)",
        "1, 'text', 1, 'en', 90, 'Latn', 'ltr', 'text', '[]', '{}', NULL)",
        "1, 'text', 1, 'en', 90, 'Latn', 'ltr', 'text', '{}', '1', NULL)",
        "1, 'text', 1, 'en', 90, 'Latn', 'ltr', 'text', '{}', '{}', 'plain')",
    ] {
        let sql = format!("{base}{values}");
        let result = sqlx::query(sqlx::AssertSqlSafe(sql.clone()))
            .bind(blob.0)
            .execute(&env.pool)
            .await;
        assert!(result.is_err(), "{sql}");
    }
    let oversized = format!(
        "{base}1, 'text', 1, 'en', 90, 'Latn', 'ltr', 'text', jsonb_build_object('pad', repeat('x', 600)), '{{}}', NULL)"
    );
    assert!(
        sqlx::query(sqlx::AssertSqlSafe(oversized))
            .bind(blob.0)
            .execute(&env.pool)
            .await
            .is_err()
    );
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "{base}1, 'text', 1, 'en', 90, 'Latn', 'ltr', 'text', '{{}}', '{{}}', 'time')"
    )))
    .bind(blob.0)
    .execute(&env.pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = false)]
async fn the_round_five_migrations_upgrade_a_populated_round_four_schema(pool: PgPool) {
    sqlx::query("CREATE SCHEMA core")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::migrate!("../../migrations")
        .run_to(25, &pool)
        .await
        .unwrap();
    let owner = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO blobs (hash, size_bytes, stored_bytes, storage, data, refcount) \
         VALUES (decode(repeat('ab', 32), 'hex'), 4, 4, 'inline', '\\x00000000', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pastes (id, owner_id, owner_name, title, visibility, blob_hash, size_bytes, \
         line_count) VALUES ('R4legacy0001', $1, 'legacy_user', 'kept', 'public', \
         decode(repeat('ab', 32), 'hex'), 4, 1)",
    )
    .bind(owner)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO mod_audit (at, actor_id, actor_name, actor_role, action, target_type, \
         target_id, prev_hash, hash) VALUES (now(), $1, 'legacy_admin', 'admin', 'note.add', 'note', \
         'x', decode(repeat('00', 32), 'hex'), decode(repeat('11', 32), 'hex'))",
    )
    .bind(owner)
    .execute(&pool)
    .await
    .unwrap();
    let env = env(pool).await;
    let applied: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success ORDER BY version")
            .fetch_all(&env.pool)
            .await
            .unwrap();
    assert_eq!(applied, all_versions());
    sealed_everything(&env, 1).await;
    let kept = env
        .store
        .get_paste(&PasteId::parse("R4legacy0001").unwrap())
        .await
        .unwrap();
    assert_eq!((kept.purpose, kept.title.as_str()), (None, "kept"));
    let unvalidated: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_constraint c JOIN pg_namespace n ON n.oid = c.connamespace \
         WHERE n.nspname = 'core' AND NOT c.convalidated",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(unvalidated, 0);
    let state: i64 = sqlx::query_scalar("SELECT pruned_through FROM channel_feed_state")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(state, 0);
}

type VerdictRow<'a> = (&'a [u8], &'a str, i32, &'a str, i16, Vec<&'a str>);

#[sqlx::test(migrations = false)]
async fn round_five_constraints_refuse_inconsistent_rows(pool: PgPool) {
    let env = env(pool).await;
    let plain = env.store.create_paste(&paste("plain row")).await.unwrap();
    let user = Uuid::now_v7();
    let blob = plain.blob_hash.unwrap();
    let sha = vec![7u8; 32];
    let refused = [
        "UPDATE pastes SET purpose = 'bio' WHERE id = $1",
        "UPDATE pastes SET purpose = 'profile' WHERE id = $1",
        "INSERT INTO user_ranks (user_id, rank, version, changed_at) VALUES (gen_random_uuid(), 'gold', 1, now()) RETURNING $1::text",
        "INSERT INTO user_ranks (user_id, rank, version, changed_at) VALUES (gen_random_uuid(), 'rich', 0, now()) RETURNING $1::text",
        "INSERT INTO profile_pins (user_id, paste_id, position) VALUES (gen_random_uuid(), $1, 0)",
        "INSERT INTO profile_pins (user_id, paste_id, position) VALUES (gen_random_uuid(), $1, 6)",
        "INSERT INTO profile_pins (user_id, paste_id, position) VALUES (gen_random_uuid(), 'missing00000', 1) RETURNING $1::text",
        "INSERT INTO profile_bios (user_id, paste_id) VALUES (gen_random_uuid(), 'missing00000') RETURNING $1::text",
        "INSERT INTO channel_feed (paste_id, cause) VALUES ($1, 'rank')",
        "INSERT INTO channel_feed (paste_id, cause) VALUES ($1, 'posted')",
        "INSERT INTO channel_feed (paste_id, user_id, cause) VALUES ($1, gen_random_uuid(), 'created')",
        "INSERT INTO channel_feed (user_id, cause) VALUES (gen_random_uuid(), 'created') RETURNING $1::text",
        "INSERT INTO channel_feed (paste_id, cause) VALUES ('short', 'created') RETURNING $1::text",
        "INSERT INTO channel_feed (seq, paste_id, cause) VALUES (1, $1, 'created')",
        "UPDATE channel_feed_state SET pruned_through = -1 WHERE $1::text IS NOT NULL",
        "INSERT INTO channel_feed_state (id) VALUES (2) RETURNING $1::text",
        "INSERT INTO channel_restrictions (user_id, reason, created_by) VALUES (gen_random_uuid(), '', gen_random_uuid()) RETURNING $1::text",
        "INSERT INTO channel_restrictions (user_id, reason, created_by, lifted_at) VALUES (gen_random_uuid(), 'r', gen_random_uuid(), now()) RETURNING $1::text",
        "INSERT INTO channel_restrictions (user_id, reason, created_by, expires_at) VALUES (gen_random_uuid(), 'r', gen_random_uuid(), now() - interval '1 day') RETURNING $1::text",
        "INSERT INTO channel_suppressions (paste_id, reason, created_by) VALUES ($1, repeat('r', 501), gen_random_uuid())",
        "INSERT INTO mod_audit (at, actor_id, actor_name, actor_role, action, target_type, target_id, prev_hash, hash) VALUES (now(), gen_random_uuid(), 'x_y', 'admin', 'a.b', 'telegram', $1, decode(repeat('00', 32), 'hex'), decode(repeat('11', 32), 'hex'))",
    ];
    for sql in refused {
        let result = sqlx::query(sql)
            .bind(plain.id.as_str())
            .execute(&env.pool)
            .await;
        assert!(result.is_err(), "{sql}");
    }
    let verdict = "INSERT INTO scan_verdicts (paste_id, blob_hash, title_tag, ruleset, revision, \
                   outcome, findings, families) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)";
    let all: Vec<&str> = vec!["secret", "link", "spam", "pii", "title"];
    let bad: [VerdictRow<'_>; 10] = [
        (&sha[..31], "2026.11.3", 1, "clean", 0, all.clone()),
        (&sha, "2026.11", 1, "clean", 0, all.clone()),
        (&sha, "2026.11.3", 0, "clean", 0, all.clone()),
        (&sha, "2026.11.3", 101, "clean", 0, all.clone()),
        (&sha, "2026.11.3", 1, "passed", 0, all.clone()),
        (&sha, "2026.11.3", 1, "clean", 1, all.clone()),
        (&sha, "2026.11.3", 1, "clean", 0, all[..4].to_vec()),
        (&sha, "2026.11.3", 1, "flagged", 0, all.clone()),
        (&sha, "2026.11.3", 1, "incomplete", 0, all.clone()),
        (&sha, "2026.11.3", 1, "incomplete", 0, vec!["secret", "dox"]),
    ];
    for (title, ruleset, revision, outcome, findings, families) in bad {
        let result = sqlx::query(verdict)
            .bind(plain.id.as_str())
            .bind(blob.0)
            .bind(title)
            .bind(ruleset)
            .bind(revision)
            .bind(outcome)
            .bind(findings)
            .bind(&families)
            .execute(&env.pool)
            .await;
        assert!(result.is_err(), "{outcome} {ruleset} {revision} {findings}");
    }
    sqlx::query(verdict)
        .bind(plain.id.as_str())
        .bind(blob.0)
        .bind(&sha)
        .bind("2026.11.3")
        .bind(1)
        .bind("flagged")
        .bind(2i16)
        .bind(vec!["secret", "link"])
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO channel_restrictions (user_id, reason, created_by) VALUES ($1, 'r', $1)",
    )
    .bind(user)
    .execute(&env.pool)
    .await
    .unwrap();
    assert!(
        sqlx::query(
            "INSERT INTO channel_restrictions (user_id, reason, created_by) VALUES ($1, 'r', $1)",
        )
        .bind(user)
        .execute(&env.pool)
        .await
        .is_err()
    );
    let mut tx = env.pool.begin().await.unwrap();
    let other = env.store.create_paste(&paste("pin two")).await.unwrap();
    sqlx::query(
        "INSERT INTO profile_pins (user_id, paste_id, position) VALUES ($1, $2, 1), ($1, $3, 2)",
    )
    .bind(user)
    .bind(plain.id.as_str())
    .bind(other.id.as_str())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE profile_pins SET position = 3 - position WHERE user_id = $1")
        .bind(user)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut clash = env.pool.begin().await.unwrap();
    sqlx::query("UPDATE profile_pins SET position = 1 WHERE user_id = $1")
        .bind(user)
        .execute(&mut *clash)
        .await
        .unwrap();
    assert!(clash.commit().await.is_err());
}

async fn sealed_everything(env: &crate::common::Env, unreadable: i64) {
    for _ in 0..2 {
        let mut after = None;
        let mut failed = 0;
        loop {
            let (done, next) = env.store.seal_legacy(after.as_ref(), 7).await.unwrap();
            failed += i64::from(done.unreadable);
            if next.is_none() {
                break;
            }
            after = next;
        }
        assert_eq!(failed, unreadable);
    }
    let plain: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pastes WHERE status <> 'deleted' AND (title <> '' \
         OR revision_message <> '' OR revision_e2e IS NOT NULL OR title_tag IS NULL)",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(plain, 0);
    let comments: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM comments WHERE body <> '' OR envelope IS NOT NULL \
         OR (body_sealed IS NULL AND envelope_sealed IS NULL)",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(comments, 0);
    let history: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM paste_revisions WHERE removed_at IS NULL AND (title <> '' \
         OR message <> '' OR e2e IS NOT NULL OR title_tag IS NULL)",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(history, 0);
    let unsealed: i64 =
        sqlx::query_scalar("SELECT count(*) FROM blobs WHERE refcount > 0 AND NOT sealed")
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(unsealed, unreadable);
    let drift: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM blobs b WHERE b.refcount <> (SELECT count(*) FROM pastes p \
         WHERE p.blob_hash = b.hash) + (SELECT count(*) FROM paste_revisions r \
         WHERE r.blob_hash = b.hash)",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(drift, 0);
}

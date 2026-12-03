use doxland_store::{
    PasteMeta, PasteModAction, SearchMode, SearchPage, SearchPageRequest, StoreError, Visibility,
};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

use crate::common::{Env, admin, env, owned, owner, paste, protect, unlisted};

fn request(limit: u32) -> SearchPageRequest {
    SearchPageRequest {
        after: None,
        limit,
        as_of: OffsetDateTime::now_utc(),
    }
}

async fn titled(env: &Env, title: &str, content: &str) -> PasteMeta {
    let mut new = paste(content);
    new.title = title.to_owned();
    env.store.create_paste(&new).await.unwrap()
}

fn ids(page: &SearchPage) -> Vec<String> {
    page.items
        .iter()
        .map(|hit| hit.meta.id.as_str().to_owned())
        .collect()
}

#[sqlx::test(migrations = false)]
async fn full_text_ranks_matches_and_reports_terms(pool: PgPool) {
    let env = env(pool).await;
    let strong = titled(&env, "rust kernel guide", "rust kernel rust kernel modules").await;
    let weak = titled(
        &env,
        "notes",
        "a long text that mentions rust once among other words",
    )
    .await;
    titled(&env, "golang", "nothing relevant at all").await;
    let page = env
        .store
        .search_v2("rust kernel", &request(10), None)
        .await
        .unwrap();
    assert_eq!(page.mode, SearchMode::Fts);
    assert_eq!(ids(&page), vec![strong.id.as_str().to_owned()]);
    assert_eq!(page.terms, ["rust", "kernel"]);
    let either = env
        .store
        .search_v2("rust", &request(10), None)
        .await
        .unwrap();
    assert_eq!(
        ids(&either),
        vec![strong.id.as_str().to_owned(), weak.id.as_str().to_owned()]
    );
    assert!(either.items[0].score > either.items[1].score);
    for hit in &either.items {
        assert!((0.0..=1.0).contains(&hit.score));
    }
    assert_eq!(either.as_of.nanosecond(), 0);
    assert!(either.next.is_none());
}

#[sqlx::test(migrations = false)]
async fn typos_fall_back_to_fuzzy_title_matching(pool: PgPool) {
    let env = env(pool).await;
    let kernel = titled(&env, "kernel panic report", "stack trace").await;
    titled(&env, "unrelated", "kernl appears only in the content").await;
    let page = env
        .store
        .search_v2("kernl panik", &request(10), None)
        .await
        .unwrap();
    assert_eq!(page.mode, SearchMode::Fuzzy);
    assert_eq!(ids(&page), vec![kernel.id.as_str().to_owned()]);
    assert_eq!(page.terms, ["kernl panik", "kernl", "panik"]);
    let infix = env
        .store
        .search_v2("rnel pan", &request(10), None)
        .await
        .unwrap();
    assert_eq!(infix.mode, SearchMode::Fuzzy);
    assert_eq!(ids(&infix), vec![kernel.id.as_str().to_owned()]);
}

#[sqlx::test(migrations = false)]
async fn unspaced_scripts_always_use_fuzzy_title_search(pool: PgPool) {
    let env = env(pool).await;
    let middle = titled(&env, "你好世界服务器", "内容").await;
    let start = titled(&env, "東京タワー", "観光").await;
    let hangul = titled(&env, "서울특별시 안내", "안내").await;
    let thai = titled(&env, "สวัสดีภาษาไทย", "ไทย").await;
    titled(&env, "no match here", "世界").await;
    for (query, expected) in [
        ("世界", &middle),
        ("东京", &middle),
        ("東京", &start),
        ("タワー", &start),
        ("특별", &hangul),
        ("ภาษา", &thai),
    ] {
        let page = env
            .store
            .search_v2(query, &request(10), None)
            .await
            .unwrap();
        assert_eq!(page.mode, SearchMode::Fuzzy, "{query}");
        if query == "东京" {
            assert!(page.items.is_empty(), "{query}");
        } else {
            assert_eq!(ids(&page), vec![expected.id.as_str().to_owned()], "{query}");
        }
    }
}

#[sqlx::test(migrations = false)]
async fn only_public_active_searchable_pastes_are_found(pool: PgPool) {
    let env = env(pool).await;
    let now = OffsetDateTime::now_utc();
    let visible = titled(&env, "visible", "zeppelin").await;
    let hidden = titled(&env, "hidden", "zeppelin").await;
    env.store
        .moderate_paste(&hidden.id, PasteModAction::Hide, &admin(), "review")
        .await
        .unwrap();
    let unlisted = unlisted(paste("zeppelin"));
    env.store.create_paste(&unlisted).await.unwrap();
    let alice = owner("alice_01");
    let mut private = protect(owned(paste("zeppelin"), &alice));
    private.visibility = Visibility::Private;
    env.store.create_paste(&private).await.unwrap();
    let mut opted_out = paste("zeppelin");
    opted_out.searchable = false;
    env.store.create_paste(&opted_out).await.unwrap();
    let mut burn = paste("zeppelin");
    burn.burn_after_read = true;
    burn.comments_enabled = false;
    burn.searchable = false;
    let burn = crate::common::unlisted(burn);
    env.store.create_paste(&burn).await.unwrap();
    let mut expiring = paste("zeppelin");
    expiring.expires_at = Some(now + Duration::minutes(2));
    let expiring = env.store.create_paste(&expiring).await.unwrap();
    sqlx::query("UPDATE pastes SET expires_at = now() - interval '1 second', created_at = now() - interval '1 hour' WHERE id = $1")
        .bind(expiring.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    let page = env
        .store
        .search_v2("zeppelin", &request(10), None)
        .await
        .unwrap();
    assert_eq!(ids(&page), vec![visible.id.as_str().to_owned()]);
    let fuzzy = env
        .store
        .search_v2("hidde", &request(10), None)
        .await
        .unwrap();
    assert_eq!(fuzzy.mode, SearchMode::Fuzzy);
    assert!(fuzzy.items.is_empty());
}

#[sqlx::test(migrations = false)]
async fn pages_are_stable_and_the_mode_is_frozen(pool: PgPool) {
    let env = env(pool).await;
    for n in 0..7 {
        titled(
            &env,
            &format!("needle {n}"),
            &format!("needle haystack {n}"),
        )
        .await;
    }
    let mut seen = Vec::new();
    let mut page = env
        .store
        .search_v2("needle", &request(3), None)
        .await
        .unwrap();
    let as_of = page.as_of;
    loop {
        assert_eq!(page.mode, SearchMode::Fts);
        assert_eq!(page.as_of, as_of);
        seen.extend(ids(&page));
        let Some(next) = page.next.clone() else {
            break;
        };
        assert_eq!(next.as_of, as_of);
        titled(&env, "needle late", "needle haystack late").await;
        page = env
            .store
            .search_v2(
                "needle",
                &SearchPageRequest {
                    after: Some(next),
                    limit: 3,
                    as_of: OffsetDateTime::now_utc() + Duration::hours(5),
                },
                None,
            )
            .await
            .unwrap();
    }
    assert_eq!(seen.len(), 7);
    let mut unique = seen.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 7);
    let fuzzy = env
        .store
        .search_v2("needel", &request(2), None)
        .await
        .unwrap();
    assert_eq!(fuzzy.mode, SearchMode::Fuzzy);
    let next = fuzzy.next.clone().unwrap();
    assert_eq!(next.mode, SearchMode::Fuzzy);
    let second = env
        .store
        .search_v2(
            "needel",
            &SearchPageRequest {
                after: Some(next),
                limit: 2,
                as_of: OffsetDateTime::now_utc(),
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(second.mode, SearchMode::Fuzzy);
    assert!(ids(&second).iter().all(|id| !ids(&fuzzy).contains(id)));
}

#[sqlx::test(migrations = false)]
async fn hostile_and_invalid_queries_are_handled(pool: PgPool) {
    let env = env(pool).await;
    let target = titled(&env, "100%_report", "quarterly numbers").await;
    let found = env
        .store
        .search_v2("100%_rep", &request(10), None)
        .await
        .unwrap();
    assert_eq!(ids(&found), vec![target.id.as_str().to_owned()]);
    assert!(
        env.store
            .search_v2("1_0", &request(10), None)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    let wildcard = env
        .store
        .search_v2("0%_", &request(10), None)
        .await
        .unwrap();
    assert!(wildcard.items.is_empty());
    for hostile in [
        "'; DROP TABLE pastes; --",
        "\\",
        "a & | ! :* (",
        "\"unterminated",
        "-quarterly",
        "%",
        "_",
        "or or or",
        "!!! ???",
    ] {
        let page = env
            .store
            .search_v2(hostile, &request(10), None)
            .await
            .unwrap();
        assert!(page.items.len() <= 1, "{hostile}");
    }
    for invalid in ["", "   ", "a\u{0}b", &"q".repeat(101)] {
        assert!(matches!(
            env.store.search_v2(invalid, &request(10), None).await,
            Err(StoreError::Invalid(_))
        ));
    }
    let mut bad_cursor = request(10);
    bad_cursor.after = Some(doxland_store::SearchKeyset {
        mode: SearchMode::Fts,
        as_of: OffsetDateTime::UNIX_EPOCH,
        score: 0.5,
        at: OffsetDateTime::UNIX_EPOCH,
        id: "not-a-paste".to_owned(),
    });
    assert!(matches!(
        env.store.search_v2("quarterly", &bad_cursor, None).await,
        Err(StoreError::Invalid(_))
    ));
}

#[sqlx::test(migrations = false)]
async fn limits_are_clamped_and_terms_truncated(pool: PgPool) {
    let env = env(pool).await;
    for n in 0..55 {
        titled(&env, &format!("bulk {n}"), "plentiful words").await;
    }
    let page = env
        .store
        .search_v2("plentiful", &request(500), None)
        .await
        .unwrap();
    assert_eq!(page.items.len(), 50);
    assert!(page.next.is_some());
    let one = env
        .store
        .search_v2("plentiful", &request(0), None)
        .await
        .unwrap();
    assert_eq!(one.items.len(), 1);
    let long = env
        .store
        .search_v2("plentiful a b c d e f g h i j", &request(5), None)
        .await
        .unwrap();
    for dropped in ["h", "i", "j"] {
        assert!(
            long.terms
                .iter()
                .all(|term| term.split(' ').all(|word| word != dropped))
        );
    }
}

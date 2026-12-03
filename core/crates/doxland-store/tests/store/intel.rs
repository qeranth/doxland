use doxland_store::{
    BACKLOG_COUNT_CAP, BacklogCursor, Display, IntelApply, IntelChange, InvalidValue, Kind, Lang,
    NewPaste, Owner, PasteEdit, PasteId, PasteMeta, RevisionChange, SearchConfig, SearchMode,
    SearchPageRequest, StoreError, TombstoneReason, Visibility,
};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

use crate::common::{
    Env, analysed, env, first_page, intel, owned, owner, paste, protect, unlisted,
};

const ENGINE: u16 = 3;

fn request(limit: u32) -> SearchPageRequest {
    SearchPageRequest {
        after: None,
        limit,
        as_of: OffsetDateTime::now_utc(),
    }
}

fn edit(id: &PasteId, owner: &Owner, base: i32) -> PasteEdit {
    PasteEdit {
        paste_id: id.clone(),
        owner: owner.id,
        base_revision: base,
        title: None,
        content: None,
        syntax: None,
        display: None,
        intel: IntelChange::Keep,
        search_config: SearchConfig::Simple,
        visibility: None,
        expires_at: None,
        message: String::new(),
        e2e: None,
        photos: None,
        crew_entry: None,
    }
}

async fn stored(env: &Env, id: &PasteId) -> (Option<String>, Option<i32>, String, bool) {
    sqlx::query_as(
        "SELECT kind, intel_engine, search_config, search_tsv IS NOT NULL FROM pastes WHERE id = $1",
    )
    .bind(id.as_str())
    .fetch_one(&env.pool)
    .await
    .unwrap()
}

async fn create(env: &Env, new: &NewPaste) -> PasteMeta {
    env.store.create_paste(new).await.unwrap()
}

fn ids(items: &[PasteMeta]) -> Vec<&str> {
    items.iter().map(|meta| meta.id.as_str()).collect()
}

#[sqlx::test(migrations = false)]
async fn a_paste_stored_with_intel_carries_it_and_caches_it_by_blob(pool: PgPool) {
    let env = env(pool).await;
    let row = intel(Kind::Text, Lang::En, ENGINE);
    let meta = create(
        &env,
        &analysed(
            paste("the dogs were running"),
            row.clone(),
            SearchConfig::English,
        ),
    )
    .await;
    assert_eq!(meta.display, Display::Auto);
    assert_eq!(meta.kind, Some(Kind::Text));
    assert_eq!(meta.lang, Some(Lang::En));
    assert_eq!(meta.dir, Some(doxland_store::Dir::Ltr));
    assert_eq!(
        stored(&env, &meta.id).await,
        (Some("text".to_owned()), Some(3), "english".to_owned(), true)
    );
    let hash = meta.blob_hash.unwrap();
    assert_eq!(
        env.store.blob_intel(&hash, ENGINE).await.unwrap(),
        Some(row)
    );
    assert_eq!(env.store.blob_intel(&hash, ENGINE + 1).await.unwrap(), None);
    let twin = create(
        &env,
        &analysed(
            paste("the dogs were running"),
            intel(Kind::Log, Lang::En, ENGINE),
            SearchConfig::English,
        ),
    )
    .await;
    assert_eq!(twin.kind, Some(Kind::Log));
    assert_eq!(
        env.store
            .blob_intel(&hash, ENGINE)
            .await
            .unwrap()
            .unwrap()
            .kind,
        Kind::Text
    );
    assert!(matches!(
        env.store.blob_intel(&hash, 0).await,
        Err(StoreError::Invalid(InvalidValue("engine")))
    ));
}

#[sqlx::test(migrations = false)]
async fn pending_and_unsearchable_pastes_keep_the_simple_configuration(pool: PgPool) {
    let env = env(pool).await;
    let pending = create(&env, &paste("no analysis yet")).await;
    assert_eq!(pending.kind, None);
    assert_eq!(
        stored(&env, &pending.id).await,
        (None, None, "simple".to_owned(), true)
    );
    let mut unsearchable = analysed(
        paste("unsearchable but analysed"),
        intel(Kind::Text, Lang::De, ENGINE),
        SearchConfig::German,
    );
    unsearchable.searchable = false;
    let unsearchable = create(&env, &unsearchable).await;
    assert_eq!(
        stored(&env, &unsearchable.id).await,
        (Some("text".to_owned()), Some(3), "simple".to_owned(), false)
    );
}

#[sqlx::test(migrations = false)]
async fn new_pastes_with_inconsistent_display_or_intel_are_refused(pool: PgPool) {
    let env = env(pool).await;
    let mut text_python = paste("print(1)");
    text_python.display = Display::Text;
    text_python.syntax = "python".to_owned();
    let mut auto_chosen = paste("print(1)");
    auto_chosen.syntax = "python".to_owned();
    let mut detected_text = paste("plain");
    detected_text.display = Display::Text;
    detected_text.syntax_detected = true;
    detected_text.syntax = "text".to_owned();
    let mut config_without_intel = paste("words");
    config_without_intel.search_config = SearchConfig::English;
    let mut encrypted_code = paste("ENVELOPE");
    encrypted_code.encrypted = true;
    encrypted_code.searchable = false;
    encrypted_code.title = String::new();
    encrypted_code.display = Display::Code;
    let mut encrypted_intel = encrypted_code.clone();
    encrypted_intel.display = Display::Auto;
    encrypted_intel.intel = Some(intel(Kind::Text, Lang::En, ENGINE));
    let mut bad_confidence = paste("words");
    let mut row = intel(Kind::Text, Lang::En, ENGINE);
    row.confidence = 101;
    bad_confidence.intel = Some(row);
    let mut low_language = paste("words");
    let mut row = intel(Kind::Text, Lang::En, ENGINE);
    row.lang_confidence = 49;
    low_language.intel = Some(row);
    let mut marker_without_line = paste("words");
    let mut row = intel(Kind::Text, Lang::En, ENGINE);
    row.observations.bidi = 2;
    marker_without_line.intel = Some(row);
    let mut marker_past_end = paste("words");
    let mut row = intel(Kind::Text, Lang::En, ENGINE);
    row.observations.controls = 1;
    row.observations.controls_line = Some(2);
    marker_past_end.intel = Some(row);
    let mut odd_code_lang = paste("words");
    let mut row = intel(Kind::Text, Lang::En, ENGINE);
    row.code_lang = "Py thon".to_owned();
    odd_code_lang.intel = Some(row);
    let mut engine_zero = paste("words");
    engine_zero.intel = Some(intel(Kind::Text, Lang::En, 0));
    for (new, field) in [
        (text_python, "display"),
        (auto_chosen, "display"),
        (detected_text, "display"),
        (config_without_intel, "search_config"),
        (encrypted_code, "display"),
        (encrypted_intel, "intel"),
        (bad_confidence, "intel"),
        (low_language, "intel"),
        (marker_without_line, "intel"),
        (marker_past_end, "intel"),
        (odd_code_lang, "intel"),
        (engine_zero, "intel"),
    ] {
        assert!(
            matches!(
                env.store.create_paste(&new).await,
                Err(StoreError::Invalid(InvalidValue(found))) if found == field
            ),
            "{field}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn search_matches_each_row_with_the_query_parsed_by_its_own_configuration(pool: PgPool) {
    let env = env(pool).await;
    let english = create(
        &env,
        &analysed(
            paste("the dogs were running through the gardens"),
            intel(Kind::Text, Lang::En, ENGINE),
            SearchConfig::English,
        ),
    )
    .await;
    let german = create(
        &env,
        &analysed(
            paste("die katzen schliefen in den häusern"),
            intel(Kind::Text, Lang::De, ENGINE),
            SearchConfig::German,
        ),
    )
    .await;
    let mut log = analysed(
        paste("worker runs nightly"),
        intel(Kind::Log, Lang::En, ENGINE),
        SearchConfig::English,
    );
    log.title = "nightly worker".to_owned();
    let log = create(&env, &log).await;
    let plain = create(&env, &paste("runs and gardens without a language")).await;
    let stemmed = env
        .store
        .search_v2("runs garden", &request(10), None)
        .await
        .unwrap();
    assert_eq!(stemmed.mode, SearchMode::Fts);
    let found: Vec<&str> = stemmed
        .items
        .iter()
        .map(|hit| hit.meta.id.as_str())
        .collect();
    assert_eq!(found, [english.id.as_str()]);
    let exact = env
        .store
        .search_v2("runs gardens", &request(10), None)
        .await
        .unwrap();
    let exact: Vec<&str> = exact.items.iter().map(|hit| hit.meta.id.as_str()).collect();
    assert!(exact.contains(&english.id.as_str()) && exact.contains(&plain.id.as_str()));
    let katze = env
        .store
        .search_v2("katze haus", &request(10), None)
        .await
        .unwrap();
    assert_eq!(katze.items.len(), 1);
    assert_eq!(katze.items[0].meta.id, german.id);
    let worker = env
        .store
        .search_v2("run", &request(10), Some(Kind::Log))
        .await
        .unwrap();
    assert_eq!(worker.items.len(), 1);
    assert_eq!(worker.items[0].meta.id, log.id);
    let none = env
        .store
        .search_v2("run", &request(10), Some(Kind::Diff))
        .await
        .unwrap();
    assert!(none.items.is_empty());
    let stopwords = env
        .store
        .search_v2("the", &request(10), None)
        .await
        .unwrap();
    assert!(
        stopwords
            .items
            .iter()
            .all(|hit| hit.meta.id != english.id && hit.meta.id != german.id)
    );
}

#[sqlx::test(migrations = false)]
async fn the_kind_filter_applies_to_fuzzy_and_cjk_searches(pool: PgPool) {
    let env = env(pool).await;
    let mut code = analysed(
        paste("fn main() {}"),
        intel(Kind::Code, Lang::Und, ENGINE),
        SearchConfig::Simple,
    );
    code.title = "kernel module loader".to_owned();
    let code = create(&env, &code).await;
    let mut text = analysed(
        paste("notes"),
        intel(Kind::Text, Lang::En, ENGINE),
        SearchConfig::English,
    );
    text.title = "kernel module notes".to_owned();
    let text = create(&env, &text).await;
    let mut cjk = analysed(
        paste("内容"),
        intel(Kind::Text, Lang::ZhCn, ENGINE),
        SearchConfig::Simple,
    );
    cjk.title = "东京天气笔记".to_owned();
    let cjk = create(&env, &cjk).await;
    let fuzzy = env
        .store
        .search_v2("kernl modul", &request(10), Some(Kind::Code))
        .await
        .unwrap();
    assert_eq!(fuzzy.mode, SearchMode::Fuzzy);
    assert_eq!(fuzzy.items.len(), 1);
    assert_eq!(fuzzy.items[0].meta.id, code.id);
    let both = env
        .store
        .search_v2("kernl modul", &request(10), None)
        .await
        .unwrap();
    assert_eq!(both.items.len(), 2);
    assert!(both.items.iter().any(|hit| hit.meta.id == text.id));
    let bigram = env
        .store
        .search_v2("东京", &request(10), Some(Kind::Text))
        .await
        .unwrap();
    assert_eq!(bigram.mode, SearchMode::Fuzzy);
    assert_eq!(bigram.items[0].meta.id, cjk.id);
    let excluded = env
        .store
        .search_v2("东京", &request(10), Some(Kind::Code))
        .await
        .unwrap();
    assert!(excluded.items.is_empty());
}

#[sqlx::test(migrations = false)]
async fn the_archive_filters_by_kind_with_pages_of_its_own(pool: PgPool) {
    let env = env(pool).await;
    let mut texts = Vec::new();
    for n in 0..5 {
        let mut new = analysed(
            paste(&format!("text {n}")),
            intel(Kind::Text, Lang::En, ENGINE),
            SearchConfig::English,
        );
        new.title = format!("text {n}");
        texts.push(create(&env, &new).await);
    }
    create(
        &env,
        &analysed(
            paste("a,b\n1,2\n"),
            intel(Kind::Data, Lang::Und, ENGINE),
            SearchConfig::Simple,
        ),
    )
    .await;
    let pending = create(&env, &paste("still pending")).await;
    create(&env, &unlisted(paste("private text"))).await;
    let first = env
        .store
        .archive(Some(Kind::Text), &first_page(3))
        .await
        .unwrap();
    assert_eq!(first.items.len(), 3);
    assert!(first.items.iter().all(|meta| meta.kind == Some(Kind::Text)));
    let second = env
        .store
        .archive(
            Some(Kind::Text),
            &doxland_store::PageRequest {
                after: first.next.clone(),
                limit: 3,
            },
        )
        .await
        .unwrap();
    assert_eq!(second.items.len(), 2);
    assert!(second.next.is_none());
    let mut seen: Vec<&str> = ids(&first.items);
    seen.extend(ids(&second.items));
    let mut expected: Vec<&str> = texts.iter().map(|meta| meta.id.as_str()).collect();
    expected.reverse();
    assert_eq!(seen, expected);
    let data = env
        .store
        .archive(Some(Kind::Data), &first_page(10))
        .await
        .unwrap();
    assert_eq!(data.items.len(), 1);
    assert!(
        env.store
            .archive(Some(Kind::Art), &first_page(10))
            .await
            .unwrap()
            .items
            .is_empty()
    );
    let all = env.store.archive(None, &first_page(20)).await.unwrap();
    assert_eq!(all.items.len(), 7);
    assert!(all.items.iter().any(|meta| meta.id == pending.id));
}

#[sqlx::test(migrations = false)]
async fn the_archives_never_list_protected_pastes(pool: PgPool) {
    let env = env(pool).await;
    let open = create(
        &env,
        &analysed(
            paste("open text"),
            intel(Kind::Text, Lang::En, ENGINE),
            SearchConfig::English,
        ),
    )
    .await;
    let mut hidden = Vec::new();
    for n in 0..3 {
        let mut new = unlisted(paste(&format!("GUARDEDENVELOPE{n}")));
        new.comments_enabled = false;
        match n {
            0 => new.visibility = Visibility::Private,
            1 => new.burn_after_read = true,
            _ => new.max_views = Some(3),
        }
        if n == 0 {
            new.owner = Some(owner("guard_01"));
            new.delete_token_hash = None;
        }
        hidden.push(create(&env, &new).await);
    }
    let texts = env
        .store
        .archive(Some(Kind::Text), &first_page(10))
        .await
        .unwrap();
    assert_eq!(ids(&texts.items), [open.id.as_str()]);
    let all = env.store.archive(None, &first_page(10)).await.unwrap();
    assert_eq!(ids(&all.items), [open.id.as_str()]);
    for meta in &hidden {
        assert_eq!(meta.kind, None);
    }
}

#[sqlx::test(migrations = false)]
async fn legacy_rows_with_a_chosen_language_read_as_code(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = create(&env, &owned(paste("fn main() {}"), &alice)).await;
    sqlx::query("UPDATE pastes SET syntax = 'rust' WHERE id = $1")
        .bind(meta.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    let legacy = env.store.get_paste(&meta.id).await.unwrap();
    assert_eq!(legacy.display, Display::Code);
    sqlx::query("UPDATE pastes SET syntax_detected = true WHERE id = $1")
        .bind(meta.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    assert_eq!(
        env.store.get_paste(&meta.id).await.unwrap().display,
        Display::Auto
    );
    sqlx::query("UPDATE pastes SET syntax_detected = false WHERE id = $1")
        .bind(meta.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    let mut retitle = edit(&meta.id, &alice, 1);
    retitle.title = Some("renamed".to_owned());
    let edited = env.store.edit_paste(&retitle).await.unwrap();
    assert_eq!(edited.display, Display::Code);
    assert_eq!(edited.revision_changes, [RevisionChange::Title]);
    let stored: String = sqlx::query_scalar("SELECT display FROM pastes WHERE id = $1")
        .bind(meta.id.as_str())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(stored, "code");
    let old = env.store.read_revision(&meta.id, 1).await.unwrap();
    assert_eq!(old.revision.display, Display::Code);
    let kept: String =
        sqlx::query_scalar("SELECT display FROM paste_revisions WHERE paste_id = $1 AND rev = 1")
            .bind(meta.id.as_str())
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(kept, "auto");
    let applied = env
        .store
        .apply_intel(
            &meta.id,
            &meta.blob_hash.unwrap(),
            &intel(Kind::Code, Lang::Und, ENGINE),
            SearchConfig::Simple,
            "fn main() {}",
        )
        .await
        .unwrap();
    assert_eq!(applied, IntelApply::Applied);
    let after = env.store.get_paste(&meta.id).await.unwrap();
    assert_eq!(
        (after.syntax.as_str(), after.display),
        ("rust", Display::Code)
    );
}

#[sqlx::test(migrations = false)]
async fn display_is_a_revision_change_only_when_its_effective_value_changes(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = create(&env, &owned(paste("some notes"), &alice)).await;
    let mut to_code = edit(&meta.id, &alice, 1);
    to_code.display = Some(Display::Code);
    to_code.syntax = Some(("python".to_owned(), false));
    let coded = env.store.edit_paste(&to_code).await.unwrap();
    assert_eq!(coded.display, Display::Code);
    assert_eq!(
        coded.revision_changes,
        [RevisionChange::Syntax, RevisionChange::Display]
    );
    let mut same = edit(&meta.id, &alice, 2);
    same.display = Some(Display::Code);
    assert!(matches!(
        env.store.edit_paste(&same).await,
        Err(StoreError::Conflict("no_change"))
    ));
    let mut text_python = edit(&meta.id, &alice, 2);
    text_python.display = Some(Display::Text);
    assert!(matches!(
        env.store.edit_paste(&text_python).await,
        Err(StoreError::Invalid(InvalidValue("display")))
    ));
    let mut to_text = edit(&meta.id, &alice, 2);
    to_text.display = Some(Display::Text);
    to_text.syntax = Some(("text".to_owned(), false));
    let texted = env.store.edit_paste(&to_text).await.unwrap();
    assert_eq!(texted.display, Display::Text);
    let (_, history) = env.store.list_revisions(&meta.id).await.unwrap();
    let displays: Vec<Display> = history.iter().map(|revision| revision.display).collect();
    assert_eq!(displays, [Display::Text, Display::Code, Display::Auto]);
}

#[sqlx::test(migrations = false)]
async fn edits_set_keep_and_clear_intel_and_rebuild_the_search_vector(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = create(
        &env,
        &owned(
            analysed(
                paste("gardens everywhere"),
                intel(Kind::Text, Lang::En, ENGINE),
                SearchConfig::English,
            ),
            &alice,
        ),
    )
    .await;
    let mut retitle = edit(&meta.id, &alice, 1);
    retitle.title = Some("my gardens".to_owned());
    retitle.search_config = SearchConfig::English;
    env.store.edit_paste(&retitle).await.unwrap();
    assert_eq!(
        stored(&env, &meta.id).await,
        (Some("text".to_owned()), Some(3), "english".to_owned(), true)
    );
    let mut again = edit(&meta.id, &alice, 2);
    again.title = Some("our gardens".to_owned());
    again.search_config = SearchConfig::English;
    env.store.edit_paste(&again).await.unwrap();
    assert_eq!(
        stored(&env, &meta.id).await,
        (Some("text".to_owned()), Some(3), "english".to_owned(), true)
    );
    let found = env
        .store
        .search_v2("garden", &request(10), None)
        .await
        .unwrap();
    assert_eq!(found.items.len(), 1);
    let mut rewrite = edit(&meta.id, &alice, 3);
    rewrite.content = Some("die gärten überall".to_owned());
    rewrite.intel = IntelChange::Set(intel(Kind::Text, Lang::De, ENGINE));
    rewrite.search_config = SearchConfig::German;
    let rewritten = env.store.edit_paste(&rewrite).await.unwrap();
    assert_eq!(rewritten.lang, Some(Lang::De));
    assert_eq!(
        stored(&env, &meta.id).await,
        (Some("text".to_owned()), Some(3), "german".to_owned(), true)
    );
    assert!(
        env.store
            .blob_intel(&rewritten.blob_hash.unwrap(), ENGINE)
            .await
            .unwrap()
            .is_some()
    );
    let mut cleared = edit(&meta.id, &alice, 4);
    cleared.content = Some("a long new text the engine had no time for".to_owned());
    cleared.intel = IntelChange::Clear;
    let cleared = env.store.edit_paste(&cleared).await.unwrap();
    assert_eq!(
        (cleared.kind, cleared.lang, cleared.dir),
        (None, None, None)
    );
    assert_eq!(
        stored(&env, &meta.id).await,
        (None, None, "simple".to_owned(), true)
    );
    let mut wrong = edit(&meta.id, &alice, 5);
    wrong.content = Some("changed again".to_owned());
    wrong.intel = IntelChange::Clear;
    wrong.search_config = SearchConfig::English;
    assert!(matches!(
        env.store.edit_paste(&wrong).await,
        Err(StoreError::Invalid(InvalidValue("search_config")))
    ));
}

#[sqlx::test(migrations = false)]
async fn applying_intel_compares_the_blob_and_respects_the_display(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let auto = create(&env, &owned(paste("def load(path):\n    pass\n"), &alice)).await;
    let mut chosen = owned(paste("SELECT 1;"), &alice);
    chosen.display = Display::Code;
    chosen.syntax = "sql".to_owned();
    let chosen = create(&env, &chosen).await;
    let code = intel(Kind::Code, Lang::Und, ENGINE);
    let hash = auto.blob_hash.unwrap();
    assert_eq!(
        env.store
            .apply_intel(&auto.id, &hash, &code, SearchConfig::Simple, "def load")
            .await
            .unwrap(),
        IntelApply::Applied
    );
    let applied = env.store.get_paste(&auto.id).await.unwrap();
    assert_eq!(applied.kind, Some(Kind::Code));
    assert_eq!(applied.syntax, "python");
    assert!(applied.syntax_detected);
    assert_eq!(applied.display, Display::Auto);
    assert_eq!(applied.revision, 1);
    env.store
        .apply_intel(
            &chosen.id,
            &chosen.blob_hash.unwrap(),
            &code,
            SearchConfig::Simple,
            "SELECT 1;",
        )
        .await
        .unwrap();
    let kept = env.store.get_paste(&chosen.id).await.unwrap();
    assert_eq!((kept.syntax.as_str(), kept.display), ("sql", Display::Code));
    let mut change = edit(&auto.id, &alice, 1);
    change.content = Some("brand new words".to_owned());
    change.intel = IntelChange::Clear;
    let changed = env.store.edit_paste(&change).await.unwrap();
    assert_eq!(
        env.store
            .apply_intel(&auto.id, &hash, &code, SearchConfig::Simple, "def load")
            .await
            .unwrap(),
        IntelApply::Stale
    );
    assert_eq!(env.store.get_paste(&auto.id).await.unwrap().kind, None);
    let fresh = changed.blob_hash.unwrap();
    env.store
        .apply_intel(
            &auto.id,
            &fresh,
            &intel(Kind::Text, Lang::En, ENGINE),
            SearchConfig::English,
            "brand new words",
        )
        .await
        .unwrap();
    assert_eq!(
        stored(&env, &auto.id).await,
        (Some("text".to_owned()), Some(3), "english".to_owned(), true)
    );
    let back = env.store.get_paste(&auto.id).await.unwrap();
    assert_eq!(
        (back.syntax.as_str(), back.syntax_detected),
        ("text", false)
    );
    env.store
        .delete_paste(&auto.id, TombstoneReason::Owner)
        .await
        .unwrap();
    assert_eq!(
        env.store
            .apply_intel(
                &auto.id,
                &fresh,
                &code,
                SearchConfig::Simple,
                "brand new words",
            )
            .await
            .unwrap(),
        IntelApply::Stale
    );
    assert_eq!(
        stored(&env, &auto.id).await,
        (None, None, "simple".to_owned(), false)
    );
    let missing = PasteId::generate();
    assert_eq!(
        env.store
            .apply_intel(&missing, &fresh, &code, SearchConfig::Simple, "")
            .await
            .unwrap(),
        IntelApply::Stale
    );
}

#[sqlx::test(migrations = false)]
async fn encrypted_pastes_are_never_given_intel(pool: PgPool) {
    let env = env(pool).await;
    let sealed = create(&env, &unlisted(paste("ENVELOPEZERO"))).await;
    assert_eq!(sealed.kind, None);
    assert_eq!(
        env.store
            .apply_intel(
                &sealed.id,
                &sealed.blob_hash.unwrap(),
                &intel(Kind::Text, Lang::En, ENGINE),
                SearchConfig::Simple,
                "",
            )
            .await
            .unwrap(),
        IntelApply::Stale
    );
    let backlog = env.store.intel_backlog(ENGINE, None, 50).await.unwrap();
    assert!(backlog.iter().all(|item| item.paste_id != sealed.id));
    let forced = sqlx::query(
        "UPDATE pastes SET kind = 'text', lang = 'en', dir = 'ltr', intel_engine = 1 WHERE id = $1",
    )
    .bind(sealed.id.as_str())
    .execute(&env.pool)
    .await;
    assert!(forced.is_err());
}

#[sqlx::test(migrations = false)]
async fn applying_and_editing_at_once_never_leaves_intel_of_a_superseded_blob(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    for round in 0..12 {
        let meta = create(
            &env,
            &owned(paste(&format!("round {round} original")), &alice),
        )
        .await;
        let hash = meta.blob_hash.unwrap();
        let store = env.store.clone();
        let id = meta.id.clone();
        let apply = tokio::spawn(async move {
            store
                .apply_intel(
                    &id,
                    &hash,
                    &intel(Kind::Log, Lang::En, ENGINE),
                    SearchConfig::English,
                    "original",
                )
                .await
                .unwrap()
        });
        let mut change = edit(&meta.id, &alice, 1);
        change.content = Some(format!("round {round} rewritten"));
        change.intel = IntelChange::Set(intel(Kind::Text, Lang::Fr, ENGINE));
        change.search_config = SearchConfig::French;
        let edited = env.store.edit_paste(&change).await.unwrap();
        let outcome = apply.await.unwrap();
        let after = env.store.get_paste(&meta.id).await.unwrap();
        assert_eq!(after.blob_hash, edited.blob_hash);
        assert_eq!(after.kind, Some(Kind::Text), "{outcome:?}");
        assert_eq!(after.lang, Some(Lang::Fr));
        assert_eq!(stored(&env, &meta.id).await.2, "french");
    }
}

#[sqlx::test(migrations = false)]
async fn the_backlog_lists_unanalysed_rows_newest_first_then_older_engines(pool: PgPool) {
    let env = env(pool).await;
    let mut created = Vec::new();
    for n in 0..4 {
        created.push(create(&env, &paste(&format!("pending {n}"))).await);
    }
    let old = create(
        &env,
        &analysed(
            paste("old engine"),
            intel(Kind::Text, Lang::En, ENGINE - 1),
            SearchConfig::English,
        ),
    )
    .await;
    let current = create(
        &env,
        &analysed(
            paste("current engine"),
            intel(Kind::Text, Lang::En, ENGINE),
            SearchConfig::English,
        ),
    )
    .await;
    let gone = create(&env, &paste("deleted soon")).await;
    env.store
        .delete_paste(&gone.id, TombstoneReason::Token)
        .await
        .unwrap();
    let mut expiring = paste("expired already");
    expiring.expires_at = Some(OffsetDateTime::now_utc() + Duration::minutes(5));
    let expiring = create(&env, &expiring).await;
    sqlx::query("UPDATE pastes SET expires_at = now() - interval '1 second', created_at = created_at - interval '1 hour' WHERE id = $1")
        .bind(expiring.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE pastes SET created_at = now() - make_interval(mins => n::int) \
         FROM unnest($1::text[]) WITH ORDINALITY AS v(id, n) WHERE pastes.id = v.id",
    )
    .bind(
        created
            .iter()
            .map(|meta| meta.id.as_str())
            .collect::<Vec<_>>(),
    )
    .execute(&env.pool)
    .await
    .unwrap();
    let first = env.store.intel_backlog(ENGINE, None, 3).await.unwrap();
    let order: Vec<&str> = first.iter().map(|item| item.paste_id.as_str()).collect();
    assert_eq!(
        order,
        [
            created[0].id.as_str(),
            created[1].id.as_str(),
            created[2].id.as_str()
        ]
    );
    assert!(first.iter().all(|item| item.engine == 0));
    let rest = env
        .store
        .intel_backlog(ENGINE, Some(&first[2].cursor()), 3)
        .await
        .unwrap();
    assert!(rest.iter().all(|item| item.paste_id != gone.id));
    let rest: Vec<(&str, u16)> = rest
        .iter()
        .map(|item| (item.paste_id.as_str(), item.engine))
        .collect();
    assert_eq!(
        rest,
        [
            (created[3].id.as_str(), 0),
            (expiring.id.as_str(), 0),
            (old.id.as_str(), ENGINE - 1)
        ]
    );
    assert!(
        env.store
            .intel_backlog(
                ENGINE,
                Some(&BacklogCursor {
                    engine: ENGINE - 1,
                    created_at: OffsetDateTime::now_utc() - Duration::days(1),
                    paste_id: old.id.clone(),
                }),
                10,
            )
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(env.store.intel_backlog_count(ENGINE).await.unwrap(), 6);
    assert_eq!(env.store.intel_backlog_count(ENGINE - 1).await.unwrap(), 5);
    assert!(
        env.store
            .intel_backlog(ENGINE + 1, None, 10)
            .await
            .unwrap()
            .iter()
            .any(|item| item.paste_id == current.id)
    );
    for (limit, engine) in [(0, ENGINE), (201, ENGINE), (10, 0)] {
        assert!(matches!(
            env.store.intel_backlog(engine, None, limit).await,
            Err(StoreError::Invalid(_))
        ));
    }
    assert_eq!(BACKLOG_COUNT_CAP, 100_000);
}

#[sqlx::test(migrations = false)]
async fn tombstones_clear_intel_and_retention_drops_stale_engines(pool: PgPool) {
    let env = env(pool).await;
    let meta = create(
        &env,
        &analysed(
            paste("short lived text"),
            intel(Kind::Text, Lang::En, ENGINE - 1),
            SearchConfig::English,
        ),
    )
    .await;
    let keep = create(
        &env,
        &analysed(
            paste("long lived text"),
            intel(Kind::Text, Lang::En, ENGINE),
            SearchConfig::English,
        ),
    )
    .await;
    env.store
        .delete_paste(&meta.id, TombstoneReason::Token)
        .await
        .unwrap();
    let gone = env.store.get_paste(&meta.id).await.unwrap();
    assert_eq!((gone.kind, gone.lang, gone.dir), (None, None, None));
    assert_eq!(
        stored(&env, &meta.id).await,
        (None, None, "simple".to_owned(), false)
    );
    let report = env
        .store
        .run_retention(OffsetDateTime::now_utc(), ENGINE)
        .await
        .unwrap();
    assert_eq!(report.intel_stale, 1);
    let left: Vec<i32> = sqlx::query_scalar("SELECT engine FROM blob_intel ORDER BY engine")
        .fetch_all(&env.pool)
        .await
        .unwrap();
    assert_eq!(left, [i32::from(ENGINE)]);
    assert!(
        env.store
            .blob_intel(&keep.blob_hash.unwrap(), ENGINE)
            .await
            .unwrap()
            .is_some()
    );
}

#[sqlx::test(migrations = false)]
async fn public_statistics_count_recent_listable_pastes_by_kind(pool: PgPool) {
    let env = env(pool).await;
    for (kind, n) in [(Kind::Text, 3), (Kind::Code, 2), (Kind::Art, 1)] {
        for i in 0..n {
            create(
                &env,
                &analysed(
                    paste(&format!("{kind} {i}")),
                    intel(kind, Lang::Und, ENGINE),
                    SearchConfig::Simple,
                ),
            )
            .await;
        }
    }
    create(&env, &paste("pending one")).await;
    create(&env, &unlisted(paste("UNLISTEDENVELOPE"))).await;
    let mut private = protect(owned(paste("ENVELOPE"), &owner("stats_01")));
    private.visibility = Visibility::Private;
    create(&env, &private).await;
    let stats = env.store.public_stats_v2().await.unwrap();
    let kinds: Vec<(&str, i64)> = stats
        .kinds
        .iter()
        .map(|(kind, n)| (kind.as_str(), *n))
        .collect();
    assert_eq!(
        kinds,
        [
            ("text", 3),
            ("code", 2),
            ("mixed", 0),
            ("data", 0),
            ("log", 0),
            ("diff", 0),
            ("markdown", 0),
            ("art", 1)
        ]
    );
    assert_eq!(stats.kinds_pending, 1);
}

#[sqlx::test(migrations = false)]
async fn scan_targets_carry_the_kind_of_the_served_revision(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = create(
        &env,
        &owned(
            analysed(
                paste("name,count\na,1\n"),
                intel(Kind::Data, Lang::Und, ENGINE),
                SearchConfig::Simple,
            ),
            &alice,
        ),
    )
    .await;
    let mut change = edit(&meta.id, &alice, 1);
    change.content = Some("plain words now".to_owned());
    change.intel = IntelChange::Set(intel(Kind::Text, Lang::En, ENGINE));
    change.search_config = SearchConfig::English;
    env.store.edit_paste(&change).await.unwrap();
    let current = env.store.scan_target(&meta.id, None, ENGINE).await.unwrap();
    assert_eq!(current.kind, Some(Kind::Text));
    let older = env
        .store
        .scan_target(&meta.id, Some(1), ENGINE)
        .await
        .unwrap();
    assert_eq!(older.kind, Some(Kind::Data));
    let unknown = env
        .store
        .scan_target(&meta.id, Some(1), ENGINE + 1)
        .await
        .unwrap();
    assert_eq!(unknown.kind, None);
}

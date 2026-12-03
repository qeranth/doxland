use doxland_store::{
    AppealDecision, BanSubject, BlobHash, FeedCause, FeedSubject, FlagInsert, FlagStatus, FlagType,
    HashKind, IpHash, NewBan, NewBlockedHash, NewComment, NewReport, NewRestriction, NewScanFlag,
    NewVerdict, PageRequest, PasteEdit, PasteId, PasteModAction, PasteStatus, Rank, RankPush,
    ReportReason, ReportStatus, ReportTarget, Reporter, ScanFamily, Severity, StoreError,
    TombstoneReason, UserId, VerdictOutcome, VerdictState, Visibility,
};
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::TestRunner;
use serde_json::json;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::common::{
    Env, admin, elite, env, first_page, grant, lasting, moderator, owned, owner, paste, protect,
    unlisted,
};

const ALL: [ScanFamily; 5] = [
    ScanFamily::Secret,
    ScanFamily::Link,
    ScanFamily::Spam,
    ScanFamily::Pii,
    ScanFamily::Title,
];

async fn feed(env: &Env) -> Vec<(String, Option<String>, Option<Uuid>)> {
    sqlx::query_as("SELECT cause, paste_id, user_id FROM channel_feed ORDER BY seq")
        .fetch_all(&env.pool)
        .await
        .unwrap()
}

async fn causes(env: &Env, id: &PasteId) -> Vec<String> {
    sqlx::query_scalar("SELECT cause FROM channel_feed WHERE paste_id = $1 ORDER BY seq")
        .bind(id.as_str())
        .fetch_all(&env.pool)
        .await
        .unwrap()
}

async fn count(env: &Env) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM channel_feed")
        .fetch_one(&env.pool)
        .await
        .unwrap()
}

async fn verdict(
    env: &Env,
    id: &PasteId,
    revision: i32,
    blob: BlobHash,
    title: &str,
) -> NewVerdict {
    let ids = env.store.keys().core_ids().await.unwrap();
    NewVerdict {
        paste_id: id.clone(),
        revision,
        blob_hash: blob,
        title_tag: ids.title(id.as_str(), title),
        ruleset: "2026.11.3".to_owned(),
        outcome: VerdictOutcome::Clean,
        findings: 0,
        families: ALL.to_vec(),
    }
}

fn flag(id: &PasteId, blob: BlobHash, detector: &str) -> NewScanFlag {
    NewScanFlag {
        paste_id: id.clone(),
        blob_hash: blob,
        flag_type: FlagType::PersonalData,
        severity: Severity::High,
        detector: detector.to_owned(),
        summary: "personal data".to_owned(),
        evidence: json!([{"count": 3, "sample": "a***@example.com"}]),
    }
}

fn report(target: ReportTarget, reason: ReportReason) -> NewReport {
    NewReport {
        target,
        reason,
        details: String::new(),
        reporter: Reporter::User(UserId(Uuid::now_v7())),
        review_token: None,
    }
}

fn edit(id: &PasteId, owner: UserId, base: i32) -> PasteEdit {
    PasteEdit {
        paste_id: id.clone(),
        owner,
        base_revision: base,
        title: None,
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
    }
}

async fn facts(env: &Env, id: &PasteId) -> doxland_store::FactsPaste {
    env.store
        .channel_facts(std::slice::from_ref(id))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .paste
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn creates_and_edits_write_feed_rows_only_for_public_pastes(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let public = env
        .store
        .create_paste(&owned(paste("public"), &alice))
        .await
        .unwrap();
    let sealed = env
        .store
        .create_paste(&unlisted(paste("SEALEDENVELOPE")))
        .await
        .unwrap();
    let unlisted = env
        .store
        .create_paste(&unlisted(owned(paste("UNLISTEDENVELOPE"), &alice)))
        .await
        .unwrap();
    assert_eq!(causes(&env, &public.id).await, ["created"]);
    assert!(causes(&env, &unlisted.id).await.is_empty());
    assert!(causes(&env, &sealed.id).await.is_empty());
    let mut retitle = edit(&public.id, alice.id, 1);
    retitle.title = Some("renamed".to_owned());
    env.store.edit_paste(&retitle).await.unwrap();
    let mut open = edit(&unlisted.id, alice.id, 1);
    open.visibility = Some(Visibility::Public);
    open.content = Some("NEXTENVELOPE".to_owned());
    open.e2e = Some(
        serde_json::json!({"v": 2, "id": "B".repeat(43), "mode": "key"})
            .as_object()
            .cloned()
            .unwrap(),
    );
    assert!(matches!(
        env.store.edit_paste(&open).await,
        Err(StoreError::Field {
            field: "visibility",
            code: "e2e_not_public"
        })
    ));
    let mut close = edit(&public.id, alice.id, 2);
    close.visibility = Some(Visibility::Unlisted);
    assert!(matches!(
        env.store.edit_paste(&close).await,
        Err(StoreError::Field {
            field: "visibility",
            code: "narrowing_requires_new_paste"
        })
    ));
    assert_eq!(causes(&env, &public.id).await, ["created", "edited"]);
    assert!(causes(&env, &unlisted.id).await.is_empty());
}

#[sqlx::test(migrations = false)]
async fn moderation_deletion_and_appeals_write_feed_rows(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = env
        .store
        .create_paste(&owned(paste("moderated"), &alice))
        .await
        .unwrap();
    let staff = moderator();
    env.store
        .moderate_paste(&meta.id, PasteModAction::Hide, &staff, "review")
        .await
        .unwrap();
    let appeal = env
        .store
        .create_appeal(
            &meta.id,
            alice.id,
            &alice.name,
            "this was a mistake, please",
        )
        .await
        .unwrap();
    env.store
        .decide_appeal(appeal.id, AppealDecision::Grant, "", &staff)
        .await
        .unwrap();
    env.store
        .moderate_paste(&meta.id, PasteModAction::Remove, &staff, "abuse")
        .await
        .unwrap();
    env.store
        .moderate_paste(&meta.id, PasteModAction::Purge, &admin(), "purge")
        .await
        .unwrap();
    assert_eq!(
        causes(&env, &meta.id).await,
        ["created", "status", "status", "status", "deleted"]
    );
    let guest = env.store.create_paste(&paste("guest")).await.unwrap();
    env.store
        .delete_paste(&guest.id, TombstoneReason::Token)
        .await
        .unwrap();
    assert_eq!(causes(&env, &guest.id).await, ["created", "deleted"]);
    assert!(matches!(
        env.store
            .delete_paste(&guest.id, TombstoneReason::Token)
            .await,
        Err(StoreError::Gone(_))
    ));
    assert_eq!(causes(&env, &guest.id).await, ["created", "deleted"]);
}

#[sqlx::test(migrations = false)]
async fn flags_reports_and_blocklist_openings_write_feed_rows(pool: PgPool) {
    let env = env(pool).await;
    let meta = env.store.create_paste(&paste("flag me")).await.unwrap();
    let blob = meta.blob_hash.unwrap();
    let created = match env
        .store
        .add_scan_flag(&flag(&meta.id, blob, "pii.email"))
        .await
        .unwrap()
    {
        FlagInsert::Created(flag) => flag,
        FlagInsert::Duplicate(_) => panic!("duplicate"),
    };
    assert!(matches!(
        env.store
            .add_scan_flag(&flag(&meta.id, blob, "pii.email"))
            .await
            .unwrap(),
        FlagInsert::Duplicate(_)
    ));
    env.store
        .resolve_scan_flag(created.id, FlagStatus::Dismissed, "", &moderator())
        .await
        .unwrap();
    let filed = env
        .store
        .create_report(&report(
            ReportTarget::Paste(meta.id.clone()),
            ReportReason::Spam,
        ))
        .await
        .unwrap();
    let author = owner("bob_02");
    let comment = env
        .store
        .add_comment(&NewComment {
            paste_id: meta.id.clone(),
            author,
            body: "a comment".to_owned(),
            ip_hash: None,
            envelope: None,
        })
        .await
        .unwrap();
    env.store
        .create_report(&report(
            ReportTarget::Comment(comment.id),
            ReportReason::Harassment,
        ))
        .await
        .unwrap();
    env.store
        .resolve_report(filed.id, ReportStatus::Resolved, "", &moderator())
        .await
        .unwrap();
    assert_eq!(
        causes(&env, &meta.id).await,
        ["created", "flag", "flag", "report", "report", "report"]
    );
    let copy = env.store.create_paste(&paste("flag me")).await.unwrap();
    env.store
        .add_blocked_hash(
            &NewBlockedHash {
                kind: HashKind::Exact,
                hash: BlobHash::of(b"flag me"),
                reason: "known dump".to_owned(),
                source_paste: None,
            },
            &admin(),
        )
        .await
        .unwrap();
    assert_eq!(causes(&env, &copy.id).await, ["created", "flag"]);
    assert_eq!(
        causes(&env, &meta.id).await.last().map(String::as_str),
        Some("flag")
    );
}

#[sqlx::test(migrations = false)]
async fn bans_restrictions_suppressions_and_ranks_write_their_rows(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = env.store.create_paste(&paste("suppress me")).await.unwrap();
    let staff = moderator();
    env.store
        .suppress_channel(&meta.id, &staff, "not for the channel")
        .await
        .unwrap();
    assert!(matches!(
        env.store.suppress_channel(&meta.id, &staff, "again").await,
        Err(StoreError::Conflict("duplicate"))
    ));
    assert!(facts(&env, &meta.id).await.suppressed);
    env.store
        .unsuppress_channel(&meta.id, &staff, "fine after all")
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .unsuppress_channel(&meta.id, &staff, "again")
            .await,
        Err(StoreError::NotFound)
    ));
    let ban = env
        .store
        .add_ban(
            &NewBan {
                subject: BanSubject::User(alice.id),
                reason: "spam".to_owned(),
                expires_at: None,
            },
            &admin(),
        )
        .await
        .unwrap();
    env.store
        .add_ban(
            &NewBan {
                subject: BanSubject::Ip(IpHash([1; 16])),
                reason: "spam".to_owned(),
                expires_at: None,
            },
            &admin(),
        )
        .await
        .unwrap();
    env.store
        .lift_ban(ban.id, &admin(), "appealed")
        .await
        .unwrap();
    let restriction = env
        .store
        .restrict_channel(
            &NewRestriction {
                user_id: alice.id,
                reason: "flooding".to_owned(),
                expires_at: None,
            },
            &staff,
        )
        .await
        .unwrap();
    env.store
        .lift_channel_restriction(restriction.id, &staff, "calm now")
        .await
        .unwrap();
    grant(&env.store, alice.id, Rank::Rich).await;
    let stale = env
        .store
        .apply_rank_push(&RankPush {
            user: alice.id,
            rank: Rank::Elite,
            version: 1,
            changed_at: OffsetDateTime::now_utc(),
        })
        .await
        .unwrap();
    assert!(!stale.applied);
    let rows = feed(&env).await;
    let users: Vec<(&str, Option<Uuid>)> = rows
        .iter()
        .filter(|(_, paste, _)| paste.is_none())
        .map(|(cause, _, user)| (cause.as_str(), *user))
        .collect();
    let id = Some(alice.id.0);
    assert_eq!(
        users,
        [
            ("ban", id),
            ("ban", id),
            ("restriction", id),
            ("restriction", id),
            ("rank", id)
        ]
    );
    assert_eq!(
        causes(&env, &meta.id).await,
        ["created", "suppression", "suppression"]
    );
    let audit: Vec<(String, String)> = sqlx::query_as(
        "SELECT action, target_type FROM mod_audit WHERE action LIKE 'channel.%' ORDER BY seq",
    )
    .fetch_all(&env.pool)
    .await
    .unwrap();
    let audit: Vec<(&str, &str)> = audit
        .iter()
        .map(|(a, t)| (a.as_str(), t.as_str()))
        .collect();
    assert_eq!(
        audit,
        [
            ("channel.suppress", "paste"),
            ("channel.unsuppress", "paste"),
            ("channel.restrict", "channel"),
            ("channel.unrestrict", "channel")
        ]
    );
    assert!(env.store.verify_audit_chain().await.unwrap().ok);
}

#[sqlx::test(migrations = false)]
async fn retention_and_erasure_announce_deleted_public_pastes(pool: PgPool) {
    let env = env(pool).await;
    let now = OffsetDateTime::now_utc();
    let mut short = paste("expires");
    short.expires_at = Some(now + Duration::minutes(10));
    let short = env.store.create_paste(&short).await.unwrap();
    let mut burn = paste("burns");
    burn.burn_after_read = true;
    burn.comments_enabled = false;
    burn.searchable = false;
    let burn = unlisted(burn);
    let burn = env.store.create_paste(&unlisted(burn)).await.unwrap();
    env.store.consume(&burn.id).await.unwrap();
    env.store
        .run_retention(now + Duration::minutes(11), 1)
        .await
        .unwrap();
    assert_eq!(causes(&env, &short.id).await, ["created", "deleted"]);
    assert!(causes(&env, &burn.id).await.is_empty());
    let alice = owner("alice_01");
    let public = env
        .store
        .create_paste(&owned(paste("erased"), &alice))
        .await
        .unwrap();
    let mut private = protect(owned(paste("private"), &alice));
    private.visibility = Visibility::Private;
    let private = env.store.create_paste(&private).await.unwrap();
    env.store.erase_account(alice.id, 10).await.unwrap();
    assert_eq!(causes(&env, &public.id).await, ["created", "deleted"]);
    assert!(causes(&env, &private.id).await.is_empty());
}

#[sqlx::test(migrations = false)]
async fn an_abandoned_transaction_leaves_no_feed_row(pool: PgPool) {
    let env = env(pool).await;
    let before = count(&env).await;
    let tx = env
        .store
        .begin_idempotent("u:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b", &[9; 32])
        .await
        .unwrap();
    let mut tx = tx;
    tx.create_paste(&paste("never committed")).await.unwrap();
    drop(tx);
    assert_eq!(count(&env).await, before);
}

#[derive(Debug, Clone, Copy)]
enum Step {
    Create(bool),
    Retitle,
    Hide,
    Restore,
    Delete,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        any::<bool>().prop_map(Step::Create),
        Just(Step::Retitle),
        Just(Step::Hide),
        Just(Step::Restore),
        Just(Step::Delete),
    ]
}

async fn apply(
    env: &Env,
    owner: &doxland_store::Owner,
    live: &mut Vec<(PasteId, bool)>,
    step: Step,
) -> i64 {
    let staff = moderator();
    let Some((id, public)) = live.last().cloned() else {
        return match step {
            Step::Create(public) => create(env, owner, live, public).await,
            _ => 0,
        };
    };
    let announced = i64::from(public);
    match step {
        Step::Create(public) => create(env, owner, live, public).await,
        Step::Retitle => {
            let meta = env.store.get_paste(&id).await.unwrap();
            let mut change = edit(&id, owner.id, meta.revision);
            change.title = Some(format!("t{}", meta.revision));
            match env.store.edit_paste(&change).await {
                Ok(_) => announced,
                Err(_) => 0,
            }
        }
        Step::Hide => match env
            .store
            .moderate_paste(&id, PasteModAction::Hide, &staff, "hide")
            .await
        {
            Ok(_) => announced,
            Err(_) => 0,
        },
        Step::Restore => match env
            .store
            .moderate_paste(&id, PasteModAction::Restore, &staff, "back")
            .await
        {
            Ok(_) => announced,
            Err(_) => 0,
        },
        Step::Delete => match env.store.delete_paste(&id, TombstoneReason::Owner).await {
            Ok(()) => {
                live.pop();
                announced
            }
            Err(_) => 0,
        },
    }
}

async fn create(
    env: &Env,
    owner: &doxland_store::Owner,
    live: &mut Vec<(PasteId, bool)>,
    public: bool,
) -> i64 {
    let mut new = owned(paste("generated"), owner);
    if !public {
        new = unlisted(new);
    }
    let meta = env.store.create_paste(&new).await.unwrap();
    live.push((meta.id, public));
    i64::from(public)
}

#[sqlx::test(migrations = false)]
async fn only_committed_changes_of_public_pastes_leave_feed_rows(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let mut runner = TestRunner::deterministic();
    let steps = proptest::collection::vec(step(), 1..24);
    for _ in 0..12 {
        let case = steps.new_tree(&mut runner).unwrap().current();
        let before = count(&env).await;
        let mut live = Vec::new();
        let mut expected = 0;
        for step in case {
            expected += apply(&env, &alice, &mut live, step).await;
        }
        assert_eq!(count(&env).await - before, expected);
    }
}

#[sqlx::test(migrations = false)]
async fn facts_withhold_titles_of_pastes_that_are_not_public_or_are_protected(pool: PgPool) {
    let env = env(pool).await;
    let alice = elite("alice_01", &env.store).await;
    let mut public = owned(paste("listed"), &alice);
    public.title = "visible title".to_owned();
    public.creator_ip_hash = Some(IpHash([5; 16]));
    let public = env.store.create_paste(&public).await.unwrap();
    let mut variants = Vec::new();
    variants.push(unlisted(owned(paste("u"), &alice)));
    let mut burn = owned(paste("b"), &alice);
    burn.burn_after_read = true;
    burn.comments_enabled = false;
    variants.push(unlisted(burn));
    let mut views = owned(paste("v"), &alice);
    views.max_views = Some(4);
    views.comments_enabled = false;
    variants.push(unlisted(views));
    let mut private = protect(owned(paste("x"), &alice));
    private.visibility = Visibility::Private;
    variants.push(private);
    let mut ids = vec![public.id.clone()];
    for mut variant in variants {
        variant.title = "secret title".to_owned();
        ids.push(env.store.create_paste(&variant).await.unwrap().id);
    }
    let missing = PasteId::parse("NotThere0001").unwrap();
    ids.push(missing.clone());
    let all = env.store.channel_facts(&ids).await.unwrap();
    assert_eq!(
        all.iter().map(|f| f.paste_id.clone()).collect::<Vec<_>>(),
        ids
    );
    let first = all[0].paste.as_ref().unwrap();
    assert_eq!(first.title, "visible title");
    assert!(first.kind.is_none() && first.line_count == Some(1));
    assert_eq!(first.size_bytes, Some(6));
    assert_eq!(first.creator_ip_hash, Some(IpHash([5; 16])));
    let author = first.author.as_ref().unwrap();
    assert_eq!(
        (author.rank, author.banned, author.restricted),
        (Rank::Elite, false, false)
    );
    for hidden in &all[1..5] {
        let found = hidden.paste.as_ref().unwrap();
        assert_eq!(found.title, "");
        assert!(found.line_count.is_none() && found.size_bytes.is_none());
        assert!(found.kind.is_none() && found.lang.is_none());
    }
    assert!(all[5].paste.is_none());
    for bad in [
        Vec::new(),
        vec![missing.clone(), missing.clone()],
        (0..101)
            .map(|n| PasteId::parse(&format!("Id{n:010}")).unwrap())
            .collect(),
    ] {
        assert!(matches!(
            env.store.channel_facts(&bad).await,
            Err(StoreError::Invalid(_))
        ));
    }
    env.store
        .delete_paste(&public.id, TombstoneReason::Owner)
        .await
        .unwrap();
    let gone = facts(&env, &public.id).await;
    assert_eq!(gone.status, PasteStatus::Deleted);
    assert!(gone.author.is_none() && gone.creator_ip_hash.is_none());
    assert_eq!(
        (gone.title.as_str(), gone.verdict),
        ("", VerdictState::Pending)
    );
}

#[sqlx::test(migrations = false)]
async fn facts_resolve_the_verdict_for_the_current_content_and_title(pool: PgPool) {
    let env = env(pool).await;
    let alice = elite("alice_01", &env.store).await;
    let meta = env
        .store
        .create_paste(&owned(paste("verdict me"), &alice))
        .await
        .unwrap();
    let blob = meta.blob_hash.unwrap();
    assert_eq!(facts(&env, &meta.id).await.verdict, VerdictState::Pending);
    let mut partial = verdict(&env, &meta.id, 1, blob, &meta.title).await;
    partial.outcome = VerdictOutcome::Incomplete;
    partial.families = ALL[..4].to_vec();
    env.store.record_verdict(&partial).await.unwrap();
    assert_eq!(
        facts(&env, &meta.id).await.verdict,
        VerdictState::Incomplete
    );
    let stored = env
        .store
        .record_verdict(&verdict(&env, &meta.id, 1, blob, &meta.title).await)
        .await
        .unwrap();
    assert!(stored.current && stored.announced);
    assert_eq!(facts(&env, &meta.id).await.verdict, VerdictState::Clean);
    let flagged = match env
        .store
        .add_scan_flag(&flag(&meta.id, blob, "pii.phone"))
        .await
        .unwrap()
    {
        FlagInsert::Created(flag) => flag,
        FlagInsert::Duplicate(_) => panic!("duplicate"),
    };
    let found = facts(&env, &meta.id).await;
    assert_eq!(found.verdict, VerdictState::Flagged);
    assert_eq!(found.blocking_flags, [FlagType::PersonalData]);
    let mut outcome = verdict(&env, &meta.id, 1, blob, &meta.title).await;
    outcome.ruleset = "2026.11.4".to_owned();
    outcome.outcome = VerdictOutcome::Flagged;
    outcome.findings = 1;
    env.store.record_verdict(&outcome).await.unwrap();
    env.store
        .resolve_scan_flag(
            flagged.id,
            FlagStatus::Dismissed,
            "false alarm",
            &moderator(),
        )
        .await
        .unwrap();
    let cleared = facts(&env, &meta.id).await;
    assert_eq!(cleared.verdict, VerdictState::Clean);
    assert!(cleared.blocking_flags.is_empty());
    let mut retitle = edit(&meta.id, alice.id, 1);
    retitle.title = Some("new title".to_owned());
    env.store.edit_paste(&retitle).await.unwrap();
    assert_eq!(facts(&env, &meta.id).await.verdict, VerdictState::Pending);
    let stale = env
        .store
        .record_verdict(&verdict(&env, &meta.id, 1, blob, &meta.title).await)
        .await
        .unwrap();
    assert!(!stale.current && !stale.announced);
    assert_eq!(facts(&env, &meta.id).await.verdict, VerdictState::Pending);
    env.store
        .record_verdict(&verdict(&env, &meta.id, 2, blob, "new title").await)
        .await
        .unwrap();
    assert_eq!(facts(&env, &meta.id).await.verdict, VerdictState::Clean);
    for (revision, title) in [(1, "new title"), (2, "verdict me"), (3, "new title")] {
        assert!(matches!(
            env.store
                .record_verdict(&verdict(&env, &meta.id, revision, blob, title).await)
                .await,
            Err(StoreError::Conflict("stale_blob"))
        ));
    }
    assert!(matches!(
        env.store
            .record_verdict(&verdict(&env, &meta.id, 2, BlobHash([1; 32]), "new title").await)
            .await,
        Err(StoreError::Conflict("stale_blob"))
    ));
    assert_eq!(
        causes(&env, &meta.id).await,
        [
            "created", "verdict", "verdict", "flag", "verdict", "flag", "edited", "verdict"
        ]
    );
    let reports = [
        (ReportReason::Spam, 1, 0),
        (ReportReason::Malware, 2, 1),
        (ReportReason::PersonalData, 3, 2),
    ];
    for (reason, open, severe) in reports {
        env.store
            .create_report(&report(ReportTarget::Paste(meta.id.clone()), reason))
            .await
            .unwrap();
        let found = facts(&env, &meta.id).await;
        assert_eq!((found.open_reports, found.severe_reports), (open, severe));
    }
    env.store
        .delete_paste(&meta.id, TombstoneReason::Owner)
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .record_verdict(&verdict(&env, &meta.id, 2, blob, "new title").await)
            .await,
        Err(StoreError::NotFound)
    ));
    let sealed = env
        .store
        .create_paste(&unlisted(owned(paste("SEALED"), &alice)))
        .await
        .unwrap();
    assert!(matches!(
        env.store
            .record_verdict(&verdict(&env, &sealed.id, 1, sealed.blob_hash.unwrap(), "").await)
            .await,
        Err(StoreError::Conflict("not_scannable"))
    ));
}

#[sqlx::test(migrations = false)]
async fn facts_report_bans_restrictions_and_expired_restrictions(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = env
        .store
        .create_paste(&owned(paste("author"), &alice))
        .await
        .unwrap();
    let staff = moderator();
    let restriction = env
        .store
        .restrict_channel(
            &NewRestriction {
                user_id: alice.id,
                reason: "flood".to_owned(),
                expires_at: Some(OffsetDateTime::now_utc() + Duration::minutes(2)),
            },
            &staff,
        )
        .await
        .unwrap();
    assert!(facts(&env, &meta.id).await.author.unwrap().restricted);
    assert!(matches!(
        env.store
            .restrict_channel(
                &NewRestriction {
                    user_id: alice.id,
                    reason: "again".to_owned(),
                    expires_at: None,
                },
                &staff,
            )
            .await,
        Err(StoreError::Conflict("duplicate"))
    ));
    sqlx::query(
        "UPDATE channel_restrictions SET created_at = now() - interval '1 hour', \
         expires_at = now() - interval '1 second' WHERE id = $1",
    )
    .bind(restriction.id)
    .execute(&env.pool)
    .await
    .unwrap();
    assert!(!facts(&env, &meta.id).await.author.unwrap().restricted);
    assert!(
        env.store
            .channel_restriction_of(alice.id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        env.store
            .lift_channel_restriction(restriction.id, &staff, "late")
            .await,
        Err(StoreError::Conflict("invalid_transition"))
    ));
    let renewed = env
        .store
        .restrict_channel(
            &NewRestriction {
                user_id: alice.id,
                reason: "again".to_owned(),
                expires_at: None,
            },
            &staff,
        )
        .await
        .unwrap();
    assert_eq!(
        env.store
            .channel_restriction_of(alice.id)
            .await
            .unwrap()
            .map(|r| r.id),
        Some(renewed.id)
    );
    let open = env
        .store
        .channel_restrictions(&first_page(10))
        .await
        .unwrap();
    assert_eq!(open.items.len(), 1);
    assert!(matches!(
        env.store
            .lift_channel_restriction(Uuid::now_v7(), &staff, "none")
            .await,
        Err(StoreError::NotFound)
    ));
    for bad in [
        Some(OffsetDateTime::now_utc()),
        Some(OffsetDateTime::now_utc() - Duration::days(1)),
    ] {
        assert!(matches!(
            env.store
                .restrict_channel(
                    &NewRestriction {
                        user_id: UserId(Uuid::now_v7()),
                        reason: "r".to_owned(),
                        expires_at: bad,
                    },
                    &staff,
                )
                .await,
            Err(StoreError::Invalid(_))
        ));
    }
    let mut user_actor = staff.clone();
    user_actor.role = doxland_store::Role::User;
    assert!(matches!(
        env.store
            .suppress_channel(&meta.id, &user_actor, "nope")
            .await,
        Err(StoreError::Invalid(_))
    ));
    env.store
        .add_ban(
            &NewBan {
                subject: BanSubject::User(alice.id),
                reason: "spam".to_owned(),
                expires_at: None,
            },
            &admin(),
        )
        .await
        .unwrap();
    assert!(facts(&env, &meta.id).await.author.unwrap().banned);
    assert_eq!(env.store.mod_stats().await.unwrap().channel_restrictions, 1);
}

#[sqlx::test(migrations = false)]
async fn feed_pages_follow_sequence_and_report_retention_gaps(pool: PgPool) {
    let env = env(pool).await;
    for n in 0..5 {
        env.store
            .create_paste(&paste(&format!("feed {n}")))
            .await
            .unwrap();
    }
    let first = env.store.channel_feed(0, 2).await.unwrap();
    assert_eq!(first.items.len(), 2);
    assert!(!first.gap);
    assert_eq!(first.tail, first.items[1].seq);
    let rest = env.store.channel_feed(first.tail, 500).await.unwrap();
    assert_eq!(rest.items.len(), 3);
    assert!(
        rest.items
            .iter()
            .all(|item| item.cause == FeedCause::Created
                && matches!(item.subject, FeedSubject::Paste(_)))
    );
    let empty = env.store.channel_feed(rest.tail, 10).await.unwrap();
    assert!(empty.items.is_empty());
    assert_eq!(empty.tail, rest.tail);
    for (after, limit) in [(-1, 10), (0, 0), (0, 501)] {
        assert!(matches!(
            env.store.channel_feed(after, limit).await,
            Err(StoreError::Invalid(_))
        ));
    }
    sqlx::query("UPDATE channel_feed SET created_at = now() - interval '8 days' WHERE seq <= $1")
        .bind(first.tail)
        .execute(&env.pool)
        .await
        .unwrap();
    let report = env
        .store
        .run_retention(OffsetDateTime::now_utc(), 1)
        .await
        .unwrap();
    assert_eq!(report.channel_feed_deleted, 2);
    let behind = env.store.channel_feed(0, 500).await.unwrap();
    assert!(behind.gap);
    assert_eq!(behind.items.len(), 3);
    let caught_up = env.store.channel_feed(first.tail, 500).await.unwrap();
    assert!(!caught_up.gap);
    sqlx::query("UPDATE channel_feed SET created_at = now() - interval '8 days'")
        .execute(&env.pool)
        .await
        .unwrap();
    env.store
        .run_retention(OffsetDateTime::now_utc(), 1)
        .await
        .unwrap();
    let drained = env.store.channel_feed(1, 500).await.unwrap();
    assert!(drained.gap && drained.items.is_empty());
    assert_eq!(drained.tail, rest.tail);
}

#[sqlx::test(migrations = false)]
async fn retention_keeps_the_current_verdict_and_drops_old_ones(pool: PgPool) {
    let env = env(pool).await;
    let alice = elite("alice_01", &env.store).await;
    let meta = env
        .store
        .create_paste(&owned(paste("verdicts"), &alice))
        .await
        .unwrap();
    let blob = meta.blob_hash.unwrap();
    env.store
        .record_verdict(&verdict(&env, &meta.id, 1, blob, &meta.title).await)
        .await
        .unwrap();
    let mut retitle = edit(&meta.id, alice.id, 1);
    retitle.title = Some("other".to_owned());
    env.store.edit_paste(&retitle).await.unwrap();
    env.store
        .record_verdict(&verdict(&env, &meta.id, 2, blob, "other").await)
        .await
        .unwrap();
    sqlx::query("UPDATE scan_verdicts SET scanned_at = now() - interval '31 days'")
        .execute(&env.pool)
        .await
        .unwrap();
    let report = env
        .store
        .run_retention(OffsetDateTime::now_utc(), 1)
        .await
        .unwrap();
    assert_eq!(report.verdicts_deleted, 1);
    let left: Vec<i32> = sqlx::query_scalar("SELECT revision FROM scan_verdicts")
        .fetch_all(&env.pool)
        .await
        .unwrap();
    assert_eq!(left, [2]);
    assert_eq!(facts(&env, &meta.id).await.verdict, VerdictState::Clean);
}

#[sqlx::test(migrations = false)]
async fn recent_lists_listable_public_pastes_inside_the_window(pool: PgPool) {
    let env = env(pool).await;
    let now = OffsetDateTime::now_utc();
    let mut made = Vec::new();
    for n in 0..3 {
        made.push(
            env.store
                .create_paste(&paste(&format!("recent {n}")))
                .await
                .unwrap(),
        );
    }
    let unlisted = unlisted(paste("hidden recent"));
    env.store.create_paste(&unlisted).await.unwrap();
    let old = env
        .store
        .create_paste(&lasting(&env.store, paste("old")).await)
        .await
        .unwrap();
    sqlx::query("UPDATE pastes SET created_at = now() - interval '3 days' WHERE id = $1")
        .bind(old.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    let since = now - Duration::hours(1);
    let page = env
        .store
        .channel_recent(since, &first_page(2))
        .await
        .unwrap();
    assert_eq!(page.items.len(), 2);
    let next = env
        .store
        .channel_recent(
            since,
            &PageRequest {
                after: page.next.clone(),
                limit: 2,
            },
        )
        .await
        .unwrap();
    let mut seen: Vec<PasteId> = page
        .items
        .iter()
        .chain(&next.items)
        .map(|item| item.paste_id.clone())
        .collect();
    seen.sort();
    let mut wanted: Vec<PasteId> = made.into_iter().map(|meta| meta.id).collect();
    wanted.sort();
    assert_eq!(seen, wanted);
    for bad in [now - Duration::hours(49), now + Duration::minutes(1)] {
        assert!(matches!(
            env.store.channel_recent(bad, &first_page(10)).await,
            Err(StoreError::Invalid(_))
        ));
    }
}

#[sqlx::test(migrations = false)]
async fn rank_pushes_keep_the_highest_version_under_concurrency(pool: PgPool) {
    let env = env(pool).await;
    let user = UserId(Uuid::now_v7());
    let mut tasks = Vec::new();
    for version in [5i64, 2, 9, 1, 7, 9, 3, 8, 6, 4] {
        let store = env.store.clone();
        tasks.push(tokio::spawn(async move {
            store
                .apply_rank_push(&RankPush {
                    user,
                    rank: if version % 2 == 0 {
                        Rank::Rich
                    } else {
                        Rank::Elite
                    },
                    version,
                    changed_at: OffsetDateTime::now_utc(),
                })
                .await
                .unwrap()
        }));
    }
    let mut applied = 0;
    for task in tasks {
        let result = task.await.unwrap();
        applied += i64::from(result.applied);
        assert!(result.version >= 1);
    }
    let stored: (String, i64) =
        sqlx::query_as("SELECT rank, version FROM user_ranks WHERE user_id = $1")
            .bind(user.0)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(stored, ("elite".to_owned(), 9));
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM channel_feed WHERE user_id = $1 AND cause = 'rank'",
    )
    .bind(user.0)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(rows, applied);
    let none = env
        .store
        .apply_rank_push(&RankPush {
            user,
            rank: Rank::None,
            version: 10,
            changed_at: OffsetDateTime::now_utc(),
        })
        .await
        .unwrap();
    assert!(none.applied);
    assert_eq!(
        env.store.user_ranks(&[user]).await.unwrap()[&user],
        Rank::None
    );
    let stale_rich = env
        .store
        .apply_rank_push(&RankPush {
            user,
            rank: Rank::Rich,
            version: 9,
            changed_at: OffsetDateTime::now_utc(),
        })
        .await
        .unwrap();
    assert_eq!((stale_rich.applied, stale_rich.version), (false, 10));
    for version in [0, -1, (1 << 62) + 1] {
        assert!(matches!(
            env.store
                .apply_rank_push(&RankPush {
                    user,
                    rank: Rank::Rich,
                    version,
                    changed_at: OffsetDateTime::now_utc(),
                })
                .await,
            Err(StoreError::Invalid(_))
        ));
    }
    let unknown = UserId(Uuid::now_v7());
    let found = env.store.user_ranks(&[user, unknown]).await.unwrap();
    assert_eq!(found[&unknown], Rank::None);
    let many: Vec<UserId> = (0..501).map(|n| UserId(Uuid::from_u128(n))).collect();
    assert!(matches!(
        env.store.user_ranks(&many).await,
        Err(StoreError::Invalid(_))
    ));
}

#[sqlx::test(migrations = false)]
async fn a_late_kind_reaches_the_feed_only_for_recent_public_pastes(pool: PgPool) {
    let env = env(pool).await;
    let row = crate::common::intel(doxland_store::Kind::Text, doxland_store::Lang::En, 1);
    let recent = env.store.create_paste(&paste("late kind")).await.unwrap();
    let old = env
        .store
        .create_paste(&lasting(&env.store, paste("late kind old")).await)
        .await
        .unwrap();
    sqlx::query("UPDATE pastes SET created_at = now() - interval '8 days' WHERE id = $1")
        .bind(old.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    for meta in [&recent, &old] {
        let applied = env
            .store
            .apply_intel(
                &meta.id,
                &meta.blob_hash.unwrap(),
                &row,
                doxland_store::SearchConfig::Simple,
                "late kind",
            )
            .await
            .unwrap();
        assert_eq!(applied, doxland_store::IntelApply::Applied);
    }
    let again = env
        .store
        .apply_intel(
            &recent.id,
            &recent.blob_hash.unwrap(),
            &row,
            doxland_store::SearchConfig::Simple,
            "late kind",
        )
        .await
        .unwrap();
    assert_eq!(again, doxland_store::IntelApply::Applied);
    assert_eq!(causes(&env, &recent.id).await, ["created", "edited"]);
    assert_eq!(causes(&env, &old.id).await, ["created"]);
    assert_eq!(
        facts(&env, &recent.id).await.kind,
        Some(doxland_store::Kind::Text)
    );
}

#[sqlx::test(migrations = false)]
async fn feed_rows_become_visible_in_sequence_order(pool: PgPool) {
    let env = env(pool).await;
    let mut first = env
        .store
        .begin_idempotent("u:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b", &[3; 32])
        .await
        .unwrap();
    let early = first.create_paste(&paste("first in")).await.unwrap();
    let store = env.store.clone();
    let second = tokio::spawn(async move { store.create_paste(&paste("second in")).await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!second.is_finished());
    assert!(
        env.store
            .channel_feed(0, 10)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    first
        .commit(&doxland_store::NewIdempotency {
            fingerprint: [1; 32],
            paste_id: early.id.clone(),
            response: json!({"paste": {"id": early.id.as_str()}}),
            token_box: Some([2; 32]),
        })
        .await
        .unwrap();
    let late = second.await.unwrap().unwrap();
    let page = env.store.channel_feed(0, 10).await.unwrap();
    let order: Vec<PasteId> = page
        .items
        .iter()
        .map(|item| match &item.subject {
            FeedSubject::Paste(id) => id.clone(),
            FeedSubject::User(_) => panic!("user row"),
        })
        .collect();
    assert_eq!(order, [early.id, late.id]);
}

#[sqlx::test(migrations = false)]
async fn facts_count_public_and_held_photos_and_the_feed_takes_photo_causes(pool: PgPool) {
    let env = env(pool).await;
    let alice = owner("alice_01");
    let meta = env
        .store
        .create_paste(&owned(paste("pictured"), &alice))
        .await
        .unwrap();
    let insert = "INSERT INTO core.photos (paste_id, att_id, position, world, state, hold_reason, \
                  block_reason, exact_tag, content_type, width, height, serve_tag) \
                  VALUES ($1, $2, $3, 'public', $4, $5, $6, $7, 1, 10, 10, $8)";
    for (position, state, hold, block) in [
        (0i16, "public", None, None),
        (1, "public", None, None),
        (2, "pending", None, None),
        (3, "review", Some("document"), None),
        (4, "blocked", None, Some("staff")),
    ] {
        let byte = u8::try_from(position).unwrap();
        sqlx::query(insert)
            .bind(meta.id.as_str())
            .bind(vec![byte; 16])
            .bind(position)
            .bind(state)
            .bind(hold)
            .bind(block)
            .bind(vec![byte; 32])
            .bind(vec![byte ^ 0x80; 16])
            .execute(&env.pool)
            .await
            .unwrap();
    }
    let found = env
        .store
        .channel_facts(std::slice::from_ref(&meta.id))
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!((found.photos.public, found.photos.held), (2, 2));
    let missing = PasteId::parse("Zz9yX8wV7uT6").unwrap();
    let absent = env
        .store
        .channel_facts(std::slice::from_ref(&missing))
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(absent.photos, doxland_store::PhotoFacts::default());
    sqlx::query("INSERT INTO core.channel_feed (paste_id, cause) VALUES ($1, 'photo')")
        .bind(meta.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    let feed = env.store.channel_feed(0, 100).await.unwrap();
    assert!(feed.items.iter().any(|item| item.cause == FeedCause::Photo
        && item.subject == FeedSubject::Paste(meta.id.clone())));
}

use doxland_store::Rank;
use http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::common::{Actor, Harness};

async fn listed(h: &Harness, name: &str) -> Actor {
    let id = Uuid::now_v7();
    let pushed = h
        .post(
            "/internal/v1/users/directory",
            &Actor::service("web-1", "service:directory"),
            &json!({
                "user_id": id.hyphenated().to_string(),
                "username": name,
                "state": "active",
                "joined_at": "2026-09-01T00:00:00Z",
                "version": 1,
            }),
        )
        .await;
    assert_eq!(pushed.status, StatusCode::OK, "{}", pushed.text());
    Actor::ranked_with(id, name, "user", Rank::None)
}

fn crew(tag: &str, name: &str) -> Value {
    json!({
        "crew_id": Uuid::now_v7().hyphenated().to_string(),
        "tag": tag,
        "name": name,
        "description": "We write short stories.",
        "join_policy": "invite",
    })
}

#[sqlx::test(migrations = false)]
async fn crew_routes_create_show_invite_and_refuse_imitation(pool: PgPool) {
    let h = Harness::new(pool).await;
    let ana = listed(&h, "ana_routes").await;
    let bo = listed(&h, "bo_routes").await;
    let made = h
        .post("/internal/v1/crews", &ana, &crew("ink", "Ink Circle"))
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text());
    assert_eq!(made.json()["crew"]["tag"], "ink");
    assert_eq!(made.json()["viewer"]["role"], "owner");
    for (tag, name, code) in [
        ("m0d", "Quiet Room", "crew_reserved"),
        ("ink2", "The D0xland Team", "crew_reserved"),
        ("ink3", "two  spaces", "validation_failed"),
    ] {
        let refused = h.post("/internal/v1/crews", &bo, &crew(tag, name)).await;
        assert_ne!(refused.status, StatusCode::CREATED, "{tag}");
        assert!(
            refused.text().contains(code) || refused.code() == code,
            "{tag}: {}",
            refused.text()
        );
    }
    let taken = h
        .post("/internal/v1/crews", &bo, &crew("ink", "Another Ink"))
        .await;
    assert_eq!(taken.status, StatusCode::CONFLICT, "{}", taken.text());
    assert_eq!(taken.code(), "crew_tag_taken");
    let shown = h.get("/internal/v1/crews/ink", &Actor::anon()).await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
    assert_eq!(shown.json()["crew"]["name"], Value::Null);
    assert_eq!(shown.json()["crew"]["text_state"], "checking");
    assert_eq!(shown.json()["viewer"], Value::Null);
    let owner_view = h.get("/internal/v1/crews/INK", &ana).await;
    assert_eq!(owner_view.json()["crew"]["name"], "Ink Circle");
    let missing = h.get("/internal/v1/crews/zz9", &ana).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let asked = h
        .post("/internal/v1/crews/ink/requests", &bo, &json!({}))
        .await;
    assert_eq!(asked.code(), "crew_request_held", "{}", asked.text());
    let invited = h
        .post(
            "/internal/v1/crews/ink/invites",
            &ana,
            &json!({"username": "bo_routes"}),
        )
        .await;
    assert_eq!(invited.status, StatusCode::OK, "{}", invited.text());
    let mine = h.get("/internal/v1/account/crew", &bo).await;
    assert_eq!(mine.json()["invites"].as_array().map(Vec::len), Some(1));
    assert_eq!(mine.json()["invites"][0]["by"]["username"], "ana_routes");
    let joined = h
        .post("/internal/v1/crews/ink/invites/accept", &bo, &json!({}))
        .await;
    assert_eq!(joined.status, StatusCode::OK, "{}", joined.text());
    let members = h.get("/internal/v1/crews/ink/members", &ana).await;
    let listed = members.json();
    let names: Vec<&str> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["user"]["username"].as_str())
        .collect();
    assert_eq!(names.len(), 2, "{}", members.text());
    assert_eq!(members.json()["items"][1]["user"]["crew"]["tag"], "ink");
    let anon_write = h
        .post(
            "/internal/v1/crews",
            &Actor::anon(),
            &crew("zz1", "Anon Crew"),
        )
        .await;
    assert_eq!(anon_write.status, StatusCode::FORBIDDEN);
    let unknown = h
        .post(
            "/internal/v1/crews/ink/members/bo_routes/promote",
            &ana,
            &json!({}),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn style_routes_offer_only_what_the_rank_allows(pool: PgPool) {
    let h = Harness::new(pool).await;
    let ana = listed(&h, "ana_styles").await;
    let plain = h.get("/internal/v1/account/style", &ana).await;
    assert_eq!(plain.status, StatusCode::OK, "{}", plain.text());
    assert_eq!(plain.json()["locked"], true, "{}", plain.text());
    assert_eq!(plain.json()["colours"], json!([]));
    let refused = h
        .put(
            "/internal/v1/account/style",
            &ana,
            &json!({"colour": "sky", "effect": "glow"}),
        )
        .await;
    assert_eq!(refused.code(), "style_not_allowed", "{}", refused.text());
    let id = Uuid::parse_str(&ana.id()).unwrap();
    h.set_rank(doxland_store::UserId(id), Rank::Elite).await;
    let saved = h
        .put(
            "/internal/v1/account/style",
            &ana,
            &json!({"colour": "aurora", "effect": "glitch"}),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    assert_eq!(
        saved.json(),
        json!({"colour": "aurora", "effect": "glitch"})
    );
    let read = h.get("/internal/v1/account/style", &ana).await;
    assert_eq!(read.json()["colour"], "aurora");
    assert_eq!(read.json()["locked"], false);
    let bad = h
        .put(
            "/internal/v1/account/style",
            &ana,
            &json!({"colour": "red", "effect": "glitch"}),
        )
        .await;
    assert_eq!(
        bad.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        bad.text()
    );
    let anon = h.get("/internal/v1/account/style", &Actor::anon()).await;
    assert_eq!(anon.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = false)]
async fn user_and_crew_reports_reach_the_staff_lists_by_target(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = listed(&h, "ink_owner").await;
    let target = listed(&h, "ink_target").await;
    let reporter = listed(&h, "ink_reporter").await;
    let body = crew("ink", "Ink Club");
    let crew_id = body["crew_id"].as_str().unwrap().to_owned();
    let made = h.post("/internal/v1/crews", &owner, &body).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text());
    let base = json!({"paste_id": null, "comment_id": null, "collection_id": null, "details": "qa", "pow": null, "review_token": null});
    let with = |extra: Value| {
        let mut out = base.clone();
        for (key, value) in extra.as_object().unwrap() {
            out[key] = value.clone();
        }
        out
    };
    let user_report = h
        .post(
            "/internal/v1/reports",
            &reporter,
            &with(json!({"target": "user", "user_id": target.id(), "reason": "impersonation"})),
        )
        .await;
    assert_eq!(
        user_report.status,
        StatusCode::CREATED,
        "{}",
        user_report.text()
    );
    let again = h
        .post(
            "/internal/v1/reports",
            &reporter,
            &with(json!({"target": "user", "user_id": target.id(), "reason": "spam"})),
        )
        .await;
    assert_eq!(again.code(), "duplicate_report");
    let wrong_reason = h
        .post(
            "/internal/v1/reports",
            &reporter,
            &with(json!({"target": "user", "user_id": target.id(), "reason": "malware"})),
        )
        .await;
    assert!(
        wrong_reason.status.is_client_error(),
        "{}",
        wrong_reason.text()
    );
    let own = h
        .post(
            "/internal/v1/reports",
            &target,
            &with(json!({"target": "user", "user_id": target.id(), "reason": "spam"})),
        )
        .await;
    assert_eq!(own.status, StatusCode::FORBIDDEN);
    let crew_report = h
        .post(
            "/internal/v1/reports",
            &reporter,
            &with(json!({"target": "crew", "crew_id": crew_id, "reason": "inappropriate"})),
        )
        .await;
    assert_eq!(
        crew_report.status,
        StatusCode::CREATED,
        "{}",
        crew_report.text()
    );
    let mixed = h
        .post("/internal/v1/reports", &reporter, &with(json!({"target": "crew", "crew_id": crew_id, "user_id": target.id(), "reason": "spam"})))
        .await;
    assert_eq!(
        mixed.json()["error"]["fields"]["target"],
        json!(["invalid"])
    );
    let paste_reason = h
        .post(
            "/internal/v1/reports",
            &reporter,
            &with(json!({"target": "user", "user_id": "not-a-uuid", "reason": "spam"})),
        )
        .await;
    assert!(paste_reason.status.is_client_error());
    let moderator = Actor::user("mod_reports", "moderator");
    let all = h
        .get("/internal/v1/mod/reports?status=open", &moderator)
        .await;
    assert_eq!(all.status, StatusCode::OK, "{}", all.text());
    assert_eq!(all.json()["items"].as_array().unwrap().len(), 2);
    for (kind, expected, member) in [
        ("user", 1, "target_user_id"),
        ("crew", 1, "crew_id"),
        ("paste", 0, "paste_id"),
        ("message", 0, "conv_id"),
    ] {
        let listed = h
            .get(
                &format!("/internal/v1/mod/reports?status=open&target={kind}"),
                &moderator,
            )
            .await;
        assert_eq!(listed.status, StatusCode::OK, "{kind} {}", listed.text());
        let items = listed.json()["items"].as_array().unwrap().clone();
        assert_eq!(items.len(), expected, "{kind}");
        for item in items {
            assert_eq!(item["target"], kind);
            assert!(item[member].is_string(), "{item}");
        }
    }
    let unknown = h
        .get("/internal/v1/mod/reports?target=wanted", &moderator)
        .await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST);
    let shown = h.get("/internal/v1/mod/crews/ink", &moderator).await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
    let shown = shown.json();
    let mut keys: Vec<&str> = shown
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["admins", "crew", "owner", "reports"]);
    assert_eq!(shown["owner"]["username"], "ink_owner");
    assert_eq!(shown["owner"]["crew"]["tag"], "ink");
    assert_eq!(shown["admins"], json!([]));
    assert_eq!(shown["reports"], 1);
    for path in [
        "/internal/v1/mod/crews?limit=50",
        "/internal/v1/mod/crews?status=reported&limit=50",
        "/internal/v1/mod/crews/search/in",
    ] {
        let page = h.get(path, &moderator).await;
        assert_eq!(page.status, StatusCode::OK, "{path}: {}", page.text());
        let page = page.json();
        let mut keys: Vec<&str> = page
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["items", "next"], "{path}");
        let item = &page["items"][0];
        let mut fields: Vec<&str> = item
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        fields.sort_unstable();
        assert_eq!(
            fields,
            [
                "created_at",
                "crew_id",
                "description",
                "join_policy",
                "members",
                "name",
                "reports_open",
                "state",
                "tag",
                "text_state"
            ],
            "{path}"
        );
        assert_eq!(item["name"], "Ink Club", "{path}");
        assert_eq!(item["reports_open"], 1, "{path}");
    }
    let staff = h
        .post(
            "/internal/v1/users/directory",
            &Actor::service("web-1", "service:directory"),
            &json!({"user_id": reporter.id(), "username": "ink_reporter", "role": "moderator", "state": "active", "joined_at": "2026-09-01T00:00:00Z", "version": 2}),
        )
        .await;
    assert_eq!(staff.status, StatusCode::OK, "{}", staff.text());
    let role: String =
        sqlx::query_scalar("SELECT role FROM user_directory WHERE username = 'ink_reporter'")
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert_eq!(role, "moderator");
    let kept = h
        .post(
            "/internal/v1/users/directory",
            &Actor::service("web-1", "service:directory"),
            &json!({"user_id": reporter.id(), "username": "ink_reporter", "state": "active", "joined_at": "2026-09-01T00:00:00Z", "version": 3}),
        )
        .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.text());
    let still: String =
        sqlx::query_scalar("SELECT role FROM user_directory WHERE username = 'ink_reporter'")
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert_eq!(still, "moderator");
}

async fn identity(
    h: &Harness,
    actor: &Actor,
    seed: u8,
) -> doxland_messages::identity::IdentitySecrets {
    let user = *Uuid::parse_str(&actor.id())
        .unwrap_or_else(|_| unreachable!())
        .as_bytes();
    let secrets = doxland_messages::identity::IdentitySecrets::new([seed; 32], [seed ^ 0x5a; 32])
        .unwrap_or_else(|_| unreachable!());
    let dxid = secrets.identity(user, 1).unwrap_or_else(|_| unreachable!());
    let aki1 = doxland_messages::identity::seal_identity_secrets(
        &[seed ^ 0x33; 32],
        user,
        1,
        &secrets,
        [seed; 12],
    )
    .unwrap_or_else(|_| unreachable!());
    let made = h
        .post(
            "/internal/v1/dm/identity",
            actor,
            &json!({"dxid": doxland_core::crypto::b64url(&dxid), "aki1": doxland_core::crypto::b64url(&aki1)}),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text());
    secrets
}

fn create_entry(
    crew: [u8; 16],
    actor: &Actor,
    secrets: &doxland_messages::identity::IdentitySecrets,
) -> String {
    let user = *Uuid::parse_str(&actor.id())
        .unwrap_or_else(|_| unreachable!())
        .as_bytes();
    let entry = doxland_messages::crew::LogEntry {
        crew,
        seq: 0,
        prev: [0; 32],
        minute: 29_900_000,
        actor: user,
        action: doxland_messages::crew::Action::Create,
        subject: user,
        keys: Some(doxland_messages::crew::PinnedKeys {
            aik: secrets.aik(),
            aek: secrets.aek(),
            aik_version: 1,
        }),
        role: doxland_messages::crew::Role::Owner,
    }
    .sign(secrets)
    .unwrap_or_else(|_| unreachable!());
    doxland_core::crypto::b64url(&entry)
}

#[sqlx::test(migrations = false)]
async fn only_the_server_owner_starts_an_empty_crew_log(pool: PgPool) {
    let h = Harness::new(pool).await;
    let owner = listed(&h, "own_log").await;
    let member = listed(&h, "mem_log").await;
    let body = crew("lg", "Log Circle");
    let crew_id = *Uuid::parse_str(body["crew_id"].as_str().unwrap_or_default())
        .unwrap_or_else(|_| unreachable!())
        .as_bytes();
    let made = h.post("/internal/v1/crews", &owner, &body).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text());
    let invited = h
        .post(
            "/internal/v1/crews/lg/invites",
            &owner,
            &json!({"username": "mem_log"}),
        )
        .await;
    assert_eq!(invited.status, StatusCode::OK, "{}", invited.text());
    let joined = h
        .post("/internal/v1/crews/lg/invites/accept", &member, &json!({}))
        .await;
    assert_eq!(joined.status, StatusCode::OK, "{}", joined.text());
    let owner_keys = identity(&h, &owner, 11).await;
    let member_keys = identity(&h, &member, 22).await;
    let taken = h
        .post(
            "/internal/v1/crews/lg/log",
            &member,
            &json!({"entry": create_entry(crew_id, &member, &member_keys)}),
        )
        .await;
    assert_eq!(
        taken.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        taken.text()
    );
    assert_eq!(taken.json()["error"]["fields"]["body"][0], "crew_log");
    let wrong_keys = h
        .post(
            "/internal/v1/crews/lg/log",
            &owner,
            &json!({"entry": create_entry(crew_id, &owner, &member_keys)}),
        )
        .await;
    assert_eq!(
        wrong_keys.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        wrong_keys.text()
    );
    assert_eq!(wrong_keys.json()["error"]["fields"]["body"][0], "crew_log");
    let started = h
        .post(
            "/internal/v1/crews/lg/log",
            &owner,
            &json!({"entry": create_entry(crew_id, &owner, &owner_keys)}),
        )
        .await;
    assert_eq!(started.status, StatusCode::CREATED, "{}", started.text());
    let listed_identities = h.get("/internal/v1/crews/lg/identities", &owner).await;
    let states: Vec<String> = listed_identities.json()["identities"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|item| item["state"].as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(states, vec!["member".to_owned(), "member".to_owned()]);
}

fn first_epoch(
    crew: [u8; 16],
    owner: &Actor,
    secrets: &doxland_messages::identity::IdentitySecrets,
) -> (String, String) {
    let user = *Uuid::parse_str(&owner.id())
        .unwrap_or_else(|_| unreachable!())
        .as_bytes();
    let cck = [0x6b; 32];
    let record = doxland_messages::crew::EpochRecord {
        crew,
        epoch: 1,
        kid: doxland_messages::crew::key_id(&cck, &crew, 1).unwrap_or_else(|_| unreachable!()),
        log_seq: 0,
        linked: false,
        rotator: user,
    }
    .sign(secrets)
    .unwrap_or_else(|_| unreachable!());
    let own = doxland_messages::crew::seal_crew_key(&[0x2c; 32], &user, &crew, 1, &cck, [0x19; 12])
        .unwrap_or_else(|_| unreachable!());
    (
        doxland_core::crypto::b64url(&record),
        doxland_core::crypto::b64url(&own),
    )
}

async fn armed_crew(
    h: &Harness,
    tag: &str,
    owner_name: &str,
    seed: u8,
) -> (Actor, [u8; 16], (String, String)) {
    let owner = listed(h, owner_name).await;
    let body = crew(tag, "Epoch Circle");
    let crew_id = *Uuid::parse_str(body["crew_id"].as_str().unwrap_or_default())
        .unwrap_or_else(|_| unreachable!())
        .as_bytes();
    let made = h.post("/internal/v1/crews", &owner, &body).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text());
    let keys = identity(h, &owner, seed).await;
    let started = h
        .post(
            &format!("/internal/v1/crews/{tag}/log"),
            &owner,
            &json!({"entry": create_entry(crew_id, &owner, &keys)}),
        )
        .await;
    assert_eq!(started.status, StatusCode::CREATED, "{}", started.text());
    let epoch = first_epoch(crew_id, &owner, &keys);
    (owner, crew_id, epoch)
}

async fn membership_v(h: &Harness, tag: &str, owner: &Actor) -> i64 {
    let found = h
        .get(&format!("/internal/v1/crews/{tag}/epochs"), owner)
        .await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.text());
    found.json()["membership_v"].as_i64().unwrap_or_default()
}

async fn invite_and_join(h: &Harness, tag: &str, owner: &Actor, member: &Actor, name: &str) -> u16 {
    let invited = h
        .post(
            &format!("/internal/v1/crews/{tag}/invites"),
            owner,
            &json!({"username": name}),
        )
        .await;
    assert_eq!(invited.status, StatusCode::OK, "{}", invited.text());
    h.post(
        &format!("/internal/v1/crews/{tag}/invites/accept"),
        member,
        &json!({}),
    )
    .await
    .status
    .as_u16()
}

fn rotation(epoch: &(String, String), membership_v: i64) -> Value {
    json!({"record": epoch.0, "own": epoch.1, "membership_v": membership_v, "grants": []})
}

#[sqlx::test(migrations = false)]
async fn a_first_epoch_built_before_a_join_is_still_accepted(pool: PgPool) {
    let h = Harness::new(pool).await;
    let (owner, _, epoch) = armed_crew(&h, "ep", "own_epoch", 31).await;
    let member = listed(&h, "mem_epoch").await;
    let seen = membership_v(&h, "ep", &owner).await;
    assert_eq!(
        invite_and_join(&h, "ep", &owner, &member, "mem_epoch").await,
        200
    );
    assert!(membership_v(&h, "ep", &owner).await > seen);
    let ahead = h
        .post(
            "/internal/v1/crews/ep/epochs",
            &owner,
            &rotation(&epoch, seen + 50),
        )
        .await;
    assert_eq!(ahead.status, StatusCode::CONFLICT, "{}", ahead.text());
    assert_eq!(ahead.code(), "crew_epoch_conflict");
    let rotated = h
        .post(
            "/internal/v1/crews/ep/epochs",
            &owner,
            &rotation(&epoch, seen),
        )
        .await;
    assert_eq!(rotated.status, StatusCode::CREATED, "{}", rotated.text());
    assert_eq!(rotated.json(), json!({"epoch": 1}));
    let after = h.get("/internal/v1/crews/ep/epochs", &owner).await;
    assert_eq!(after.json()["key_epoch"], 1, "{}", after.text());
    let again = h
        .post(
            "/internal/v1/crews/ep/epochs",
            &owner,
            &rotation(&epoch, seen),
        )
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.text());

    let (second_owner, _, second) = armed_crew(&h, "eq", "own_epoch2", 41).await;
    let second_member = listed(&h, "mem_epoch2").await;
    let current = membership_v(&h, "eq", &second_owner).await;
    let first = h
        .post(
            "/internal/v1/crews/eq/epochs",
            &second_owner,
            &rotation(&second, current),
        )
        .await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.text());
    assert_eq!(
        invite_and_join(&h, "eq", &second_owner, &second_member, "mem_epoch2").await,
        200
    );
}

#[sqlx::test(migrations = false)]
async fn a_first_epoch_and_a_join_at_the_same_moment_both_succeed(pool: PgPool) {
    let h = std::sync::Arc::new(Harness::new(pool).await);
    let (owner, _, epoch) = armed_crew(&h, "er", "own_race", 51).await;
    let member = listed(&h, "mem_race").await;
    let invited = h
        .post(
            "/internal/v1/crews/er/invites",
            &owner,
            &json!({"username": "mem_race"}),
        )
        .await;
    assert_eq!(invited.status, StatusCode::OK, "{}", invited.text());
    let seen = membership_v(&h, "er", &owner).await;
    let joining = {
        let h = std::sync::Arc::clone(&h);
        let member = member.clone();
        tokio::spawn(async move {
            h.post("/internal/v1/crews/er/invites/accept", &member, &json!({}))
                .await
                .status
        })
    };
    let rotating = {
        let h = std::sync::Arc::clone(&h);
        let owner = owner.clone();
        let body = rotation(&epoch, seen);
        tokio::spawn(async move { h.post("/internal/v1/crews/er/epochs", &owner, &body).await })
    };
    assert_eq!(joining.await.unwrap(), StatusCode::OK);
    let rotated = rotating.await.unwrap();
    if rotated.status == StatusCode::CONFLICT {
        let fresh = membership_v(&h, "er", &owner).await;
        let retried = h
            .post(
                "/internal/v1/crews/er/epochs",
                &owner,
                &rotation(&epoch, fresh),
            )
            .await;
        assert_eq!(retried.status, StatusCode::CREATED, "{}", retried.text());
    } else {
        assert_eq!(rotated.status, StatusCode::CREATED, "{}", rotated.text());
    }
    let after = h.get("/internal/v1/crews/er/epochs", &owner).await;
    assert_eq!(after.json()["key_epoch"], 1, "{}", after.text());
    let members = h.get("/internal/v1/crews/er/members", &owner).await;
    assert!(members.text().contains("mem_race"), "{}", members.text());
}

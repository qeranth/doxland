use std::collections::BTreeMap;

use doxland_core::api::catalogue::OPS;
use doxland_core::api::op::{ANON, SESSION, Verb};
use http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::api_v1::{api_key, directory, public, session, session_router};
use crate::common::{Actor, Harness, Reply};

fn method_of(verb: Verb) -> Method {
    verb.method()
}

struct World {
    paste: String,
    other_paste: String,
    comment: String,
    collection: String,
    week: String,
    owner: Actor,
    reader: Actor,
    moderator: Actor,
    admin: Actor,
    third: Actor,
    key: String,
}

fn sample(name: &str, world: &World) -> String {
    match name {
        "id" => world.paste.clone(),
        "n" | "a" | "job" => "1".to_owned(),
        "b" => "2".to_owned(),
        "cid" => world.comment.clone(),
        "collection" => world.collection.clone(),
        "username" => world.reader.name.clone(),
        "week" => world.week.clone(),
        "date" => "2026-11-10".to_owned(),
        "reaction" => "heart".to_owned(),
        "position" => "0".to_owned(),
        "variant" => "display".to_owned(),
        "tag" | "prefix" => "qa".to_owned(),
        "envelope_id" => "A".repeat(43),
        "action" => "mute".to_owned(),
        "badge" => "early".to_owned(),
        _ => "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b".to_owned(),
    }
}

fn concrete(path: &str, world: &World, overrides: &BTreeMap<&str, String>) -> String {
    path.split('/')
        .map(
            |segment| match segment.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                Some(name) => overrides
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| sample(name, world)),
                None => segment.to_owned(),
            },
        )
        .collect::<Vec<_>>()
        .join("/")
}

async fn as_session(
    router: &axum::Router,
    method: Method,
    path: &str,
    actor: &Actor,
    body: Option<&Value>,
) -> Reply {
    let target = path.replacen("/api/v1", "/internal/v1/api", 1);
    session(router, method, &target, actor, body, &[]).await
}

async fn world(h: &Harness) -> World {
    let owner = Actor::user("tour_owner", "user");
    let reader = Actor::user("tour_reader", "user");
    let moderator = Actor::user("tour_mod", "moderator");
    let admin = Actor::user("tour_admin", "admin");
    let third = Actor::user("tour_third", "user");
    for actor in [&owner, &reader, &moderator, &admin, &third] {
        directory(h, actor).await;
    }
    let paste = h
        .create_ok(
            &owner,
            &json!({"title": "tour", "content": "a tour of the api\nline two\n"}),
        )
        .await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let other_paste = h
        .create_ok(
            &reader,
            &json!({"title": "other", "content": "another paste\n"}),
        )
        .await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let comment = h
        .post(
            &format!("/internal/v1/pastes/{paste}/comments"),
            &reader,
            &json!({"body": "nice tour", "parent_id": null}),
        )
        .await
        .json()["comment"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let collection = h
        .post(
            "/internal/v1/collections",
            &owner,
            &json!({"title": "tour list", "description": "", "visibility": "public"}),
        )
        .await
        .json()["collection"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let added = h
        .post(
            &format!("/internal/v1/collections/{collection}/items"),
            &owner,
            &json!({"paste_id": paste, "note": ""}),
        )
        .await;
    assert!(added.status.is_success(), "{}", added.text());
    let week = doxland_store::social::Week::containing(time::OffsetDateTime::now_utc()).label();
    h.state
        .store
        .contest_tick(time::OffsetDateTime::now_utc())
        .await
        .unwrap();
    let key = api_key(h, &owner).await;
    World {
        paste,
        other_paste,
        comment,
        collection,
        week,
        owner,
        reader,
        moderator,
        admin,
        third,
        key,
    }
}

fn call<'a>(
    id: &'a str,
    actor: &'a Actor,
    body: Option<Value>,
) -> (&'a str, &'a Actor, Option<Value>) {
    (id, actor, body)
}

#[sqlx::test(migrations = false)]
async fn every_operation_answers_errors_in_the_envelope(pool: PgPool) {
    let h = Harness::new(pool).await;
    let world = world(&h).await;
    let router = session_router(&h);
    for op in OPS {
        if op.event_stream {
            continue;
        }
        let path = concrete(op.path, &world, &BTreeMap::new());
        let target = format!("{path}?zz=1");
        let reply = if op.allows(ANON) || !op.allows(SESSION) {
            public(&h, method_of(op.verb), &target, None, None, &[]).await
        } else {
            let target = target.replacen("/api/v1", "/internal/v1/api", 1);
            session(
                &router,
                method_of(op.verb),
                &target,
                &world.reader,
                None,
                &[],
            )
            .await
        };
        assert!(
            reply.status.is_client_error(),
            "{} {} {}",
            op.id,
            reply.status,
            reply.text()
        );
        if op.verb != Verb::Head {
            assert_eq!(
                reply.json()["error"]["request_id"],
                reply.headers["x-request-id"].to_str().unwrap(),
                "{}",
                op.id
            );
        }
    }
}

#[sqlx::test(migrations = false)]
async fn the_main_operations_answer_their_documented_success(pool: PgPool) {
    let h = Harness::new(pool).await;
    let world = world(&h).await;
    let router = session_router(&h);
    let owner = &world.owner;
    let reader = &world.reader;
    let moderator = &world.moderator;
    let admin = &world.admin;
    let calls: Vec<(&str, &Actor, Option<Value>)> = vec![
        call("getMyCounts", reader, None),
        call("getMe", owner, None),
        call("listMyPastes", owner, None),
        call("getSimilarPastes", reader, None),
        call("getUploadAllowance", owner, None),
        call("listComments", reader, None),
        call("getReactions", reader, None),
        call("putPasteReaction", reader, None),
        call("deletePasteReaction", reader, None),
        call("putCommentReaction", owner, None),
        call("deleteCommentReaction", owner, None),
        call("getDiscoverHome", reader, None),
        call("listRecentPastes", reader, None),
        call("getBest", reader, None),
        call("getLive", reader, None),
        call("getToday", reader, None),
        call("listDays", reader, None),
        call("listContests", reader, None),
        call("getCurrentContest", reader, None),
        call("getContest", reader, None),
        call("getUser", owner, None),
        call("getUserRelation", owner, None),
        call("listUserPastes", owner, None),
        call("listUserCollections", owner, None),
        call("listUserFriends", owner, None),
        call("listFollowers", reader, None),
        call("listFollowing", reader, None),
        call("followUser", owner, None),
        call("unfollowUser", owner, None),
        call("blockUser", owner, None),
        call("unblockUser", owner, None),
        call("search", reader, None),
        call("getCollection", owner, None),
        call(
            "createCollection",
            owner,
            Some(json!({"title": "second", "description": "", "visibility": "unlisted"})),
        ),
        call("moveCollectionItem", owner, Some(json!({"position": 1}))),
        call("listFriends", reader, None),
        call("listFriendRequests", reader, None),
        call("listSentFriendRequests", reader, None),
        call("getMyBadges", owner, None),
        call("getMyCrew", owner, None),
        call("listMyCollections", owner, None),
        call("getFollowingFeed", owner, None),
        call("getNotificationSettings", owner, None),
        call("getMessageSettings", owner, None),
        call("getFriendSettings", owner, None),
        call("listNotifications", owner, None),
        call("readNotifications", owner, Some(json!({"all": true}))),
        call("getMyStyle", owner, None),
        call("listMyBlocks", owner, None),
        call("listMyBookmarks", owner, None),
        call("listMyAppeals", owner, None),
        call("listApiKeys", owner, None),
        call("createApiKey", owner, Some(json!({"name": "tour"}))),
        call("bookmarkPaste", reader, None),
        call("unbookmarkPaste", reader, None),
        call("getMyProfile", owner, None),
        call(
            "putMyBio",
            owner,
            Some(json!({"content": "hello from the tour"})),
        ),
        call("deleteMyBio", owner, None),
        call("getDmUnread", reader, None),
        call("getDmIdentity", reader, None),
        call("listConversations", reader, None),
        call("listConversationRequests", reader, None),
        call("listGroups", reader, None),
        call("listGroupInvites", reader, None),
        call("getGroupsUnread", reader, None),
        call(
            "reportPaste",
            reader,
            Some(json!({"reason": "spam", "details": ""})),
        ),
        call(
            "reportComment",
            &world.third,
            Some(json!({"reason": "spam", "details": ""})),
        ),
        call(
            "reportCollection",
            reader,
            Some(json!({"reason": "spam", "details": ""})),
        ),
        call(
            "reportUser",
            owner,
            Some(json!({"reason": "spam", "details": ""})),
        ),
        call("staffGetStats", moderator, None),
        call("staffListPastes", moderator, None),
        call("staffGetPaste", moderator, None),
        call(
            "staffHidePaste",
            moderator,
            Some(json!({"reason": "tour check"})),
        ),
        call(
            "staffRestorePaste",
            moderator,
            Some(json!({"reason": "tour check"})),
        ),
        call("staffGetComment", moderator, None),
        call("staffListReports", moderator, None),
        call("staffListFlags", moderator, None),
        call("staffListAppeals", moderator, None),
        call("staffListCollections", moderator, None),
        call("staffGetCollection", moderator, None),
        call("staffListCrews", moderator, None),
        call("staffListGroups", moderator, None),
        call("staffListPhotos", moderator, None),
        call("staffGetToday", moderator, None),
        call("staffGetContest", moderator, None),
        call("staffListChannelRestrictions", moderator, None),
        call("staffListBlocklist", admin, None),
        call("staffListBans", admin, None),
        call("staffListJobs", admin, None),
        call("staffListAudit", admin, None),
        call("staffVerifyAudit", admin, None),
        call("deleteComment", reader, None),
        call("removeCollectionItem", owner, None),
        call("deleteCollection", owner, None),
    ];
    let mut failures = Vec::new();
    for (id, actor, body) in calls {
        let op = doxland_core::api::layer::by_id(id).unwrap();
        let mut overrides = BTreeMap::new();
        if id == "getUser"
            || id == "listUserPastes"
            || id == "listUserCollections"
            || id == "listUserFriends"
            || id == "getUserRelation"
            || id == "followUser"
            || id == "unfollowUser"
            || id == "blockUser"
            || id == "unblockUser"
            || id == "reportUser"
        {
            overrides.insert(
                "username",
                if id == "getUser" || id.starts_with("listUser") {
                    owner.name.clone()
                } else {
                    reader.name.clone()
                },
            );
        }
        if id == "getUserRelation" {
            overrides.insert("username", reader.name.clone());
        }
        if id == "listFollowers" || id == "listFollowing" {
            overrides.insert("username", reader.name.clone());
        }
        if id == "bookmarkPaste" || id == "unbookmarkPaste" {
            overrides.insert("id", world.other_paste.clone());
        }
        if id == "moveCollectionItem" || id == "removeCollectionItem" {
            overrides.insert("id", world.paste.clone());
        }
        let mut path = concrete(op.path, &world, &overrides);
        if id == "search" {
            path.push_str("?q=tour");
        }
        let reply = if op.allows(SESSION) {
            as_session(&router, method_of(op.verb), &path, actor, body.as_ref()).await
        } else {
            public(
                &h,
                method_of(op.verb),
                &path,
                Some(&world.key),
                body.as_ref(),
                &[],
            )
            .await
        };
        if !reply.status.is_success() {
            failures.push(format!("{id}: {} {}", reply.status, reply.text()));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[sqlx::test(migrations = false)]
async fn api_keys_reach_their_documented_operations(pool: PgPool) {
    let h = Harness::new(pool).await;
    let world = world(&h).await;
    for id in [
        "getMe",
        "listMyPastes",
        "getUploadAllowance",
        "listComments",
        "getUser",
        "getCrew",
    ] {
        let op = doxland_core::api::layer::by_id(id).unwrap();
        let mut overrides = BTreeMap::new();
        overrides.insert("username", world.owner.name.clone());
        let path = concrete(op.path, &world, &overrides);
        let reply = public(&h, method_of(op.verb), &path, Some(&world.key), None, &[]).await;
        if id == "getCrew" {
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.text());
        } else {
            assert!(
                reply.status.is_success(),
                "{id} {} {}",
                reply.status,
                reply.text()
            );
        }
    }
}

type Step<'a> = (
    Method,
    String,
    &'a Actor,
    Option<&'a Value>,
    StatusCode,
    &'a str,
);

fn expect(reply: &Reply, wanted: StatusCode, label: &str) -> Value {
    if wanted == StatusCode::OK {
        assert!(
            reply.status == StatusCode::OK || reply.status == StatusCode::NO_CONTENT,
            "{label}: {} {}",
            reply.status,
            reply.text()
        );
    } else {
        assert_eq!(reply.status, wanted, "{label}: {}", reply.text());
    }
    reply.json()
}

#[sqlx::test(migrations = false)]
async fn the_remaining_reads_and_writes_answer_their_documented_success(pool: PgPool) {
    let h = Harness::new(pool).await;
    let world = world(&h).await;
    let router = session_router(&h);
    let (owner, reader, moderator, admin) =
        (&world.owner, &world.reader, &world.moderator, &world.admin);
    let id = world.paste.clone();
    for path in [
        "/api/v1/health".to_owned(),
        "/api/v1/openapi.yaml".to_owned(),
        "/api/v1/languages".to_owned(),
        "/api/v1/ranks".to_owned(),
        "/api/v1/stats".to_owned(),
        "/api/v1/trending".to_owned(),
        "/api/v1/pow/challenge?scope=paste".to_owned(),
        "/api/v1/pastes?limit=1".to_owned(),
        format!("/api/v1/pastes/{id}"),
        format!("/api/v1/pastes/{id}/revisions"),
        format!("/api/v1/pastes/{id}/revisions/1"),
        format!("/api/v1/pastes/{id}/forks"),
        format!("/api/v1/collections/{}", world.collection),
        format!("/raw/{id}"),
        format!("/raw/{id}/rev/1"),
    ] {
        expect(
            &public(&h, Method::GET, &path, None, None, &[]).await,
            StatusCode::OK,
            &path,
        );
    }
    for path in [
        format!("/api/v1/pastes/{id}"),
        format!("/raw/{id}"),
        format!("/raw/{id}/rev/1"),
    ] {
        let reply = public(&h, Method::HEAD, &path, None, None, &[]).await;
        assert_eq!(reply.status, StatusCode::OK, "HEAD {path}");
    }
    let edited = public(
        &h,
        Method::POST,
        &format!("/api/v1/pastes/{id}/revisions"),
        Some(&world.key),
        Some(&json!({"base_revision": 1, "content": "a tour of the api\nline two, edited\n"})),
        &[],
    )
    .await;
    expect(&edited, StatusCode::CREATED, "editPaste");
    expect(
        &public(
            &h,
            Method::GET,
            &format!("/api/v1/pastes/{id}/diff/1/2"),
            None,
            None,
            &[],
        )
        .await,
        StatusCode::OK,
        "diffRevisions",
    );
    expect(
        &public(
            &h,
            Method::POST,
            &format!("/api/v1/pastes/{id}/revisions/1/remove"),
            Some(&world.key),
            None,
            &[],
        )
        .await,
        StatusCode::OK,
        "removeRevision",
    );
    let created = public(
        &h,
        Method::POST,
        "/api/v1/pastes",
        Some(&world.key),
        Some(&crate::common::paste_body(
            &json!({"title": "made by key", "syntax": "text"}),
        )),
        &[("idempotency-key", "tour-create-key-0001")],
    )
    .await;
    let created = expect(&created, StatusCode::CREATED, "createPaste");
    let made = created["paste"]["id"].as_str().unwrap().to_owned();
    let deleted = public(
        &h,
        Method::DELETE,
        &format!("/api/v1/pastes/{made}"),
        Some(&world.key),
        None,
        &[],
    )
    .await;
    assert_eq!(
        deleted.status,
        StatusCode::NO_CONTENT,
        "deletePaste {}",
        deleted.text()
    );
    let burn = h
        .create_ok(
            owner,
            &json!({"title": "burn", "content": "once\n", "burn_after_read": true}),
        )
        .await["paste"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let consumed = public(
        &h,
        Method::POST,
        &format!("/api/v1/pastes/{burn}/consume"),
        None,
        Some(&json!({"password": null, "grant": null})),
        &[],
    )
    .await;
    expect(&consumed, StatusCode::OK, "consumePaste");
    let collection = format!("/internal/v1/api/collections/{}", world.collection);
    let read = session(&router, Method::GET, &collection, owner, None, &[]).await;
    let tag = read.headers["etag"].to_str().unwrap().to_owned();
    let patched = session(
        &router,
        Method::PATCH,
        &collection,
        owner,
        Some(&json!({"title": "renamed"})),
        &[("if-match", tag.as_str())],
    )
    .await;
    expect(&patched, StatusCode::OK, "updateCollection");
    for (path, body) in [
        (
            "/internal/v1/api/me/notification-settings",
            json!({"site": ["comment"], "telegram": []}),
        ),
        (
            "/internal/v1/api/me/message-settings",
            json!({"who": "friends"}),
        ),
        (
            "/internal/v1/api/me/friend-settings",
            json!({"requests": "everyone", "list": "friends", "group_adds": true}),
        ),
    ] {
        expect(
            &session(&router, Method::PUT, path, owner, Some(&body), &[]).await,
            StatusCode::OK,
            path,
        );
    }
    let pins = session(
        &router,
        Method::GET,
        "/internal/v1/api/me/profile",
        owner,
        None,
        &[],
    )
    .await;
    let pins_tag = pins.headers["etag"].to_str().unwrap().to_owned();
    let pinned = session(
        &router,
        Method::PUT,
        "/internal/v1/api/me/profile/pins",
        owner,
        Some(&json!({"paste_ids": [id]})),
        &[("if-match", pins_tag.as_str())],
    )
    .await;
    expect(&pinned, StatusCode::OK, "putMyPins");
    let reader_name = reader.name.clone();
    let owner_name = owner.name.clone();
    expect(
        &session(
            &router,
            Method::POST,
            &format!("/internal/v1/api/friends/{reader_name}/request"),
            owner,
            None,
            &[],
        )
        .await,
        StatusCode::OK,
        "requestFriend",
    );
    expect(
        &session(
            &router,
            Method::POST,
            &format!("/internal/v1/api/friends/{owner_name}/accept"),
            reader,
            None,
            &[],
        )
        .await,
        StatusCode::OK,
        "acceptFriend",
    );
    let removed = session(
        &router,
        Method::DELETE,
        &format!("/internal/v1/api/friends/{reader_name}"),
        owner,
        None,
        &[],
    )
    .await;
    expect(&removed, StatusCode::OK, "removeFriend");
    expect(
        &session(
            &router,
            Method::POST,
            &format!("/internal/v1/api/friends/{reader_name}/request"),
            owner,
            None,
            &[],
        )
        .await,
        StatusCode::OK,
        "requestFriend again",
    );
    expect(
        &session(
            &router,
            Method::POST,
            &format!("/internal/v1/api/friends/{reader_name}/cancel"),
            owner,
            None,
            &[],
        )
        .await,
        StatusCode::OK,
        "cancelFriendRequest",
    );
    expect(
        &session(
            &router,
            Method::POST,
            &format!("/internal/v1/api/friends/{reader_name}/request"),
            owner,
            None,
            &[],
        )
        .await,
        StatusCode::OK,
        "requestFriend third",
    );
    expect(
        &session(
            &router,
            Method::POST,
            &format!("/internal/v1/api/friends/{owner_name}/decline"),
            reader,
            None,
            &[],
        )
        .await,
        StatusCode::OK,
        "declineFriend",
    );
    let key = session(
        &router,
        Method::POST,
        "/internal/v1/api/me/api-keys",
        owner,
        Some(&json!({"name": "spare"})),
        &[],
    )
    .await;
    assert_eq!(
        crate::common::header(&key, "cache-control"),
        "no-store, no-transform, private"
    );
    assert_eq!(crate::common::header(&key, "x-doxland-compress"), "no");
    let key = expect(&key, StatusCode::CREATED, "createApiKey");
    let key_id = key["api_key"]["id"].as_str().unwrap().to_owned();
    let revoked = session(
        &router,
        Method::DELETE,
        &format!("/internal/v1/api/me/api-keys/{key_id}"),
        owner,
        None,
        &[],
    )
    .await;
    assert!(
        revoked.status.is_success(),
        "revokeApiKey {}",
        revoked.text()
    );
    let report = session(
        &router,
        Method::POST,
        &format!("/internal/v1/api/pastes/{}/reports", world.other_paste),
        owner,
        Some(&json!({"reason": "spam", "details": "tour"})),
        &[],
    )
    .await;
    let report = expect(&report, StatusCode::CREATED, "reportPaste");
    let report_id = report["report"]["id"].as_str().unwrap().to_owned();
    expect(
        &session(
            &router,
            Method::GET,
            &format!("/internal/v1/api/staff/reports/{report_id}"),
            moderator,
            None,
            &[],
        )
        .await,
        StatusCode::OK,
        "staffGetReport",
    );
    expect(
        &session(
            &router,
            Method::POST,
            &format!("/internal/v1/api/staff/reports/{report_id}/resolve"),
            moderator,
            Some(&json!({"status": "dismissed", "note": "tour"})),
            &[],
        )
        .await,
        StatusCode::OK,
        "staffResolveReport",
    );
    expect(
        &session(
            &router,
            Method::POST,
            &format!("/internal/v1/api/staff/pastes/{id}/pin"),
            moderator,
            Some(&json!({"reason": "tour"})),
            &[],
        )
        .await,
        StatusCode::OK,
        "staffPinPaste",
    );
    expect(
        &session(
            &router,
            Method::POST,
            &format!("/internal/v1/api/staff/pastes/{id}/unpin"),
            moderator,
            Some(&json!({"reason": "tour"})),
            &[],
        )
        .await,
        StatusCode::OK,
        "staffUnpinPaste",
    );
    let comment = &world.comment;
    expect(
        &session(
            &router,
            Method::POST,
            &format!("/internal/v1/api/staff/comments/{comment}/hide"),
            moderator,
            Some(&json!({"reason": "tour"})),
            &[],
        )
        .await,
        StatusCode::OK,
        "staffHideComment",
    );
    expect(
        &session(
            &router,
            Method::POST,
            &format!("/internal/v1/api/staff/comments/{comment}/restore"),
            moderator,
            Some(&json!({"reason": "tour"})),
            &[],
        )
        .await,
        StatusCode::OK,
        "staffRestoreComment",
    );
    expect(
        &session(
            &router,
            Method::POST,
            &format!("/internal/v1/api/staff/pastes/{id}/hide"),
            moderator,
            Some(&json!({"reason": "tour"})),
            &[],
        )
        .await,
        StatusCode::OK,
        "staffHidePaste",
    );
    let appeal = session(
        &router,
        Method::POST,
        &format!("/internal/v1/api/pastes/{id}/appeals"),
        owner,
        Some(&json!({"reason": "this paste follows the rules"})),
        &[],
    )
    .await;
    let appeal = expect(&appeal, StatusCode::CREATED, "appealPaste");
    let appeal_id = appeal["appeal"]["id"].as_str().unwrap().to_owned();
    expect(
        &session(
            &router,
            Method::GET,
            &format!("/internal/v1/api/pastes/{id}/appeals"),
            owner,
            None,
            &[],
        )
        .await,
        StatusCode::OK,
        "getPasteAppeal",
    );
    expect(
        &session(
            &router,
            Method::GET,
            &format!("/internal/v1/api/staff/appeals/{appeal_id}"),
            moderator,
            None,
            &[],
        )
        .await,
        StatusCode::OK,
        "staffGetAppeal",
    );
    expect(
        &session(
            &router,
            Method::POST,
            &format!("/internal/v1/api/staff/appeals/{appeal_id}/decide"),
            moderator,
            Some(&json!({"decision": "grant", "note": "tour"})),
            &[],
        )
        .await,
        StatusCode::OK,
        "staffDecideAppeal",
    );
    let note = session(
        &router,
        Method::POST,
        "/internal/v1/api/staff/notes",
        moderator,
        Some(&json!({"target_type": "paste", "target_id": id, "body": "tour note"})),
        &[],
    )
    .await;
    let note = expect(&note, StatusCode::CREATED, "staffAddNote");
    let note_id = note["note"]["id"].as_str().unwrap().to_owned();
    expect(
        &session(
            &router,
            Method::GET,
            &format!("/internal/v1/api/staff/notes?target_type=paste&target_id={id}"),
            moderator,
            None,
            &[],
        )
        .await,
        StatusCode::OK,
        "staffListNotes",
    );
    let deleted = session(
        &router,
        Method::POST,
        &format!("/internal/v1/api/staff/notes/{note_id}/delete"),
        moderator,
        Some(&json!({"reason": "tour"})),
        &[],
    )
    .await;
    assert!(
        deleted.status.is_success(),
        "staffDeleteNote {}",
        deleted.text()
    );
    expect(
        &session(
            &router,
            Method::POST,
            &format!(
                "/internal/v1/api/staff/collections/{}/hide",
                world.collection
            ),
            moderator,
            Some(&json!({"reason": "tour"})),
            &[],
        )
        .await,
        StatusCode::OK,
        "staffHideCollection",
    );
    expect(
        &session(
            &router,
            Method::POST,
            &format!(
                "/internal/v1/api/staff/collections/{}/restore",
                world.collection
            ),
            moderator,
            Some(&json!({"reason": "tour"})),
            &[],
        )
        .await,
        StatusCode::OK,
        "staffRestoreCollection",
    );
    expect(
        &session(
            &router,
            Method::GET,
            "/internal/v1/api/staff/audit",
            admin,
            None,
            &[],
        )
        .await,
        StatusCode::OK,
        "staffListAudit",
    );
    let other = world.other_paste.clone();
    let collection = world.collection.clone();
    let comment = world.comment.clone();
    let reason = json!({"reason": "tour"});
    let item = json!({"paste_id": other, "note": ""});
    let steps: Vec<Step<'_>> = vec![
        (
            Method::POST,
            format!("/internal/v1/api/collections/{collection}/items"),
            owner,
            Some(&item),
            StatusCode::CREATED,
            "addCollectionItem",
        ),
        (
            Method::POST,
            format!("/internal/v1/api/staff/channel/pastes/{other}/suppress"),
            moderator,
            Some(&reason),
            StatusCode::OK,
            "staffSuppressChannelPaste",
        ),
        (
            Method::POST,
            format!("/internal/v1/api/staff/channel/pastes/{other}/unsuppress"),
            moderator,
            Some(&reason),
            StatusCode::OK,
            "staffUnsuppressChannelPaste",
        ),
        (
            Method::POST,
            format!("/internal/v1/api/staff/comments/{comment}/delete"),
            moderator,
            Some(&reason),
            StatusCode::OK,
            "staffDeleteComment",
        ),
        (
            Method::POST,
            format!("/internal/v1/api/staff/pastes/{other}/remove"),
            moderator,
            Some(&reason),
            StatusCode::OK,
            "staffRemovePaste",
        ),
        (
            Method::POST,
            format!("/internal/v1/api/staff/collections/{collection}/remove"),
            moderator,
            Some(&reason),
            StatusCode::OK,
            "staffRemoveCollection",
        ),
        (
            Method::POST,
            format!("/internal/v1/api/staff/pastes/{other}/purge"),
            admin,
            Some(&reason),
            StatusCode::OK,
            "staffPurgePaste",
        ),
    ];
    for (method, target, actor, body, wanted, label) in steps {
        expect(
            &session(&router, method, &target, actor, body, &[]).await,
            wanted,
            label,
        );
    }
}

use std::collections::BTreeSet;

use doxland_core::groups::gid_text;
use doxland_store::dm::{NewDevice, NewIdentity, Position};
use doxland_store::friends::Action;
use doxland_store::groups::{KeyCopy, NewGroup, NewGroupReport};
use doxland_store::{Rank, ReportReason, UserId};
use http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::common::{Actor, Harness};

struct Member {
    actor: Actor,
    user: UserId,
    device: Uuid,
}

fn members_of(value: &Value) -> BTreeSet<String> {
    value
        .as_object()
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default()
}

fn names(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

const SUMMARY: [&str; 12] = [
    "gid",
    "family",
    "crew_tag",
    "role",
    "state",
    "members",
    "epoch",
    "state_version",
    "unread",
    "muted",
    "rotation_due",
    "activity_minute",
];

fn prekey(kind: u8) -> Vec<u8> {
    let mut key = vec![0u8; 102];
    key[..4].copy_from_slice(b"DXOK");
    key[4] = 1;
    key[5] = kind;
    key[6..38].copy_from_slice(&rand::random::<[u8; 32]>());
    key
}

async fn member(h: &Harness, name: &str) -> Member {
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
    let user = UserId(id);
    let dm = h.state.store.dm();
    dm.create_identity(
        &NewIdentity {
            user,
            aik_version: 1,
            identity: vec![7; 254],
        },
        false,
    )
    .await
    .unwrap();
    let device = Uuid::now_v7();
    dm.add_device(
        user,
        0,
        1,
        &[9; 200],
        &NewDevice {
            device_id: device,
            ik: rand::random(),
            sk: rand::random(),
            added_day: OffsetDateTime::now_utc().date(),
            one_time: vec![prekey(1), prekey(1)],
            fallback: prekey(2),
        },
    )
    .await
    .unwrap();
    Member {
        actor: Actor::ranked_with(id, name, "user", Rank::None),
        user,
        device,
    }
}

async fn befriend(h: &Harness, a: &Member, b: &Member) {
    let friends = h.state.store.friends();
    friends.act(a.user, b.user, Action::Request).await.unwrap();
    friends.act(b.user, a.user, Action::Accept).await.unwrap();
}

fn epoch_bytes(members: usize) -> Vec<u8> {
    let mut out = vec![0x11; doxland_store::groups::EPOCH_LEN];
    out.extend_from_slice(&u16::try_from(members).unwrap().to_be_bytes());
    out.extend(std::iter::repeat_n(0x22, members * 16));
    out
}

async fn group(h: &Harness, owner: &Member, direct: &[&Member], invited: &[&Member]) -> Uuid {
    let group_id = Uuid::new_v4();
    let mut adds: Vec<UserId> = direct.iter().map(|m| m.user).collect();
    adds.extend(invited.iter().map(|m| m.user));
    let mut epoch_members = vec![owner.user];
    epoch_members.extend(direct.iter().map(|m| m.user));
    let devices: Vec<Uuid> = direct.iter().map(|m| m.device).collect();
    h.state
        .store
        .groups()
        .create(&NewGroup {
            group_id,
            creator: owner.user,
            creator_device: owner.device,
            log: vec![vec![0x33; doxland_store::groups::LOG_ENTRY_LEN]; adds.len() + 1],
            adds,
            state: vec![0x44; doxland_store::groups::STATE_LEN],
            epoch: epoch_bytes(epoch_members.len()),
            epoch_members,
            copies: devices
                .iter()
                .map(|device| KeyCopy {
                    device: *device,
                    envelope: vec![0x42; 120],
                    carries_state: true,
                    position: Position {
                        ratchet_key: rand::random(),
                        chain_index: 0,
                    },
                })
                .collect(),
            devices,
            avatar: None,
        })
        .await
        .unwrap();
    group_id
}

#[sqlx::test(migrations = false)]
async fn group_reads_answer_the_exact_objects_web_parses(pool: PgPool) {
    let h = Harness::new(pool).await;
    let ana = member(&h, "ana_groutes").await;
    let bo = member(&h, "bo_groutes").await;
    let cy = member(&h, "cy_groutes").await;
    befriend(&h, &ana, &bo).await;
    let gid = group(&h, &ana, &[&bo], &[&cy]).await;
    let text = gid_text(gid);
    let listed = h
        .get("/internal/v1/groups?state=member&limit=30", &bo.actor)
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text());
    assert_eq!(members_of(&listed.json()), names(&["items", "next"]));
    let items = listed.json()["items"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(items.len(), 1);
    assert_eq!(members_of(&items[0]), names(&SUMMARY));
    assert_eq!(items[0]["gid"], text.as_str());
    assert_eq!(items[0]["role"], "member");
    assert_eq!(items[0]["family"], "group");
    let invites = h.get("/internal/v1/groups?state=invited", &cy.actor).await;
    assert_eq!(
        invites.json()["items"][0]["state"],
        "invited",
        "{}",
        invites.text()
    );
    assert_eq!(invites.json()["items"][0]["role"], "member");
    let unknown = h.get("/internal/v1/groups?state=refused", &cy.actor).await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST);
    let shown = h
        .get(&format!("/internal/v1/groups/{text}"), &ana.actor)
        .await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
    let mut wanted: Vec<&str> = SUMMARY.to_vec();
    wanted.extend(["log_head", "next_seq", "devices_version"]);
    assert_eq!(members_of(&shown.json()), names(&wanted));
    let identities = h
        .get(&format!("/internal/v1/groups/{text}/identities"), &bo.actor)
        .await;
    assert_eq!(identities.status, StatusCode::OK, "{}", identities.text());
    for item in identities.json()["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        assert_eq!(
            members_of(&item),
            names(&["user", "username", "aik_version", "dxid", "roster", "state"])
        );
    }
    assert_eq!(shown.json()["role"], "owner");
    assert_eq!(shown.json()["devices_version"], 2);
    assert_eq!(shown.json()["log_head"], 2);
    let preview = h
        .get(&format!("/internal/v1/groups/{text}"), &cy.actor)
        .await;
    assert_eq!(preview.json()["state"], "invited", "{}", preview.text());
    let stranger = member(&h, "dee_groutes").await;
    for path in [
        format!("/internal/v1/groups/{text}"),
        format!("/internal/v1/groups/{text}/members"),
        format!("/internal/v1/groups/{text}/log"),
        format!("/internal/v1/groups/{text}/messages/{}", stranger.device),
    ] {
        let hidden = h.get(&path, &stranger.actor).await;
        assert_eq!(hidden.status, StatusCode::NOT_FOUND, "{path}");
    }
    let people = h
        .get(
            &format!("/internal/v1/groups/{text}/members?limit=100"),
            &ana.actor,
        )
        .await;
    assert_eq!(people.status, StatusCode::OK, "{}", people.text());
    assert_eq!(members_of(&people.json()), names(&["items", "next"]));
    assert_eq!(people.json()["next"], Value::Null);
    let rows = people.json()["items"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(rows.len(), 3, "owners and admins see open invitations");
    for row in &rows {
        assert_eq!(
            members_of(row),
            names(&["user", "role", "state", "joined_day"])
        );
    }
    let as_member = h
        .get(&format!("/internal/v1/groups/{text}/members"), &bo.actor)
        .await;
    assert_eq!(as_member.json()["items"].as_array().map(Vec::len), Some(2));
    let oversized = h
        .get(
            &format!("/internal/v1/groups/{text}/members?limit=101"),
            &ana.actor,
        )
        .await;
    assert_eq!(oversized.status, StatusCode::BAD_REQUEST);
    let muted = h
        .post(
            &format!("/internal/v1/groups/{text}/mute"),
            &bo.actor,
            &json!({}),
        )
        .await;
    assert_eq!(muted.json(), json!({"muted": true}), "{}", muted.text());
    let shown = h
        .get(&format!("/internal/v1/groups/{text}"), &bo.actor)
        .await;
    assert_eq!(shown.json()["muted"], true);
    let unread = h.get("/internal/v1/groups/unread", &bo.actor).await;
    assert_eq!(unread.json(), json!({"groups": 0}), "{}", unread.text());
    let anon = h.get("/internal/v1/groups", &Actor::anon()).await;
    assert_eq!(anon.status, StatusCode::FORBIDDEN);
    let fetched = h
        .get(
            &format!(
                "/internal/v1/groups/{text}/messages/{}?after=0&limit=5",
                bo.device
            ),
            &bo.actor,
        )
        .await;
    assert_eq!(fetched.status, StatusCode::OK, "{}", fetched.text());
    assert_eq!(fetched.json()["items"], json!([]));
    let negative = h
        .get(
            &format!("/internal/v1/groups/{text}/messages/{}?after=-1", bo.device),
            &bo.actor,
        )
        .await;
    assert_eq!(negative.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = false)]
async fn group_staff_pages_list_volumes_and_verified_report_summaries(pool: PgPool) {
    let h = Harness::new(pool).await;
    let ana = member(&h, "ana_gstaff").await;
    let bo = member(&h, "bo_gstaff").await;
    befriend(&h, &ana, &bo).await;
    let gid = group(&h, &ana, &[&bo], &[]).await;
    let text = gid_text(gid);
    h.state
        .store
        .groups()
        .report(&NewGroupReport {
            reporter: bo.user,
            group_id: gid,
            reason: ReportReason::Targeting,
            note: "they plan to expose someone".to_owned(),
            items: vec![json!({
                "kind": "message",
                "seq": 1,
                "minute": 1_762_646_400,
                "e": 1,
                "from_user": ana.user.0,
                "from_device": ana.device,
                "verified": true,
            })],
            verified: true,
        })
        .await
        .unwrap();
    let staff = Actor::user("root_gstaff", "admin");
    let list = h.get("/internal/v1/mod/groups?limit=50", &staff).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.text());
    let first = &list.json()["items"][0];
    assert_eq!(
        members_of(first),
        names(&[
            "gid",
            "family",
            "crew_tag",
            "state",
            "members",
            "created_day",
            "reports_open",
            "messages_per_day"
        ])
    );
    assert_eq!(first["messages_per_day"].as_array().map(Vec::len), Some(30));
    assert_eq!(first["reports_open"], 1);
    let shown = h
        .get(&format!("/internal/v1/mod/groups/{text}"), &staff)
        .await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.text());
    assert_eq!(members_of(&shown.json()), names(&["group", "reports"]));
    let report = &shown.json()["reports"][0];
    assert_eq!(members_of(report), names(&["report", "items"]));
    assert_eq!(report["report"]["group_id"], text.as_str());
    assert_eq!(report["report"]["reason"], "targeting");
    assert_eq!(report["report"]["details"], "they plan to expose someone");
    let item = &report["items"][0];
    assert_eq!(
        members_of(item),
        names(&["kind", "verified", "from", "minute"])
    );
    assert_eq!(item["kind"], "message");
    assert_eq!(item["verified"], true);
    assert_eq!(item["from"]["username"], "ana_gstaff");
    assert!(item["minute"].as_str().is_some_and(|at| at.ends_with('Z')));
    let audited: i64 =
        sqlx::query_scalar("SELECT count(*) FROM mod_audit WHERE action = 'group.report_evidence'")
            .fetch_one(&h.pool)
            .await
            .unwrap();
    assert_eq!(audited, 1);
    for path in [
        "/internal/v1/mod/reports?limit=50",
        "/internal/v1/mod/reports?status=open&target=group&limit=50",
    ] {
        let reports = h.get(path, &staff).await;
        assert_eq!(reports.status, StatusCode::OK, "{path}: {}", reports.text());
        let listed = &reports.json()["items"][0];
        assert_eq!(listed["target"], "group", "{path}");
        assert_eq!(listed["group_id"], text.as_str(), "{path}");
    }
    let member_view = h
        .get(&format!("/internal/v1/mod/groups/{text}"), &bo.actor)
        .await;
    assert_eq!(member_view.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = false)]
async fn crew_chat_route_answers_members_only_and_bundles_follow_their_context(pool: PgPool) {
    let h = Harness::new(pool).await;
    let ana = member(&h, "ana_gbundle").await;
    let bo = member(&h, "bo_gbundle").await;
    let cy = member(&h, "cy_gbundle").await;
    let made = h
        .post(
            "/internal/v1/crews",
            &ana.actor,
            &json!({
                "crew_id": Uuid::now_v7().hyphenated().to_string(),
                "tag": "bnd",
                "name": "Bundle Circle",
                "description": "We write short stories.",
                "join_policy": "anyone",
            }),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text());
    let chat = h.get("/internal/v1/crews/bnd/chat", &ana.actor).await;
    assert_eq!(chat.status, StatusCode::OK, "{}", chat.text());
    assert_eq!(members_of(&chat.json()), names(&["gid"]));
    let gid = chat.json()["gid"].as_str().unwrap_or_default().to_owned();
    assert_eq!(gid.len(), 22);
    let outsider = h.get("/internal/v1/crews/bnd/chat", &bo.actor).await;
    assert_eq!(outsider.status, StatusCode::NOT_FOUND);
    let group_list = h.get("/internal/v1/groups", &ana.actor).await;
    assert_eq!(
        group_list.json()["items"],
        json!([]),
        "{}",
        group_list.text()
    );
    let crew_view = h
        .get(&format!("/internal/v1/groups/{gid}"), &ana.actor)
        .await;
    assert_eq!(crew_view.json()["family"], "crew", "{}", crew_view.text());
    assert_eq!(crew_view.json()["crew_tag"], "bnd");
    assert_eq!(crew_view.json()["role"], "owner");
    let target = |who: &Member| json!({"user": who.user.0, "device": who.device});
    let strangers = h
        .post(
            "/internal/v1/dm/bundles",
            &bo.actor,
            &json!({"context": "group", "gid": gid, "device": bo.device, "devices": [target(&ana)]}),
        )
        .await;
    assert_eq!(strangers.code(), "dm_not_allowed", "{}", strangers.text());
    befriend(&h, &ana, &bo).await;
    let gid_group = group(&h, &ana, &[&bo], &[]).await;
    let peers = h
        .post(
            "/internal/v1/dm/bundles",
            &bo.actor,
            &json!({"context": "group", "gid": gid_text(gid_group), "device": bo.device, "devices": [target(&ana)]}),
        )
        .await;
    assert_eq!(peers.status, StatusCode::OK, "{}", peers.text());
    let bundle = &peers.json()["bundles"][0];
    assert_eq!(
        members_of(bundle),
        names(&["user", "device", "prekey", "one_time"])
    );
    assert_eq!(bundle["one_time"], true);
    let again = h
        .post(
            "/internal/v1/dm/bundles",
            &bo.actor,
            &json!({"context": "group", "gid": gid_text(gid_group), "device": bo.device, "devices": [target(&ana)]}),
        )
        .await;
    assert_eq!(
        again.json()["bundles"][0]["one_time"],
        false,
        "{}",
        again.text()
    );
    let outside = h
        .post(
            "/internal/v1/dm/bundles",
            &bo.actor,
            &json!({"context": "group", "gid": gid_text(gid_group), "device": bo.device, "devices": [target(&cy)]}),
        )
        .await;
    assert_eq!(outside.code(), "dm_not_allowed", "{}", outside.text());
    let foreign_device = h
        .post(
            "/internal/v1/dm/bundles",
            &bo.actor,
            &json!({"context": "dm", "device": ana.device, "devices": [target(&ana)]}),
        )
        .await;
    assert_eq!(
        foreign_device.code(),
        "dm_device_removed",
        "{}",
        foreign_device.text()
    );
    let direct = h
        .post(
            "/internal/v1/dm/bundles",
            &cy.actor,
            &json!({"context": "dm", "device": cy.device, "devices": [target(&ana)]}),
        )
        .await;
    assert_eq!(direct.status, StatusCode::OK, "{}", direct.text());
    let own = h
        .post(
            "/internal/v1/dm/bundles",
            &cy.actor,
            &json!({"context": "dm", "device": cy.device, "devices": [{"user": cy.user.0, "device": Uuid::now_v7()}]}),
        )
        .await;
    assert_eq!(own.json()["bundles"], json!([null]), "{}", own.text());
}

use doxland_store::social::{NewEntry, Week};
use doxland_store::{PasteId, UserId};
use http::StatusCode;
use serde_json::{Map, Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::common::{Actor, Harness, Reply};

const ENV: &str = "DOXLAND_CONTRACTS_RECORD";
const NIL: &str = "00000000-0000-0000-0000-000000000000";
const TIME: &str = "2026-01-05T00:00:00Z";
const PASTE: &str = "AAAAAAAAAAAA";

fn is_uuid(text: &str) -> bool {
    Uuid::parse_str(text).is_ok() && text.len() == 36
}

fn is_time(text: &str) -> bool {
    text.len() == 20
        && text.ends_with('Z')
        && time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339).is_ok()
}

fn is_paste_id(key: &str, text: &str) -> bool {
    (key == "id" || key == "paste" || key.ends_with("paste_id") || key.ends_with("_id"))
        && PasteId::parse(text).is_ok()
}

fn is_week(text: &str) -> bool {
    Week::parse(text).is_ok()
}

const SCHEDULE: [&str; 4] = [
    "opens_at",
    "entry_closes_at",
    "voting_closes_at",
    "final_at",
];

fn parse_time(value: Option<&Value>) -> Option<time::OffsetDateTime> {
    let text = value?.as_str()?;
    if !is_time(text) {
        return None;
    }
    time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339).ok()
}

fn schedule_time(anchor: time::OffsetDateTime, value: &Value) -> Option<Value> {
    let at = parse_time(Some(value))?;
    let base = parse_time(Some(&Value::String(TIME.to_owned())))?;
    let shifted = base + (at - anchor);
    let text = shifted
        .format(&time::format_description::well_known::Rfc3339)
        .ok()?;
    Some(Value::String(text))
}

pub fn normalize(key: &str, value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let anchor = parse_time(map.get("opens_at"));
            let mut out = Map::new();
            for (name, inner) in map {
                let fixed = anchor
                    .filter(|_| SCHEDULE.contains(&name.as_str()))
                    .and_then(|anchor| schedule_time(anchor, inner));
                out.insert(
                    name.clone(),
                    fixed.unwrap_or_else(|| normalize(name, inner)),
                );
            }
            Value::Object(out)
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| normalize(key, item)).collect())
        }
        Value::String(text) if is_uuid(text) => Value::String(NIL.to_owned()),
        Value::String(text) if is_time(text) => Value::String(TIME.to_owned()),
        Value::String(text) if is_week(text) => Value::String("2026-w02".to_owned()),
        Value::String(text) if is_paste_id(key, text) => Value::String(PASTE.to_owned()),
        other => other.clone(),
    }
}

pub fn record(name: &str, route: &str, reply: &Reply) {
    let Ok(dir) = std::env::var(ENV) else {
        return;
    };
    let payload = json!({
        "route": route,
        "status": reply.status.as_u16(),
        "body": normalize("", &reply.json()),
    });
    let mut text = serde_json::to_string_pretty(&payload).unwrap_or_default();
    text.push('\n');
    let path = std::path::Path::new(&dir).join(format!("{name}.json"));
    std::fs::create_dir_all(&dir).unwrap_or(());
    std::fs::write(path, text).unwrap_or(());
}

#[sqlx::test(migrations = false)]
async fn the_staff_contest_review_answers_entries_inside_the_contest(pool: PgPool) {
    let h = Harness::new(pool).await;
    let entrant = Actor::user("contest_entrant", "user");
    let moderator = Actor::user("contest_staff", "moderator");
    crate::api_v1::directory(&h, &entrant).await;
    crate::api_v1::directory(&h, &moderator).await;
    let created = h
        .create_ok(
            &entrant,
            &json!({"title": "entry", "content": "a short contest poem\nwith two lines\n"}),
        )
        .await;
    let paste = PasteId::parse(created["paste"]["id"].as_str().unwrap()).unwrap();
    let week = Week::containing(time::OffsetDateTime::now_utc());
    let during = doxland_store::social::opens_at(week) + time::Duration::hours(1);
    h.state.store.contest_tick(during).await.unwrap();
    h.state
        .store
        .enter_contest(&NewEntry {
            now: during,
            week,
            user: UserId(Uuid::parse_str(&entrant.id()).unwrap()),
            paste_id: &paste,
            fits: true,
        })
        .await
        .unwrap();
    let route = "/internal/v1/mod/contests/{week}";
    let reply = h
        .get(&route.replace("{week}", &week.label()), &moderator)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let body = reply.json();
    let entries = body["contest"]["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{body}");
    for member in ["paste", "state", "votes", "place"] {
        assert!(entries[0].get(member).is_some(), "{member} {body}");
    }
    assert!(body.get("entries").is_none());
    record("mod-contest", &format!("GET {route}"), &reply);
}

#[test]
fn normalized_payloads_hide_ids_and_times() {
    let value = json!({
        "id": "Ab3dE5gH9jK1",
        "user_id": "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b",
        "at": "2026-11-11T09:07:11Z",
        "week": "2026-w45",
        "title": "Ab3dE5gH9jK1",
        "items": [{"paste": "Zz3dE5gH9jK1"}]
    });
    let normal = normalize("", &value);
    assert_eq!(normal["id"], PASTE);
    assert_eq!(normal["user_id"], NIL);
    assert_eq!(normal["at"], TIME);
    assert_eq!(normal["week"], "2026-w02");
    assert_eq!(normal["title"], "Ab3dE5gH9jK1");
    assert_eq!(normal["items"][0]["paste"], PASTE);
}

#[test]
fn normalized_schedules_keep_their_order_and_spacing() {
    let value = json!({
        "contest": {
            "opens_at": "2026-11-09T00:00:00Z",
            "entry_closes_at": "2026-11-12T00:00:00Z",
            "voting_closes_at": "2026-11-15T00:00:00Z",
            "final_at": "2026-11-15T12:00:00Z",
            "created_at": "2026-11-11T09:07:11Z"
        }
    });
    let normal = normalize("", &value);
    let contest = &normal["contest"];
    assert_eq!(contest["opens_at"], TIME);
    assert_eq!(contest["entry_closes_at"], "2026-01-08T00:00:00Z");
    assert_eq!(contest["voting_closes_at"], "2026-01-11T00:00:00Z");
    assert_eq!(contest["final_at"], "2026-01-11T12:00:00Z");
    assert_eq!(contest["created_at"], TIME);
}

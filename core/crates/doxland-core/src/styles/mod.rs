use std::collections::HashMap;

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use doxland_store::styles::{Colour, Effect, Error, NameStyle, Refusal, UserRef};
use doxland_store::{Rank, Role, UserId};
use http::StatusCode;
use serde::Serialize;

use crate::error::{ApiError, json_response};
use crate::http::internal::{Need, guard};
use crate::json::Obj;
use crate::principal::{Ctx, Principal};
use crate::ratelimit::Class;
use crate::service::{Call, limit_actor, traced};
use crate::state::AppState;

pub const PATH: &str = "/internal/v1/account/style";

pub fn routes(state: &AppState) -> Router<AppState> {
    Router::new().route(
        PATH,
        guard(state, Need::User, get(read_style).put(write_style)),
    )
}

pub fn api_error(error: &Error) -> ApiError {
    match error {
        Error::Refused(Refusal::NotAllowed) => ApiError::coded(
            StatusCode::UNPROCESSABLE_ENTITY,
            "style_not_allowed",
            "This name style is not available for your rank.",
        ),
        Error::Refused(Refusal::Unknown) => ApiError::not_found(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StyleOut {
    pub colour: Option<Colour>,
    pub effect: Effect,
}

impl From<NameStyle> for StyleOut {
    fn from(style: NameStyle) -> StyleOut {
        StyleOut {
            colour: style.colour,
            effect: style.effect,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CrewOut {
    pub tag: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UserRefOut {
    pub username: String,
    pub rank: Option<&'static str>,
    pub role: &'static str,
    pub style: Option<StyleOut>,
    pub crew: Option<CrewOut>,
}

impl UserRefOut {
    pub fn new(found: &UserRef) -> UserRefOut {
        UserRefOut {
            username: found.username.as_str().to_owned(),
            rank: match found.rank {
                Rank::None => None,
                Rank::Rich => Some("rich"),
                Rank::Elite => Some("elite"),
            },
            role: found.role.as_str(),
            style: found
                .style
                .filter(|_| found.role == Role::User)
                .map(StyleOut::from),
            crew: found.crew.clone().map(|tag| CrewOut { tag }),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Refs(HashMap<UserId, UserRefOut>);

impl Refs {
    pub fn of(&self, user: Option<UserId>) -> Option<&UserRefOut> {
        user.and_then(|user| self.0.get(&user))
    }

    pub fn get(&self, user: UserId) -> Option<&UserRefOut> {
        self.0.get(&user)
    }
}

pub async fn refs(st: &AppState, users: &[UserId]) -> Refs {
    let mut wanted: Vec<UserId> = users.to_vec();
    wanted.sort_unstable_by_key(|user| user.0);
    wanted.dedup();
    let mut out = HashMap::with_capacity(wanted.len());
    for chunk in wanted.chunks(doxland_store::styles::REF_LOOKUP_MAX) {
        match traced(st).styles().refs(chunk).await {
            Ok(found) => {
                out.extend(
                    found
                        .iter()
                        .map(|(user, item)| (*user, UserRefOut::new(item))),
                );
            }
            Err(error) => {
                metrics::counter!("doxland_core_degraded_total", "part" => "user_refs")
                    .increment(1);
                tracing::warn!(
                    code = "user_refs_failed",
                    kind = error.kind(),
                    "names are shown plain"
                );
                return Refs(out);
            }
        }
    }
    Refs(out)
}

#[derive(Serialize)]
struct StyleChoice {
    colour: Option<Colour>,
    effect: Effect,
    shown: Option<StyleOut>,
    colours: Vec<Colour>,
    effects: Vec<Effect>,
    locked: bool,
}

fn viewer_role(ctx: &Ctx) -> Role {
    match &ctx.principal {
        Principal::User(user) => user.role,
        _ => Role::User,
    }
}

async fn read_style(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.finish()?;
    let user = call.ctx.user_id().ok_or_else(ApiError::forbidden)?;
    let stored = traced(&st).styles().stored(user).await?;
    let (colours, effects) = NameStyle::options(stored.rank);
    let shown = stored
        .style
        .shown(stored.rank, viewer_role(&call.ctx))
        .map(StyleOut::from);
    Ok(json_response(
        StatusCode::OK,
        &StyleChoice {
            colour: stored.style.colour,
            effect: stored.style.effect,
            shown,
            colours,
            effects,
            locked: stored.rank == Rank::None,
        },
    ))
}

fn parse_style(body: &[u8]) -> Result<NameStyle, ApiError> {
    let mut obj = Obj::parse(body)?;
    let colour = obj.nullable_string("colour");
    let effect = obj.string("effect");
    let mut problems = obj.finish();
    let colour = match colour {
        Some(Some(code)) => {
            if let Ok(colour) = Colour::parse(&code) {
                Some(Some(colour))
            } else {
                problems.add("colour", "invalid");
                None
            }
        }
        Some(None) => Some(None),
        None => None,
    };
    let effect = problems.parse(effect, "effect", "invalid", |code| Effect::parse(code).ok());
    problems.check()?;
    match (colour, effect) {
        (Some(colour), Some(effect)) => Ok(NameStyle { colour, effect }),
        _ => Err(ApiError::bad_request()),
    }
}

async fn write_style(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.finish()?;
    let user = call.ctx.user_id().ok_or_else(ApiError::forbidden)?;
    let style = parse_style(&call.body)?;
    limit_actor(&st, &call.ctx, Class::StyleWrite).await?;
    let saved = traced(&st).styles().set(user, style).await?;
    Ok(json_response(StatusCode::OK, &StyleOut::from(saved)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bodies_are_strict() {
        assert_eq!(
            parse_style(br#"{"colour":"sky","effect":"glow"}"#).ok(),
            Some(NameStyle {
                colour: Some(Colour::Sky),
                effect: Effect::Glow
            })
        );
        assert_eq!(
            parse_style(br#"{"colour":null,"effect":"none"}"#).ok(),
            Some(NameStyle::PLAIN)
        );
        for bad in [
            &br#"{"colour":"red","effect":"glow"}"#[..],
            br#"{"colour":"sky"}"#,
            br#"{"colour":"sky","effect":"glow","css":"x"}"#,
            br#"{"colour":1,"effect":"glow"}"#,
            b"[]",
        ] {
            assert!(parse_style(bad).is_err());
        }
    }

    #[test]
    fn staff_never_carry_a_member_style() {
        let item = UserRef {
            user_id: UserId(uuid::Uuid::from_u128(1)),
            username: doxland_store::Username::parse("qa_admin").unwrap_or_else(|_| unreachable!()),
            rank: Rank::Elite,
            role: Role::Admin,
            style: Some(NameStyle {
                colour: Some(Colour::Frost),
                effect: Effect::Glitch,
            }),
            crew: Some("ink".to_owned()),
            active: true,
        };
        let out = UserRefOut::new(&item);
        assert_eq!(out.style, None);
        assert_eq!(out.role, "admin");
        assert_eq!(out.rank, Some("elite"));
        let json = serde_json::to_value(&out).unwrap_or_default();
        assert_eq!(json["crew"]["tag"], "ink");
    }
}

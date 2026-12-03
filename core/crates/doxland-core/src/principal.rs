use std::sync::{Arc, Mutex};

use doxland_store::{
    IpHash, IpSubject, ModActor, Owner, PasteMeta, PasteStatus, Role, UserId, Username, Visibility,
};
use uuid::Uuid;

use time::OffsetDateTime;

use crate::pages::PageGrant;
use crate::ratelimit::RateState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallerKind {
    Web,
    Scanner,
    Pay,
    Tgbot,
    Cards,
}

impl CallerKind {
    pub fn from_key_id(id: &str) -> Option<CallerKind> {
        let (kind, number) = id.split_once('-')?;
        if number.is_empty() || number.len() > 4 || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        match kind {
            "web" => Some(CallerKind::Web),
            "scanner" => Some(CallerKind::Scanner),
            "pay" => Some(CallerKind::Pay),
            "tgbot" => Some(CallerKind::Tgbot),
            "cards" => Some(CallerKind::Cards),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserPrincipal {
    pub id: UserId,
    pub name: Username,
    pub role: Role,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPrincipal {
    pub key_id: Uuid,
    pub owner: Owner,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Principal {
    Anon,
    User(UserPrincipal),
    Key(KeyPrincipal),
    Scanner,
    Pay,
    Announcer,
    Directory,
    Notifier,
    Cards,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMethod {
    Anonymous,
    ApiKey,
    Session,
    Service,
}

impl AuthMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            AuthMethod::Anonymous => "anonymous",
            AuthMethod::ApiKey => "api_key",
            AuthMethod::Session => "session",
            AuthMethod::Service => "service",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Internal,
    Public,
}

#[derive(Debug, Clone, Default)]
pub struct RateSlot(Arc<Mutex<Option<RateState>>>);

impl RateSlot {
    pub fn record(&self, state: RateState) {
        if let Ok(mut slot) = self.0.lock() {
            let keep = slot
                .as_ref()
                .is_some_and(|held| held.class != state.class && held.remaining < state.remaining);
            if !keep {
                *slot = Some(state);
            }
        }
    }

    pub fn peek(&self) -> Option<RateState> {
        self.0.lock().ok().and_then(|slot| slot.clone())
    }

    pub fn take(&self) -> Option<RateState> {
        self.0.lock().ok().and_then(|mut slot| slot.take())
    }
}

#[derive(Debug, Clone)]
pub struct Origin {
    pub ban: IpHash,
    pub subject: IpSubject,
}

#[derive(Debug, Clone)]
pub struct Ctx {
    pub principal: Principal,
    pub ip: Option<IpHash>,
    pub origin: Option<Origin>,
    pub onion: bool,
    pub surface: Surface,
    pub rate: RateSlot,
    pub page: Option<PageGrant>,
}

impl Ctx {
    pub fn user_id(&self) -> Option<UserId> {
        match &self.principal {
            Principal::User(user) => Some(user.id),
            Principal::Key(key) => Some(key.owner.id),
            Principal::Anon
            | Principal::Scanner
            | Principal::Pay
            | Principal::Announcer
            | Principal::Directory
            | Principal::Notifier
            | Principal::Cards => None,
        }
    }

    pub fn owner(&self) -> Option<Owner> {
        match &self.principal {
            Principal::User(user) => Some(Owner {
                id: user.id,
                name: user.name.clone(),
            }),
            Principal::Key(key) => Some(key.owner.clone()),
            Principal::Anon
            | Principal::Scanner
            | Principal::Pay
            | Principal::Announcer
            | Principal::Directory
            | Principal::Notifier
            | Principal::Cards => None,
        }
    }

    pub fn is_staff(&self) -> bool {
        matches!(&self.principal, Principal::User(user) if matches!(user.role, Role::Moderator | Role::Admin))
    }

    pub fn is_admin(&self) -> bool {
        matches!(&self.principal, Principal::User(user) if user.role == Role::Admin)
    }

    pub fn is_signed_in(&self) -> bool {
        matches!(self.principal, Principal::User(_) | Principal::Key(_))
    }

    pub fn is_anonymous(&self) -> bool {
        matches!(self.principal, Principal::Anon)
    }

    pub fn is_owner(&self, meta: &PasteMeta) -> bool {
        self.user_id().is_some() && meta.owner_id == self.user_id()
    }

    pub fn mod_actor(&self) -> Option<ModActor> {
        match &self.principal {
            Principal::User(user) if matches!(user.role, Role::Moderator | Role::Admin) => {
                Some(ModActor {
                    id: user.id,
                    name: user.name.clone(),
                    role: user.role,
                    bulk_id: None,
                })
            }
            _ => None,
        }
    }

    pub fn api_key(&self) -> Option<Uuid> {
        match &self.principal {
            Principal::Key(key) => Some(key.key_id),
            _ => None,
        }
    }

    pub fn actor_label(&self) -> &'static str {
        match &self.principal {
            Principal::Anon => "anon",
            Principal::User(_) if self.is_staff() => "staff",
            Principal::User(_) => "user",
            Principal::Key(_) => "key",
            Principal::Scanner => "scanner",
            Principal::Pay => "pay",
            Principal::Announcer => "announcer",
            Principal::Directory | Principal::Notifier | Principal::Cards => "service",
        }
    }

    pub fn auth_method(&self) -> AuthMethod {
        match &self.principal {
            Principal::Anon => AuthMethod::Anonymous,
            Principal::Key(_) => AuthMethod::ApiKey,
            Principal::User(_) => AuthMethod::Session,
            Principal::Scanner
            | Principal::Pay
            | Principal::Announcer
            | Principal::Directory
            | Principal::Notifier
            | Principal::Cards => AuthMethod::Service,
        }
    }

    pub fn is_user(&self) -> bool {
        matches!(self.principal, Principal::User(_))
    }

    pub fn viewer(&self, meta: &PasteMeta) -> Viewer {
        let at = OffsetDateTime::now_utc();
        let is_owner = self.is_owner(meta);
        let active = meta.status == PasteStatus::Active;
        let live = active && meta.expires_at.is_none_or(|exp| exp > at);
        let ephemeral = meta.ephemeral();
        let bio = meta.purpose.is_some();
        let v1_encrypted = meta.encrypted && meta.revision_e2e.is_none();
        Viewer {
            is_owner,
            is_staff: self.is_staff(),
            can_delete: meta.status != PasteStatus::Deleted
                && (is_owner || meta.owner_id.is_none()),
            can_comment: self.is_signed_in()
                && active
                && meta.comments_enabled
                && meta.visibility != Visibility::Private
                && !ephemeral,
            can_report: active && !is_owner,
            can_edit: is_owner
                && live
                && !ephemeral
                && !bio
                && !v1_encrypted
                && meta.revision < doxland_store::REVISIONS_MAX,
            can_fork: live && !ephemeral && !bio && !self.is_staff_only_reader(meta),
            can_appeal: is_owner
                && self.is_user()
                && matches!(meta.status, PasteStatus::Hidden | PasteStatus::Removed),
            can_bookmark: self.is_user() && meta.status != PasteStatus::Deleted && !bio,
            bookmarked: false,
            can_collect: self.is_user()
                && live
                && !ephemeral
                && !bio
                && (is_owner || meta.listable()),
            embeddable: embeddable(meta, at),
        }
    }

    fn is_staff_only_reader(&self, meta: &PasteMeta) -> bool {
        !self.is_owner(meta) && self.is_staff() && meta.visibility == Visibility::Private
    }
}

pub fn embeddable(meta: &PasteMeta, at: OffsetDateTime) -> bool {
    meta.status == PasteStatus::Active
        && meta.purpose.is_none()
        && matches!(meta.visibility, Visibility::Public | Visibility::Unlisted)
        && !meta.ephemeral()
        && !meta.encrypted
        && meta.expires_at.is_none_or(|exp| exp > at)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Viewer {
    pub is_owner: bool,
    pub is_staff: bool,
    pub can_delete: bool,
    pub can_comment: bool,
    pub can_report: bool,
    pub can_edit: bool,
    pub can_fork: bool,
    pub can_appeal: bool,
    pub can_bookmark: bool,
    pub bookmarked: bool,
    pub can_collect: bool,
    pub embeddable: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(class: &'static str, remaining: u64) -> RateState {
        RateState {
            class,
            quota: crate::ratelimit::Quota { q: 10, w: 60, b: 5 },
            remaining,
            reset_secs: 1,
        }
    }

    #[test]
    fn the_rate_slot_keeps_the_class_with_the_fewest_requests_left() {
        let slot = RateSlot::default();
        assert!(slot.peek().is_none());
        slot.record(state("list", 4));
        slot.record(state("react", 9));
        assert_eq!(slot.peek().unwrap().class, "list");
        slot.record(state("react", 1));
        assert_eq!(slot.peek().unwrap().class, "react");
        slot.record(state("react", 3));
        assert_eq!(slot.peek().unwrap().remaining, 3);
        assert_eq!(slot.take().unwrap().class, "react");
        assert!(slot.take().is_none());
    }

    #[test]
    fn key_ids_follow_the_pattern() {
        assert_eq!(CallerKind::from_key_id("web-1"), Some(CallerKind::Web));
        assert_eq!(
            CallerKind::from_key_id("scanner-9999"),
            Some(CallerKind::Scanner)
        );
        assert_eq!(CallerKind::from_key_id("pay-1"), Some(CallerKind::Pay));
        assert_eq!(CallerKind::from_key_id("tgbot-12"), Some(CallerKind::Tgbot));
        assert_eq!(CallerKind::from_key_id("cards-1"), Some(CallerKind::Cards));
        assert_eq!(CallerKind::from_key_id("cards-"), None);
        assert_eq!(CallerKind::from_key_id("telegram-1"), None);
        assert_eq!(CallerKind::from_key_id("web-10000"), None);
        assert_eq!(CallerKind::from_key_id("web-"), None);
        assert_eq!(CallerKind::from_key_id("admin-1"), None);
        assert_eq!(CallerKind::from_key_id("web-1a"), None);
        assert_eq!(CallerKind::from_key_id("web-+1"), None);
    }
}

use doxland_store::Role;
use http::Method;

use crate::ratelimit::Class;

pub const PREFIX: &str = "/api/v1";
pub const SESSION_PREFIX: &str = "/internal/v1/api";
pub const VERSION: &str = "1.1.0";

pub const ANON: u8 = 1;
pub const KEY: u8 = 2;
pub const SESSION: u8 = 4;

pub const JSON_BODY_MAX: usize = 64 * 1024;
pub const PASTE_BODY_MAX: usize = 13 * 1024 * 1024;
pub const TRANSPORT_BODY_MAX: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Verb {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
}

impl Verb {
    pub fn method(self) -> Method {
        match self {
            Verb::Get => Method::GET,
            Verb::Head => Method::HEAD,
            Verb::Post => Method::POST,
            Verb::Put => Method::PUT,
            Verb::Patch => Method::PATCH,
            Verb::Delete => Method::DELETE,
        }
    }

    pub fn of(method: &Method) -> Option<Verb> {
        match *method {
            Method::GET => Some(Verb::Get),
            Method::HEAD => Some(Verb::Head),
            Method::POST => Some(Verb::Post),
            Method::PUT => Some(Verb::Put),
            Method::PATCH => Some(Verb::Patch),
            Method::DELETE => Some(Verb::Delete),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Verb::Get => "get",
            Verb::Head => "head",
            Verb::Post => "post",
            Verb::Put => "put",
            Verb::Patch => "patch",
            Verb::Delete => "delete",
        }
    }

    pub const fn bodiless(self) -> bool {
        matches!(self, Verb::Get | Verb::Head | Verb::Delete)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body {
    None,
    Json,
    Paste,
    Transport,
}

impl Body {
    pub const fn cap(self) -> usize {
        match self {
            Body::None => 0,
            Body::Json => JSON_BODY_MAX,
            Body::Paste => PASTE_BODY_MAX,
            Body::Transport => TRANSPORT_BODY_MAX,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paging {
    None,
    Cursor,
    Sequence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Precondition {
    None,
    Optional(&'static str),
    Required(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Pass,
    Json(&'static str),
    Merge {
        forced: &'static str,
        defaults: &'static [&'static str],
    },
    Overlay {
        read: &'static str,
        member: &'static str,
        fields: &'static [&'static str],
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Pass,
    Created,
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wrap {
    pub verb: Verb,
    pub path: &'static str,
    pub body: Shape,
    pub answer: Answer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Native,
    Wrap(Wrap),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sunset {
    pub deprecated_unix: i64,
    pub sunset: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct Op {
    pub id: &'static str,
    pub verb: Verb,
    pub path: &'static str,
    pub tag: &'static str,
    pub auth: u8,
    pub role: Option<Role>,
    pub rate: Class,
    pub idempotent: bool,
    pub handler_idempotency: bool,
    pub handler_rate: bool,
    pub handler_etag: bool,
    pub event_stream: bool,
    pub etag: bool,
    pub precondition: Precondition,
    pub secret: &'static [&'static str],
    pub body: Body,
    pub paging: Paging,
    pub since: &'static str,
    pub sunset: Option<Sunset>,
    pub events: &'static [&'static str],
    pub target: Target,
}

pub const fn op(id: &'static str, verb: Verb, path: &'static str, tag: &'static str) -> Op {
    Op {
        id,
        verb,
        path,
        tag,
        auth: SESSION,
        role: None,
        rate: if verb.bodiless() {
            Class::List
        } else {
            Class::CollectionWrite
        },
        idempotent: false,
        handler_idempotency: false,
        handler_rate: false,
        handler_etag: false,
        event_stream: false,
        etag: false,
        precondition: Precondition::None,
        secret: &[],
        body: if verb.bodiless() {
            Body::None
        } else {
            Body::Json
        },
        paging: Paging::None,
        since: VERSION,
        sunset: None,
        events: &[],
        target: Target::Native,
    }
}

impl Op {
    #[must_use]
    pub const fn auth(mut self, auth: u8) -> Op {
        self.auth = auth;
        self
    }

    #[must_use]
    pub const fn role(mut self, role: Role) -> Op {
        self.role = Some(role);
        self
    }

    #[must_use]
    pub const fn rate(mut self, rate: Class) -> Op {
        self.rate = rate;
        self
    }

    #[must_use]
    pub const fn idempotent(mut self) -> Op {
        self.idempotent = true;
        self
    }

    #[must_use]
    pub const fn handler_idempotency(mut self) -> Op {
        self.idempotent = true;
        self.handler_idempotency = true;
        self
    }

    #[must_use]
    pub const fn event_stream(mut self) -> Op {
        self.event_stream = true;
        self
    }

    #[must_use]
    pub const fn handler_rate(mut self) -> Op {
        self.handler_rate = true;
        self
    }

    #[must_use]
    pub const fn handler_etag(mut self) -> Op {
        self.etag = true;
        self.handler_etag = true;
        self
    }

    #[must_use]
    pub const fn etag(mut self) -> Op {
        self.etag = true;
        self
    }

    #[must_use]
    pub const fn precondition(mut self, precondition: Precondition) -> Op {
        self.precondition = precondition;
        self
    }

    #[must_use]
    pub const fn secret(mut self, members: &'static [&'static str]) -> Op {
        self.secret = members;
        self
    }

    #[must_use]
    pub const fn body(mut self, body: Body) -> Op {
        self.body = body;
        self
    }

    #[must_use]
    pub const fn cursor(mut self) -> Op {
        self.paging = Paging::Cursor;
        self
    }

    #[must_use]
    pub const fn sequence(mut self) -> Op {
        self.paging = Paging::Sequence;
        self
    }

    #[must_use]
    pub const fn since(mut self, since: &'static str) -> Op {
        self.since = since;
        self
    }

    #[must_use]
    pub const fn events(mut self, events: &'static [&'static str]) -> Op {
        self.events = events;
        self
    }

    #[must_use]
    pub const fn wrap(mut self, verb: Verb, path: &'static str) -> Op {
        self.target = Target::Wrap(Wrap {
            verb,
            path,
            body: Shape::Pass,
            answer: Answer::Pass,
        });
        self
    }

    #[must_use]
    pub const fn wrap_json(mut self, verb: Verb, path: &'static str, body: &'static str) -> Op {
        self.target = Target::Wrap(Wrap {
            verb,
            path,
            body: Shape::Json(body),
            answer: Answer::Pass,
        });
        self
    }

    #[must_use]
    pub const fn wrap_merge(
        mut self,
        verb: Verb,
        path: &'static str,
        forced: &'static str,
        defaults: &'static [&'static str],
    ) -> Op {
        self.target = Target::Wrap(Wrap {
            verb,
            path,
            body: Shape::Merge { forced, defaults },
            answer: Answer::Pass,
        });
        self
    }

    #[must_use]
    pub const fn overlay(
        mut self,
        verb: Verb,
        path: &'static str,
        read: &'static str,
        member: &'static str,
        fields: &'static [&'static str],
    ) -> Op {
        self.target = Target::Wrap(Wrap {
            verb,
            path,
            body: Shape::Overlay {
                read,
                member,
                fields,
            },
            answer: Answer::Pass,
        });
        self
    }

    #[must_use]
    pub const fn answer(mut self, answer: Answer) -> Op {
        if let Target::Wrap(mut wrap) = self.target {
            wrap.answer = answer;
            self.target = Target::Wrap(wrap);
        }
        self
    }

    pub fn allows(&self, bit: u8) -> bool {
        self.auth & bit != 0
    }

    pub fn session_path(&self) -> Option<String> {
        self.path
            .strip_prefix(PREFIX)
            .map(|rest| format!("{SESSION_PREFIX}{rest}"))
    }

    pub fn secret_answer(&self) -> bool {
        !self.secret.is_empty()
    }
}

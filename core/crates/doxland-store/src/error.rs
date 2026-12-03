use crate::types::{InvalidValue, Tier, TierRule, TombstoneReason};

pub const UNNAMED: &str = "unnamed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DbKind {
    Unique,
    ForeignKey,
    Check,
    Serialization,
    Lock,
    Deadline,
    Connection,
    Other,
}

impl DbKind {
    pub fn of(error: &sqlx::Error) -> DbKind {
        match error {
            sqlx::Error::PoolTimedOut
            | sqlx::Error::PoolClosed
            | sqlx::Error::Io(_)
            | sqlx::Error::Tls(_)
            | sqlx::Error::WorkerCrashed => DbKind::Connection,
            sqlx::Error::Database(database) => match database.code().as_deref() {
                Some("23505") => DbKind::Unique,
                Some("23503") => DbKind::ForeignKey,
                Some("23514" | "23502" | "23P01") => DbKind::Check,
                Some("40001") => DbKind::Serialization,
                Some("40P01" | "55P03") => DbKind::Lock,
                Some("57014") => DbKind::Deadline,
                Some(code)
                    if code.starts_with("08")
                        || matches!(code, "57P01" | "57P02" | "57P03" | "53300") =>
                {
                    DbKind::Connection
                }
                _ => DbKind::Other,
            },
            _ => DbKind::Other,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            DbKind::Unique => "unique",
            DbKind::ForeignKey => "foreign_key",
            DbKind::Check => "check",
            DbKind::Serialization => "serialization",
            DbKind::Lock => "lock",
            DbKind::Deadline => "deadline",
            DbKind::Connection => "connection",
            DbKind::Other => "other",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("not found")]
    NotFound,
    #[error("gone: {0}")]
    Gone(TombstoneReason),
    #[error("revision removed")]
    RevisionRemoved,
    #[error("request deadline reached")]
    Deadline,
    #[error("conflict: {0}")]
    Conflict(&'static str),
    #[error("blocked content")]
    BlockedContent,
    #[error("limit exceeded: {0}")]
    LimitExceeded(&'static str),
    #[error("tier limit: {rule} for {tier}")]
    TierLimit { rule: TierRule, tier: Tier },
    #[error(transparent)]
    Invalid(#[from] InvalidValue),
    #[error("corrupt blob")]
    CorruptBlob,
    #[error("database error in {op}: {}", kind.label())]
    Database {
        op: &'static str,
        kind: DbKind,
        #[source]
        source: sqlx::Error,
    },
    #[error("key service unavailable")]
    Keys,
    #[error("migration error")]
    Migrate(#[source] sqlx::migrate::MigrateError),
    #[error("blob storage error")]
    Blob(#[source] std::io::Error),
    #[error("refused: {0}")]
    Refused(&'static str),
    #[error("not eligible: {0}")]
    NotEligible(&'static str),
    #[error("invalid field {field}: {code}")]
    Field {
        field: &'static str,
        code: &'static str,
    },
    #[error(transparent)]
    Media(#[from] crate::media::Error),
    #[error(transparent)]
    Dm(#[from] crate::dm::Error),
    #[error(transparent)]
    Crew(#[from] crate::crews::Error),
    #[error(transparent)]
    Live(#[from] crate::live::Error),
    #[error(transparent)]
    Style(#[from] crate::styles::Error),
    #[error(transparent)]
    Friend(#[from] crate::friends::Error),
    #[error(transparent)]
    Group(#[from] crate::groups::Error),
}

impl StoreError {
    pub fn database(op: &'static str, source: sqlx::Error) -> StoreError {
        StoreError::Database {
            op,
            kind: DbKind::of(&source),
            source,
        }
    }

    #[must_use]
    pub fn named(self, name: &'static str) -> StoreError {
        match self {
            StoreError::Database {
                op: UNNAMED,
                kind,
                source,
            } => StoreError::Database {
                op: name,
                kind,
                source,
            },
            other => other,
        }
    }

    pub fn op(&self) -> Option<&'static str> {
        match self {
            StoreError::Database { op, .. } => Some(op),
            _ => None,
        }
    }

    pub fn db_kind(&self) -> Option<DbKind> {
        match self {
            StoreError::Database { kind, .. } => Some(*kind),
            _ => None,
        }
    }

    pub fn sql(&self) -> Option<&sqlx::Error> {
        match self {
            StoreError::Database { source, .. } => Some(source),
            _ => None,
        }
    }

    pub fn sqlstate(&self) -> Option<String> {
        self.sql()
            .and_then(sqlx::Error::as_database_error)
            .and_then(sqlx::error::DatabaseError::code)
            .map(|code| code.chars().take(5).collect())
    }

    pub fn kind(&self) -> &'static str {
        match self {
            StoreError::NotFound => "not_found",
            StoreError::Gone(_) => "gone",
            StoreError::RevisionRemoved => "revision_removed",
            StoreError::Deadline => "deadline",
            StoreError::Conflict(_) => "conflict",
            StoreError::BlockedContent => "blocked_content",
            StoreError::LimitExceeded(_) => "limit",
            StoreError::TierLimit { .. } => "tier_limit",
            StoreError::Invalid(_) => "invalid",
            StoreError::CorruptBlob => "corrupt_blob",
            StoreError::Database {
                source: sqlx::Error::PoolTimedOut,
                ..
            } => "pool_timeout",
            StoreError::Database {
                source: sqlx::Error::Io(_),
                ..
            } => "database_io",
            StoreError::Database { kind, .. } => match kind {
                DbKind::Deadline => "statement_timeout",
                DbKind::Unique => "database_unique",
                DbKind::ForeignKey => "database_foreign_key",
                DbKind::Check => "database_check",
                DbKind::Serialization => "database_serialization",
                DbKind::Lock => "database_lock",
                DbKind::Connection => "database_connection",
                DbKind::Other => "database",
            },
            StoreError::Keys => "keys",
            StoreError::Migrate(_) => "migrate",
            StoreError::Blob(_) => "blob",
            StoreError::Refused(_)
            | StoreError::Crew(_)
            | StoreError::Dm(_)
            | StoreError::Live(_)
            | StoreError::Style(_)
            | StoreError::Friend(_)
            | StoreError::Group(_) => "refused",
            StoreError::NotEligible(_) => "not_eligible",
            StoreError::Field { .. } => "field",
            StoreError::Media(error) => error.code(),
        }
    }
}

pub type StoreResult<T> = Result<T, StoreError>;

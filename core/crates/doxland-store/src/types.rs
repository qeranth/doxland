use std::fmt;

use rand::RngExt;
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

pub const PASTE_ID_LEN: usize = 12;
pub const TITLE_MAX_CHARS: usize = 120;
pub const CONTENT_MAX_BYTES: usize = 2 * 1024 * 1024;
pub const COMMENT_MAX_CHARS: usize = 2000;
pub const REPORT_DETAILS_MAX_CHARS: usize = 1000;
pub const REASON_MAX_CHARS: usize = 500;
pub const API_KEY_NAME_MAX_CHARS: usize = 64;
pub const MAX_ACTIVE_API_KEYS: i64 = 10;
pub const PAGE_LIMIT_MAX: u32 = 100;
pub const INLINE_BLOB_MAX: usize = 64 * 1024;
pub const SEARCH_TEXT_MAX_CHARS: usize = 65_536;
pub const TOMBSTONE_RETENTION: Duration = Duration::days(30);
pub const REMOVED_RETENTION: Duration = Duration::days(30);
pub const CREATOR_IP_RETENTION: Duration = Duration::days(7);
pub const SEARCH_LIMIT_MAX: u32 = 50;
pub const SEARCH_TERMS_MAX: usize = 8;
pub const JOB_MAX_ATTEMPTS_DEFAULT: i32 = 8;
pub const JOB_RETRY_DELAY_MAX: std::time::Duration = std::time::Duration::from_mins(10);
pub const JOB_LEASE_MAX: std::time::Duration = std::time::Duration::from_hours(1);
pub const REVISIONS_MAX: i32 = 100;
pub const REVISION_MESSAGE_MAX_CHARS: usize = 200;
pub const E2E_OBJECT_MAX_BYTES: usize = 4096;
pub const E2E_OBJECT_MAX_DEPTH: usize = 4;
pub const MAX_VIEWS_LIMIT: i32 = 1000;
pub const GRACE_WINDOW: Duration = Duration::seconds(60);
pub const COLLECTIONS_MAX: i64 = 100;
pub const COLLECTION_ITEMS_MAX: i64 = 500;
pub const COLLECTION_PAGE_SIZE: u32 = 50;
pub const COLLECTION_PAGES_MAX: u32 = 10;
pub const COLLECTION_DESCRIPTION_MAX_CHARS: usize = 1000;
pub const COLLECTION_NOTE_MAX_CHARS: usize = 200;
pub const BOOKMARKS_MAX: i64 = 1000;
pub const TRENDING_MAX: u32 = 100;
pub const UNIQUES_PER_DAY_MAX: i32 = 500;
pub const UNIQUES_ENTRIES_MAX: usize = 100_000;
pub const APPEAL_REASON_MIN_CHARS: usize = 10;
pub const APPEAL_REASON_MAX_CHARS: usize = 2000;
pub const DECISION_NOTE_MAX_CHARS: usize = 1000;
pub const NOTE_BODY_MAX_CHARS: usize = 2000;
pub const ERASE_BATCH_MAX: u32 = 2000;
pub const ENCRYPTED_COMMENTS_MAX: i64 = 10_000;
pub const COMMENT_ENVELOPE_MIN_CHARS: usize = 491;
pub const COMMENT_ENVELOPE_MAX_CHARS: usize = 11_072;
pub const ENVELOPE_ID_CHARS: usize = 43;

const BASE62: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

struct Redacted;

impl fmt::Debug for Redacted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

macro_rules! debug_redacted {
    ($name:ident { $($shown:ident),* $(,)? } { $($hidden:ident),* $(,)? }) => {
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($name))
                    $(.field(stringify!($shown), &self.$shown))*
                    $(.field(stringify!($hidden), &Redacted))*
                    .finish()
            }
        }
    };
}

fn base62_id() -> String {
    let mut rng = rand::rng();
    let mut out = String::with_capacity(PASTE_ID_LEN);
    while out.len() < PASTE_ID_LEN {
        let byte: u8 = rng.random();
        if byte < 248 {
            out.push(char::from(BASE62[usize::from(byte % 62)]));
        }
    }
    out
}

fn is_base62_id(value: &str) -> bool {
    value.len() == PASTE_ID_LEN && value.bytes().all(|b| b.is_ascii_alphanumeric())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("invalid {0}")]
pub struct InvalidValue(pub &'static str);

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PasteId(String);

impl PasteId {
    pub fn generate() -> PasteId {
        PasteId(base62_id())
    }

    pub fn parse(value: &str) -> Result<PasteId, InvalidValue> {
        if is_base62_id(value) {
            Ok(PasteId(value.to_owned()))
        } else {
            Err(InvalidValue("paste id"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PasteId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for PasteId {
    type Error = InvalidValue;

    fn try_from(value: String) -> Result<PasteId, InvalidValue> {
        PasteId::parse(&value)
    }
}

impl From<PasteId> for String {
    fn from(value: PasteId) -> String {
        value.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CollectionId(String);

impl CollectionId {
    pub fn generate() -> CollectionId {
        CollectionId(base62_id())
    }

    pub fn parse(value: &str) -> Result<CollectionId, InvalidValue> {
        if is_base62_id(value) {
            Ok(CollectionId(value.to_owned()))
        } else {
            Err(InvalidValue("collection id"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CollectionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for CollectionId {
    type Error = InvalidValue;

    fn try_from(value: String) -> Result<CollectionId, InvalidValue> {
        CollectionId::parse(&value)
    }
}

impl From<CollectionId> for String {
    fn from(value: CollectionId) -> String {
        value.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UserId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Username(String);

impl Username {
    pub fn parse(value: &str) -> Result<Username, InvalidValue> {
        let ok = (3..=24).contains(&value.len())
            && value
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if ok {
            Ok(Username(value.to_owned()))
        } else {
            Err(InvalidValue("username"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Username {
    type Error = InvalidValue;

    fn try_from(value: String) -> Result<Username, InvalidValue> {
        Username::parse(&value)
    }
}

impl From<Username> for String {
    fn from(value: Username) -> String {
        value.0
    }
}

macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident, $what:literal, { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename = $text)] $variant),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $text),+
                }
            }

            pub fn parse(value: &str) -> Result<$name, InvalidValue> {
                match value {
                    $($text => Ok($name::$variant),)+
                    _ => Err(InvalidValue($what)),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

string_enum!(Role, "role", { User => "user", Moderator => "moderator", Admin => "admin" });
string_enum!(Visibility, "visibility", { Public => "public", Unlisted => "unlisted", Private => "private", Crew => "crew" });
string_enum!(PasteStatus, "paste status", { Active => "active", Hidden => "hidden", Removed => "removed", Deleted => "deleted" });
string_enum!(TombstoneReason, "tombstone reason", {
    Expired => "expired",
    Burned => "burned",
    Owner => "owner",
    Token => "token",
    Purged => "purged",
    ViewLimit => "view_limit",
    Crew => "crew",
});
string_enum!(RevisionChange, "revision change", {
    Created => "created",
    Title => "title",
    Content => "content",
    Syntax => "syntax",
    Display => "display",
    Visibility => "visibility",
    Expiry => "expiry",
});
string_enum!(Display, "display", { Auto => "auto", Text => "text", Code => "code" });
string_enum!(Kind, "kind", {
    Text => "text",
    Code => "code",
    Mixed => "mixed",
    Data => "data",
    Log => "log",
    Diff => "diff",
    Markdown => "markdown",
    Art => "art",
});
string_enum!(Lang, "language", {
    Ar => "ar",
    Bn => "bn",
    Cs => "cs",
    De => "de",
    En => "en",
    Es => "es",
    Fa => "fa",
    Fil => "fil",
    Fr => "fr",
    Hi => "hi",
    Id => "id",
    It => "it",
    Ja => "ja",
    Ko => "ko",
    Ms => "ms",
    Nl => "nl",
    Pl => "pl",
    PtBr => "pt-BR",
    Ro => "ro",
    Ru => "ru",
    Sw => "sw",
    Th => "th",
    Tr => "tr",
    Uk => "uk",
    Ur => "ur",
    Vi => "vi",
    ZhCn => "zh-CN",
    Und => "und",
});
string_enum!(Script, "script", {
    Latn => "Latn",
    Cyrl => "Cyrl",
    Grek => "Grek",
    Armn => "Armn",
    Hebr => "Hebr",
    Arab => "Arab",
    Deva => "Deva",
    Beng => "Beng",
    Guru => "Guru",
    Gujr => "Gujr",
    Taml => "Taml",
    Telu => "Telu",
    Knda => "Knda",
    Mlym => "Mlym",
    Sinh => "Sinh",
    Thai => "Thai",
    Laoo => "Laoo",
    Khmr => "Khmr",
    Mymr => "Mymr",
    Geor => "Geor",
    Ethi => "Ethi",
    Hang => "Hang",
    Hani => "Hani",
    Jpan => "Jpan",
    Zyyy => "Zyyy",
    Zzzz => "Zzzz",
});
string_enum!(Dir, "direction", { Ltr => "ltr", Rtl => "rtl" });
string_enum!(LineEndings, "line endings", { Lf => "lf", Crlf => "crlf", Mixed => "mixed", None => "none" });
string_enum!(Degraded, "degraded", { Size => "size", Budget => "budget", Time => "time", Spans => "spans" });
string_enum!(SearchConfig, "search config", {
    Simple => "simple",
    Arabic => "arabic",
    Dutch => "dutch",
    English => "english",
    French => "french",
    German => "german",
    Hindi => "hindi",
    Indonesian => "indonesian",
    Italian => "italian",
    Portuguese => "portuguese",
    Romanian => "romanian",
    Russian => "russian",
    Spanish => "spanish",
    Turkish => "turkish",
});
string_enum!(CollectionStatus, "collection status", { Active => "active", Hidden => "hidden" });
string_enum!(CollectionModAction, "collection moderation action", {
    Hide => "hide",
    Restore => "restore",
    Remove => "remove",
});
string_enum!(AppealStatus, "appeal status", {
    Open => "open",
    Granted => "granted",
    Denied => "denied",
    Closed => "closed",
});
string_enum!(AppealDecision, "appeal decision", { Grant => "grant", Deny => "deny" });
string_enum!(Expiry, "expiry", {
    Never => "never",
    TenMinutes => "10m",
    OneHour => "1h",
    OneDay => "1d",
    OneWeek => "1w",
    OneMonth => "1M",
    OneYear => "1y",
});
string_enum!(CommentStatus, "comment status", { Visible => "visible", Hidden => "hidden" });
string_enum!(ReportReason, "report reason", {
    Spam => "spam",
    Malware => "malware",
    Phishing => "phishing",
    PersonalData => "personal_data",
    Copyright => "copyright",
    Harassment => "harassment",
    Illegal => "illegal",
    Other => "other",
    Impersonation => "impersonation",
    Inappropriate => "inappropriate",
    Targeting => "targeting",
});
string_enum!(ReportStatus, "report status", { Open => "open", Resolved => "resolved", Dismissed => "dismissed" });
string_enum!(FlagType, "flag type", {
    SecretLeak => "secret_leak",
    MaliciousLink => "malicious_link",
    Spam => "spam",
    PersonalData => "personal_data",
    BlockedHashMatch => "blocked_hash_match",
});
string_enum!(Severity, "severity", { Low => "low", Medium => "medium", High => "high", Critical => "critical" });
string_enum!(FlagStatus, "flag status", { Open => "open", Confirmed => "confirmed", Dismissed => "dismissed" });
string_enum!(HashKind, "hash kind", { Exact => "exact", Normalized => "normalized" });
string_enum!(EventType, "event type", {
    PasteCreated => "paste.created",
    PasteDeleted => "paste.deleted",
    PasteUpdated => "paste.updated",
    PhotoCreated => "photo.created",
});
string_enum!(PasteModAction, "paste moderation action", {
    Hide => "hide",
    Remove => "remove",
    Restore => "restore",
    Purge => "purge",
});
string_enum!(CommentModAction, "comment moderation action", {
    Hide => "hide",
    Delete => "delete",
    Restore => "restore",
});
string_enum!(SearchMode, "search mode", { Fts => "fts", Fuzzy => "fuzzy" });
string_enum!(JobState, "job state", {
    Queued => "queued",
    Running => "running",
    Done => "done",
    Dead => "dead",
});
string_enum!(Rank, "rank", { None => "none", Rich => "rich", Elite => "elite" });
string_enum!(Tier, "tier", { Guest => "guest", User => "user", Rich => "rich", Elite => "elite" });
string_enum!(Purpose, "purpose", { Bio => "bio", Banner => "banner" });
string_enum!(TierRule, "tier rule", {
    Content => "content",
    Expiry => "expiry",
    Revisions => "revisions",
    Collections => "collections",
    Items => "items",
    Bio => "bio",
    Pins => "pins",
});
string_enum!(FeedCause, "feed cause", {
    Created => "created",
    Edited => "edited",
    Status => "status",
    Deleted => "deleted",
    Flag => "flag",
    Verdict => "verdict",
    Report => "report",
    Suppression => "suppression",
    Photo => "photo",
    Rank => "rank",
    Ban => "ban",
    Restriction => "restriction",
});
string_enum!(VerdictOutcome, "verdict outcome", {
    Clean => "clean",
    Flagged => "flagged",
    Incomplete => "incomplete",
});
string_enum!(VerdictState, "verdict state", {
    Clean => "clean",
    Flagged => "flagged",
    Incomplete => "incomplete",
    Pending => "pending",
});
string_enum!(ScanFamily, "scan family", {
    Secret => "secret",
    Link => "link",
    Spam => "spam",
    Pii => "pii",
    Title => "title",
});
string_enum!(BioState, "bio state", {
    None => "none",
    Pending => "pending",
    Shown => "shown",
    Held => "held",
    Hidden => "hidden",
});

pub const BIO_MAX_CHARS: usize = 500;
pub const PINS_MAX: usize = 5;
pub const RANK_LOOKUP_MAX: usize = 500;
pub const FACTS_MAX: usize = 100;
pub const FEED_LIMIT_MAX: u32 = 500;
pub const RECENT_WINDOW: Duration = Duration::hours(48);
pub const FEED_RETENTION: Duration = Duration::days(7);
pub const VERDICT_RETENTION: Duration = Duration::days(30);
pub const RESTRICTION_MIN_DURATION: Duration = Duration::minutes(1);
pub const VERDICT_FINDINGS_MAX: i16 = 1000;
pub const BLOCKING_FLAGS: [FlagType; 5] = [
    FlagType::PersonalData,
    FlagType::SecretLeak,
    FlagType::MaliciousLink,
    FlagType::Spam,
    FlagType::BlockedHashMatch,
];
pub const SEVERE_REPORTS: [ReportReason; 4] = [
    ReportReason::PersonalData,
    ReportReason::Illegal,
    ReportReason::Malware,
    ReportReason::Phishing,
];

const GUEST_EXPIRIES: &[Expiry] = &[
    Expiry::TenMinutes,
    Expiry::OneHour,
    Expiry::OneDay,
    Expiry::OneWeek,
    Expiry::OneMonth,
];
const USER_EXPIRIES: &[Expiry] = &[
    Expiry::TenMinutes,
    Expiry::OneHour,
    Expiry::OneDay,
    Expiry::OneWeek,
    Expiry::OneMonth,
    Expiry::OneYear,
];
const PAID_EXPIRIES: &[Expiry] = &[
    Expiry::TenMinutes,
    Expiry::OneHour,
    Expiry::OneDay,
    Expiry::OneWeek,
    Expiry::OneMonth,
    Expiry::OneYear,
    Expiry::Never,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TierCaps {
    pub tier: Tier,
    pub content_bytes: usize,
    pub expiries: &'static [Expiry],
    pub default_expiry: Expiry,
    pub revisions: i32,
    pub collections: i64,
    pub collection_items: i64,
    pub bio_chars: usize,
    pub pins: usize,
}

pub const TIERS: [TierCaps; 4] = [
    TierCaps {
        tier: Tier::Guest,
        content_bytes: 512 * 1024,
        expiries: GUEST_EXPIRIES,
        default_expiry: Expiry::OneMonth,
        revisions: 0,
        collections: 0,
        collection_items: 0,
        bio_chars: 0,
        pins: 0,
    },
    TierCaps {
        tier: Tier::User,
        content_bytes: 1024 * 1024,
        expiries: USER_EXPIRIES,
        default_expiry: Expiry::OneYear,
        revisions: 20,
        collections: 20,
        collection_items: 100,
        bio_chars: 0,
        pins: 0,
    },
    TierCaps {
        tier: Tier::Rich,
        content_bytes: 1536 * 1024,
        expiries: PAID_EXPIRIES,
        default_expiry: Expiry::Never,
        revisions: 50,
        collections: 50,
        collection_items: 250,
        bio_chars: 0,
        pins: 0,
    },
    TierCaps {
        tier: Tier::Elite,
        content_bytes: CONTENT_MAX_BYTES,
        expiries: PAID_EXPIRIES,
        default_expiry: Expiry::Never,
        revisions: REVISIONS_MAX,
        collections: COLLECTIONS_MAX,
        collection_items: COLLECTION_ITEMS_MAX,
        bio_chars: BIO_MAX_CHARS,
        pins: PINS_MAX,
    },
];

impl Rank {
    pub fn tier(self) -> Tier {
        match self {
            Rank::None => Tier::User,
            Rank::Rich => Tier::Rich,
            Rank::Elite => Tier::Elite,
        }
    }

    pub fn shown(self) -> Option<Rank> {
        (self != Rank::None).then_some(self)
    }
}

impl Tier {
    pub fn caps(self) -> &'static TierCaps {
        match self {
            Tier::Guest => &TIERS[0],
            Tier::User => &TIERS[1],
            Tier::Rich => &TIERS[2],
            Tier::Elite => &TIERS[3],
        }
    }

    pub fn paid(self) -> bool {
        matches!(self, Tier::Rich | Tier::Elite)
    }
}

impl TierCaps {
    pub fn offers(&self, expiry: Expiry) -> bool {
        self.expiries.contains(&expiry)
    }

    pub fn allows_expiry(&self, expires_at: Option<OffsetDateTime>, now: OffsetDateTime) -> bool {
        match expires_at {
            None => self.offers(Expiry::Never),
            Some(at) => self
                .expiries
                .iter()
                .filter_map(|expiry| expiry.duration())
                .max()
                .is_some_and(|longest| at <= now.saturating_add(longest)),
        }
    }
}

impl VerdictOutcome {
    pub fn consistent(self, findings: i16, families: &[ScanFamily]) -> bool {
        let complete = ScanFamily::ALL
            .iter()
            .all(|family| families.contains(family));
        match self {
            VerdictOutcome::Clean => findings == 0 && complete,
            VerdictOutcome::Flagged => findings > 0,
            VerdictOutcome::Incomplete => findings == 0 && !complete,
        }
    }
}

impl Expiry {
    pub fn duration(self) -> Option<Duration> {
        match self {
            Expiry::Never => None,
            Expiry::TenMinutes => Some(Duration::minutes(10)),
            Expiry::OneHour => Some(Duration::hours(1)),
            Expiry::OneDay => Some(Duration::days(1)),
            Expiry::OneWeek => Some(Duration::weeks(1)),
            Expiry::OneMonth => Some(Duration::days(30)),
            Expiry::OneYear => Some(Duration::days(365)),
        }
    }

    pub fn expires_at(self, now: OffsetDateTime) -> Option<OffsetDateTime> {
        self.duration().map(|d| now.saturating_add(d))
    }
}

impl Visibility {
    pub fn rank(self) -> u8 {
        match self {
            Visibility::Private | Visibility::Crew => 0,
            Visibility::Unlisted => 1,
            Visibility::Public => 2,
        }
    }
}

impl RevisionRemover {
    pub fn as_str(self) -> &'static str {
        match self {
            RevisionRemover::Owner(_) => "owner",
            RevisionRemover::Staff => "staff",
        }
    }
}

impl NoteTarget {
    pub fn type_str(&self) -> &'static str {
        match self {
            NoteTarget::Paste(_) => "paste",
            NoteTarget::User(_) => "user",
            NoteTarget::Collection(_) => "collection",
        }
    }

    pub fn id_string(&self) -> String {
        match self {
            NoteTarget::Paste(id) => id.as_str().to_owned(),
            NoteTarget::User(id) => id.0.hyphenated().to_string(),
            NoteTarget::Collection(id) => id.as_str().to_owned(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlobHash(pub [u8; 32]);

impl BlobHash {
    pub fn of(bytes: &[u8]) -> BlobHash {
        BlobHash(*blake3::hash(bytes).as_bytes())
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    pub fn from_hex(value: &str) -> Result<BlobHash, InvalidValue> {
        let mut out = [0u8; 32];
        if value.len() != 64
            || !value
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(InvalidValue("blob hash"));
        }
        hex::decode_to_slice(value, &mut out).map_err(|_| InvalidValue("blob hash"))?;
        Ok(BlobHash(out))
    }
}

impl fmt::Debug for BlobHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BlobHash({})", self.to_hex())
    }
}

pub fn normalized_content_hash(content: &str) -> BlobHash {
    BlobHash::of(normalized_content(content).as_bytes())
}

pub fn normalized_content(content: &str) -> String {
    let unified = content.replace("\r\n", "\n").replace('\r', "\n");
    let composed: String = unified.nfc().collect();
    let lines: Vec<&str> = composed
        .split('\n')
        .map(|line| line.trim_end_matches([' ', '\t']))
        .collect();
    let start = lines.iter().position(|l| !l.is_empty());
    let end = lines.iter().rposition(|l| !l.is_empty());
    match (start, end) {
        (Some(s), Some(e)) => lines[s..=e].join("\n"),
        _ => String::new(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct IpHash(pub [u8; 16]);

impl IpHash {
    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    pub fn from_hex(value: &str) -> Result<IpHash, InvalidValue> {
        let mut out = [0u8; 16];
        if value.len() != 32
            || !value
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(InvalidValue("ip hash"));
        }
        hex::decode_to_slice(value, &mut out).map_err(|_| InvalidValue("ip hash"))?;
        Ok(IpHash(out))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct IpSubject(String);

impl IpSubject {
    pub fn new(subject: String) -> IpSubject {
        IpSubject(subject)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for IpSubject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IpSubject(..)")
    }
}

impl fmt::Debug for IpHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "IpHash({})", self.to_hex())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TokenHash(pub [u8; 32]);

impl fmt::Debug for TokenHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TokenHash(..)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub id: UserId,
    pub name: Username,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModActor {
    pub id: UserId,
    pub name: Username,
    pub role: Role,
    pub bulk_id: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkRef {
    pub paste_id: PasteId,
    pub revision: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForkSource {
    pub live: bool,
    pub listable: bool,
    pub owner_id: Option<UserId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntelStats {
    pub bytes: u32,
    pub chars: u32,
    pub words: u32,
    pub lines: u32,
    pub cjk_chars: u32,
    pub reading_seconds: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntelObservations {
    pub bom: bool,
    pub line_endings: LineEndings,
    pub final_newline: bool,
    pub tabs: u32,
    pub trailing_spaces: u32,
    pub invisible: u32,
    pub invisible_line: Option<u32>,
    pub bidi: u32,
    pub bidi_line: Option<u32>,
    pub controls: u32,
    pub controls_line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntelRow {
    pub engine: u16,
    pub kind: Kind,
    pub confidence: u8,
    pub lang: Lang,
    pub lang_confidence: u8,
    pub script: Script,
    pub dir: Dir,
    pub code_lang: String,
    pub stats: IntelStats,
    pub observations: IntelObservations,
    pub degraded: Option<Degraded>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntelChange {
    Keep,
    Set(IntelRow),
    Clear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntelApply {
    Applied,
    Stale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BacklogCursor {
    pub engine: u16,
    pub created_at: OffsetDateTime,
    pub paste_id: PasteId,
}

#[derive(Clone, PartialEq, Eq)]
pub struct BacklogItem {
    pub paste_id: PasteId,
    pub blob_hash: BlobHash,
    pub title: String,
    pub engine: u16,
    pub created_at: OffsetDateTime,
}

impl BacklogItem {
    pub fn cursor(&self) -> BacklogCursor {
        BacklogCursor {
            engine: self.engine,
            created_at: self.created_at,
            paste_id: self.paste_id.clone(),
        }
    }
}

debug_redacted!(BacklogItem { paste_id, blob_hash, engine, created_at } { title });

#[derive(Clone)]
pub struct NewPaste {
    pub id: PasteId,
    pub owner: Option<Owner>,
    pub title: String,
    pub syntax: String,
    pub display: Display,
    pub intel: Option<IntelRow>,
    pub search_config: SearchConfig,
    pub visibility: Visibility,
    pub expires_at: Option<OffsetDateTime>,
    pub burn_after_read: bool,
    pub encrypted: bool,
    pub comments_enabled: bool,
    pub content: String,
    pub delete_token_hash: Option<TokenHash>,
    pub creator_ip_hash: Option<IpHash>,
    pub creator_ip: Option<IpSubject>,
    pub creator_api_key: Option<Uuid>,
    pub searchable: bool,
    pub syntax_detected: bool,
    pub forked_from: Option<ForkRef>,
    pub max_views: Option<i32>,
    pub e2e: Option<serde_json::Map<String, serde_json::Value>>,
    pub photos: Option<crate::media::PhotoInput>,
    pub crew: Option<crate::crews::CrewBinding>,
}

impl fmt::Debug for NewPaste {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewPaste")
            .field("id", &self.id)
            .field("owner", &self.owner)
            .field("syntax", &self.syntax)
            .field("syntax_detected", &self.syntax_detected)
            .field("display", &self.display)
            .field("intel", &self.intel)
            .field("search_config", &self.search_config)
            .field("visibility", &self.visibility)
            .field("expires_at", &self.expires_at)
            .field("burn_after_read", &self.burn_after_read)
            .field("max_views", &self.max_views)
            .field("encrypted", &self.encrypted)
            .field("has_e2e", &self.e2e.is_some())
            .field("comments_enabled", &self.comments_enabled)
            .field("content_len", &self.content.len())
            .field("searchable", &self.searchable)
            .field("forked_from", &self.forked_from)
            .field("photos", &self.photos)
            .field("crew", &self.crew)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct PasteMeta {
    pub id: PasteId,
    pub owner_id: Option<UserId>,
    pub owner_name: Option<Username>,
    pub title: String,
    pub syntax: String,
    pub display: Display,
    pub kind: Option<Kind>,
    pub lang: Option<Lang>,
    pub dir: Option<Dir>,
    pub visibility: Visibility,
    pub status: PasteStatus,
    pub tombstone_reason: Option<TombstoneReason>,
    pub encrypted: bool,
    pub burn_after_read: bool,
    pub has_password: bool,
    pub comments_enabled: bool,
    pub size_bytes: i32,
    pub line_count: i32,
    pub views: i64,
    pub comment_count: i32,
    pub pinned: bool,
    pub blob_hash: Option<BlobHash>,
    pub created_at: OffsetDateTime,
    pub expires_at: Option<OffsetDateTime>,
    pub status_changed_at: Option<OffsetDateTime>,
    pub revision: i32,
    pub updated_at: Option<OffsetDateTime>,
    pub revision_changes: Vec<RevisionChange>,
    pub revision_message: String,
    pub revision_e2e: Option<serde_json::Map<String, serde_json::Value>>,
    pub syntax_detected: bool,
    pub forked_from: Option<ForkRef>,
    pub fork_source: Option<ForkSource>,
    pub max_views: Option<i32>,
    pub views_consumed: i32,
    pub consumed_at: Option<OffsetDateTime>,
    pub purpose: Option<Purpose>,
    pub e2e_root: Option<[u8; 32]>,
    pub photo_count: i16,
}

impl PasteMeta {
    pub fn ephemeral(&self) -> bool {
        self.burn_after_read || self.max_views.is_some()
    }

    pub fn views_left(&self) -> Option<i32> {
        self.max_views.map(|max| {
            if self.consumed_at.is_some() {
                0
            } else {
                (max - self.views_consumed).max(0)
            }
        })
    }

    pub fn listable(&self) -> bool {
        self.status == PasteStatus::Active
            && self.visibility == Visibility::Public
            && self.consumed_at.is_none()
    }

    pub fn current_time(&self) -> OffsetDateTime {
        self.updated_at.unwrap_or(self.created_at)
    }
}

impl fmt::Debug for PasteMeta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasteMeta")
            .field("id", &self.id)
            .field("owner_id", &self.owner_id)
            .field("owner_name", &self.owner_name)
            .field("syntax", &self.syntax)
            .field("display", &self.display)
            .field("kind", &self.kind)
            .field("lang", &self.lang)
            .field("dir", &self.dir)
            .field("visibility", &self.visibility)
            .field("status", &self.status)
            .field("tombstone_reason", &self.tombstone_reason)
            .field("encrypted", &self.encrypted)
            .field("burn_after_read", &self.burn_after_read)
            .field("comments_enabled", &self.comments_enabled)
            .field("size_bytes", &self.size_bytes)
            .field("line_count", &self.line_count)
            .field("views", &self.views)
            .field("comment_count", &self.comment_count)
            .field("pinned", &self.pinned)
            .field("blob_hash", &self.blob_hash)
            .field("created_at", &self.created_at)
            .field("expires_at", &self.expires_at)
            .field("status_changed_at", &self.status_changed_at)
            .field("revision", &self.revision)
            .field("updated_at", &self.updated_at)
            .field("revision_changes", &self.revision_changes)
            .field("has_e2e", &self.revision_e2e.is_some())
            .field("syntax_detected", &self.syntax_detected)
            .field("forked_from", &self.forked_from)
            .field("fork_source", &self.fork_source)
            .field("max_views", &self.max_views)
            .field("views_consumed", &self.views_consumed)
            .field("consumed_at", &self.consumed_at)
            .field("purpose", &self.purpose)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub struct PasteSecrets {
    pub delete_token_hash: Option<TokenHash>,
    pub creator_ip_hash: Option<IpHash>,
}

impl fmt::Debug for PasteSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasteSecrets")
            .field("has_delete_token", &self.delete_token_hash.is_some())
            .field("has_creator_ip", &self.creator_ip_hash.is_some())
            .finish()
    }
}

#[derive(Clone)]
pub struct PasteContent {
    pub meta: PasteMeta,
    pub content: String,
}

impl fmt::Debug for PasteContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasteContent")
            .field("meta", &self.meta)
            .field("content_len", &self.content.len())
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct BlobData {
    pub content: String,
    pub frame: Vec<u8>,
}

impl fmt::Debug for BlobData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BlobData")
            .field("content_len", &self.content.len())
            .field("frame_len", &self.frame.len())
            .finish()
    }
}

#[derive(Clone)]
pub struct PasteBlob {
    pub meta: PasteMeta,
    pub content: String,
    pub frame: Vec<u8>,
}

impl fmt::Debug for PasteBlob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasteBlob")
            .field("meta", &self.meta)
            .field("content_len", &self.content.len())
            .field("frame_len", &self.frame.len())
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyset {
    pub at: OffsetDateTime,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRequest {
    pub after: Option<Keyset>,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next: Option<Keyset>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeqPageRequest {
    pub before: Option<i64>,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeqPage<T> {
    pub items: Vec<T>,
    pub next_before: Option<i64>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct CommentEnvelope {
    pub armored: String,
    pub revision_id: String,
}

debug_redacted!(CommentEnvelope {} { armored, revision_id });

#[derive(Clone, PartialEq, Eq)]
pub struct NewComment {
    pub paste_id: PasteId,
    pub author: Owner,
    pub body: String,
    pub ip_hash: Option<IpHash>,
    pub envelope: Option<CommentEnvelope>,
}

debug_redacted!(NewComment { paste_id, author, ip_hash } { body, envelope });

#[derive(Clone, PartialEq, Eq)]
pub struct Comment {
    pub id: Uuid,
    pub paste_id: PasteId,
    pub author_id: UserId,
    pub author_name: Username,
    pub body: String,
    pub envelope: Option<String>,
    pub status: CommentStatus,
    pub created_at: OffsetDateTime,
}

debug_redacted!(Comment { id, paste_id, author_id, author_name, status, created_at } { body, envelope });

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportTarget {
    Paste(PasteId),
    Comment(Uuid),
    Collection(CollectionId),
    User(UserId),
    Photo(PasteId, [u8; 16]),
    Conversation(Uuid),
    Crew(Uuid),
    Group(Uuid),
}

impl ReportTarget {
    pub const KINDS: [&'static str; 8] = [
        "paste",
        "comment",
        "collection",
        "user",
        "photo",
        "message",
        "crew",
        "group",
    ];

    pub fn kind(&self) -> &'static str {
        match self {
            ReportTarget::Paste(_) => "paste",
            ReportTarget::Comment(_) => "comment",
            ReportTarget::Collection(_) => "collection",
            ReportTarget::User(_) => "user",
            ReportTarget::Photo(..) => "photo",
            ReportTarget::Conversation(_) => "message",
            ReportTarget::Crew(_) => "crew",
            ReportTarget::Group(_) => "group",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ReviewTokenInput {
    pub report_id: Uuid,
    pub token: zeroize::Zeroizing<Vec<u8>>,
}

debug_redacted!(ReviewTokenInput { report_id } { token });

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reporter {
    User(UserId),
    Anonymous(IpHash),
}

#[derive(Clone, PartialEq, Eq)]
pub struct NewReport {
    pub target: ReportTarget,
    pub reason: ReportReason,
    pub details: String,
    pub reporter: Reporter,
    pub review_token: Option<ReviewTokenInput>,
}

debug_redacted!(NewReport { target, reason, reporter, review_token } { details });

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub id: Uuid,
    pub target: ReportTarget,
    pub paste_id: Option<PasteId>,
    pub collection_id: Option<CollectionId>,
    pub reason: ReportReason,
    pub details: String,
    pub reporter_id: Option<UserId>,
    pub status: ReportStatus,
    pub created_at: OffsetDateTime,
    pub resolved_at: Option<OffsetDateTime>,
    pub resolved_by: Option<UserId>,
    pub resolution_note: Option<String>,
    pub has_review_token: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewScanFlag {
    pub paste_id: PasteId,
    pub blob_hash: BlobHash,
    pub flag_type: FlagType,
    pub severity: Severity,
    pub detector: String,
    pub summary: String,
    pub evidence: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScanFlag {
    pub id: Uuid,
    pub paste_id: PasteId,
    pub blob_hash: BlobHash,
    pub flag_type: FlagType,
    pub severity: Severity,
    pub detector: String,
    pub summary: String,
    pub evidence: serde_json::Value,
    pub status: FlagStatus,
    pub created_at: OffsetDateTime,
    pub resolved_at: Option<OffsetDateTime>,
    pub resolved_by: Option<UserId>,
    pub resolution_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FlagInsert {
    Created(ScanFlag),
    Duplicate(ScanFlag),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBlockedHash {
    pub kind: HashKind,
    pub hash: BlobHash,
    pub reason: String,
    pub source_paste: Option<PasteId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockedHash {
    pub id: Uuid,
    pub kind: HashKind,
    pub hash: BlobHash,
    pub reason: String,
    pub source_paste: Option<PasteId>,
    pub created_by: UserId,
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewApiKey {
    pub owner: Owner,
    pub name: String,
    pub key_hash: TokenHash,
    pub prefix: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiKey {
    pub id: Uuid,
    pub owner_id: UserId,
    pub owner_name: Username,
    pub name: String,
    pub prefix: String,
    pub created_at: OffsetDateTime,
    pub last_used_at: Option<OffsetDateTime>,
    pub revoked_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BanSubject {
    User(UserId),
    Ip(IpHash),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBan {
    pub subject: BanSubject,
    pub reason: String,
    pub expires_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ban {
    pub id: Uuid,
    pub subject: BanSubject,
    pub reason: String,
    pub created_by: UserId,
    pub created_at: OffsetDateTime,
    pub expires_at: Option<OffsetDateTime>,
    pub lifted_at: Option<OffsetDateTime>,
    pub lifted_by: Option<UserId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutboxEvent {
    pub id: i64,
    pub event_type: EventType,
    pub paste_id: PasteId,
    pub payload: serde_json::Value,
    pub created_at: OffsetDateTime,
    pub traceparent: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditEntry {
    pub seq: i64,
    pub at: OffsetDateTime,
    pub actor_id: UserId,
    pub actor_name: Username,
    pub actor_role: Role,
    pub action: String,
    pub target_type: String,
    pub target_id: String,
    pub reason: String,
    pub details: serde_json::Value,
    pub prev_hash: [u8; 32],
    pub hash: [u8; 32],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditVerification {
    pub ok: bool,
    pub checked: i64,
    pub first_bad_seq: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RetentionReport {
    pub expired: u64,
    pub removed_purged: u64,
    pub tombstones_deleted: u64,
    pub creator_ips_cleared: u64,
    pub outbox_deleted: u64,
    pub reports_deleted: u64,
    pub flags_deleted: u64,
    pub view_days_deleted: u64,
    pub idempotency_keys_deleted: u64,
    pub jobs_deleted: u64,
    pub comment_counts_fixed: u64,
    pub consumed: u64,
    pub uniques_deleted: u64,
    pub stats_deleted: u64,
    pub notes_deleted: u64,
    pub review_tokens_cleared: u64,
    pub intel_stale: u64,
    pub channel_feed_deleted: u64,
    pub verdicts_deleted: u64,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BlobGcReport {
    pub blobs_deleted: u64,
    pub orphan_files_deleted: u64,
    pub bytes_freed: u64,
    pub refcounts_fixed: u64,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PublicStats {
    pub active_pastes: i64,
    pub pastes_last_24h: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModStats {
    pub active_pastes: i64,
    pub pastes_last_24h: i64,
    pub hidden_pastes: i64,
    pub removed_pastes: i64,
    pub open_reports: i64,
    pub open_flags: i64,
    pub active_bans: i64,
    pub blocked_hashes: i64,
    pub open_appeals: i64,
    pub hidden_collections: i64,
    pub channel_restrictions: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PoolStats {
    pub size: u32,
    pub idle: u32,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ScanTarget {
    pub paste_id: PasteId,
    pub revision: i32,
    pub blob_hash: BlobHash,
    pub status: PasteStatus,
    pub visibility: Visibility,
    pub encrypted: bool,
    pub kind: Option<Kind>,
    pub title: String,
    pub title_tag: [u8; 32],
    pub content_tag: [u8; 32],
    pub content: String,
}

impl fmt::Debug for ScanTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScanTarget")
            .field("paste_id", &self.paste_id)
            .field("revision", &self.revision)
            .field("blob_hash", &self.blob_hash)
            .field("status", &self.status)
            .field("visibility", &self.visibility)
            .field("encrypted", &self.encrypted)
            .field("kind", &self.kind)
            .field("title_len", &self.title.len())
            .field("title_tag", &hex::encode(self.title_tag))
            .field("content_tag", &hex::encode(self.content_tag))
            .field("content_len", &self.content.len())
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchKeyset {
    pub mode: SearchMode,
    pub as_of: OffsetDateTime,
    pub score: f64,
    pub at: OffsetDateTime,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchPageRequest {
    pub after: Option<SearchKeyset>,
    pub limit: u32,
    pub as_of: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub meta: PasteMeta,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchPage {
    pub mode: SearchMode,
    pub as_of: OffsetDateTime,
    pub terms: Vec<String>,
    pub items: Vec<SearchHit>,
    pub next: Option<SearchKeyset>,
}

#[derive(Clone, PartialEq)]
pub struct IdempotencyRecord {
    pub fingerprint: [u8; 32],
    pub paste_id: PasteId,
    pub response: serde_json::Value,
    pub token_box: Option<[u8; 32]>,
    pub created_at: OffsetDateTime,
}

impl fmt::Debug for IdempotencyRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdempotencyRecord")
            .field("paste_id", &self.paste_id)
            .field("has_token_box", &self.token_box.is_some())
            .field("created_at", &self.created_at)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq)]
pub struct NewIdempotency {
    pub fingerprint: [u8; 32],
    pub paste_id: PasteId,
    pub response: serde_json::Value,
    pub token_box: Option<[u8; 32]>,
}

impl fmt::Debug for NewIdempotency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewIdempotency")
            .field("paste_id", &self.paste_id)
            .field("has_token_box", &self.token_box.is_some())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq)]
pub struct NewJob {
    pub kind: String,
    pub dedupe_key: Option<String>,
    pub payload: serde_json::Value,
    pub max_attempts: i32,
    pub run_at: Option<OffsetDateTime>,
}

impl fmt::Debug for NewJob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewJob")
            .field("kind", &self.kind)
            .field("dedupe_key", &self.dedupe_key)
            .field("max_attempts", &self.max_attempts)
            .field("run_at", &self.run_at)
            .finish_non_exhaustive()
    }
}

impl NewJob {
    pub fn new(kind: &str) -> NewJob {
        NewJob {
            kind: kind.to_owned(),
            dedupe_key: None,
            payload: serde_json::Value::Object(serde_json::Map::new()),
            max_attempts: JOB_MAX_ATTEMPTS_DEFAULT,
            run_at: None,
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct ClaimedJob {
    pub id: i64,
    pub kind: String,
    pub payload: serde_json::Value,
    pub attempts: i32,
    pub max_attempts: i32,
    pub run_at: OffsetDateTime,
    pub lease_until: OffsetDateTime,
    pub claimed_at: OffsetDateTime,
    pub lease: std::time::Duration,
}

impl fmt::Debug for ClaimedJob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClaimedJob")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("attempts", &self.attempts)
            .field("max_attempts", &self.max_attempts)
            .field("run_at", &self.run_at)
            .field("lease_until", &self.lease_until)
            .field("lease", &self.lease)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: i64,
    pub kind: String,
    pub state: JobState,
    pub attempts: i32,
    pub max_attempts: i32,
    pub run_at: OffsetDateTime,
    pub last_error: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    pub finished_at: Option<OffsetDateTime>,
    pub lease_until: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReapReport {
    pub requeued: u64,
    pub dead: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PendingRequests {
    pub friend_requests: i64,
    pub crew_requests: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScheduleTick {
    pub kinds: Vec<String>,
    pub next_due: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Completion {
    Done,
    Requeued,
    LeaseLost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    Queued,
    Rerun,
    Pending,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobSignal {
    Claim,
    Wake(String),
    Reconnected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobCount {
    pub kind: String,
    pub state: JobState,
    pub count: i64,
}

#[derive(Clone, PartialEq, Eq)]
pub struct PasteEdit {
    pub paste_id: PasteId,
    pub owner: UserId,
    pub base_revision: i32,
    pub title: Option<String>,
    pub content: Option<String>,
    pub syntax: Option<(String, bool)>,
    pub display: Option<Display>,
    pub intel: IntelChange,
    pub search_config: SearchConfig,
    pub visibility: Option<Visibility>,
    pub expires_at: Option<Option<OffsetDateTime>>,
    pub message: String,
    pub e2e: Option<serde_json::Map<String, serde_json::Value>>,
    pub photos: Option<crate::media::PhotoInput>,
    pub crew_entry: Option<(i32, Vec<u8>, i32)>,
}

impl fmt::Debug for PasteEdit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasteEdit")
            .field("paste_id", &self.paste_id)
            .field("owner", &self.owner)
            .field("base_revision", &self.base_revision)
            .field("has_title", &self.title.is_some())
            .field("content_len", &self.content.as_ref().map(String::len))
            .field("syntax", &self.syntax)
            .field("display", &self.display)
            .field("intel", &self.intel)
            .field("search_config", &self.search_config)
            .field("visibility", &self.visibility)
            .field("expires_at", &self.expires_at)
            .field("has_e2e", &self.e2e.is_some())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevisionRemover {
    Owner(UserId),
    Staff,
}

#[derive(Clone, PartialEq, Eq)]
pub struct RevisionMeta {
    pub paste_id: PasteId,
    pub rev: i32,
    pub current: bool,
    pub blob_hash: Option<BlobHash>,
    pub title: String,
    pub syntax: String,
    pub syntax_detected: bool,
    pub display: Display,
    pub visibility: Visibility,
    pub expires_at: Option<OffsetDateTime>,
    pub size_bytes: i32,
    pub line_count: i32,
    pub changes: Vec<RevisionChange>,
    pub message: String,
    pub e2e: Option<serde_json::Map<String, serde_json::Value>>,
    pub created_at: OffsetDateTime,
    pub superseded_at: Option<OffsetDateTime>,
    pub removed: Option<(OffsetDateTime, RevisionRemover)>,
}

debug_redacted!(RevisionMeta {
    paste_id, rev, current, blob_hash, syntax, syntax_detected, display, visibility, expires_at,
    size_bytes, line_count, changes, created_at, superseded_at, removed,
} { title, message, e2e });

#[derive(Clone)]
pub struct RevisionContent {
    pub paste: PasteMeta,
    pub revision: RevisionMeta,
    pub content: std::sync::Arc<str>,
    pub frame: bytes::Bytes,
}

impl fmt::Debug for RevisionContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RevisionContent")
            .field("paste", &self.paste)
            .field("revision", &self.revision)
            .field("content_len", &self.content.len())
            .field("frame_len", &self.frame.len())
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct Consumption {
    pub content: PasteContent,
    pub unit: i32,
    pub last: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Collection {
    pub id: CollectionId,
    pub owner_id: UserId,
    pub owner_name: Username,
    pub title: String,
    pub description: String,
    pub visibility: Visibility,
    pub status: CollectionStatus,
    pub items: i32,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    pub status_changed_at: Option<OffsetDateTime>,
}

debug_redacted!(Collection {
    id, owner_id, owner_name, visibility, status, items, created_at, updated_at, status_changed_at,
} { title, description });

#[derive(Clone, PartialEq, Eq)]
pub struct NewCollection {
    pub id: CollectionId,
    pub owner_id: UserId,
    pub owner_name: Username,
    pub title: String,
    pub description: String,
    pub visibility: Visibility,
}

debug_redacted!(NewCollection { id, owner_id, owner_name, visibility } { title, description });

#[derive(Clone, PartialEq, Eq)]
pub struct CollectionUpdate {
    pub title: String,
    pub description: String,
    pub visibility: Visibility,
}

debug_redacted!(CollectionUpdate { visibility } { title, description });

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemView {
    Manage,
    Public,
}

#[derive(Clone, PartialEq, Eq)]
pub struct CollectionEntry {
    pub position: i32,
    pub note: String,
    pub added_at: OffsetDateTime,
    pub paste: PasteMeta,
}

debug_redacted!(CollectionEntry { position, added_at, paste } { note });

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionPage {
    pub collection: Collection,
    pub entries: Vec<CollectionEntry>,
    pub page: u32,
    pub pages: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub paste: PasteMeta,
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrendingItem {
    pub rank: i16,
    pub score: f64,
    pub uniques: i32,
    pub paste: PasteMeta,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrendingPage {
    pub computed_at: Option<OffsetDateTime>,
    pub items: Vec<TrendingItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrendingReport {
    pub candidates: u64,
    pub ranked: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StatsRollup {
    pub days: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicStatsV2 {
    pub days: Vec<(time::Date, i32)>,
    pub syntaxes: Vec<(String, i64)>,
    pub kinds: Vec<(Kind, i64)>,
    pub kinds_pending: i64,
    pub active_pastes: i64,
    pub public_pastes: i64,
    pub pastes_last_24h: i64,
    pub pastes_30d: i64,
    pub collections: i64,
    pub computed_at: OffsetDateTime,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Appeal {
    pub id: Uuid,
    pub paste_id: PasteId,
    pub owner_id: UserId,
    pub owner_name: Username,
    pub against_status: PasteStatus,
    pub against_changed_at: OffsetDateTime,
    pub reason: String,
    pub status: AppealStatus,
    pub created_at: OffsetDateTime,
    pub decided_at: Option<OffsetDateTime>,
    pub decided_by: Option<UserId>,
    pub decided_by_name: Option<Username>,
    pub decision_note: String,
}

debug_redacted!(Appeal {
    id, paste_id, owner_id, owner_name, against_status, against_changed_at, status, created_at,
    decided_at, decided_by, decided_by_name,
} { reason, decision_note });

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteTarget {
    Paste(PasteId),
    User(UserId),
    Collection(CollectionId),
}

#[derive(Clone, PartialEq, Eq)]
pub struct ModNote {
    pub id: Uuid,
    pub target: NoteTarget,
    pub author_id: UserId,
    pub author_name: Username,
    pub body: String,
    pub created_at: OffsetDateTime,
}

debug_redacted!(ModNote { id, target, author_id, author_name, created_at } { body });

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountSummary {
    pub pastes: i64,
    pub saved: i64,
    pub collections: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EraseReport {
    pub pastes_deleted: u64,
    pub pastes_left: u64,
    pub comments_deleted: u64,
    pub collections_deleted: u64,
    pub bookmarks_deleted: u64,
    pub appeals_closed: u64,
    pub api_keys_revoked: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RankPush {
    pub user: UserId,
    pub rank: Rank,
    pub version: i64,
    pub changed_at: OffsetDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RankApply {
    pub applied: bool,
    pub version: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewVerdict {
    pub paste_id: PasteId,
    pub revision: i32,
    pub blob_hash: BlobHash,
    pub title_tag: [u8; 32],
    pub ruleset: String,
    pub outcome: VerdictOutcome,
    pub findings: i16,
    pub families: Vec<ScanFamily>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerdictStored {
    pub current: bool,
    pub announced: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedSubject {
    Paste(PasteId),
    User(UserId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedItem {
    pub seq: i64,
    pub subject: FeedSubject,
    pub cause: FeedCause,
    pub at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedPage {
    pub items: Vec<FeedItem>,
    pub tail: i64,
    pub gap: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactsAuthor {
    pub user_id: UserId,
    pub username: Username,
    pub rank: Rank,
    pub banned: bool,
    pub restricted: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct FactsPaste {
    pub status: PasteStatus,
    pub visibility: Visibility,
    pub encrypted: bool,
    pub has_password: bool,
    pub burn_after_read: bool,
    pub max_views: Option<i32>,
    pub purpose: Option<Purpose>,
    pub created_at: OffsetDateTime,
    pub expires_at: Option<OffsetDateTime>,
    pub revision: i32,
    pub title: String,
    pub kind: Option<Kind>,
    pub lang: Option<Lang>,
    pub line_count: Option<i32>,
    pub size_bytes: Option<i32>,
    pub author: Option<FactsAuthor>,
    pub creator_ip_hash: Option<IpHash>,
    pub verdict: VerdictState,
    pub blocking_flags: Vec<FlagType>,
    pub open_reports: i64,
    pub severe_reports: i64,
    pub suppressed: bool,
}

debug_redacted!(FactsPaste {
    status, visibility, encrypted, has_password, burn_after_read, max_views, purpose, created_at,
    expires_at, revision, kind, lang, line_count, size_bytes, author, verdict, blocking_flags,
    open_reports, severe_reports, suppressed,
} { title, creator_ip_hash });

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnounceFacts {
    pub paste_id: PasteId,
    pub paste: Option<FactsPaste>,
    pub photos: PhotoFacts,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PhotoFacts {
    pub public: i16,
    pub held: i16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentPaste {
    pub paste_id: PasteId,
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restriction {
    pub id: Uuid,
    pub user_id: UserId,
    pub reason: String,
    pub created_by: UserId,
    pub created_at: OffsetDateTime,
    pub expires_at: Option<OffsetDateTime>,
    pub lifted_at: Option<OffsetDateTime>,
    pub lifted_by: Option<UserId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRestriction {
    pub user_id: UserId,
    pub reason: String,
    pub expires_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelState {
    pub suppressed: bool,
    pub verdict: Option<VerdictState>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BioResult {
    pub paste: PasteMeta,
    pub state: BioState,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Bio {
    pub text: String,
    pub paste_id: PasteId,
    pub updated_at: OffsetDateTime,
}

debug_redacted!(Bio { paste_id, updated_at } { text });

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub user_id: UserId,
    pub rank: Rank,
    pub bio: Option<Bio>,
    pub bio_state: BioState,
    pub pins: Vec<PasteMeta>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct NewBio {
    pub owner: Owner,
    pub content: String,
    pub creator_ip_hash: Option<IpHash>,
}

debug_redacted!(NewBio { owner, creator_ip_hash } { content });

pub const VAULT_ENTRY_LEN: usize = 631;

#[derive(Clone, PartialEq, Eq)]
pub struct VaultEntry {
    pub version: i32,
    pub entry: Vec<u8>,
}

impl fmt::Debug for VaultEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultEntry")
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

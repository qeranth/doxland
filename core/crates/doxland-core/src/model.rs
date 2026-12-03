use doxland_store::{
    ApiKey, Appeal, AuditEntry, Ban, BanSubject, BlockedHash, ChannelState, Collection, Comment,
    IntelStats, Job, ModNote, PasteMeta, PublicStatsV2, Purpose, Report, ReportTarget, Restriction,
    RevisionChange, RevisionMeta, ScanFlag, UserId,
};
use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::principal::Ctx;
use crate::ranks::Ranks;
use crate::styles::UserRefOut;
use crate::timefmt::{ser, ser_micros, ser_opt};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Seer {
    pub user: Option<UserId>,
    pub staff: bool,
}

impl Seer {
    pub fn of(ctx: &Ctx) -> Seer {
        Seer {
            user: ctx.user_id(),
            staff: ctx.is_staff(),
        }
    }

    pub fn reveals_fork(self, meta: &PasteMeta) -> bool {
        let Some(source) = meta.fork_source else {
            return false;
        };
        let related = self
            .user
            .is_some_and(|user| source.owner_id == Some(user) || meta.owner_id == Some(user));
        source.live && (source.listable || related || self.staff)
    }

    pub fn reveals_intel(self, meta: &PasteMeta) -> bool {
        !meta.ephemeral() || self.staff || self.user.is_some_and(|user| meta.owner_id == Some(user))
    }

    pub fn syntax(self, meta: &PasteMeta) -> (&str, bool) {
        if meta.syntax_detected && !self.reveals_intel(meta) {
            ("text", false)
        } else {
            (&meta.syntax, meta.syntax_detected)
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ForkOut<'a> {
    paste_id: Option<&'a str>,
    revision: Option<i32>,
}

fn fork_out(meta: &PasteMeta, seer: Seer) -> Option<ForkOut<'_>> {
    let fork = meta.forked_from.as_ref()?;
    Some(if seer.reveals_fork(meta) {
        ForkOut {
            paste_id: Some(fork.paste_id.as_str()),
            revision: Some(fork.revision),
        }
    } else {
        ForkOut {
            paste_id: None,
            revision: None,
        }
    })
}

fn changes(meta: &PasteMeta) -> Vec<&'static str> {
    ordered_changes(&meta.revision_changes)
}

pub fn ordered_changes(changes: &[RevisionChange]) -> Vec<&'static str> {
    RevisionChange::ALL
        .iter()
        .filter(|change| changes.contains(change))
        .map(|change| change.as_str())
        .collect()
}

#[derive(Debug, Serialize)]
struct Round3<'a> {
    revision: i32,
    #[serde(serialize_with = "ser_opt")]
    updated_at: Option<OffsetDateTime>,
    revision_changes: Vec<&'static str>,
    revision_message: &'a str,
    syntax_detected: bool,
    forked_from: Option<ForkOut<'a>>,
    max_views: Option<i32>,
    views_left: Option<i32>,
    consumed: bool,
    e2e: Option<&'a Map<String, Value>>,
}

impl<'a> Round3<'a> {
    fn new(meta: &'a PasteMeta, seer: Seer) -> Round3<'a> {
        Round3 {
            revision: meta.revision,
            updated_at: meta.updated_at,
            revision_changes: changes(meta),
            revision_message: &meta.revision_message,
            syntax_detected: seer.syntax(meta).1,
            forked_from: fork_out(meta, seer),
            max_views: meta.max_views,
            views_left: meta.views_left(),
            consumed: meta.consumed_at.is_some(),
            e2e: meta.revision_e2e.as_ref().filter(|_| meta.encrypted),
        }
    }
}

#[derive(Debug, Serialize)]
struct Round4 {
    display: &'static str,
    kind: Option<&'static str>,
    lang: Option<&'static str>,
    dir: Option<&'static str>,
}

impl Round4 {
    fn new(meta: &PasteMeta, seer: Seer) -> Round4 {
        let shown = seer.reveals_intel(meta);
        Round4 {
            display: meta.display.as_str(),
            kind: meta.kind.filter(|_| shown).map(doxland_store::Kind::as_str),
            lang: meta.lang.filter(|_| shown).map(doxland_store::Lang::as_str),
            dir: meta.dir.filter(|_| shown).map(doxland_store::Dir::as_str),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ChannelOut {
    suppressed: bool,
    verdict: Option<&'static str>,
}

impl ChannelOut {
    pub fn new(state: ChannelState) -> ChannelOut {
        ChannelOut {
            suppressed: state.suppressed,
            verdict: state.verdict.map(doxland_store::VerdictState::as_str),
        }
    }
}

#[derive(Debug, Serialize)]
struct Round5 {
    owner_rank: Option<&'static str>,
    purpose: Option<&'static str>,
}

impl Round5 {
    fn new(meta: &PasteMeta, ranks: &Ranks) -> Round5 {
        Round5 {
            owner_rank: ranks.of(meta.owner_id),
            purpose: meta.purpose.map(Purpose::as_str),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct PasteOut<'a> {
    id: &'a str,
    title: &'a str,
    owner_id: Option<Uuid>,
    owner_name: Option<&'a str>,
    syntax: &'a str,
    visibility: &'static str,
    status: &'static str,
    tombstone_reason: Option<&'static str>,
    encrypted: bool,
    burn_after_read: bool,
    has_password: bool,
    comments_enabled: bool,
    size_bytes: i32,
    line_count: i32,
    views: i64,
    comment_count: i32,
    photo_count: i16,
    owner_ref: Option<UserRefOut>,
    pinned: bool,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
    #[serde(serialize_with = "ser_opt")]
    expires_at: Option<OffsetDateTime>,
    #[serde(serialize_with = "ser_opt")]
    status_changed_at: Option<OffsetDateTime>,
    #[serde(flatten)]
    round3: Round3<'a>,
    #[serde(flatten)]
    round4: Round4,
    #[serde(flatten)]
    round5: Round5,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    staff: Option<StaffOut<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel: Option<ChannelOut>,
}

#[derive(Debug, Serialize)]
struct StaffOut<'a> {
    blob_hash: Option<String>,
    has_creator_ip: bool,
    forked_from_id: Option<&'a str>,
    forked_from_rev: Option<i32>,
}

impl<'a> PasteOut<'a> {
    pub fn new(meta: &'a PasteMeta, ranks: &Ranks) -> PasteOut<'a> {
        PasteOut::seen(meta, Seer::default(), ranks)
    }

    pub fn seen(meta: &'a PasteMeta, seer: Seer, ranks: &Ranks) -> PasteOut<'a> {
        PasteOut {
            id: meta.id.as_str(),
            title: &meta.title,
            owner_id: meta.owner_id.map(|id| id.0),
            owner_name: meta
                .owner_name
                .as_ref()
                .map(doxland_store::Username::as_str),
            syntax: seer.syntax(meta).0,
            visibility: meta.visibility.as_str(),
            status: meta.status.as_str(),
            tombstone_reason: meta
                .tombstone_reason
                .map(doxland_store::TombstoneReason::as_str),
            encrypted: meta.encrypted,
            burn_after_read: meta.burn_after_read,
            has_password: false,
            comments_enabled: meta.comments_enabled,
            size_bytes: meta.size_bytes,
            line_count: meta.line_count,
            views: meta.views,
            comment_count: meta.comment_count,
            photo_count: meta.photo_count,
            owner_ref: ranks.user_ref(meta.owner_id).cloned(),
            pinned: meta.pinned,
            created_at: meta.created_at,
            expires_at: meta.expires_at,
            status_changed_at: meta.status_changed_at,
            round3: Round3::new(meta, seer),
            round4: Round4::new(meta, seer),
            round5: Round5::new(meta, ranks),
            staff: None,
            channel: None,
        }
    }

    pub fn of(meta: &'a PasteMeta, ctx: &Ctx, ranks: &Ranks) -> PasteOut<'a> {
        PasteOut::seen(meta, Seer::of(ctx), ranks)
    }

    #[must_use]
    pub fn with_channel(mut self, state: ChannelState) -> PasteOut<'a> {
        self.channel = Some(ChannelOut::new(state));
        self
    }

    pub fn staff(meta: &'a PasteMeta, has_creator_ip: bool, ranks: &Ranks) -> PasteOut<'a> {
        let mut out = PasteOut::seen(
            meta,
            Seer {
                user: None,
                staff: true,
            },
            ranks,
        );
        out.staff = Some(StaffOut {
            blob_hash: meta.blob_hash.map(|hash| hash.to_hex()),
            has_creator_ip,
            forked_from_id: meta.forked_from.as_ref().map(|fork| fork.paste_id.as_str()),
            forked_from_rev: meta.forked_from.as_ref().map(|fork| fork.revision),
        });
        out
    }
}

#[derive(Debug, Serialize)]
pub struct PublicPasteOut<'a> {
    id: &'a str,
    title: &'a str,
    author: Option<&'a str>,
    syntax: &'a str,
    visibility: &'static str,
    encrypted: bool,
    burn_after_read: bool,
    has_password: bool,
    comments_enabled: bool,
    size_bytes: i32,
    line_count: i32,
    views: i64,
    comment_count: i32,
    photo_count: i16,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
    #[serde(serialize_with = "ser_opt")]
    expires_at: Option<OffsetDateTime>,
    url: String,
    raw_url: String,
    #[serde(flatten)]
    round3: Round3<'a>,
    #[serde(flatten)]
    round4: Round4,
    author_rank: Option<&'static str>,
    reactions: Option<CountsOut<'a>>,
}

impl<'a> PublicPasteOut<'a> {
    #[must_use]
    pub fn with_reactions(
        mut self,
        counts: &'a doxland_store::social::Counts,
    ) -> PublicPasteOut<'a> {
        self.reactions = Some(CountsOut(counts));
        self
    }

    pub fn new(meta: &'a PasteMeta, base_url: &str, ranks: &Ranks) -> PublicPasteOut<'a> {
        PublicPasteOut::seen(meta, base_url, Seer::default(), ranks)
    }

    pub fn of(meta: &'a PasteMeta, base_url: &str, ctx: &Ctx, ranks: &Ranks) -> PublicPasteOut<'a> {
        PublicPasteOut::seen(meta, base_url, Seer::of(ctx), ranks)
    }

    pub fn seen(
        meta: &'a PasteMeta,
        base_url: &str,
        seer: Seer,
        ranks: &Ranks,
    ) -> PublicPasteOut<'a> {
        PublicPasteOut {
            id: meta.id.as_str(),
            title: &meta.title,
            author: meta
                .owner_name
                .as_ref()
                .map(doxland_store::Username::as_str),
            syntax: seer.syntax(meta).0,
            visibility: meta.visibility.as_str(),
            encrypted: meta.encrypted,
            burn_after_read: meta.burn_after_read,
            has_password: false,
            comments_enabled: meta.comments_enabled,
            size_bytes: meta.size_bytes,
            line_count: meta.line_count,
            views: meta.views,
            comment_count: meta.comment_count,
            photo_count: meta.photo_count,
            created_at: meta.created_at,
            expires_at: meta.expires_at,
            url: format!("{base_url}/p/{}", meta.id),
            raw_url: format!("{base_url}/raw/{}", meta.id),
            round3: Round3::new(meta, seer),
            round4: Round4::new(meta, seer),
            author_rank: ranks.of(meta.owner_id),
            reactions: None,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct CommentOut<'a> {
    id: Uuid,
    paste_id: &'a str,
    author_id: Uuid,
    author_name: &'a str,
    author_rank: Option<&'static str>,
    author_ref: Option<UserRefOut>,
    body: &'a str,
    envelope: Option<&'a str>,
    status: &'static str,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
}

impl<'a> CommentOut<'a> {
    pub fn new(comment: &'a Comment, ranks: &Ranks) -> CommentOut<'a> {
        CommentOut {
            id: comment.id,
            paste_id: comment.paste_id.as_str(),
            author_id: comment.author_id.0,
            author_name: comment.author_name.as_str(),
            author_rank: ranks.of(Some(comment.author_id)),
            author_ref: ranks.user_ref(Some(comment.author_id)).cloned(),
            body: &comment.body,
            envelope: comment.envelope.as_deref(),
            status: comment.status.as_str(),
            created_at: comment.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ReportOut<'a> {
    id: Uuid,
    paste_id: Option<&'a str>,
    comment_id: Option<Uuid>,
    collection_id: Option<&'a str>,
    reason: &'static str,
    details: &'a str,
    reporter_id: Option<Uuid>,
    anonymous: bool,
    status: &'static str,
    has_review_token: bool,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
    #[serde(serialize_with = "ser_opt")]
    resolved_at: Option<OffsetDateTime>,
    resolved_by: Option<Uuid>,
    resolution_note: Option<&'a str>,
    target: &'static str,
    target_user_id: Option<Uuid>,
    att_id: Option<String>,
    conv_id: Option<Uuid>,
    crew_id: Option<Uuid>,
    group_id: Option<String>,
}

impl<'a> ReportOut<'a> {
    pub fn new(report: &'a Report) -> ReportOut<'a> {
        ReportOut {
            id: report.id,
            paste_id: report.paste_id.as_ref().map(doxland_store::PasteId::as_str),
            comment_id: match report.target {
                ReportTarget::Comment(id) => Some(id),
                _ => None,
            },
            collection_id: report
                .collection_id
                .as_ref()
                .map(doxland_store::CollectionId::as_str),
            reason: report.reason.as_str(),
            details: &report.details,
            reporter_id: report.reporter_id.map(|id| id.0),
            anonymous: report.reporter_id.is_none(),
            status: report.status.as_str(),
            has_review_token: report.has_review_token,
            created_at: report.created_at,
            resolved_at: report.resolved_at,
            resolved_by: report.resolved_by.map(|id| id.0),
            resolution_note: report.resolution_note.as_deref(),
            target: report.target.kind(),
            target_user_id: match report.target {
                ReportTarget::User(user) => Some(user.0),
                _ => None,
            },
            att_id: match &report.target {
                ReportTarget::Photo(_, att) => Some(doxland_store::media::att_id_hex(att)),
                _ => None,
            },
            conv_id: match report.target {
                ReportTarget::Conversation(conv) => Some(conv),
                _ => None,
            },
            crew_id: match report.target {
                ReportTarget::Crew(crew) => Some(crew),
                _ => None,
            },
            group_id: match report.target {
                ReportTarget::Group(group) => Some(crate::groups::gid_text(group)),
                _ => None,
            },
        }
    }
}

#[derive(Debug, Serialize)]
pub struct FlagOut<'a> {
    id: Uuid,
    paste_id: &'a str,
    blob_hash: String,
    flag_type: &'static str,
    severity: &'static str,
    detector: &'a str,
    summary: &'a str,
    evidence: &'a serde_json::Value,
    status: &'static str,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
    #[serde(serialize_with = "ser_opt")]
    resolved_at: Option<OffsetDateTime>,
    resolved_by: Option<Uuid>,
    resolution_note: Option<&'a str>,
}

impl<'a> FlagOut<'a> {
    pub fn new(flag: &'a ScanFlag) -> FlagOut<'a> {
        FlagOut {
            id: flag.id,
            paste_id: flag.paste_id.as_str(),
            blob_hash: flag.blob_hash.to_hex(),
            flag_type: flag.flag_type.as_str(),
            severity: flag.severity.as_str(),
            detector: &flag.detector,
            summary: &flag.summary,
            evidence: &flag.evidence,
            status: flag.status.as_str(),
            created_at: flag.created_at,
            resolved_at: flag.resolved_at,
            resolved_by: flag.resolved_by.map(|id| id.0),
            resolution_note: flag.resolution_note.as_deref(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct BlockedOut<'a> {
    id: Uuid,
    kind: &'static str,
    hash: String,
    reason: &'a str,
    source_paste: Option<&'a str>,
    created_by: Uuid,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
}

impl<'a> BlockedOut<'a> {
    pub fn new(entry: &'a BlockedHash) -> BlockedOut<'a> {
        BlockedOut {
            id: entry.id,
            kind: entry.kind.as_str(),
            hash: entry.hash.to_hex(),
            reason: &entry.reason,
            source_paste: entry
                .source_paste
                .as_ref()
                .map(doxland_store::PasteId::as_str),
            created_by: entry.created_by.0,
            created_at: entry.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct BanOut<'a> {
    id: Uuid,
    kind: &'static str,
    subject: String,
    reason: &'a str,
    created_by: Uuid,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
    #[serde(serialize_with = "ser_opt")]
    expires_at: Option<OffsetDateTime>,
    #[serde(serialize_with = "ser_opt")]
    lifted_at: Option<OffsetDateTime>,
    lifted_by: Option<Uuid>,
}

impl<'a> BanOut<'a> {
    pub fn new(ban: &'a Ban) -> BanOut<'a> {
        let (kind, subject) = match ban.subject {
            BanSubject::User(user) => ("user", user.0.to_string()),
            BanSubject::Ip(ip) => ("ip", ip.to_hex()),
        };
        BanOut {
            id: ban.id,
            kind,
            subject,
            reason: &ban.reason,
            created_by: ban.created_by.0,
            created_at: ban.created_at,
            expires_at: ban.expires_at,
            lifted_at: ban.lifted_at,
            lifted_by: ban.lifted_by.map(|id| id.0),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ApiKeyOut<'a> {
    id: Uuid,
    name: &'a str,
    prefix: &'a str,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
    #[serde(serialize_with = "ser_opt")]
    last_used_at: Option<OffsetDateTime>,
}

impl<'a> ApiKeyOut<'a> {
    pub fn new(key: &'a ApiKey) -> ApiKeyOut<'a> {
        ApiKeyOut {
            id: key.id,
            name: &key.name,
            prefix: &key.prefix,
            created_at: key.created_at,
            last_used_at: key.last_used_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct AuditOut<'a> {
    seq: i64,
    #[serde(serialize_with = "ser_micros")]
    at: OffsetDateTime,
    actor_id: Uuid,
    actor_name: &'a str,
    actor_role: &'static str,
    action: &'a str,
    target_type: &'a str,
    target_id: &'a str,
    reason: &'a str,
    details: &'a serde_json::Value,
    prev_hash: String,
    hash: String,
}

impl<'a> AuditOut<'a> {
    pub fn new(entry: &'a AuditEntry) -> AuditOut<'a> {
        AuditOut {
            seq: entry.seq,
            at: entry.at,
            actor_id: entry.actor_id.0,
            actor_name: entry.actor_name.as_str(),
            actor_role: entry.actor_role.as_str(),
            action: &entry.action,
            target_type: &entry.target_type,
            target_id: &entry.target_id,
            reason: &entry.reason,
            details: &entry.details,
            prev_hash: hex::encode(entry.prev_hash),
            hash: hex::encode(entry.hash),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum ViewContent {
    Document(DocumentContent),
    Encrypted(EncryptedContent),
}

#[derive(Debug, Serialize)]
pub struct DocumentContent {
    mode: &'static str,
    view: &'static str,
    document: Box<RawValue>,
}

#[derive(Debug, Serialize)]
pub struct EncryptedContent {
    mode: &'static str,
    envelope: String,
}

impl ViewContent {
    pub fn encrypted(envelope: String) -> ViewContent {
        ViewContent::Encrypted(EncryptedContent {
            mode: "encrypted",
            envelope,
        })
    }

    pub fn document(rendered: crate::intel::Rendered) -> ViewContent {
        ViewContent::Document(DocumentContent {
            mode: "document",
            view: rendered.view.as_str(),
            document: rendered.json,
        })
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct StatsOut {
    bytes: u32,
    chars: u32,
    words: u32,
    lines: u32,
    cjk_chars: u32,
    reading_seconds: u32,
}

impl StatsOut {
    pub fn new(stats: &IntelStats) -> StatsOut {
        StatsOut {
            bytes: stats.bytes,
            chars: stats.chars,
            words: stats.words,
            lines: stats.lines,
            cjk_chars: stats.cjk_chars,
            reading_seconds: stats.reading_seconds,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct LanguageOut {
    id: &'static str,
    name: &'static str,
}

pub fn languages() -> Vec<LanguageOut> {
    doxland_intel::languages()
        .iter()
        .map(|language| LanguageOut {
            id: language.id,
            name: language.name,
        })
        .collect()
}

#[derive(Debug, Serialize)]
pub struct PageOut<T: Serialize> {
    pub items: Vec<T>,
    pub next: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct JobOut<'a> {
    id: i64,
    kind: &'a str,
    state: &'static str,
    attempts: i32,
    max_attempts: i32,
    #[serde(serialize_with = "ser")]
    run_at: OffsetDateTime,
    last_error: Option<&'a str>,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
    #[serde(serialize_with = "ser_opt")]
    finished_at: Option<OffsetDateTime>,
}

impl<'a> JobOut<'a> {
    pub fn new(job: &'a Job) -> JobOut<'a> {
        JobOut {
            id: job.id,
            kind: &job.kind,
            state: job.state.as_str(),
            attempts: job.attempts,
            max_attempts: job.max_attempts,
            run_at: job.run_at,
            last_error: job.last_error.as_deref(),
            created_at: job.created_at,
            finished_at: job.finished_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct SearchItemOut<'a> {
    #[serde(flatten)]
    pub paste: PasteOut<'a>,
    pub snippet: Option<&'a [doxland_store::snippet::Segment]>,
    #[serde(rename = "match")]
    pub matched: &'static str,
}

#[derive(Debug, Serialize)]
pub struct RemovedOut {
    #[serde(serialize_with = "ser")]
    at: OffsetDateTime,
    by: &'static str,
}

#[derive(Debug, Serialize)]
pub struct RevisionOut<'a> {
    paste_id: &'a str,
    revision: i32,
    current: bool,
    title: &'a str,
    syntax: &'a str,
    syntax_detected: bool,
    display: &'static str,
    visibility: &'static str,
    #[serde(serialize_with = "ser_opt")]
    expires_at: Option<OffsetDateTime>,
    size_bytes: i32,
    line_count: i32,
    changes: Vec<&'static str>,
    message: &'a str,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
    #[serde(serialize_with = "ser_opt")]
    superseded_at: Option<OffsetDateTime>,
    removed: Option<RemovedOut>,
    e2e: Option<&'a Map<String, Value>>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    staff: Option<RevisionStaffOut>,
}

#[derive(Debug, Serialize)]
struct RevisionStaffOut {
    blob_hash: Option<String>,
}

impl<'a> RevisionOut<'a> {
    pub fn new(revision: &'a RevisionMeta, staff: bool) -> RevisionOut<'a> {
        RevisionOut {
            paste_id: revision.paste_id.as_str(),
            revision: revision.rev,
            current: revision.current,
            title: &revision.title,
            syntax: &revision.syntax,
            syntax_detected: revision.syntax_detected,
            display: revision.display.as_str(),
            visibility: revision.visibility.as_str(),
            expires_at: revision.expires_at,
            size_bytes: revision.size_bytes,
            line_count: revision.line_count,
            changes: ordered_changes(&revision.changes),
            message: &revision.message,
            created_at: revision.created_at,
            superseded_at: revision.superseded_at,
            removed: revision.removed.map(|(at, by)| RemovedOut {
                at,
                by: by.as_str(),
            }),
            e2e: revision.e2e.as_ref(),
            staff: staff.then(|| RevisionStaffOut {
                blob_hash: revision.blob_hash.map(|hash| hash.to_hex()),
            }),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct GrantOut {
    pub token: String,
    #[serde(serialize_with = "ser")]
    pub expires_at: OffsetDateTime,
    pub views_left: Option<i32>,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct DetectionOut {
    syntax: &'static str,
    confidence: f64,
    source: &'static str,
}

impl DetectionOut {
    pub fn new(detection: &doxland_intel::Detection) -> DetectionOut {
        DetectionOut {
            syntax: detection.syntax,
            confidence: f64::from(detection.confidence.min(100)) / 100.0,
            source: detection.source.as_str(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct CollectionOut<'a> {
    id: &'a str,
    owner_id: Uuid,
    owner_name: &'a str,
    owner_rank: Option<&'static str>,
    title: &'a str,
    description: &'a str,
    visibility: &'static str,
    status: &'static str,
    items: i32,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
    #[serde(serialize_with = "ser")]
    updated_at: OffsetDateTime,
    #[serde(serialize_with = "ser_opt")]
    status_changed_at: Option<OffsetDateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    contains: Option<bool>,
}

impl<'a> CollectionOut<'a> {
    pub fn new(collection: &'a Collection, ranks: &Ranks) -> CollectionOut<'a> {
        CollectionOut {
            id: collection.id.as_str(),
            owner_id: collection.owner_id.0,
            owner_name: collection.owner_name.as_str(),
            owner_rank: ranks.of(Some(collection.owner_id)),
            title: &collection.title,
            description: &collection.description,
            visibility: collection.visibility.as_str(),
            status: collection.status.as_str(),
            items: collection.items,
            created_at: collection.created_at,
            updated_at: collection.updated_at,
            status_changed_at: collection.status_changed_at,
            contains: None,
        }
    }

    pub fn containing(
        collection: &'a Collection,
        contains: Option<bool>,
        ranks: &Ranks,
    ) -> CollectionOut<'a> {
        let mut out = CollectionOut::new(collection, ranks);
        out.contains = contains;
        out
    }
}

#[derive(Debug, Serialize)]
pub struct CollectionItemOut<'a, P: Serialize> {
    pub position: i32,
    pub paste_id: &'a str,
    pub note: &'a str,
    #[serde(serialize_with = "ser")]
    pub added_at: OffsetDateTime,
    pub paste: Option<P>,
}

#[derive(Debug, Serialize)]
pub struct BookmarkOut<'a> {
    pub paste_id: &'a str,
    #[serde(serialize_with = "ser")]
    pub created_at: OffsetDateTime,
    pub paste: Option<PasteOut<'a>>,
}

#[derive(Debug, Serialize)]
struct AppealStaffOut<'a> {
    owner_id: Uuid,
    decided_by: Option<Uuid>,
    decided_by_name: Option<&'a str>,
}

#[derive(Debug, Serialize)]
pub struct AppealOut<'a> {
    id: Uuid,
    paste_id: &'a str,
    owner_name: &'a str,
    against: &'static str,
    reason: &'a str,
    status: &'static str,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
    #[serde(serialize_with = "ser_opt")]
    decided_at: Option<OffsetDateTime>,
    decision_note: &'a str,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    staff: Option<AppealStaffOut<'a>>,
}

impl<'a> AppealOut<'a> {
    pub fn new(appeal: &'a Appeal, staff: bool) -> AppealOut<'a> {
        AppealOut {
            id: appeal.id,
            paste_id: appeal.paste_id.as_str(),
            owner_name: appeal.owner_name.as_str(),
            against: appeal.against_status.as_str(),
            reason: &appeal.reason,
            status: appeal.status.as_str(),
            created_at: appeal.created_at,
            decided_at: appeal.decided_at,
            decision_note: &appeal.decision_note,
            staff: staff.then(|| AppealStaffOut {
                owner_id: appeal.owner_id.0,
                decided_by: appeal.decided_by.map(|id| id.0),
                decided_by_name: appeal
                    .decided_by_name
                    .as_ref()
                    .map(doxland_store::Username::as_str),
            }),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct NoteOut<'a> {
    id: Uuid,
    target_type: &'static str,
    target_id: String,
    author_id: Uuid,
    author_name: &'a str,
    body: &'a str,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
}

impl<'a> NoteOut<'a> {
    pub fn new(note: &'a ModNote) -> NoteOut<'a> {
        NoteOut {
            id: note.id,
            target_type: note.target.type_str(),
            target_id: note.target.id_string(),
            author_id: note.author_id.0,
            author_name: note.author_name.as_str(),
            body: &note.body,
            created_at: note.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct TrendingItemOut<P: Serialize> {
    pub rank: i16,
    pub score: f64,
    pub uniques: i32,
    pub paste: P,
}

#[derive(Debug, Serialize)]
pub struct DayOut {
    day: String,
    pastes: i32,
}

#[derive(Debug, Serialize)]
pub struct SyntaxCountOut<'a> {
    id: &'a str,
    name: &'static str,
    pastes: i64,
}

#[derive(Debug, Serialize)]
pub struct TotalsOut {
    active_pastes: i64,
    public_pastes: i64,
    pastes_last_24h: i64,
    pastes_30d: i64,
    collections: i64,
}

#[derive(Debug, Serialize)]
pub struct KindCountOut {
    kind: &'static str,
    pastes: i64,
}

#[derive(Debug, Serialize)]
pub struct PublicStatsOut<'a> {
    days: Vec<DayOut>,
    syntaxes: Vec<SyntaxCountOut<'a>>,
    kinds: Vec<KindCountOut>,
    kinds_pending: i64,
    totals: TotalsOut,
    #[serde(serialize_with = "ser")]
    computed_at: OffsetDateTime,
}

impl<'a> PublicStatsOut<'a> {
    pub fn new(stats: &'a PublicStatsV2) -> PublicStatsOut<'a> {
        PublicStatsOut {
            days: stats
                .days
                .iter()
                .map(|(day, pastes)| DayOut {
                    day: format!(
                        "{:04}-{:02}-{:02}",
                        day.year(),
                        u8::from(day.month()),
                        day.day()
                    ),
                    pastes: *pastes,
                })
                .collect(),
            syntaxes: stats
                .syntaxes
                .iter()
                .filter_map(|(id, pastes)| {
                    doxland_intel::language(id).map(|language| SyntaxCountOut {
                        id: language.id,
                        name: language.name,
                        pastes: *pastes,
                    })
                })
                .collect(),
            kinds: stats
                .kinds
                .iter()
                .map(|(kind, pastes)| KindCountOut {
                    kind: kind.as_str(),
                    pastes: *pastes,
                })
                .collect(),
            kinds_pending: stats.kinds_pending,
            totals: TotalsOut {
                active_pastes: stats.active_pastes,
                public_pastes: stats.public_pastes,
                pastes_last_24h: stats.pastes_last_24h,
                pastes_30d: stats.pastes_30d,
                collections: stats.collections,
            },
            computed_at: stats.computed_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct RestrictionOut<'a> {
    id: Uuid,
    user_id: Uuid,
    reason: &'a str,
    created_by: Uuid,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
    #[serde(serialize_with = "ser_opt")]
    expires_at: Option<OffsetDateTime>,
    #[serde(serialize_with = "ser_opt")]
    lifted_at: Option<OffsetDateTime>,
    lifted_by: Option<Uuid>,
}

impl<'a> RestrictionOut<'a> {
    pub fn new(restriction: &'a Restriction) -> RestrictionOut<'a> {
        RestrictionOut {
            id: restriction.id,
            user_id: restriction.user_id.0,
            reason: &restriction.reason,
            created_by: restriction.created_by.0,
            created_at: restriction.created_at,
            expires_at: restriction.expires_at,
            lifted_at: restriction.lifted_at,
            lifted_by: restriction.lifted_by.map(|id| id.0),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CountsOut<'a>(pub &'a doxland_store::social::Counts);

impl Serialize for CountsOut<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let items = self.0.items();
        let mut map = serializer.serialize_map(Some(items.len()))?;
        for (code, count) in items {
            map.serialize_entry(code.as_str(), count)?;
        }
        map.end()
    }
}

#[derive(Debug, Serialize)]
pub struct ReactionsOut<'a> {
    pub counts: CountsOut<'a>,
    pub mine: Vec<&'static str>,
}

impl<'a> ReactionsOut<'a> {
    pub fn new(state: &'a doxland_store::social::ReactionState) -> ReactionsOut<'a> {
        ReactionsOut {
            counts: CountsOut(&state.counts),
            mine: state.mine.iter().map(|code| code.as_str()).collect(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct SocialPasteOut<'a> {
    #[serde(flatten)]
    pub paste: PasteOut<'a>,
    pub discoverable: bool,
    pub reactions: CountsOut<'a>,
}

#[derive(Debug, Serialize)]
pub struct ThreadCommentOut<'a> {
    #[serde(flatten)]
    pub comment: CommentOut<'a>,
    pub parent_id: Option<Uuid>,
    pub root_id: Option<Uuid>,
    pub depth: i16,
    pub mentions: Vec<&'a str>,
    pub reactions: ReactionsOut<'a>,
    pub blocked: bool,
}

impl<'a> ThreadCommentOut<'a> {
    pub fn new(
        view: &'a doxland_store::social::CommentView,
        ranks: &Ranks,
    ) -> ThreadCommentOut<'a> {
        let open = view.threaded.comment.status == doxland_store::CommentStatus::Visible;
        ThreadCommentOut {
            comment: CommentOut::new(&view.threaded.comment, ranks),
            parent_id: view.threaded.parent_id,
            root_id: view.threaded.root_id,
            depth: view.threaded.depth,
            mentions: if open {
                view.mentions
                    .iter()
                    .map(doxland_store::Username::as_str)
                    .collect()
            } else {
                Vec::new()
            },
            reactions: ReactionsOut::new(&view.reactions),
            blocked: view.blocked,
        }
    }
}

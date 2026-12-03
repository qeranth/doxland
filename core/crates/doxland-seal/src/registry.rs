#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Domain(u8);

impl Domain {
    pub const PASTE: Domain = Domain(0x01);
    pub const REPORT: Domain = Domain(0x02);
    pub const NOTE: Domain = Domain(0x03);
    pub const APPEAL: Domain = Domain(0x04);
    pub const COLLECTION: Domain = Domain(0x05);
    pub const BAN: Domain = Domain(0x06);
    pub const BLOCKLIST: Domain = Domain(0x07);
    pub const AUDIT: Domain = Domain(0x08);
    pub const ACCOUNT: Domain = Domain(0x09);
    pub const IP_DAY: Domain = Domain(0x0A);
    pub const SOCIAL: Domain = Domain(0x0B);
    pub const CONTEST: Domain = Domain(0x0C);
    pub const UPLOAD: Domain = Domain(0x0D);
    pub const CONVERSATION: Domain = Domain(0x0E);
    pub const PHOTO: Domain = Domain(0x0F);
    pub const CREW: Domain = Domain(0x10);
    pub const GROUP: Domain = Domain(0x11);
    pub const WEB_USER: Domain = Domain(0x20);
    pub const WEB_AUDIT: Domain = Domain(0x21);
    pub const TG_DAY: Domain = Domain(0x40);
    pub const TG_USER: Domain = Domain(0x41);
    pub const PAY_MONTH: Domain = Domain(0x60);

    pub const KNOWN: [Domain; 22] = [
        Domain::PASTE,
        Domain::REPORT,
        Domain::NOTE,
        Domain::APPEAL,
        Domain::COLLECTION,
        Domain::BAN,
        Domain::BLOCKLIST,
        Domain::AUDIT,
        Domain::ACCOUNT,
        Domain::IP_DAY,
        Domain::SOCIAL,
        Domain::CONTEST,
        Domain::UPLOAD,
        Domain::CONVERSATION,
        Domain::PHOTO,
        Domain::CREW,
        Domain::GROUP,
        Domain::WEB_USER,
        Domain::WEB_AUDIT,
        Domain::TG_DAY,
        Domain::TG_USER,
        Domain::PAY_MONTH,
    ];

    pub const fn new(id: u8) -> Domain {
        Domain(id)
    }

    pub const fn id(self) -> u8 {
        self.0
    }

    pub const fn principal(self) -> Option<Principal> {
        match self.0 {
            0x01..=0x1F => Some(Principal::Core),
            0x20..=0x3F => Some(Principal::Web),
            0x40..=0x5F => Some(Principal::Tgbot),
            0x60..=0x7F => Some(Principal::Pay),
            _ => None,
        }
    }

    pub const fn name(self) -> Option<&'static str> {
        Some(match self.0 {
            0x01 => "paste",
            0x02 => "report",
            0x03 => "note",
            0x04 => "appeal",
            0x05 => "collection",
            0x06 => "ban",
            0x07 => "blocklist",
            0x08 => "audit",
            0x09 => "account",
            0x0A => "ip_day",
            0x0B => "social",
            0x0C => "contest",
            0x0D => "upload",
            0x0E => "conversation",
            0x0F => "photo",
            0x10 => "crew",
            0x11 => "group",
            0x20 => "user",
            0x21 => "web_audit",
            0x40 => "tg_day",
            0x41 => "tg_user",
            0x60 => "pay_month",
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Principal {
    Core,
    Web,
    Tgbot,
    Pay,
}

impl Principal {
    pub const ALL: [Principal; 4] = [
        Principal::Core,
        Principal::Web,
        Principal::Tgbot,
        Principal::Pay,
    ];

    pub const fn id(self) -> u8 {
        match self {
            Principal::Core => 1,
            Principal::Web => 2,
            Principal::Tgbot => 3,
            Principal::Pay => 4,
        }
    }

    pub const fn from_id(id: u8) -> Option<Principal> {
        match id {
            1 => Some(Principal::Core),
            2 => Some(Principal::Web),
            3 => Some(Principal::Tgbot),
            4 => Some(Principal::Pay),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Principal::Core => "core",
            Principal::Web => "web",
            Principal::Tgbot => "tgbot",
            Principal::Pay => "pay",
        }
    }

    pub fn parse(name: &str) -> Option<Principal> {
        Principal::ALL.into_iter().find(|p| p.name() == name)
    }

    pub fn owns_domain(self, domain: Domain) -> bool {
        domain.principal() == Some(self)
    }

    pub const fn may_use(self, key: PurposeKeyId) -> bool {
        matches!(
            (self, key),
            (
                Principal::Core,
                PurposeKeyId::CoreIds
                    | PurposeKeyId::CoreSearch
                    | PurposeKeyId::CoreSimilar
                    | PurposeKeyId::Ip
                    | PurposeKeyId::CoreCache
            ) | (
                Principal::Web,
                PurposeKeyId::WebLogin
                    | PurposeKeyId::Ip
                    | PurposeKeyId::WebSession
                    | PurposeKeyId::WebCache
            ) | (Principal::Tgbot, PurposeKeyId::TgIds)
                | (Principal::Pay, PurposeKeyId::PayIds)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Epoch {
    Hour,
    Day,
}

impl Epoch {
    pub const fn seconds(self) -> u64 {
        match self {
            Epoch::Hour => 3_600,
            Epoch::Day => 86_400,
        }
    }

    pub fn number(self, unix_seconds: u64) -> u32 {
        u32::try_from(unix_seconds / self.seconds()).unwrap_or(u32::MAX)
    }

    pub fn not_after(self, number: u32) -> u64 {
        (u64::from(number) + 2) * self.seconds()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PurposeKeyId {
    CoreIds,
    CoreSearch,
    CoreSimilar,
    WebLogin,
    TgIds,
    PayIds,
    Ip,
    CoreCache,
    WebCache,
    WebSession,
}

impl PurposeKeyId {
    pub const ALL: [PurposeKeyId; 10] = [
        PurposeKeyId::CoreIds,
        PurposeKeyId::CoreSearch,
        PurposeKeyId::CoreSimilar,
        PurposeKeyId::WebLogin,
        PurposeKeyId::TgIds,
        PurposeKeyId::PayIds,
        PurposeKeyId::Ip,
        PurposeKeyId::CoreCache,
        PurposeKeyId::WebCache,
        PurposeKeyId::WebSession,
    ];

    pub const PERSISTENT: [PurposeKeyId; 6] = [
        PurposeKeyId::CoreIds,
        PurposeKeyId::CoreSearch,
        PurposeKeyId::CoreSimilar,
        PurposeKeyId::WebLogin,
        PurposeKeyId::TgIds,
        PurposeKeyId::PayIds,
    ];

    pub const fn id(self) -> u8 {
        match self {
            PurposeKeyId::CoreIds => 1,
            PurposeKeyId::CoreSearch => 2,
            PurposeKeyId::CoreSimilar => 3,
            PurposeKeyId::WebLogin => 4,
            PurposeKeyId::TgIds => 5,
            PurposeKeyId::PayIds => 6,
            PurposeKeyId::Ip => 7,
            PurposeKeyId::CoreCache => 8,
            PurposeKeyId::WebCache => 9,
            PurposeKeyId::WebSession => 10,
        }
    }

    pub const fn from_id(id: u8) -> Option<PurposeKeyId> {
        Some(match id {
            1 => PurposeKeyId::CoreIds,
            2 => PurposeKeyId::CoreSearch,
            3 => PurposeKeyId::CoreSimilar,
            4 => PurposeKeyId::WebLogin,
            5 => PurposeKeyId::TgIds,
            6 => PurposeKeyId::PayIds,
            7 => PurposeKeyId::Ip,
            8 => PurposeKeyId::CoreCache,
            9 => PurposeKeyId::WebCache,
            10 => PurposeKeyId::WebSession,
            _ => return None,
        })
    }

    pub const fn name(self) -> &'static str {
        match self {
            PurposeKeyId::CoreIds => "core.ids",
            PurposeKeyId::CoreSearch => "core.search",
            PurposeKeyId::CoreSimilar => "core.similar",
            PurposeKeyId::WebLogin => "web.login",
            PurposeKeyId::TgIds => "tg.ids",
            PurposeKeyId::PayIds => "pay.ids",
            PurposeKeyId::Ip => "ip",
            PurposeKeyId::CoreCache => "core.cache",
            PurposeKeyId::WebCache => "web.cache",
            PurposeKeyId::WebSession => "web.session",
        }
    }

    pub fn parse(name: &str) -> Option<PurposeKeyId> {
        PurposeKeyId::ALL.into_iter().find(|k| k.name() == name)
    }

    pub const fn epoch(self) -> Option<Epoch> {
        match self {
            PurposeKeyId::Ip | PurposeKeyId::WebSession => Some(Epoch::Day),
            PurposeKeyId::CoreCache | PurposeKeyId::WebCache => Some(Epoch::Hour),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pad {
    Padme,
    Exact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Keying {
    Data(Domain),
    Epoch(PurposeKeyId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Purpose {
    pub id: u16,
    pub label: &'static str,
    pub keying: Keying,
    pub pad: Pad,
    pub text: bool,
    pub max_len: usize,
}

pub const BLOB_DATA_MAX: usize = 2_097_152 + 16_384;

const fn data(
    id: u16,
    label: &'static str,
    domain: Domain,
    pad: Pad,
    text: bool,
    max_len: usize,
) -> Purpose {
    Purpose {
        id,
        label,
        keying: Keying::Data(domain),
        pad,
        text,
        max_len,
    }
}

const fn epoch(id: u16, label: &'static str, key: PurposeKeyId, max_len: usize) -> Purpose {
    Purpose {
        id,
        label,
        keying: Keying::Epoch(key),
        pad: Pad::Padme,
        text: false,
        max_len,
    }
}

impl Purpose {
    pub const BLOB: Purpose = data(
        0x0101,
        "blob",
        Domain::PASTE,
        Pad::Exact,
        false,
        BLOB_DATA_MAX,
    );
    pub const TITLE: Purpose = data(0x0102, "title", Domain::PASTE, Pad::Padme, true, 480);
    pub const REVISION_MESSAGE: Purpose = data(
        0x0103,
        "revision_message",
        Domain::PASTE,
        Pad::Padme,
        true,
        800,
    );
    pub const E2E_META: Purpose = data(0x0104, "e2e_meta", Domain::PASTE, Pad::Exact, true, 4_096);
    pub const COMMENT: Purpose = data(0x0105, "comment", Domain::PASTE, Pad::Padme, true, 8_000);
    pub const COMMENT_ENVELOPE: Purpose = data(
        0x0106,
        "comment_envelope",
        Domain::PASTE,
        Pad::Exact,
        true,
        11_072,
    );
    pub const FLAG: Purpose = data(0x0107, "flag", Domain::PASTE, Pad::Padme, true, 65_536);
    pub const IDEMPOTENCY: Purpose = data(
        0x0108,
        "idempotency",
        Domain::PASTE,
        Pad::Padme,
        false,
        65_536,
    );
    pub const SUPPRESSION: Purpose = data(
        0x0109,
        "suppression",
        Domain::PASTE,
        Pad::Padme,
        true,
        2_000,
    );
    pub const VAULT_ENTRY: Purpose =
        data(0x010A, "vault_entry", Domain::PASTE, Pad::Exact, false, 631);
    pub const PHOTO_MANIFEST: Purpose = data(
        0x010B,
        "photo_manifest",
        Domain::PASTE,
        Pad::Exact,
        false,
        39_055,
    );
    pub const CREW_ENTRY: Purpose =
        data(0x010C, "crew_entry", Domain::PASTE, Pad::Exact, false, 586);
    pub const REPORT_DETAILS: Purpose = data(
        0x0201,
        "report_details",
        Domain::REPORT,
        Pad::Padme,
        true,
        4_000,
    );
    pub const REPORT_RESOLUTION: Purpose = data(
        0x0202,
        "report_resolution",
        Domain::REPORT,
        Pad::Padme,
        true,
        2_000,
    );
    pub const REVIEW_TOKEN: Purpose = data(
        0x0203,
        "review_token",
        Domain::REPORT,
        Pad::Exact,
        false,
        133,
    );
    pub const DM_EVIDENCE: Purpose = data(
        0x0204,
        "dm_evidence",
        Domain::REPORT,
        Pad::Padme,
        true,
        327_680,
    );
    pub const GROUP_EVIDENCE: Purpose = data(
        0x0205,
        "group_evidence",
        Domain::REPORT,
        Pad::Padme,
        true,
        335_868,
    );
    pub const NOTE_BODY: Purpose = data(0x0301, "note_body", Domain::NOTE, Pad::Padme, true, 8_000);
    pub const APPEAL_REASON: Purpose = data(
        0x0401,
        "appeal_reason",
        Domain::APPEAL,
        Pad::Padme,
        true,
        8_000,
    );
    pub const APPEAL_DECISION: Purpose = data(
        0x0402,
        "appeal_decision",
        Domain::APPEAL,
        Pad::Padme,
        true,
        4_000,
    );
    pub const COLLECTION_TITLE: Purpose = data(
        0x0501,
        "collection_title",
        Domain::COLLECTION,
        Pad::Padme,
        true,
        480,
    );
    pub const COLLECTION_DESCRIPTION: Purpose = data(
        0x0502,
        "collection_description",
        Domain::COLLECTION,
        Pad::Padme,
        true,
        4_000,
    );
    pub const COLLECTION_NOTE: Purpose = data(
        0x0503,
        "collection_note",
        Domain::COLLECTION,
        Pad::Padme,
        true,
        800,
    );
    pub const BAN_REASON: Purpose =
        data(0x0601, "ban_reason", Domain::BAN, Pad::Padme, true, 2_000);
    pub const BLOCK_REASON: Purpose = data(
        0x0701,
        "block_reason",
        Domain::BLOCKLIST,
        Pad::Padme,
        true,
        2_000,
    );
    pub const AUDIT_REASON: Purpose = data(
        0x0801,
        "audit_reason",
        Domain::AUDIT,
        Pad::Padme,
        true,
        2_000,
    );
    pub const AUDIT_DETAILS: Purpose = data(
        0x0802,
        "audit_details",
        Domain::AUDIT,
        Pad::Padme,
        true,
        65_536,
    );
    pub const API_KEY_NAME: Purpose = data(
        0x0901,
        "api_key_name",
        Domain::ACCOUNT,
        Pad::Padme,
        true,
        256,
    );
    pub const DM_IDENTITY: Purpose = data(
        0x0905,
        "dm_identity",
        Domain::ACCOUNT,
        Pad::Exact,
        false,
        254,
    );
    pub const DM_ROSTER: Purpose =
        data(0x0906, "dm_roster", Domain::ACCOUNT, Pad::Exact, false, 518);
    pub const IP: Purpose = data(0x0A01, "ip", Domain::IP_DAY, Pad::Padme, true, 64);
    pub const API_IDEMPOTENCY: Purpose = data(
        0x0A02,
        "api_idempotency",
        Domain::IP_DAY,
        Pad::Padme,
        false,
        65_536,
    );
    pub const BLOCK_TARGET: Purpose = data(
        0x0B01,
        "block_target",
        Domain::SOCIAL,
        Pad::Exact,
        false,
        16,
    );
    pub const TODAY_VETO: Purpose = data(
        0x0B02,
        "today_veto",
        Domain::SOCIAL,
        Pad::Padme,
        true,
        2_000,
    );
    pub const FRIEND_TARGET: Purpose = data(
        0x0B03,
        "friend_target",
        Domain::SOCIAL,
        Pad::Exact,
        false,
        16,
    );
    pub const FRIEND_REQUEST_PARTY: Purpose = data(
        0x0B04,
        "friend_request_party",
        Domain::SOCIAL,
        Pad::Exact,
        false,
        16,
    );
    pub const GROUP_REF: Purpose = data(0x0B05, "group_ref", Domain::SOCIAL, Pad::Exact, false, 16);
    pub const NOTIFICATION_ACTOR: Purpose = data(
        0x0B06,
        "notification_actor",
        Domain::SOCIAL,
        Pad::Exact,
        false,
        16,
    );
    pub const GROUP_KEY_COPY: Purpose = data(
        0x0B07,
        "group_key_copy",
        Domain::SOCIAL,
        Pad::Exact,
        false,
        2_602,
    );
    pub const CONTEST_VOTER: Purpose = data(
        0x0C01,
        "contest_voter",
        Domain::CONTEST,
        Pad::Exact,
        false,
        16,
    );
    pub const CORE_CACHE: Purpose =
        epoch(0x0D01, "core_cache", PurposeKeyId::CoreCache, BLOB_DATA_MAX);
    pub const STAGED_CHUNK: Purpose = data(
        0x0D02,
        "staged_chunk",
        Domain::UPLOAD,
        Pad::Exact,
        false,
        1_048_576,
    );
    pub const DM_COPY: Purpose = data(
        0x0E01,
        "dm_copy",
        Domain::CONVERSATION,
        Pad::Exact,
        false,
        22_042,
    );
    pub const DM_COPY_META: Purpose = data(
        0x0E02,
        "dm_copy_meta",
        Domain::CONVERSATION,
        Pad::Padme,
        true,
        1_024,
    );
    pub const PHOTO_VARIANT: Purpose = data(
        0x0F01,
        "photo_variant",
        Domain::PHOTO,
        Pad::Exact,
        false,
        65_536,
    );
    pub const PHOTO_ALT: Purpose =
        data(0x0F02, "photo_alt", Domain::PHOTO, Pad::Padme, true, 1_024);
    pub const PHOTO_HASH: Purpose = data(0x0F03, "photo_hash", Domain::PHOTO, Pad::Exact, false, 8);
    pub const CREW_NAME: Purpose = data(0x1001, "crew_name", Domain::CREW, Pad::Padme, true, 160);
    pub const CREW_DESCRIPTION: Purpose = data(
        0x1002,
        "crew_description",
        Domain::CREW,
        Pad::Padme,
        true,
        2_000,
    );
    pub const CREW_LOG: Purpose = data(0x1003, "crew_log", Domain::CREW, Pad::Exact, false, 231);
    pub const CREW_EPOCH: Purpose =
        data(0x1004, "crew_epoch", Domain::CREW, Pad::Exact, false, 190);
    pub const CREW_KEY: Purpose = data(0x1005, "crew_key", Domain::CREW, Pad::Exact, false, 69);
    pub const CREW_GRANT: Purpose = data(0x1006, "crew_grant", Domain::CREW, Pad::Exact, false, 89);
    pub const GROUP_LOG: Purpose = data(0x1101, "group_log", Domain::GROUP, Pad::Exact, false, 231);
    pub const GROUP_EPOCH: Purpose = data(
        0x1102,
        "group_epoch",
        Domain::GROUP,
        Pad::Padme,
        false,
        166 + 2 + 100 * 16,
    );
    pub const GROUP_STATE: Purpose = data(
        0x1103,
        "group_state",
        Domain::GROUP,
        Pad::Exact,
        false,
        2_105,
    );
    pub const GROUP_MEMBER: Purpose =
        data(0x1104, "group_member", Domain::GROUP, Pad::Exact, false, 16);
    pub const GROUP_MESSAGE: Purpose = data(
        0x1105,
        "group_message",
        Domain::GROUP,
        Pad::Exact,
        false,
        22_094,
    );
    pub const GROUP_MESSAGE_META: Purpose = data(
        0x1106,
        "group_message_meta",
        Domain::GROUP,
        Pad::Padme,
        true,
        1_024,
    );
    pub const TOTP_SECRET: Purpose = data(
        0x2001,
        "totp_secret",
        Domain::WEB_USER,
        Pad::Exact,
        false,
        128,
    );
    pub const WEB_BAN_REASON: Purpose = data(
        0x2002,
        "ban_reason",
        Domain::WEB_USER,
        Pad::Padme,
        true,
        2_000,
    );
    pub const PASSKEY_NAME: Purpose = data(
        0x2003,
        "passkey_name",
        Domain::WEB_USER,
        Pad::Padme,
        true,
        256,
    );
    pub const SESSION_SUMMARY: Purpose = data(
        0x2004,
        "session_summary",
        Domain::WEB_USER,
        Pad::Padme,
        true,
        512,
    );
    pub const VAULT_WRAP: Purpose = data(
        0x2005,
        "vault_wrap",
        Domain::WEB_USER,
        Pad::Exact,
        false,
        65,
    );
    pub const ADMIN_AUDIT_DETAILS: Purpose = data(
        0x2101,
        "admin_audit_details",
        Domain::WEB_AUDIT,
        Pad::Padme,
        true,
        65_536,
    );
    pub const WEB_SESSION: Purpose =
        epoch(0x2201, "web_session", PurposeKeyId::WebSession, 262_144);
    pub const WEB_CACHE: Purpose =
        epoch(0x2202, "web_cache", PurposeKeyId::WebCache, BLOB_DATA_MAX);
    pub const UPDATE_PAYLOAD: Purpose = data(
        0x4001,
        "update_payload",
        Domain::TG_DAY,
        Pad::Padme,
        true,
        262_144,
    );
    pub const OP_PAYLOAD: Purpose = data(
        0x4002,
        "op_payload",
        Domain::TG_DAY,
        Pad::Padme,
        true,
        262_144,
    );
    pub const PAY_REPORT_PAYLOAD: Purpose = data(
        0x4003,
        "pay_report_payload",
        Domain::TG_DAY,
        Pad::Padme,
        true,
        65_536,
    );
    pub const TG_USER_ID: Purpose =
        data(0x4101, "tg_user_id", Domain::TG_USER, Pad::Exact, false, 8);
    pub const TG_USERNAME: Purpose = data(
        0x4102,
        "tg_username",
        Domain::TG_USER,
        Pad::Padme,
        true,
        128,
    );
    pub const PAY_REASON: Purpose = data(
        0x6001,
        "pay_reason",
        Domain::PAY_MONTH,
        Pad::Padme,
        true,
        2_000,
    );
    pub const PAY_AUDIT_REASON: Purpose = data(
        0x6002,
        "pay_audit_reason",
        Domain::PAY_MONTH,
        Pad::Padme,
        true,
        2_000,
    );

    pub const ALL: [Purpose; 74] = [
        Purpose::BLOB,
        Purpose::TITLE,
        Purpose::REVISION_MESSAGE,
        Purpose::E2E_META,
        Purpose::COMMENT,
        Purpose::COMMENT_ENVELOPE,
        Purpose::FLAG,
        Purpose::IDEMPOTENCY,
        Purpose::SUPPRESSION,
        Purpose::VAULT_ENTRY,
        Purpose::PHOTO_MANIFEST,
        Purpose::CREW_ENTRY,
        Purpose::REPORT_DETAILS,
        Purpose::REPORT_RESOLUTION,
        Purpose::REVIEW_TOKEN,
        Purpose::DM_EVIDENCE,
        Purpose::GROUP_EVIDENCE,
        Purpose::NOTE_BODY,
        Purpose::APPEAL_REASON,
        Purpose::APPEAL_DECISION,
        Purpose::COLLECTION_TITLE,
        Purpose::COLLECTION_DESCRIPTION,
        Purpose::COLLECTION_NOTE,
        Purpose::BAN_REASON,
        Purpose::BLOCK_REASON,
        Purpose::AUDIT_REASON,
        Purpose::AUDIT_DETAILS,
        Purpose::API_KEY_NAME,
        Purpose::DM_IDENTITY,
        Purpose::DM_ROSTER,
        Purpose::IP,
        Purpose::API_IDEMPOTENCY,
        Purpose::BLOCK_TARGET,
        Purpose::TODAY_VETO,
        Purpose::FRIEND_TARGET,
        Purpose::FRIEND_REQUEST_PARTY,
        Purpose::GROUP_REF,
        Purpose::NOTIFICATION_ACTOR,
        Purpose::GROUP_KEY_COPY,
        Purpose::CONTEST_VOTER,
        Purpose::CORE_CACHE,
        Purpose::STAGED_CHUNK,
        Purpose::DM_COPY,
        Purpose::DM_COPY_META,
        Purpose::PHOTO_VARIANT,
        Purpose::PHOTO_ALT,
        Purpose::PHOTO_HASH,
        Purpose::CREW_NAME,
        Purpose::CREW_DESCRIPTION,
        Purpose::CREW_LOG,
        Purpose::CREW_EPOCH,
        Purpose::CREW_KEY,
        Purpose::CREW_GRANT,
        Purpose::GROUP_LOG,
        Purpose::GROUP_EPOCH,
        Purpose::GROUP_STATE,
        Purpose::GROUP_MEMBER,
        Purpose::GROUP_MESSAGE,
        Purpose::GROUP_MESSAGE_META,
        Purpose::TOTP_SECRET,
        Purpose::WEB_BAN_REASON,
        Purpose::PASSKEY_NAME,
        Purpose::SESSION_SUMMARY,
        Purpose::VAULT_WRAP,
        Purpose::ADMIN_AUDIT_DETAILS,
        Purpose::WEB_SESSION,
        Purpose::WEB_CACHE,
        Purpose::UPDATE_PAYLOAD,
        Purpose::OP_PAYLOAD,
        Purpose::PAY_REPORT_PAYLOAD,
        Purpose::TG_USER_ID,
        Purpose::TG_USERNAME,
        Purpose::PAY_REASON,
        Purpose::PAY_AUDIT_REASON,
    ];

    pub fn by_id(id: u16) -> Option<Purpose> {
        Purpose::ALL.into_iter().find(|purpose| purpose.id == id)
    }

    pub const fn domain(&self) -> Option<Domain> {
        match self.keying {
            Keying::Data(domain) => Some(domain),
            Keying::Epoch(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn ids_and_labels_are_unique_and_in_range() {
        let mut ids = HashSet::new();
        let mut labels = HashSet::new();
        for purpose in Purpose::ALL {
            assert!(ids.insert(purpose.id), "{:#06x}", purpose.id);
            assert!(purpose.max_len > 0);
            assert!(
                purpose
                    .label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            );
            let owner = match purpose.keying {
                Keying::Data(domain) => domain.principal().unwrap(),
                Keying::Epoch(key) => Principal::ALL
                    .into_iter()
                    .find(|principal| principal.may_use(key))
                    .unwrap(),
            };
            let expected = match purpose.id >> 8 {
                0x01..=0x1F => Principal::Core,
                0x20..=0x3F => Principal::Web,
                0x40..=0x5F => Principal::Tgbot,
                _ => Principal::Pay,
            };
            assert_eq!(owner, expected, "{}", purpose.label);
            assert!(labels.insert((owner, purpose.label)), "{}", purpose.label);
            assert_eq!(Purpose::by_id(purpose.id), Some(purpose));
        }
        assert_eq!(Purpose::by_id(0x0000), None);
        assert_eq!(Purpose::by_id(0xFFFF), None);
    }

    #[test]
    fn domains_belong_to_their_ranges() {
        for domain in Domain::KNOWN {
            assert!(domain.name().is_some());
            assert!(domain.principal().is_some());
        }
        assert_eq!(Domain::new(0x00).principal(), None);
        assert_eq!(Domain::new(0x80).principal(), None);
        assert!(Principal::Core.owns_domain(Domain::new(0x1F)));
        assert!(!Principal::Core.owns_domain(Domain::new(0x20)));
        assert!(Principal::Pay.owns_domain(Domain::new(0x7F)));
    }

    #[test]
    fn purpose_keys_round_trip() {
        for key in PurposeKeyId::ALL {
            assert_eq!(PurposeKeyId::from_id(key.id()), Some(key));
            assert_eq!(PurposeKeyId::parse(key.name()), Some(key));
            let holders = Principal::ALL
                .into_iter()
                .filter(|p| p.may_use(key))
                .count();
            assert!(holders >= 1);
            assert_eq!(holders == 2, key == PurposeKeyId::Ip);
        }
        assert_eq!(PurposeKeyId::from_id(0), None);
        assert_eq!(PurposeKeyId::from_id(11), None);
        for principal in Principal::ALL {
            assert_eq!(Principal::from_id(principal.id()), Some(principal));
            assert_eq!(Principal::parse(principal.name()), Some(principal));
        }
    }

    #[test]
    fn round_seven_rows_follow_the_storage_registry() {
        let domains = [
            (Domain::UPLOAD, 0x0D, "upload", Principal::Core),
            (Domain::CONVERSATION, 0x0E, "conversation", Principal::Core),
            (Domain::PHOTO, 0x0F, "photo", Principal::Core),
            (Domain::CREW, 0x10, "crew", Principal::Core),
            (Domain::PAY_MONTH, 0x60, "pay_month", Principal::Pay),
        ];
        for (domain, id, name, principal) in domains {
            assert_eq!(domain.id(), id);
            assert_eq!(domain.name(), Some(name));
            assert_eq!(domain.principal(), Some(principal));
            assert!(Domain::KNOWN.contains(&domain), "{name}");
        }
        let rows = [
            (Purpose::PHOTO_MANIFEST, 0x010B, Domain::PASTE, Pad::Exact),
            (Purpose::CREW_ENTRY, 0x010C, Domain::PASTE, Pad::Exact),
            (Purpose::DM_EVIDENCE, 0x0204, Domain::REPORT, Pad::Padme),
            (Purpose::DM_IDENTITY, 0x0905, Domain::ACCOUNT, Pad::Exact),
            (Purpose::DM_ROSTER, 0x0906, Domain::ACCOUNT, Pad::Exact),
            (Purpose::TODAY_VETO, 0x0B02, Domain::SOCIAL, Pad::Padme),
            (Purpose::STAGED_CHUNK, 0x0D02, Domain::UPLOAD, Pad::Exact),
            (Purpose::DM_COPY, 0x0E01, Domain::CONVERSATION, Pad::Exact),
            (
                Purpose::DM_COPY_META,
                0x0E02,
                Domain::CONVERSATION,
                Pad::Padme,
            ),
            (Purpose::PHOTO_VARIANT, 0x0F01, Domain::PHOTO, Pad::Exact),
            (Purpose::PHOTO_ALT, 0x0F02, Domain::PHOTO, Pad::Padme),
            (Purpose::PHOTO_HASH, 0x0F03, Domain::PHOTO, Pad::Exact),
            (Purpose::CREW_NAME, 0x1001, Domain::CREW, Pad::Padme),
            (Purpose::CREW_DESCRIPTION, 0x1002, Domain::CREW, Pad::Padme),
            (Purpose::CREW_LOG, 0x1003, Domain::CREW, Pad::Exact),
            (Purpose::CREW_EPOCH, 0x1004, Domain::CREW, Pad::Exact),
            (Purpose::CREW_KEY, 0x1005, Domain::CREW, Pad::Exact),
            (Purpose::CREW_GRANT, 0x1006, Domain::CREW, Pad::Exact),
            (Purpose::PAY_REASON, 0x6001, Domain::PAY_MONTH, Pad::Padme),
            (
                Purpose::PAY_AUDIT_REASON,
                0x6002,
                Domain::PAY_MONTH,
                Pad::Padme,
            ),
        ];
        for (purpose, id, domain, pad) in rows {
            assert_eq!(purpose.id, id, "{}", purpose.label);
            assert_eq!(purpose.domain(), Some(domain), "{}", purpose.label);
            assert_eq!(purpose.pad, pad, "{}", purpose.label);
            assert_eq!(purpose.text, pad == Pad::Padme, "{}", purpose.label);
            assert_eq!(Purpose::by_id(id), Some(purpose));
        }
        assert_eq!(Purpose::DM_IDENTITY.max_len, 153 + 101);
        assert_eq!(Purpose::CREW_EPOCH.max_len, 130 + 60);
        assert_eq!(Purpose::STAGED_CHUNK.max_len, 1 << 20);
    }

    #[test]
    fn round_eight_rows_follow_the_storage_registry() {
        assert_eq!(Domain::GROUP.id(), 0x11);
        assert_eq!(Domain::GROUP.name(), Some("group"));
        assert_eq!(Domain::GROUP.principal(), Some(Principal::Core));
        assert!(Domain::KNOWN.contains(&Domain::GROUP));
        let rows: [(u16, &str, u8, bool, bool, usize); 12] = [
            (0x0B03, "friend_target", 0x0B, false, false, 16),
            (0x0B04, "friend_request_party", 0x0B, false, false, 16),
            (0x0B05, "group_ref", 0x0B, false, false, 16),
            (0x0B06, "notification_actor", 0x0B, false, false, 16),
            (0x0B07, "group_key_copy", 0x0B, false, false, 42 + 2_560),
            (0x1101, "group_log", 0x11, false, false, 231),
            (0x1102, "group_epoch", 0x11, true, false, 166 + 2 + 100 * 16),
            (0x1103, "group_state", 0x11, false, false, 2_105),
            (0x1104, "group_member", 0x11, false, false, 16),
            (0x1105, "group_message", 0x11, false, false, 78 + 22_016),
            (0x1106, "group_message_meta", 0x11, true, true, 1_024),
            (0x0205, "group_evidence", 0x02, true, true, 335_868),
        ];
        for (id, label, domain, padme, text, max_len) in rows {
            let purpose = Purpose::by_id(id).unwrap();
            assert_eq!(purpose.label, label);
            assert_eq!(purpose.domain(), Some(Domain::new(domain)), "{label}");
            assert_eq!(purpose.pad == Pad::Padme, padme, "{label}");
            assert_eq!(purpose.text, text, "{label}");
            assert_eq!(purpose.max_len, max_len, "{label}");
        }
        assert_eq!(Purpose::GROUP_LOG.id, 0x1101);
        assert_eq!(Purpose::GROUP_EVIDENCE.id, 0x0205);
        assert_eq!(Purpose::by_id(0x0B08), None);
        assert_eq!(Purpose::by_id(0x1107), None);
        assert_eq!(Purpose::by_id(0x0206), None);
    }

    #[test]
    fn epochs() {
        assert_eq!(Epoch::Day.number(86_400 * 3 + 5), 3);
        assert_eq!(Epoch::Hour.number(7_200), 2);
        assert_eq!(Epoch::Day.not_after(3), 86_400 * 5);
    }
}

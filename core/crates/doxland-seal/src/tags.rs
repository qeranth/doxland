use core::fmt;

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::error::SealError;
use crate::keys::{KEY_LEN, PurposeKey, hkdf32};
use crate::registry::PurposeKeyId;

pub const ACCOUNT_LABEL_PREFIX: &[u8] = b"doxland-account-v1 ";

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct Subkey([u8; KEY_LEN]);

impl Subkey {
    pub fn derive(
        key: &PurposeKey,
        purpose: PurposeKeyId,
        label: &str,
    ) -> Result<Subkey, SealError> {
        Ok(Subkey(hkdf32(
            key.expose(),
            &[],
            &[
                b"doxland-",
                purpose.name().as_bytes(),
                b"-v1 ",
                label.as_bytes(),
                &[0],
            ],
        )?))
    }

    pub fn expose(&self) -> &[u8; KEY_LEN] {
        &self.0
    }

    fn hmac(&self, parts: &[&[u8]]) -> [u8; 32] {
        hmac_sha256(&self.0, parts)
    }

    fn blake3(&self, parts: &[&[u8]]) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new_keyed(&self.0);
        for part in parts {
            hasher.update(part);
        }
        *hasher.finalize().as_bytes()
    }
}

impl fmt::Debug for Subkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Subkey(redacted)")
    }
}

pub(crate) fn hmac_sha256(key: &[u8; KEY_LEN], parts: &[&[u8]]) -> [u8; 32] {
    let mut block = Zeroizing::new([0u8; 64]);
    block[..KEY_LEN].copy_from_slice(key);
    let mut mac = <Hmac<Sha256> as KeyInit>::new((&*block).into());
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

pub(crate) fn first16(full: [u8; 32]) -> [u8; 16] {
    let mut out = [0u8; 16];
    out.copy_from_slice(&full[..16]);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReactionTarget<'a> {
    Paste(&'a str),
    Comment(&'a str),
}

#[derive(Debug, Clone)]
pub struct CoreIds {
    version: u32,
    blob: Subkey,
    title: Subkey,
    content: Subkey,
    block: Subkey,
    ban: Subkey,
    idem: Subkey,
    reaction: Subkey,
    reaction_author: Subkey,
    block_pair: Subkey,
    vote: Subkey,
    page: Subkey,
    frank: Subkey,
    live: Subkey,
    friend_pair: Subkey,
    friend_request: Subkey,
    group_member: Subkey,
    user_group: Subkey,
    group_copy: Subkey,
    group_cursor: Subkey,
    dm_wait: Subkey,
    otk_served: Subkey,
}

impl CoreIds {
    pub fn new(key: &PurposeKey, version: u32) -> Result<CoreIds, SealError> {
        let sub = |label| Subkey::derive(key, PurposeKeyId::CoreIds, label);
        Ok(CoreIds {
            version,
            blob: sub("blob")?,
            title: sub("title")?,
            content: sub("content")?,
            block: sub("block")?,
            ban: sub("ban")?,
            idem: sub("idem")?,
            reaction: sub("reaction")?,
            reaction_author: sub("reaction-author")?,
            block_pair: sub("block-pair")?,
            vote: sub("vote")?,
            page: sub("page")?,
            frank: sub("frank")?,
            live: sub("live-token")?,
            friend_pair: sub("friend-pair")?,
            friend_request: sub("friend-request")?,
            group_member: sub("group-member")?,
            user_group: sub("user-group")?,
            group_copy: sub("group-copy")?,
            group_cursor: sub("group-cursor")?,
            dm_wait: sub("dm-wait")?,
            otk_served: sub("otk-served")?,
        })
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn blob(&self, paste_id: &str, content: &[u8]) -> [u8; 32] {
        self.blob
            .blake3(&[b"doxland-blob-v1\0", paste_id.as_bytes(), &[0], content])
    }

    pub fn title(&self, paste_id: &str, title: &str) -> [u8; 32] {
        self.title.blake3(&[
            b"doxland-title-v1\0",
            paste_id.as_bytes(),
            &[0],
            title.as_bytes(),
        ])
    }

    pub fn content(&self, normalised: &[u8]) -> [u8; 32] {
        self.content.blake3(&[b"doxland-content-v1\0", normalised])
    }

    pub fn block_exact(&self, content: &[u8]) -> [u8; 32] {
        self.block.blake3(&[b"exact\0", content])
    }

    pub fn block_normalized(&self, normalised: &[u8]) -> [u8; 32] {
        self.block.blake3(&[b"normalized\0", normalised])
    }

    pub fn ban(&self, ip_subject: &str) -> [u8; 16] {
        first16(self.ban.hmac(&[b"doxland-ban-v1\0", ip_subject.as_bytes()]))
    }

    pub fn idempotency(&self, canonical: &[u8]) -> [u8; 32] {
        self.idem.hmac(&[canonical])
    }

    pub fn reactor(&self, target: ReactionTarget<'_>, user: &[u8; 16]) -> [u8; 32] {
        let (prefix, id) = match target {
            ReactionTarget::Paste(id) => (b"p:", id),
            ReactionTarget::Comment(id) => (b"c:", id),
        };
        self.reaction
            .hmac(&[b"doxland-reaction-v1\0", prefix, id.as_bytes(), &[0], user])
    }

    pub fn reactor_author(&self, reactor: &[u8; 16], author: &[u8; 16]) -> [u8; 32] {
        self.reaction_author
            .hmac(&[b"doxland-reaction-author-v1\0", reactor, author])
    }

    pub fn block_pair(&self, owner: &[u8; 16], target: &[u8; 16]) -> [u8; 32] {
        self.block_pair
            .hmac(&[b"doxland-block-v1\0", owner, target])
    }

    pub fn vote(&self, week: &str, voter: &[u8; 16]) -> [u8; 32] {
        self.vote
            .hmac(&[b"doxland-vote-v1\0", week.as_bytes(), &[0], voter])
    }

    pub fn frank_key(&self) -> &Subkey {
        &self.frank
    }

    pub fn live_token(&self, token: &[u8; 32]) -> [u8; 16] {
        first16(self.live.hmac(&[b"doxland-live-token-v1\0", token]))
    }

    pub fn page(&self, subject: &str, page: &[u8; 16]) -> [u8; 16] {
        first16(
            self.page
                .hmac(&[b"doxland-page-v1\0", subject.as_bytes(), &[0], page]),
        )
    }

    pub fn prefetch_page(&self, subject: &str, page: &[u8; 16]) -> [u8; 16] {
        first16(self.page.hmac(&[
            b"doxland-page-prefetch-v1\0",
            subject.as_bytes(),
            &[0],
            page,
        ]))
    }

    pub fn friend_pair(&self, owner: &[u8; 16], other: &[u8; 16]) -> [u8; 32] {
        self.friend_pair
            .hmac(&[b"doxland-friend-v1\0", owner, other])
    }

    pub fn friend_request(&self, requester: &[u8; 16], target: &[u8; 16]) -> [u8; 32] {
        self.friend_request
            .hmac(&[b"doxland-friend-request-v1\0", requester, target])
    }

    pub fn group_member(&self, group: &[u8; 16], user: &[u8; 16]) -> [u8; 32] {
        self.group_member
            .hmac(&[b"doxland-group-member-v1\0", group, user])
    }

    pub fn user_group(&self, user: &[u8; 16], group: &[u8; 16]) -> [u8; 32] {
        self.user_group
            .hmac(&[b"doxland-user-group-v1\0", user, group])
    }

    pub fn group_copy(&self, group: &[u8; 16]) -> [u8; 32] {
        self.group_copy.hmac(&[b"doxland-group-copy-v1\0", group])
    }

    pub fn group_cursor(&self, device: &[u8; 16], group: &[u8; 16]) -> [u8; 32] {
        self.group_cursor
            .hmac(&[b"doxland-group-cursor-v1\0", device, group])
    }

    pub fn dm_wait(&self, sender: &[u8; 16], recipient: &[u8; 16]) -> [u8; 32] {
        self.dm_wait
            .hmac(&[b"doxland-dm-wait-v1\0", sender, recipient])
    }

    pub fn otk_served(&self, device: &[u8; 16], key: &[u8; 32]) -> [u8; 32] {
        self.otk_served
            .hmac(&[b"doxland-otk-served-v1\0", device, key])
    }
}

#[derive(Debug, Clone)]
pub struct WebLogin {
    verifier: Subkey,
    recovery: Subkey,
    username: Subkey,
}

impl WebLogin {
    pub fn new(key: &PurposeKey) -> Result<WebLogin, SealError> {
        let sub = |label| Subkey::derive(key, PurposeKeyId::WebLogin, label);
        Ok(WebLogin {
            verifier: sub("verifier")?,
            recovery: sub("recovery")?,
            username: sub("username")?,
        })
    }

    pub fn verifier(&self, user: &[u8; 16], auth_key: &[u8; 32]) -> [u8; 32] {
        self.verifier
            .hmac(&[ACCOUNT_LABEL_PREFIX, b"verifier\0", user, auth_key])
    }

    pub fn recovery(&self, user: &[u8; 16], normalised_code: &str) -> [u8; 32] {
        self.recovery.hmac(&[user, normalised_code.as_bytes()])
    }

    pub fn username(&self, lowercase_typed: &str) -> [u8; 16] {
        first16(self.username.hmac(&[lowercase_typed.as_bytes()]))
    }
}

#[derive(Debug, Clone)]
pub struct TgIds {
    user: Subkey,
    rendered: Subkey,
}

impl TgIds {
    pub fn new(key: &PurposeKey) -> Result<TgIds, SealError> {
        let sub = |label| Subkey::derive(key, PurposeKeyId::TgIds, label);
        Ok(TgIds {
            user: sub("user")?,
            rendered: sub("rendered")?,
        })
    }

    pub fn user(&self, tg_user_id: u64) -> [u8; 32] {
        self.user.hmac(&[&tg_user_id.to_be_bytes()])
    }

    pub fn rendered(&self, text: &str) -> [u8; 32] {
        self.rendered.hmac(&[text.as_bytes()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(byte: u8) -> PurposeKey {
        PurposeKey::from_bytes([byte; 32]).unwrap()
    }

    #[test]
    fn subkeys_are_separated_by_label_and_purpose() {
        let p = key(1);
        let a = Subkey::derive(&p, PurposeKeyId::CoreIds, "blob").unwrap();
        let b = Subkey::derive(&p, PurposeKeyId::CoreIds, "title").unwrap();
        let c = Subkey::derive(&p, PurposeKeyId::CoreSearch, "blob").unwrap();
        assert_ne!(a.expose(), b.expose());
        assert_ne!(a.expose(), c.expose());
        assert_eq!(format!("{a:?}"), "Subkey(redacted)");
    }

    #[test]
    fn blob_tags_include_the_paste_id() {
        let ids = CoreIds::new(&key(2), 1).unwrap();
        let one = ids.blob("AAAAAAAAAAAA", b"same text");
        let two = ids.blob("BBBBBBBBBBBB", b"same text");
        assert_ne!(one, two);
        assert_eq!(one, ids.blob("AAAAAAAAAAAA", b"same text"));
        assert_ne!(
            ids.blob("AAAAAAAAAAAA", b"same text"),
            ids.blob("AAAAAAAAAAA", b"Asame text")
        );
        let other = CoreIds::new(&key(3), 2).unwrap();
        assert_ne!(one, other.blob("AAAAAAAAAAAA", b"same text"));
        assert_eq!(other.version(), 2);
    }

    #[test]
    fn tags_are_domain_separated() {
        let ids = CoreIds::new(&key(4), 1).unwrap();
        assert_ne!(ids.block_exact(b"x"), ids.block_normalized(b"x"));
        assert_ne!(ids.content(b"x"), ids.block_normalized(b"x"));
        let user = [5u8; 16];
        let other = [6u8; 16];
        assert_ne!(
            ids.reactor(ReactionTarget::Paste("AAAAAAAAAAAA"), &user),
            ids.reactor(ReactionTarget::Comment("AAAAAAAAAAAA"), &user)
        );
        assert_ne!(ids.block_pair(&user, &other), ids.block_pair(&other, &user));
        assert_ne!(ids.vote("2026-11-02", &user), ids.vote("2026-11-09", &user));
        assert_eq!(ids.ban("203.0.113.7").len(), 16);
        assert_ne!(
            ids.reactor_author(&user, &other),
            ids.reactor_author(&other, &user)
        );
    }

    #[test]
    fn franking_and_live_token_keys_are_separate_subkeys() {
        let ids = CoreIds::new(&key(4), 1).unwrap();
        let derived = Subkey::derive(&key(4), PurposeKeyId::CoreIds, "frank").unwrap();
        assert_eq!(ids.frank_key().expose(), derived.expose());
        let live = Subkey::derive(&key(4), PurposeKeyId::CoreIds, "live-token").unwrap();
        let token = [3u8; 32];
        assert_eq!(
            ids.live_token(&token),
            first16(hmac_sha256(
                live.expose(),
                &[b"doxland-live-token-v1\0", &token]
            ))
        );
        assert_ne!(ids.live_token(&token), ids.live_token(&[4u8; 32]));
        assert_ne!(ids.frank_key().expose(), live.expose());
    }

    #[test]
    fn page_tags_bind_the_actor_and_the_page() {
        let ids = CoreIds::new(&key(4), 1).unwrap();
        let page = [9u8; 16];
        let mut next = page;
        next[15] ^= 1;
        let user = "u:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b";
        let tag = ids.page(user, &page);
        assert_eq!(tag, ids.page(user, &page));
        assert_ne!(
            tag,
            ids.page("u:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c", &page)
        );
        assert_ne!(tag, ids.page(user, &next));
        assert_ne!(ids.page("ip:ab", &page), ids.page("ip:a", &page));
        let other = CoreIds::new(&key(5), 1).unwrap();
        assert_ne!(tag, other.page(user, &page));
    }

    #[test]
    fn prefetch_page_tags_never_equal_page_tags() {
        let ids = CoreIds::new(&key(4), 1).unwrap();
        let page = [9u8; 16];
        let user = "u:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b";
        assert_ne!(ids.prefetch_page(user, &page), ids.page(user, &page));
        assert_eq!(
            ids.prefetch_page(user, &page),
            ids.prefetch_page(user, &page)
        );
        let page_key = Subkey::derive(&key(4), PurposeKeyId::CoreIds, "page").unwrap();
        assert_eq!(
            ids.prefetch_page(user, &page),
            first16(hmac_sha256(
                page_key.expose(),
                &[b"doxland-page-prefetch-v1\0", user.as_bytes(), &[0], &page]
            ))
        );
    }

    #[test]
    fn round_eight_tags_follow_their_definitions_and_stay_directional() {
        let ids = CoreIds::new(&key(4), 1).unwrap();
        let a = [1u8; 16];
        let b = [2u8; 16];
        let g = [3u8; 16];
        let otk = [4u8; 32];
        let defined: [(&str, &[u8], [u8; 32]); 8] = [
            (
                "friend-pair",
                b"doxland-friend-v1\0",
                ids.friend_pair(&a, &b),
            ),
            (
                "friend-request",
                b"doxland-friend-request-v1\0",
                ids.friend_request(&a, &b),
            ),
            (
                "group-member",
                b"doxland-group-member-v1\0",
                ids.group_member(&g, &a),
            ),
            (
                "user-group",
                b"doxland-user-group-v1\0",
                ids.user_group(&a, &g),
            ),
            ("group-copy", b"doxland-group-copy-v1\0", ids.group_copy(&g)),
            (
                "group-cursor",
                b"doxland-group-cursor-v1\0",
                ids.group_cursor(&a, &g),
            ),
            ("dm-wait", b"doxland-dm-wait-v1\0", ids.dm_wait(&a, &b)),
            (
                "otk-served",
                b"doxland-otk-served-v1\0",
                ids.otk_served(&a, &otk),
            ),
        ];
        let inputs: [&[&[u8]]; 8] = [
            &[&a, &b],
            &[&a, &b],
            &[&g, &a],
            &[&a, &g],
            &[&g],
            &[&a, &g],
            &[&a, &b],
            &[&a, &otk],
        ];
        let mut seen = std::collections::HashSet::new();
        for ((label, prefix, tag), parts) in defined.iter().zip(inputs) {
            let sub = Subkey::derive(&key(4), PurposeKeyId::CoreIds, label).unwrap();
            let mut message: Vec<&[u8]> = vec![prefix];
            message.extend_from_slice(parts);
            assert_eq!(*tag, hmac_sha256(sub.expose(), &message), "{label}");
            assert!(seen.insert(*tag), "{label}");
        }
        assert_ne!(ids.friend_pair(&a, &b), ids.friend_pair(&b, &a));
        assert_ne!(ids.friend_request(&a, &b), ids.friend_request(&b, &a));
        assert_ne!(ids.dm_wait(&a, &b), ids.dm_wait(&b, &a));
        assert_ne!(ids.group_cursor(&a, &g), ids.group_cursor(&b, &g));
        let other = CoreIds::new(&key(5), 2).unwrap();
        assert_ne!(ids.group_copy(&g), other.group_copy(&g));
    }

    #[test]
    fn web_and_telegram_tags() {
        let login = WebLogin::new(&key(7)).unwrap();
        let user = [1u8; 16];
        let auth = [2u8; 32];
        assert_ne!(
            login.verifier(&user, &auth),
            login.verifier(&[0u8; 16], &auth)
        );
        assert_ne!(
            login.recovery(&user, "abcd-efgh"),
            login.recovery(&[3; 16], "abcd-efgh")
        );
        assert_eq!(login.username("ayla_dev"), login.username("ayla_dev"));
        let tg = TgIds::new(&key(8)).unwrap();
        assert_ne!(tg.user(1), tg.user(2));
        assert_ne!(tg.rendered("a"), tg.rendered("b"));
    }
}

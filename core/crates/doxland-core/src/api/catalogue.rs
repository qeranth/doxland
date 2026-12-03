use doxland_store::Role;

use super::op::Verb::{Delete, Get, Head, Patch, Post, Put};
use super::op::{ANON, Answer, Body, KEY, Op, Precondition, SESSION, op};
use crate::ratelimit::Class;

const ALL: u8 = ANON | KEY | SESSION;
const ACCOUNT: u8 = KEY | SESSION;
const PUBLIC: u8 = ANON | SESSION;

pub static OPS: &[Op] = &[
    op("health", Get, "/api/v1/health", "meta")
        .auth(ALL)
        .handler_rate()
        .since("1.0.0"),
    op("openapi", Get, "/api/v1/openapi.yaml", "meta")
        .auth(ALL)
        .handler_rate()
        .since("1.0.0"),
    op("listLanguages", Get, "/api/v1/languages", "meta")
        .auth(ALL)
        .etag()
        .handler_rate()
        .since("1.0.0"),
    op("listRanks", Get, "/api/v1/ranks", "ranks")
        .auth(ALL)
        .etag()
        .handler_rate()
        .since("1.0.0"),
    op("getStats", Get, "/api/v1/stats", "meta")
        .auth(ALL)
        .etag()
        .handler_rate()
        .since("1.0.0"),
    op("powChallenge", Get, "/api/v1/pow/challenge", "pow")
        .auth(ALL)
        .rate(Class::PowChallenge)
        .handler_rate()
        .since("1.0.0"),
    op("getMe", Get, "/api/v1/me", "ranks")
        .auth(ACCOUNT)
        .handler_rate()
        .since("1.0.0"),
    op("listMyPastes", Get, "/api/v1/me/pastes", "pastes")
        .auth(ACCOUNT)
        .cursor()
        .handler_rate()
        .since("1.0.0"),
    op("streamEvents", Get, "/api/v1/events", "events")
        .auth(PUBLIC)
        .rate(Class::EventsStream)
        .event_stream(),
    op("getMyCounts", Get, "/api/v1/me/counts", "me")
        .rate(Class::NotifyRead)
        .etag()
        .events(&["inbox.count"])
        .wrap(Get, "/internal/v1/me/counts"),
    op("listPastes", Get, "/api/v1/pastes", "pastes")
        .auth(ALL)
        .cursor()
        .etag()
        .handler_rate()
        .since("1.0.0"),
    op("createPaste", Post, "/api/v1/pastes", "pastes")
        .auth(ALL)
        .rate(Class::PasteCreate)
        .handler_idempotency()
        .body(Body::Paste)
        .secret(&["delete_token"])
        .handler_rate()
        .since("1.0.0"),
    op("getPaste", Get, "/api/v1/pastes/{id}", "pastes")
        .auth(ALL)
        .rate(Class::PasteRead)
        .handler_etag()
        .handler_rate()
        .since("1.0.0"),
    op("headPaste", Head, "/api/v1/pastes/{id}", "pastes")
        .auth(ALL)
        .rate(Class::PasteRead)
        .handler_rate()
        .handler_etag(),
    op("deletePaste", Delete, "/api/v1/pastes/{id}", "pastes")
        .auth(ALL)
        .rate(Class::PasteDelete)
        .handler_rate()
        .since("1.0.0"),
    op(
        "consumePaste",
        Post,
        "/api/v1/pastes/{id}/consume",
        "pastes",
    )
    .auth(ALL)
    .rate(Class::PasteConsume)
    .handler_rate()
    .since("1.0.0"),
    op(
        "listRevisions",
        Get,
        "/api/v1/pastes/{id}/revisions",
        "pastes",
    )
    .auth(ALL)
    .etag()
    .handler_rate()
    .since("1.0.0"),
    op("editPaste", Post, "/api/v1/pastes/{id}/revisions", "pastes")
        .auth(ACCOUNT)
        .rate(Class::PasteEdit)
        .idempotent()
        .body(Body::Paste)
        .events(&["paste.revision"])
        .handler_rate()
        .since("1.0.0"),
    op(
        "getRevision",
        Get,
        "/api/v1/pastes/{id}/revisions/{n}",
        "pastes",
    )
    .auth(ALL)
    .rate(Class::PasteRead)
    .etag()
    .handler_rate()
    .since("1.0.0"),
    op(
        "removeRevision",
        Post,
        "/api/v1/pastes/{id}/revisions/{n}/remove",
        "pastes",
    )
    .auth(ACCOUNT)
    .rate(Class::PasteEdit)
    .handler_rate()
    .since("1.0.0"),
    op(
        "diffRevisions",
        Get,
        "/api/v1/pastes/{id}/diff/{a}/{b}",
        "pastes",
    )
    .auth(ALL)
    .rate(Class::Diff)
    .etag()
    .handler_rate()
    .since("1.0.0"),
    op("listForks", Get, "/api/v1/pastes/{id}/forks", "pastes")
        .auth(ALL)
        .cursor()
        .etag()
        .handler_rate()
        .since("1.0.0"),
    op(
        "getEnvelopeRevision",
        Get,
        "/api/v1/pastes/{id}/e2e/{envelope_id}",
        "pastes",
    )
    .auth(ALL)
    .rate(Class::PasteRead)
    .etag()
    .handler_rate()
    .since("1.0.0"),
    op(
        "getSimilarPastes",
        Get,
        "/api/v1/pastes/{id}/similar",
        "discovery",
    )
    .auth(ALL)
    .etag()
    .wrap(Get, "/internal/v1/pastes/{id}/similar"),
    op("getNextPaste", Get, "/api/v1/pastes/{id}/next", "discovery")
        .auth(ALL)
        .etag()
        .wrap(Get, "/internal/v1/pastes/{id}/next"),
    op("getPastePeek", Get, "/api/v1/pastes/{id}/peek", "discovery")
        .auth(ALL)
        .rate(Class::PasteRead)
        .etag()
        .wrap(Get, "/internal/v1/pastes/{id}/peek"),
    op(
        "putVaultEntry",
        Put,
        "/api/v1/pastes/{id}/vault-entry",
        "pastes",
    )
    .rate(Class::Bookmark)
    .wrap(Put, "/internal/v1/pastes/{id}/vault-entry"),
    op("rawPaste", Get, "/raw/{id}", "raw")
        .auth(ALL)
        .rate(Class::PasteRead)
        .handler_rate()
        .since("1.0.0"),
    op("rawPasteHead", Head, "/raw/{id}", "raw")
        .auth(ALL)
        .rate(Class::PasteRead)
        .handler_rate()
        .since("1.0.0"),
    op("rawRevision", Get, "/raw/{id}/rev/{n}", "raw")
        .auth(ALL)
        .rate(Class::PasteRead)
        .handler_rate()
        .since("1.0.0"),
    op("rawRevisionHead", Head, "/raw/{id}/rev/{n}", "raw")
        .auth(ALL)
        .rate(Class::PasteRead)
        .handler_rate()
        .since("1.0.0"),
    op("startUpload", Post, "/api/v1/uploads", "photos")
        .auth(ACCOUNT)
        .rate(Class::PhotoStart)
        .idempotent()
        .handler_rate()
        .since("1.0.0"),
    op(
        "getUploadAllowance",
        Get,
        "/api/v1/uploads/allowance",
        "photos",
    )
    .auth(ACCOUNT)
    .wrap(Get, "/internal/v1/uploads/allowance"),
    op(
        "discardUpload",
        Post,
        "/api/v1/uploads/{upload}/discard",
        "photos",
    )
    .auth(ACCOUNT)
    .rate(Class::PhotoStart)
    .wrap(Post, "/internal/v1/uploads/{upload}/discard"),
    op(
        "getHeldPhoto",
        Get,
        "/api/v1/pastes/{id}/photos/{position}/{variant}",
        "photos",
    )
    .rate(Class::PasteRead)
    .wrap(Get, "/internal/v1/pastes/{id}/photos/{position}/{variant}"),
    op(
        "listComments",
        Get,
        "/api/v1/pastes/{id}/comments",
        "comments",
    )
    .auth(ALL)
    .cursor()
    .etag()
    .wrap(Get, "/internal/v1/pastes/{id}/comments"),
    op(
        "addComment",
        Post,
        "/api/v1/pastes/{id}/comments",
        "comments",
    )
    .rate(Class::CommentCreate)
    .idempotent()
    .events(&["paste.comment"])
    .wrap(Post, "/internal/v1/pastes/{id}/comments"),
    op(
        "getReactions",
        Get,
        "/api/v1/pastes/{id}/reactions",
        "comments",
    )
    .auth(ALL)
    .etag(),
    op(
        "putPasteReaction",
        Put,
        "/api/v1/pastes/{id}/reactions/{reaction}",
        "comments",
    )
    .rate(Class::React)
    .body(Body::None)
    .events(&["paste.reaction"])
    .wrap_json(
        Post,
        "/internal/v1/pastes/{id}/reactions",
        r#"{"reaction":{reaction},"on":true}"#,
    ),
    op(
        "deletePasteReaction",
        Delete,
        "/api/v1/pastes/{id}/reactions/{reaction}",
        "comments",
    )
    .rate(Class::React)
    .events(&["paste.reaction"])
    .wrap_json(
        Post,
        "/internal/v1/pastes/{id}/reactions",
        r#"{"reaction":{reaction},"on":false}"#,
    ),
    op(
        "putCommentReaction",
        Put,
        "/api/v1/comments/{cid}/reactions/{reaction}",
        "comments",
    )
    .rate(Class::React)
    .body(Body::None)
    .events(&["paste.reaction"])
    .wrap_json(
        Post,
        "/internal/v1/comments/{cid}/reactions",
        r#"{"reaction":{reaction},"on":true}"#,
    ),
    op(
        "deleteCommentReaction",
        Delete,
        "/api/v1/comments/{cid}/reactions/{reaction}",
        "comments",
    )
    .rate(Class::React)
    .events(&["paste.reaction"])
    .wrap_json(
        Post,
        "/internal/v1/comments/{cid}/reactions",
        r#"{"reaction":{reaction},"on":false}"#,
    ),
    op("getDiscoverHome", Get, "/api/v1/discover/home", "discovery")
        .auth(ALL)
        .etag()
        .wrap(Get, "/internal/v1/discover/home"),
    op(
        "listRecentPastes",
        Get,
        "/api/v1/discover/recent",
        "discovery",
    )
    .auth(ALL)
    .cursor()
    .etag()
    .wrap(Get, "/internal/v1/discover/recent"),
    op(
        "getRandomPaste",
        Get,
        "/api/v1/discover/random",
        "discovery",
    )
    .auth(ALL)
    .wrap(Get, "/internal/v1/discover/random"),
    op("getTrending", Get, "/api/v1/trending", "discovery")
        .auth(ALL)
        .etag()
        .handler_rate()
        .since("1.0.0"),
    op("getBest", Get, "/api/v1/best", "discovery")
        .auth(ALL)
        .etag()
        .wrap(Get, "/internal/v1/best"),
    op("getLive", Get, "/api/v1/live", "discovery")
        .auth(ALL)
        .cursor()
        .wrap(Get, "/internal/v1/live"),
    op("getToday", Get, "/api/v1/today", "discovery")
        .auth(ALL)
        .etag()
        .wrap(Get, "/internal/v1/today"),
    op("getTodayOn", Get, "/api/v1/today/{date}", "discovery")
        .auth(ALL)
        .etag()
        .wrap(Get, "/internal/v1/today/{date}"),
    op("listDays", Get, "/api/v1/days", "discovery")
        .auth(ALL)
        .etag()
        .cursor()
        .wrap(Get, "/internal/v1/days"),
    op(
        "getCollection",
        Get,
        "/api/v1/collections/{collection}",
        "collections",
    )
    .auth(ALL)
    .etag()
    .handler_rate()
    .since("1.0.0"),
    op("listContests", Get, "/api/v1/contests", "contests")
        .auth(ALL)
        .etag()
        .cursor()
        .wrap(Get, "/internal/v1/contests"),
    op(
        "getCurrentContest",
        Get,
        "/api/v1/contests/current",
        "contests",
    )
    .auth(ALL)
    .etag()
    .wrap(Get, "/internal/v1/contests/current"),
    op("getContest", Get, "/api/v1/contests/{week}", "contests")
        .auth(ALL)
        .etag()
        .wrap(Get, "/internal/v1/contests/{week}"),
    op(
        "enterContest",
        Post,
        "/api/v1/contests/{week}/entries",
        "contests",
    )
    .rate(Class::ContestWrite)
    .idempotent()
    .wrap(Post, "/internal/v1/contests/{week}/entries"),
    op(
        "withdrawContestEntry",
        Post,
        "/api/v1/contests/{week}/entries/withdraw",
        "contests",
    )
    .rate(Class::ContestWrite)
    .wrap(Post, "/internal/v1/contests/{week}/entries/withdraw"),
    op(
        "voteContest",
        Post,
        "/api/v1/contests/{week}/votes",
        "contests",
    )
    .rate(Class::ContestWrite)
    .idempotent()
    .wrap(Post, "/internal/v1/contests/{week}/votes"),
    op(
        "listUserCollections",
        Get,
        "/api/v1/users/{username}/collections",
        "users",
    )
    .auth(ALL)
    .rate(Class::ApiList)
    .cursor()
    .etag()
    .wrap(Get, "/internal/v1/users/{username@id}/collections"),
    op(
        "listUserFriends",
        Get,
        "/api/v1/users/{username}/friends",
        "users",
    )
    .auth(ALL)
    .rate(Class::ApiList)
    .cursor()
    .etag()
    .wrap(Get, "/internal/v1/users/{username}/friends"),
    op(
        "listFollowers",
        Get,
        "/api/v1/users/{username}/followers",
        "users",
    )
    .rate(Class::ApiList)
    .cursor()
    .wrap(Get, "/internal/v1/users/{username@id}/followers"),
    op(
        "listFollowing",
        Get,
        "/api/v1/users/{username}/following",
        "users",
    )
    .rate(Class::ApiList)
    .cursor()
    .wrap(Get, "/internal/v1/users/{username@id}/following"),
    op(
        "followUser",
        Put,
        "/api/v1/users/{username}/follow",
        "users",
    )
    .rate(Class::Follow)
    .body(Body::None)
    .wrap_json(
        Post,
        "/internal/v1/users/{username@id}/follow",
        r#"{"on":true}"#,
    ),
    op(
        "unfollowUser",
        Delete,
        "/api/v1/users/{username}/follow",
        "users",
    )
    .rate(Class::Follow)
    .wrap_json(
        Post,
        "/internal/v1/users/{username@id}/follow",
        r#"{"on":false}"#,
    ),
    op("blockUser", Put, "/api/v1/users/{username}/block", "users")
        .rate(Class::Block)
        .body(Body::None)
        .wrap_json(
            Post,
            "/internal/v1/users/{username@id}/block",
            r#"{"on":true}"#,
        ),
    op(
        "unblockUser",
        Delete,
        "/api/v1/users/{username}/block",
        "users",
    )
    .rate(Class::Block)
    .wrap_json(
        Post,
        "/internal/v1/users/{username@id}/block",
        r#"{"on":false}"#,
    ),
    op(
        "createCollection",
        Post,
        "/api/v1/collections",
        "collections",
    )
    .idempotent()
    .wrap(Post, "/internal/v1/collections"),
    op(
        "updateCollection",
        Patch,
        "/api/v1/collections/{collection}",
        "collections",
    )
    .precondition(Precondition::Required("getCollection"))
    .overlay(
        Post,
        "/internal/v1/collections/{collection}/update",
        "getCollection",
        "collection",
        &["title", "description", "visibility"],
    ),
    op(
        "deleteCollection",
        Delete,
        "/api/v1/collections/{collection}",
        "collections",
    )
    .precondition(Precondition::Optional("getCollection"))
    .wrap_json(Post, "/internal/v1/collections/{collection}/delete", "{}")
    .answer(Answer::Empty),
    op(
        "addCollectionItem",
        Post,
        "/api/v1/collections/{collection}/items",
        "collections",
    )
    .idempotent()
    .wrap(Post, "/internal/v1/collections/{collection}/items"),
    op(
        "moveCollectionItem",
        Post,
        "/api/v1/collections/{collection}/items/{id}/move",
        "collections",
    )
    .wrap(
        Post,
        "/internal/v1/collections/{collection}/items/{id}/move",
    )
        .answer(Answer::Empty),
    op(
        "removeCollectionItem",
        Delete,
        "/api/v1/collections/{collection}/items/{id}",
        "collections",
    )
    .wrap_json(
        Post,
        "/internal/v1/collections/{collection}/items/{id}/remove",
        "{}",
    )
        .answer(Answer::Empty),
    op("listFriends", Get, "/api/v1/friends", "friends")
        .rate(Class::ApiList)
        .cursor()
        .wrap(Get, "/internal/v1/friends"),
    op(
        "listFriendRequests",
        Get,
        "/api/v1/friends/requests",
        "friends",
    )
    .rate(Class::ApiList)
    .cursor()
    .wrap(Get, "/internal/v1/friends/requests"),
    op(
        "listSentFriendRequests",
        Get,
        "/api/v1/friends/sent",
        "friends",
    )
    .rate(Class::ApiList)
    .cursor()
    .wrap(Get, "/internal/v1/friends/sent"),
    op(
        "requestFriend",
        Post,
        "/api/v1/friends/{username}/request",
        "friends",
    )
    .rate(Class::FriendWrite)
    .idempotent()
    .events(&["inbox.count"])
    .wrap(Post, "/internal/v1/friends/{username}/request"),
    op(
        "cancelFriendRequest",
        Post,
        "/api/v1/friends/{username}/cancel",
        "friends",
    )
    .rate(Class::FriendWrite)
    .events(&["inbox.count"])
    .wrap(Post, "/internal/v1/friends/{username}/cancel"),
    op(
        "acceptFriend",
        Post,
        "/api/v1/friends/{username}/accept",
        "friends",
    )
    .rate(Class::FriendWrite)
    .events(&["inbox.count"])
    .wrap(Post, "/internal/v1/friends/{username}/accept"),
    op(
        "declineFriend",
        Post,
        "/api/v1/friends/{username}/decline",
        "friends",
    )
    .rate(Class::FriendWrite)
    .events(&["inbox.count"])
    .wrap(Post, "/internal/v1/friends/{username}/decline"),
    op(
        "removeFriend",
        Delete,
        "/api/v1/friends/{username}",
        "friends",
    )
    .rate(Class::FriendWrite)
    .wrap_json(Post, "/internal/v1/friends/{username}/remove", "{}"),
    op(
        "getFriendIdentity",
        Get,
        "/api/v1/friends/{username}/identity",
        "friends",
    )
    .rate(Class::DmFetch)
    .wrap(Get, "/internal/v1/friends/{username}/identity"),
    op("getMyBadges", Get, "/api/v1/me/badges", "me")
        .etag()
        .wrap(Get, "/internal/v1/users/{@me}/badges"),
    op("getMyCrew", Get, "/api/v1/me/crew", "me")
        .etag()
        .wrap(Get, "/internal/v1/account/crew"),
    op("listMyCollections", Get, "/api/v1/me/collections", "me")
        .cursor()
        .etag()
        .wrap(Get, "/internal/v1/account/collections"),
    op("getFollowingFeed", Get, "/api/v1/me/following-feed", "me")
        .cursor()
        .wrap(Get, "/internal/v1/discover/following"),
    op(
        "getNotificationSettings",
        Get,
        "/api/v1/me/notification-settings",
        "me",
    )
    .etag()
    .wrap(Get, "/internal/v1/notifications/prefs"),
    op(
        "putNotificationSettings",
        Put,
        "/api/v1/me/notification-settings",
        "me",
    )
    .rate(Class::ProfileWrite)
    .precondition(Precondition::Optional("getNotificationSettings"))
    .wrap(Post, "/internal/v1/notifications/prefs"),
    op(
        "getMessageSettings",
        Get,
        "/api/v1/me/message-settings",
        "me",
    )
    .etag()
    .wrap(Get, "/internal/v1/dm/settings"),
    op(
        "putMessageSettings",
        Put,
        "/api/v1/me/message-settings",
        "me",
    )
    .rate(Class::ProfileWrite)
    .precondition(Precondition::Optional("getMessageSettings"))
    .wrap(Put, "/internal/v1/dm/settings"),
    op("getFriendSettings", Get, "/api/v1/me/friend-settings", "me")
        .etag()
        .wrap(Get, "/internal/v1/friends/settings"),
    op("putFriendSettings", Put, "/api/v1/me/friend-settings", "me")
        .rate(Class::ProfileWrite)
        .precondition(Precondition::Optional("getFriendSettings"))
        .wrap(Put, "/internal/v1/friends/settings"),
    op("listNotifications", Get, "/api/v1/me/notifications", "me")
        .cursor()
        .wrap(Get, "/internal/v1/notifications"),
    op(
        "readNotifications",
        Post,
        "/api/v1/me/notifications/read",
        "me",
    )
    .rate(Class::NotifyRead)
    .events(&["inbox.count"])
    .wrap(Post, "/internal/v1/notifications/read")
        .answer(Answer::Empty),
    op("putMyBanner", Put, "/api/v1/me/profile/banner", "me")
        .rate(Class::ProfileWrite)
        .wrap(Post, "/internal/v1/users/{@me}/banner"),
    op("deleteMyBanner", Delete, "/api/v1/me/profile/banner", "me")
        .rate(Class::ProfileWrite)
        .wrap_json(Post, "/internal/v1/users/{@me}/banner/delete", "{}"),
    op("getMyStyle", Get, "/api/v1/me/profile/style", "me")
        .etag()
        .wrap(Get, "/internal/v1/account/style"),
    op("putMyStyle", Put, "/api/v1/me/profile/style", "me")
        .rate(Class::StyleWrite)
        .precondition(Precondition::Optional("getMyStyle"))
        .wrap(Put, "/internal/v1/account/style"),
    op("listMyBlocks", Get, "/api/v1/me/blocks", "me")
        .cursor()
        .wrap(Get, "/internal/v1/me/blocks"),
    op("listMyBookmarks", Get, "/api/v1/me/bookmarks", "me")
        .cursor()
        .wrap(Get, "/internal/v1/account/bookmarks"),
    op("listMyAppeals", Get, "/api/v1/me/appeals", "me")
        .cursor()
        .wrap(Get, "/internal/v1/account/appeals"),
    op("getDmIdentity", Get, "/api/v1/dm/identity", "messages")
        .rate(Class::DmFetch)
        .secret(&["identity"])
        .wrap(Get, "/internal/v1/dm/identity"),
    op("createDmIdentity", Post, "/api/v1/dm/identity", "messages")
        .rate(Class::DmBundle)
        .body(Body::Transport)
        .idempotent()
        .secret(&["identity"])
        .wrap(Post, "/internal/v1/dm/identity"),
    op(
        "deleteDmIdentity",
        Delete,
        "/api/v1/dm/identity",
        "messages",
    )
    .rate(Class::DmBundle)
    .wrap(Delete, "/internal/v1/dm/identity"),
    op(
        "getPeerIdentity",
        Get,
        "/api/v1/dm/users/{username}/identity",
        "messages",
    )
    .rate(Class::DmFetch)
    .wrap(Get, "/internal/v1/dm/users/{username}/identity"),
    op("putDmRoster", Put, "/api/v1/dm/roster", "messages")
        .rate(Class::DmBundle)
        .body(Body::Transport)
        .wrap(Put, "/internal/v1/dm/roster"),
    op("addDmDevice", Post, "/api/v1/dm/devices", "messages")
        .rate(Class::DmBundle)
        .body(Body::Transport)
        .idempotent()
        .wrap(Post, "/internal/v1/dm/devices"),
    op(
        "uploadDmDeviceKeys",
        Post,
        "/api/v1/dm/devices/{device}/keys",
        "messages",
    )
    .rate(Class::DmBundle)
    .body(Body::Transport)
    .wrap(Post, "/internal/v1/dm/devices/{device}/keys"),
    op(
        "rotateDmFallbackKey",
        Post,
        "/api/v1/dm/devices/{device}/fallback",
        "messages",
    )
    .rate(Class::DmBundle)
    .body(Body::Transport)
    .wrap(Post, "/internal/v1/dm/devices/{device}/fallback"),
    op(
        "removeDmDevice",
        Delete,
        "/api/v1/dm/devices/{device}",
        "messages",
    )
    .rate(Class::DmBundle)
    .wrap(Delete, "/internal/v1/dm/devices/{device}"),
    op(
        "getDmBundle",
        Get,
        "/api/v1/dm/users/{username}/devices/{device}/bundle",
        "messages",
    )
    .rate(Class::DmFetch)
    .wrap(
        Get,
        "/internal/v1/dm/users/{username}/devices/{device}/bundle",
    ),
    op("getDmBundles", Post, "/api/v1/dm/bundles", "messages")
        .rate(Class::DmFetch)
        .body(Body::Transport)
        .wrap(Post, "/internal/v1/dm/bundles"),
    op(
        "listConversations",
        Get,
        "/api/v1/dm/conversations",
        "messages",
    )
    .rate(Class::DmFetch)
    .cursor()
    .wrap(Get, "/internal/v1/dm/conversations"),
    op(
        "listConversationRequests",
        Get,
        "/api/v1/dm/requests",
        "messages",
    )
    .rate(Class::DmFetch)
    .cursor()
    .wrap(Get, "/internal/v1/dm/requests"),
    op(
        "acceptConversation",
        Post,
        "/api/v1/dm/conversations/{conv}/accept",
        "messages",
    )
    .rate(Class::DmFetch)
    .wrap(Post, "/internal/v1/dm/conversations/{conv}/accept"),
    op(
        "declineConversation",
        Post,
        "/api/v1/dm/conversations/{conv}/decline",
        "messages",
    )
    .rate(Class::DmFetch)
    .wrap(Post, "/internal/v1/dm/conversations/{conv}/decline"),
    op(
        "muteConversation",
        Post,
        "/api/v1/dm/conversations/{conv}/mute",
        "messages",
    )
    .rate(Class::DmFetch)
    .wrap(Post, "/internal/v1/dm/conversations/{conv}/mute"),
    op(
        "unmuteConversation",
        Post,
        "/api/v1/dm/conversations/{conv}/unmute",
        "messages",
    )
    .rate(Class::DmFetch)
    .wrap(Post, "/internal/v1/dm/conversations/{conv}/unmute"),
    op(
        "hideConversation",
        Post,
        "/api/v1/dm/conversations/{conv}/hide",
        "messages",
    )
    .rate(Class::DmFetch)
    .wrap(Post, "/internal/v1/dm/conversations/{conv}/hide"),
    op("sendDm", Post, "/api/v1/dm/send", "messages")
        .rate(Class::DmSend)
        .body(Body::Transport)
        .idempotent()
        .events(&["dm.message"])
        .wrap(Post, "/internal/v1/dm/send"),
    op(
        "getDmPending",
        Get,
        "/api/v1/dm/pending/{device}",
        "messages",
    )
    .rate(Class::DmFetch)
    .wrap(Get, "/internal/v1/dm/pending/{device}"),
    op(
        "ackDmPending",
        Post,
        "/api/v1/dm/pending/{device}/ack",
        "messages",
    )
    .rate(Class::DmFetch)
    .body(Body::Transport)
    .wrap(Post, "/internal/v1/dm/pending/{device}/ack"),
    op("getDmUnread", Get, "/api/v1/dm/unread", "messages")
        .rate(Class::DmFetch)
        .wrap(Get, "/internal/v1/dm/unread"),
    op("getDmWith", Get, "/api/v1/dm/with/{username}", "messages")
        .rate(Class::DmFetch)
        .wrap(Get, "/internal/v1/dm/with/{username}"),
    op(
        "waitDmWith",
        Post,
        "/api/v1/dm/with/{username}/wait",
        "messages",
    )
    .rate(Class::DmConversation)
    .wrap(Post, "/internal/v1/dm/with/{username}/wait"),
    op("reportDm", Post, "/api/v1/dm/reports", "messages")
        .rate(Class::ReportCreate)
        .body(Body::Transport)
        .idempotent()
        .wrap(Post, "/internal/v1/dm/reports"),
    op("listGroups", Get, "/api/v1/groups", "groups")
        .rate(Class::GroupFetch)
        .cursor()
        .wrap(Get, "/internal/v1/groups"),
    op("createGroup", Post, "/api/v1/groups", "groups")
        .rate(Class::GroupWrite)
        .body(Body::Transport)
        .idempotent()
        .events(&["group.state"])
        .wrap(Post, "/internal/v1/groups"),
    op("reserveGroup", Post, "/api/v1/groups/reserve", "groups")
        .rate(Class::GroupWrite)
        .wrap(Post, "/internal/v1/groups/reserve"),
    op("listGroupInvites", Get, "/api/v1/groups/invites", "groups")
        .rate(Class::GroupFetch)
        .cursor()
        .wrap(Get, "/internal/v1/groups/invites"),
    op("getGroupsUnread", Get, "/api/v1/groups/unread", "groups")
        .rate(Class::GroupFetch)
        .wrap(Get, "/internal/v1/groups/unread"),
    op(
        "getGroupCopies",
        Get,
        "/api/v1/groups/copies/{device}",
        "groups",
    )
    .rate(Class::GroupFetch)
    .wrap(Get, "/internal/v1/groups/copies/{device}"),
    op(
        "ackGroupCopies",
        Post,
        "/api/v1/groups/copies/{device}/ack",
        "groups",
    )
    .rate(Class::GroupFetch)
    .body(Body::Transport)
    .wrap(Post, "/internal/v1/groups/copies/{device}/ack"),
    op(
        "joinGroup",
        Post,
        "/api/v1/groups/invites/{gid}/join",
        "groups",
    )
    .rate(Class::GroupWrite)
    .body(Body::Transport)
    .events(&["group.state"])
    .wrap(Post, "/internal/v1/groups/invites/{gid}/join"),
    op(
        "declineGroupInvite",
        Post,
        "/api/v1/groups/invites/{gid}/decline",
        "groups",
    )
    .rate(Class::GroupWrite)
    .wrap(Post, "/internal/v1/groups/invites/{gid}/decline"),
    op("getGroup", Get, "/api/v1/groups/{gid}", "groups")
        .rate(Class::GroupFetch)
        .wrap(Get, "/internal/v1/groups/{gid}"),
    op(
        "listGroupMembers",
        Get,
        "/api/v1/groups/{gid}/members",
        "groups",
    )
    .rate(Class::GroupFetch)
    .wrap(Get, "/internal/v1/groups/{gid}/members"),
    op(
        "getGroupIdentities",
        Get,
        "/api/v1/groups/{gid}/identities",
        "groups",
    )
    .rate(Class::GroupBundle)
    .wrap(Get, "/internal/v1/groups/{gid}/identities"),
    op(
        "getGroupLacking",
        Get,
        "/api/v1/groups/{gid}/lacking",
        "groups",
    )
    .rate(Class::GroupFetch)
    .wrap(Get, "/internal/v1/groups/{gid}/lacking"),
    op("getGroupLog", Get, "/api/v1/groups/{gid}/log", "groups")
        .rate(Class::GroupFetch)
        .sequence()
        .wrap(Get, "/internal/v1/groups/{gid}/log"),
    op("appendGroupLog", Post, "/api/v1/groups/{gid}/log", "groups")
        .rate(Class::GroupWrite)
        .body(Body::Transport)
        .events(&["group.state"])
        .wrap(Post, "/internal/v1/groups/{gid}/log"),
    op(
        "getGroupEpochs",
        Get,
        "/api/v1/groups/{gid}/epochs",
        "groups",
    )
    .rate(Class::GroupFetch)
    .sequence()
    .wrap(Get, "/internal/v1/groups/{gid}/epochs"),
    op(
        "rotateGroupEpoch",
        Post,
        "/api/v1/groups/{gid}/epochs",
        "groups",
    )
    .rate(Class::GroupWrite)
    .body(Body::Transport)
    .events(&["group.state"])
    .wrap(Post, "/internal/v1/groups/{gid}/epochs"),
    op("getGroupState", Get, "/api/v1/groups/{gid}/state", "groups")
        .rate(Class::GroupFetch)
        .wrap(Get, "/internal/v1/groups/{gid}/state"),
    op("putGroupState", Put, "/api/v1/groups/{gid}/state", "groups")
        .rate(Class::GroupWrite)
        .body(Body::Transport)
        .events(&["group.state"])
        .wrap(Put, "/internal/v1/groups/{gid}/state"),
    op(
        "sendGroupMessage",
        Post,
        "/api/v1/groups/{gid}/messages",
        "groups",
    )
    .rate(Class::DmSend)
    .body(Body::Transport)
    .idempotent()
    .events(&["group.message"])
    .wrap(Post, "/internal/v1/groups/{gid}/messages"),
    op(
        "getGroupMessages",
        Get,
        "/api/v1/groups/{gid}/messages/{device}",
        "groups",
    )
    .rate(Class::GroupFetch)
    .sequence()
    .wrap(Get, "/internal/v1/groups/{gid}/messages/{device}"),
    op(
        "putGroupCursor",
        Put,
        "/api/v1/groups/{gid}/cursor",
        "groups",
    )
    .rate(Class::GroupFetch)
    .wrap(Put, "/internal/v1/groups/{gid}/cursor"),
    op(
        "reportGroup",
        Post,
        "/api/v1/groups/{gid}/reports",
        "groups",
    )
    .rate(Class::ReportCreate)
    .body(Body::Transport)
    .idempotent()
    .wrap(Post, "/internal/v1/groups/{gid}/report"),
    op(
        "cancelGroupInvite",
        Post,
        "/api/v1/groups/{gid}/invites/{username}/cancel",
        "groups",
    )
    .rate(Class::GroupWrite)
    .wrap(Post, "/internal/v1/groups/{gid}/invites/{username}/cancel"),
    op("muteGroup", Post, "/api/v1/groups/{gid}/mute", "groups")
        .rate(Class::GroupWrite)
        .wrap(Post, "/internal/v1/groups/{gid}/mute"),
    op("unmuteGroup", Post, "/api/v1/groups/{gid}/unmute", "groups")
        .rate(Class::GroupWrite)
        .wrap(Post, "/internal/v1/groups/{gid}/unmute"),
    op("createCrew", Post, "/api/v1/crews", "crews")
        .rate(Class::CrewWrite)
        .idempotent()
        .wrap(Post, "/internal/v1/crews"),
    op("getCrew", Get, "/api/v1/crews/{tag}", "crews")
        .auth(ALL)
        .etag()
        .wrap(Get, "/internal/v1/crews/{tag}"),
    op("updateCrew", Patch, "/api/v1/crews/{tag}", "crews")
        .rate(Class::CrewWrite)
        .precondition(Precondition::Required("getCrew"))
        .wrap(Patch, "/internal/v1/crews/{tag}"),
    op("deleteCrew", Delete, "/api/v1/crews/{tag}", "crews")
        .rate(Class::CrewWrite)
        .wrap(Delete, "/internal/v1/crews/{tag}"),
    op(
        "listCrewMembers",
        Get,
        "/api/v1/crews/{tag}/members",
        "crews",
    )
    .auth(ALL)
    .rate(Class::ApiList)
    .etag()
    .wrap(Get, "/internal/v1/crews/{tag}/members"),
    op("listCrewPastes", Get, "/api/v1/crews/{tag}/pastes", "crews")
        .auth(ALL)
        .cursor()
        .etag()
        .wrap(Get, "/internal/v1/crews/{tag}/pastes"),
    op("inviteToCrew", Post, "/api/v1/crews/{tag}/invite", "crews")
        .rate(Class::CrewWrite)
        .events(&["inbox.count"])
        .wrap(Post, "/internal/v1/crews/{tag}/invites"),
    op(
        "cancelCrewInvite",
        Post,
        "/api/v1/crews/{tag}/invites/{username}/cancel",
        "crews",
    )
    .rate(Class::CrewWrite)
    .wrap(Post, "/internal/v1/crews/{tag}/invites/{username}/cancel"),
    op("joinCrew", Post, "/api/v1/crews/{tag}/join", "crews")
        .rate(Class::CrewWrite)
        .wrap(Post, "/internal/v1/crews/{tag}/invites/accept"),
    op(
        "declineCrewInvite",
        Post,
        "/api/v1/crews/{tag}/decline",
        "crews",
    )
    .rate(Class::CrewWrite)
    .wrap(Post, "/internal/v1/crews/{tag}/invites/decline"),
    op("askToJoinCrew", Post, "/api/v1/crews/{tag}/ask", "crews")
        .rate(Class::CrewWrite)
        .events(&["inbox.count"])
        .wrap(Post, "/internal/v1/crews/{tag}/requests"),
    op("leaveCrew", Post, "/api/v1/crews/{tag}/leave", "crews")
        .rate(Class::CrewWrite)
        .wrap(Post, "/internal/v1/crews/{tag}/leave"),
    op(
        "acceptCrewRequest",
        Post,
        "/api/v1/crews/{tag}/requests/{username}/accept",
        "crews",
    )
    .rate(Class::CrewWrite)
    .wrap(Post, "/internal/v1/crews/{tag}/requests/{username}/accept"),
    op(
        "declineCrewRequest",
        Post,
        "/api/v1/crews/{tag}/requests/{username}/decline",
        "crews",
    )
    .rate(Class::CrewWrite)
    .wrap(Post, "/internal/v1/crews/{tag}/requests/{username}/decline"),
    op(
        "setCrewMemberRole",
        Post,
        "/api/v1/crews/{tag}/members/{username}/role",
        "crews",
    )
    .rate(Class::CrewWrite)
    .wrap(Post, "/internal/v1/crews/{tag}/members/{username}/role"),
    op(
        "removeCrewMember",
        Post,
        "/api/v1/crews/{tag}/members/{username}/remove",
        "crews",
    )
    .rate(Class::CrewWrite)
    .wrap(Post, "/internal/v1/crews/{tag}/members/{username}/remove"),
    op(
        "transferCrew",
        Post,
        "/api/v1/crews/{tag}/transfer",
        "crews",
    )
    .rate(Class::CrewWrite)
    .wrap(Post, "/internal/v1/crews/{tag}/transfer"),
    op("reportCrew", Post, "/api/v1/crews/{tag}/reports", "crews")
        .rate(Class::ReportCreate)
        .idempotent()
        .wrap(Post, "/internal/v1/crews/{tag}/report"),
    op("getCrewLog", Get, "/api/v1/crews/{tag}/log", "crews")
        .rate(Class::DmFetch)
        .sequence()
        .wrap(Get, "/internal/v1/crews/{tag}/log"),
    op("appendCrewLog", Post, "/api/v1/crews/{tag}/log", "crews")
        .rate(Class::CrewWrite)
        .body(Body::Transport)
        .wrap(Post, "/internal/v1/crews/{tag}/log"),
    op("getCrewEpochs", Get, "/api/v1/crews/{tag}/epochs", "crews")
        .rate(Class::DmFetch)
        .wrap(Get, "/internal/v1/crews/{tag}/epochs"),
    op(
        "rotateCrewEpoch",
        Post,
        "/api/v1/crews/{tag}/epochs",
        "crews",
    )
    .rate(Class::CrewWrite)
    .body(Body::Transport)
    .wrap(Post, "/internal/v1/crews/{tag}/epochs"),
    op("grantCrewKeys", Post, "/api/v1/crews/{tag}/grants", "crews")
        .rate(Class::CrewWrite)
        .body(Body::Transport)
        .wrap(Post, "/internal/v1/crews/{tag}/grants"),
    op(
        "getMyCrewGrants",
        Get,
        "/api/v1/crews/{tag}/grants/mine",
        "crews",
    )
    .rate(Class::DmFetch)
    .wrap(Get, "/internal/v1/crews/{tag}/grants/mine"),
    op(
        "getMyCrewKeys",
        Get,
        "/api/v1/crews/{tag}/keys/mine",
        "crews",
    )
    .rate(Class::DmFetch)
    .wrap(Get, "/internal/v1/crews/{tag}/keys/mine"),
    op(
        "putMyCrewKeys",
        Put,
        "/api/v1/crews/{tag}/keys/mine",
        "crews",
    )
    .rate(Class::CrewWrite)
    .body(Body::Transport)
    .wrap(Put, "/internal/v1/crews/{tag}/keys/mine"),
    op(
        "getCrewIdentities",
        Get,
        "/api/v1/crews/{tag}/identities",
        "crews",
    )
    .rate(Class::DmFetch)
    .wrap(Get, "/internal/v1/crews/{tag}/identities"),
    op("getCrewChat", Get, "/api/v1/crews/{tag}/chat", "crews")
        .rate(Class::DmFetch)
        .wrap(Get, "/internal/v1/crews/{tag}/chat"),
    op("reportPaste", Post, "/api/v1/pastes/{id}/reports", "pastes")
        .auth(PUBLIC)
        .rate(Class::ReportCreate)
        .idempotent()
        .wrap_merge(
            Post,
            "/internal/v1/reports",
            r#"{"target":"paste","paste_id":{id},"comment_id":null,"collection_id":null,"review_token":null}"#,
            &["pow"],
        ),
    op(
        "reportComment",
        Post,
        "/api/v1/comments/{cid}/reports",
        "comments",
    )
    .auth(PUBLIC)
    .rate(Class::ReportCreate)
    .idempotent()
    .wrap_merge(
        Post,
        "/internal/v1/reports",
        r#"{"target":"comment","paste_id":{cid@paste},"comment_id":{cid},"collection_id":null,"review_token":null}"#,
            &["pow"],
        ),
    op(
        "reportCollection",
        Post,
        "/api/v1/collections/{collection}/reports",
        "collections",
    )
    .auth(PUBLIC)
    .rate(Class::ReportCreate)
    .idempotent()
    .wrap_merge(
        Post,
        "/internal/v1/reports",
        r#"{"target":"collection","paste_id":null,"comment_id":null,"collection_id":{collection},"review_token":null}"#,
            &["pow"],
        ),
    op(
        "reportUser",
        Post,
        "/api/v1/users/{username}/reports",
        "users",
    )
    .auth(PUBLIC)
    .rate(Class::ReportCreate)
    .idempotent()
    .wrap_merge(
        Post,
        "/internal/v1/reports",
        r#"{"target":"user","paste_id":null,"comment_id":null,"collection_id":null,"user_id":{username@id},"review_token":null}"#,
            &["pow"],
        ),
    op(
        "deleteComment",
        Delete,
        "/api/v1/comments/{cid}",
        "comments",
    )
    .rate(Class::CommentCreate)
    .wrap(Post, "/internal/v1/comments/{cid}/delete")
        .answer(Answer::Empty),
    op("getUser", Get, "/api/v1/users/{username}", "users")
        .auth(ALL)
        .rate(Class::ApiList)
        .etag()
        .wrap(Get, "/internal/v1/users/{username@id}/profile"),
    op(
        "getUserRelation",
        Get,
        "/api/v1/users/{username}/relation",
        "users",
    )
    .rate(Class::ApiList)
    .wrap(Get, "/internal/v1/users/{username@id}/relation"),
    op(
        "listUserPastes",
        Get,
        "/api/v1/users/{username}/pastes",
        "users",
    )
    .auth(ALL)
    .rate(Class::ApiList)
    .cursor()
    .etag()
    .wrap(Get, "/internal/v1/users/{username@id}/pastes"),
    op("search", Get, "/api/v1/search", "discovery")
        .auth(ALL)
        .rate(Class::Search)
        .cursor()
        .wrap(Get, "/internal/v1/search"),
    op("listApiKeys", Get, "/api/v1/me/api-keys", "me").wrap(Get, "/internal/v1/account/api-keys"),
    op("createApiKey", Post, "/api/v1/me/api-keys", "me")
        .rate(Class::ApiKeyCreate)
        .idempotent()
        .secret(&["key"])
        .wrap(Post, "/internal/v1/account/api-keys"),
    op("revokeApiKey", Delete, "/api/v1/me/api-keys/{key}", "me")
        .wrap(Post, "/internal/v1/account/api-keys/{key}/revoke"),
    op("bookmarkPaste", Put, "/api/v1/pastes/{id}/bookmark", "me")
        .rate(Class::Bookmark)
        .body(Body::None)
        .wrap(Post, "/internal/v1/pastes/{id}/bookmark")
        .answer(Answer::Empty),
    op(
        "unbookmarkPaste",
        Delete,
        "/api/v1/pastes/{id}/bookmark",
        "me",
    )
    .rate(Class::Bookmark)
    .wrap(Post, "/internal/v1/pastes/{id}/unbookmark")
        .answer(Answer::Empty),
    op("getPasteAppeal", Get, "/api/v1/pastes/{id}/appeals", "me")
        .wrap(Get, "/internal/v1/pastes/{id}/appeal"),
    op("appealPaste", Post, "/api/v1/pastes/{id}/appeals", "me")
        .rate(Class::AppealCreate)
        .idempotent()
        .wrap(Post, "/internal/v1/pastes/{id}/appeal"),
    op("getMyProfile", Get, "/api/v1/me/profile", "me")
        .etag()
        .wrap(Get, "/internal/v1/users/{@me}/profile"),
    op("putMyBio", Put, "/api/v1/me/profile/bio", "me")
        .rate(Class::ProfileWrite)
        .precondition(Precondition::Optional("getMyProfile"))
        .wrap(Put, "/internal/v1/account/bio"),
    op("deleteMyBio", Delete, "/api/v1/me/profile/bio", "me")
        .rate(Class::ProfileWrite)
        .wrap_json(Post, "/internal/v1/account/bio/delete", "{}")
        .answer(Answer::Empty),
    op("putMyPins", Put, "/api/v1/me/profile/pins", "me")
        .rate(Class::ProfileWrite)
        .precondition(Precondition::Required("getMyProfile"))
        .wrap(Put, "/internal/v1/account/pins"),
    op("staffGetStats", Get, "/api/v1/staff/stats", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .wrap(Get, "/internal/v1/mod/stats"),
    op("staffListPastes", Get, "/api/v1/staff/pastes", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .cursor()
        .wrap(Get, "/internal/v1/mod/pastes"),
    op("staffGetPaste", Get, "/api/v1/staff/pastes/{id}", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .wrap(Get, "/internal/v1/mod/pastes/{id}"),
    op(
        "staffHidePaste",
        Post,
        "/api/v1/staff/pastes/{id}/hide",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/pastes/{id}/hide"),
    op(
        "staffRemovePaste",
        Post,
        "/api/v1/staff/pastes/{id}/remove",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/pastes/{id}/remove"),
    op(
        "staffRestorePaste",
        Post,
        "/api/v1/staff/pastes/{id}/restore",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/pastes/{id}/restore"),
    op(
        "staffPurgePaste",
        Post,
        "/api/v1/staff/pastes/{id}/purge",
        "staff",
    )
    .role(Role::Admin)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/pastes/{id}/purge"),
    op(
        "staffPinPaste",
        Post,
        "/api/v1/staff/pastes/{id}/pin",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/pastes/{id}/pin"),
    op(
        "staffUnpinPaste",
        Post,
        "/api/v1/staff/pastes/{id}/unpin",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/pastes/{id}/unpin"),
    op(
        "staffBlockPaste",
        Post,
        "/api/v1/staff/pastes/{id}/block",
        "staff",
    )
    .role(Role::Admin)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/pastes/{id}/block"),
    op(
        "staffBanPasteCreator",
        Post,
        "/api/v1/staff/pastes/{id}/ban-creator",
        "staff",
    )
    .role(Role::Admin)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/pastes/{id}/ban-creator"),
    op(
        "staffRemoveRevision",
        Post,
        "/api/v1/staff/pastes/{id}/revisions/{n}/remove",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/pastes/{id}/revisions/{n}/remove"),
    op(
        "staffSuppressChannelPaste",
        Post,
        "/api/v1/staff/channel/pastes/{id}/suppress",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/channel/pastes/{id}/suppress"),
    op(
        "staffUnsuppressChannelPaste",
        Post,
        "/api/v1/staff/channel/pastes/{id}/unsuppress",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/channel/pastes/{id}/unsuppress"),
    op(
        "staffListChannelRestrictions",
        Get,
        "/api/v1/staff/channel/restrictions",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .cursor()
        .wrap(Get, "/internal/v1/mod/channel/restrictions"),
    op(
        "staffRestrictChannelUser",
        Post,
        "/api/v1/staff/channel/restrictions",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/channel/restrictions"),
    op(
        "staffLiftChannelRestriction",
        Post,
        "/api/v1/staff/channel/restrictions/{restriction}/lift",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(
        Post,
        "/internal/v1/mod/channel/restrictions/{restriction}/lift",
    ),
    op(
        "staffGetChannelUser",
        Get,
        "/api/v1/staff/channel/users/{user}",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Get, "/internal/v1/mod/channel/users/{user}"),
    op(
        "staffGetComment",
        Get,
        "/api/v1/staff/comments/{cid}",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Get, "/internal/v1/mod/comments/{cid}"),
    op(
        "staffHideComment",
        Post,
        "/api/v1/staff/comments/{cid}/hide",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/comments/{cid}/hide"),
    op(
        "staffRestoreComment",
        Post,
        "/api/v1/staff/comments/{cid}/restore",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/comments/{cid}/restore"),
    op(
        "staffDeleteComment",
        Post,
        "/api/v1/staff/comments/{cid}/delete",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/comments/{cid}/delete"),
    op("staffListReports", Get, "/api/v1/staff/reports", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .cursor()
        .wrap(Get, "/internal/v1/mod/reports"),
    op(
        "staffGetReport",
        Get,
        "/api/v1/staff/reports/{report}",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Get, "/internal/v1/mod/reports/{report}"),
    op(
        "staffResolveReport",
        Post,
        "/api/v1/staff/reports/{report}/resolve",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .events(&["staff.queue"])
    .wrap(Post, "/internal/v1/mod/reports/{report}/resolve"),
    op("staffListFlags", Get, "/api/v1/staff/flags", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .cursor()
        .wrap(Get, "/internal/v1/mod/flags"),
    op("staffGetFlag", Get, "/api/v1/staff/flags/{flag}", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .wrap(Get, "/internal/v1/mod/flags/{flag}"),
    op(
        "staffResolveFlag",
        Post,
        "/api/v1/staff/flags/{flag}/resolve",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .events(&["staff.queue"])
    .wrap(Post, "/internal/v1/mod/flags/{flag}/resolve"),
    op("staffListAppeals", Get, "/api/v1/staff/appeals", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .cursor()
        .wrap(Get, "/internal/v1/mod/appeals"),
    op(
        "staffGetAppeal",
        Get,
        "/api/v1/staff/appeals/{appeal}",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Get, "/internal/v1/mod/appeals/{appeal}"),
    op(
        "staffDecideAppeal",
        Post,
        "/api/v1/staff/appeals/{appeal}/decide",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .events(&["staff.queue"])
    .wrap(Post, "/internal/v1/mod/appeals/{appeal}/decide"),
    op("staffListNotes", Get, "/api/v1/staff/notes", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .cursor()
        .wrap(Get, "/internal/v1/mod/notes"),
    op("staffAddNote", Post, "/api/v1/staff/notes", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .idempotent()
        .wrap(Post, "/internal/v1/mod/notes"),
    op(
        "staffDeleteNote",
        Post,
        "/api/v1/staff/notes/{note}/delete",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/notes/{note}/delete"),
    op("staffRunBulk", Post, "/api/v1/staff/bulk", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .idempotent()
        .wrap(Post, "/internal/v1/mod/bulk"),
    op(
        "staffListCollections",
        Get,
        "/api/v1/staff/collections",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .cursor()
    .wrap(Get, "/internal/v1/mod/collections"),
    op(
        "staffGetCollection",
        Get,
        "/api/v1/staff/collections/{collection}",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Get, "/internal/v1/mod/collections/{collection}"),
    op(
        "staffHideCollection",
        Post,
        "/api/v1/staff/collections/{collection}/hide",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/collections/{collection}/hide"),
    op(
        "staffRestoreCollection",
        Post,
        "/api/v1/staff/collections/{collection}/restore",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/collections/{collection}/restore"),
    op(
        "staffRemoveCollection",
        Post,
        "/api/v1/staff/collections/{collection}/remove",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/collections/{collection}/remove"),
    op(
        "staffListBlocklist",
        Get,
        "/api/v1/staff/blocklist",
        "staff",
    )
    .role(Role::Admin)
    .rate(Class::Mod)
    .cursor()
    .wrap(Get, "/internal/v1/mod/blocklist"),
    op(
        "staffAddBlocklist",
        Post,
        "/api/v1/staff/blocklist",
        "staff",
    )
    .role(Role::Admin)
    .rate(Class::Mod)
    .idempotent()
    .wrap(Post, "/internal/v1/mod/blocklist"),
    op(
        "staffDeleteBlocklist",
        Post,
        "/api/v1/staff/blocklist/{block}/delete",
        "staff",
    )
    .role(Role::Admin)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/blocklist/{block}/delete"),
    op("staffListBans", Get, "/api/v1/staff/bans", "staff")
        .role(Role::Admin)
        .rate(Class::Mod)
        .cursor()
        .wrap(Get, "/internal/v1/mod/bans"),
    op("staffAddBan", Post, "/api/v1/staff/bans", "staff")
        .role(Role::Admin)
        .rate(Class::Mod)
        .idempotent()
        .wrap(Post, "/internal/v1/mod/bans"),
    op(
        "staffLiftBan",
        Post,
        "/api/v1/staff/bans/{ban}/lift",
        "staff",
    )
    .role(Role::Admin)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/bans/{ban}/lift"),
    op(
        "staffLiftBansOfSubject",
        Post,
        "/api/v1/staff/bans/lift-subject",
        "staff",
    )
    .role(Role::Admin)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/bans/lift-subject"),
    op("staffListJobs", Get, "/api/v1/staff/jobs", "staff")
        .role(Role::Admin)
        .rate(Class::Mod)
        .cursor()
        .wrap(Get, "/internal/v1/mod/jobs"),
    op(
        "staffRetryJob",
        Post,
        "/api/v1/staff/jobs/{job}/retry",
        "staff",
    )
    .role(Role::Admin)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/jobs/{job}/retry"),
    op("staffListAudit", Get, "/api/v1/staff/audit", "staff")
        .role(Role::Admin)
        .rate(Class::Mod)
        .wrap(Get, "/internal/v1/mod/audit"),
    op(
        "staffVerifyAudit",
        Post,
        "/api/v1/staff/audit/verify",
        "staff",
    )
    .role(Role::Admin)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/audit/verify"),
    op("staffListCrews", Get, "/api/v1/staff/crews", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .cursor()
        .wrap(Get, "/internal/v1/mod/crews"),
    op(
        "staffSearchCrews",
        Get,
        "/api/v1/staff/crews/search/{prefix}",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Get, "/internal/v1/mod/crews/search/{prefix}"),
    op("staffGetCrew", Get, "/api/v1/staff/crews/{tag}", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .wrap(Get, "/internal/v1/mod/crews/{tag}"),
    op(
        "staffModerateCrew",
        Post,
        "/api/v1/staff/crews/{tag}/{action}",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/crews/{tag}/{action}"),
    op("staffListGroups", Get, "/api/v1/staff/groups", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .cursor()
        .wrap(Get, "/internal/v1/mod/groups"),
    op("staffGetGroup", Get, "/api/v1/staff/groups/{gid}", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .wrap(Get, "/internal/v1/mod/groups/{gid}"),
    op(
        "staffCloseGroup",
        Post,
        "/api/v1/staff/groups/{gid}/close",
        "staff",
    )
    .role(Role::Admin)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/groups/{gid}/close"),
    op(
        "staffSuspendGroups",
        Post,
        "/api/v1/staff/group-suspensions/{user}/{action}",
        "staff",
    )
    .role(Role::Admin)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/group-suspensions/{user}/{action}"),
    op(
        "staffGetReportGroup",
        Get,
        "/api/v1/staff/reports/{report}/group",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Get, "/internal/v1/mod/reports/{report}/group"),
    op(
        "staffGetReportMessages",
        Get,
        "/api/v1/staff/reports/{report}/messages",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Get, "/internal/v1/mod/reports/{report}/messages"),
    op("staffListPhotos", Get, "/api/v1/staff/photos", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .cursor()
        .wrap(Get, "/internal/v1/mod/photos"),
    op(
        "staffGetPhoto",
        Get,
        "/api/v1/staff/photos/{id}/{position}",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Get, "/internal/v1/mod/photos/{id}/{position}"),
    op(
        "staffApprovePhoto",
        Post,
        "/api/v1/staff/photos/{id}/{position}/approve",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .events(&["photo.state"])
    .wrap(Post, "/internal/v1/mod/photos/{id}/{position}/approve"),
    op(
        "staffRemovePhoto",
        Post,
        "/api/v1/staff/photos/{id}/{position}/remove",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .events(&["photo.state"])
    .wrap(Post, "/internal/v1/mod/photos/{id}/{position}/remove"),
    op(
        "staffBlockPhoto",
        Post,
        "/api/v1/staff/photos/{id}/{position}/block",
        "staff",
    )
    .role(Role::Admin)
    .rate(Class::Mod)
    .events(&["photo.state"])
    .wrap(Post, "/internal/v1/mod/photos/{id}/{position}/block"),
    op(
        "staffLiftPhotoSuspension",
        Post,
        "/api/v1/staff/photo-suspensions/{user}/lift",
        "staff",
    )
    .role(Role::Admin)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/photo-suspensions/{user}/lift"),
    op("staffGetToday", Get, "/api/v1/staff/today", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .wrap(Get, "/internal/v1/mod/today"),
    op("staffVetoToday", Post, "/api/v1/staff/today/veto", "staff")
        .role(Role::Moderator)
        .rate(Class::Mod)
        .wrap(Post, "/internal/v1/mod/today/veto"),
    op(
        "staffGetContest",
        Get,
        "/api/v1/staff/contests/{week}",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Get, "/internal/v1/mod/contests/{week}"),
    op(
        "staffSetContestTheme",
        Post,
        "/api/v1/staff/contests/{week}/theme",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/contests/{week}/theme"),
    op(
        "staffDisqualifyEntry",
        Post,
        "/api/v1/staff/contests/{week}/entries/{entry}/disqualify",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(
        Post,
        "/internal/v1/mod/contests/{week}/entries/{entry}/disqualify",
    ),
    op(
        "staffRequalifyEntry",
        Post,
        "/api/v1/staff/contests/{week}/entries/{entry}/requalify",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(
        Post,
        "/internal/v1/mod/contests/{week}/entries/{entry}/requalify",
    ),
    op(
        "staffAdjustContestVotes",
        Post,
        "/api/v1/staff/contests/{week}/votes",
        "staff",
    )
    .role(Role::Moderator)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/contests/{week}/votes"),
    op(
        "staffRevokeBadge",
        Post,
        "/api/v1/staff/users/{user}/badges/{badge}/revoke",
        "staff",
    )
    .role(Role::Admin)
    .rate(Class::Mod)
    .wrap(Post, "/internal/v1/mod/users/{user}/badges/{badge}/revoke"),
];

pub const PARAM_KINDS: &[(&str, ParamKind)] = &[
    ("id", ParamKind::PasteId),
    ("n", ParamKind::Revision),
    ("a", ParamKind::Revision),
    ("b", ParamKind::Revision),
    ("envelope_id", ParamKind::Envelope),
    ("upload", ParamKind::Uuid),
    ("position", ParamKind::Small),
    ("variant", ParamKind::Word),
    ("cid", ParamKind::Uuid),
    ("reaction", ParamKind::Word),
    ("date", ParamKind::Date),
    ("week", ParamKind::Week),
    ("collection", ParamKind::Token),
    ("username", ParamKind::Username),
    ("device", ParamKind::Uuid),
    ("conv", ParamKind::Uuid),
    ("gid", ParamKind::Uuid),
    ("tag", ParamKind::Token),
    ("prefix", ParamKind::Token),
    ("action", ParamKind::Word),
    ("user", ParamKind::Uuid),
    ("report", ParamKind::Uuid),
    ("entry", ParamKind::Uuid),
    ("badge", ParamKind::Word),
    ("key", ParamKind::Uuid),
    ("flag", ParamKind::Uuid),
    ("appeal", ParamKind::Uuid),
    ("note", ParamKind::Uuid),
    ("block", ParamKind::Uuid),
    ("ban", ParamKind::Uuid),
    ("restriction", ParamKind::Uuid),
    ("job", ParamKind::Job),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    PasteId,
    Revision,
    Token,
    Uuid,
    Small,
    Word,
    Date,
    Week,
    Username,
    Job,
    Envelope,
}

impl ParamKind {
    pub fn accepts(self, value: &str) -> bool {
        match self {
            ParamKind::PasteId => doxland_store::PasteId::parse(value).is_ok(),
            ParamKind::Revision => crate::service::revisions::revision_number(value).is_some(),
            ParamKind::Token => {
                (1..=64).contains(&value.len())
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            }
            ParamKind::Uuid => crate::validate::lowercase_uuid(value).is_some(),
            ParamKind::Small => {
                (1..=2).contains(&value.len())
                    && value.bytes().all(|b| b.is_ascii_digit())
                    && (value == "0" || !value.starts_with('0'))
            }
            ParamKind::Word => {
                (1..=24).contains(&value.len())
                    && value.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
            }
            ParamKind::Date => {
                value.len() == 10
                    && value.bytes().enumerate().all(|(index, b)| {
                        if index == 4 || index == 7 {
                            b == b'-'
                        } else {
                            b.is_ascii_digit()
                        }
                    })
            }
            ParamKind::Week => doxland_store::social::Week::parse(value).is_ok(),
            ParamKind::Username => doxland_store::Username::parse(value).is_ok(),
            ParamKind::Job => crate::http::job_id(value).is_some(),
            ParamKind::Envelope => {
                value.len() == 43
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            }
        }
    }
}

pub fn param_kind(name: &str) -> Option<ParamKind> {
    PARAM_KINDS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, kind)| *kind)
}

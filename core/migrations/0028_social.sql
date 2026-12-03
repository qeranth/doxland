CREATE TABLE user_directory (
    user_id     uuid        PRIMARY KEY,
    username    text        NOT NULL CHECK (username ~ '^[a-z0-9_]{3,24}$'),
    state       text        NOT NULL CHECK (state IN ('active', 'banned')),
    joined_at   timestamptz NOT NULL,
    version     bigint      NOT NULL CHECK (version >= 1),
    updated_at  timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX user_directory_username ON user_directory (username);

CREATE TABLE follows (
    follower_id  uuid        NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    followed_id  uuid        NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    created_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (follower_id, followed_id),
    CHECK (follower_id <> followed_id)
);
CREATE INDEX follows_followed ON follows (followed_id, created_at DESC, follower_id);

CREATE TABLE follow_notices (
    follower_id  uuid        NOT NULL,
    followed_id  uuid        NOT NULL,
    notified_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (follower_id, followed_id)
);
CREATE INDEX follow_notices_age ON follow_notices (notified_at);

CREATE TABLE blocks (
    pair_tag        bytea       PRIMARY KEY CHECK (octet_length(pair_tag) = 32),
    blocker_id      uuid        NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    blocked_sealed  bytea       NOT NULL CHECK (octet_length(blocked_sealed) = 67
                                                AND substr(blocked_sealed, 1, 4) = '\x44585331'::bytea),
    tag_v           smallint    NOT NULL CHECK (tag_v >= 1),
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX blocks_blocker ON blocks (blocker_id, created_at DESC, pair_tag);

CREATE TABLE paste_reactions (
    paste_id     text          NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    reaction     text          NOT NULL CHECK (reaction IN ('plus', 'lol', 'heart', 'wow', 'hmm', 'thanks', 'cheer',
                                                            'confused', 'approve', 'ugh', 'happy', 'starry')),
    reactor_tag  bytea         NOT NULL CHECK (octet_length(reactor_tag) = 32),
    author_tag   bytea         CHECK (octet_length(author_tag) = 32),
    weight       numeric(5, 4) NOT NULL CHECK (weight BETWEEN 0 AND 1),
    tag_v        smallint      NOT NULL CHECK (tag_v >= 1),
    created_at   timestamptz   NOT NULL DEFAULT now(),
    PRIMARY KEY (paste_id, reaction, reactor_tag)
);
CREATE INDEX paste_reactions_reactor ON paste_reactions (paste_id, reactor_tag);
CREATE INDEX paste_reactions_author ON paste_reactions (author_tag, created_at) WHERE author_tag IS NOT NULL;
CREATE INDEX paste_reactions_age ON paste_reactions (created_at, paste_id);

CREATE TABLE comment_reactions (
    comment_id   uuid          NOT NULL REFERENCES comments (id) ON DELETE CASCADE,
    paste_id     text          NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    reaction     text          NOT NULL CHECK (reaction IN ('plus', 'lol', 'heart', 'wow', 'hmm', 'thanks', 'cheer',
                                                            'confused', 'approve', 'ugh', 'happy', 'starry')),
    reactor_tag  bytea         NOT NULL CHECK (octet_length(reactor_tag) = 32),
    author_tag   bytea         NOT NULL CHECK (octet_length(author_tag) = 32),
    weight       numeric(5, 4) NOT NULL CHECK (weight BETWEEN 0 AND 1),
    tag_v        smallint      NOT NULL CHECK (tag_v >= 1),
    created_at   timestamptz   NOT NULL DEFAULT now(),
    PRIMARY KEY (comment_id, reaction, reactor_tag)
);
CREATE INDEX comment_reactions_paste ON comment_reactions (paste_id, comment_id);
CREATE INDEX comment_reactions_author ON comment_reactions (author_tag, created_at);

CREATE TABLE notifications (
    id          uuid        PRIMARY KEY DEFAULT uuidv7(),
    user_id     uuid        NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    type        text        NOT NULL CHECK (type IN ('comment', 'reply', 'mention', 'reaction', 'follow', 'milestone',
                                                     'following_paste', 'following_more', 'badge', 'contest',
                                                     'moderation', 'legacy')),
    actor_id    uuid,
    paste_id    text        CHECK (paste_id ~ '^[0-9A-Za-z]{12}$'),
    comment_id  uuid,
    codes       text[]      CHECK (codes <@ ARRAY['plus', 'lol', 'heart', 'wow', 'hmm', 'thanks', 'cheer', 'confused',
                                                  'approve', 'ugh', 'happy', 'starry']::text[]),
    threshold   integer     CHECK (threshold IN (10, 100, 1000, 10000)),
    badge       text        CHECK (badge ~ '^[a-z_]{3,24}$'),
    week        date        CHECK (week IS NULL OR extract(isodow FROM week) = 1),
    place       smallint    CHECK (place BETWEEN 1 AND 1000),
    event       text        CHECK (event IN ('accepted', 'refused', 'disqualified', 'voting', 'place', 'hidden', 'removed',
                                             'restored', 'appeal', 'start', 'week', 'day')),
    count       integer     NOT NULL DEFAULT 1 CHECK (count BETWEEN 1 AND 1000000),
    group_key   text        CHECK (group_key ~ '^[a-z_]{3,16}:[0-9A-Za-z-]{1,40}$'),
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    read_at     timestamptz,
    CHECK ((type = 'reaction') = (codes IS NOT NULL)),
    CHECK ((type = 'milestone') = (threshold IS NOT NULL)),
    CHECK ((type = 'badge') = (badge IS NOT NULL)),
    CHECK ((type IN ('contest', 'moderation', 'legacy')) = (event IS NOT NULL))
);
CREATE INDEX notifications_user ON notifications (user_id, updated_at DESC, id DESC);
CREATE INDEX notifications_unread ON notifications (user_id) WHERE read_at IS NULL;
CREATE UNIQUE INDEX notifications_group ON notifications (user_id, group_key) WHERE read_at IS NULL AND group_key IS NOT NULL;
CREATE INDEX notifications_paste ON notifications (paste_id) WHERE paste_id IS NOT NULL;
CREATE INDEX notifications_age ON notifications (created_at);
CREATE INDEX notifications_read ON notifications (read_at) WHERE read_at IS NOT NULL;

CREATE TABLE notification_prefs (
    user_id          uuid        PRIMARY KEY REFERENCES user_directory (user_id) ON DELETE CASCADE,
    site             text[]      NOT NULL,
    telegram         text[]      NOT NULL,
    telegram_linked  boolean     NOT NULL DEFAULT false,
    updated_at       timestamptz NOT NULL DEFAULT now(),
    CHECK (site <@ ARRAY['comment', 'reply', 'mention', 'reaction', 'follow', 'milestone', 'following_paste', 'badge',
                         'contest', 'moderation', 'legacy']::text[]),
    CHECK (telegram <@ ARRAY['comment', 'reply', 'mention', 'reaction', 'follow', 'milestone', 'following_paste',
                             'badge', 'contest', 'moderation', 'legacy']::text[])
);

CREATE TABLE notify_deliveries (
    seq              bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    notification_id  uuid        NOT NULL REFERENCES notifications (id) ON DELETE CASCADE,
    user_id          uuid        NOT NULL,
    created_at       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX notify_deliveries_age ON notify_deliveries (created_at);

CREATE TABLE discovery (
    paste_id    text        PRIMARY KEY REFERENCES pastes (id) ON DELETE CASCADE,
    owner_id    uuid,
    created_at  timestamptz NOT NULL,
    kind        text        CHECK (kind IN ('text', 'code', 'mixed', 'data', 'log', 'diff', 'markdown', 'art')),
    since       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX discovery_recent ON discovery (created_at DESC, paste_id DESC);
CREATE INDEX discovery_owner ON discovery (owner_id, created_at DESC, paste_id DESC) WHERE owner_id IS NOT NULL;
CREATE INDEX discovery_since ON discovery (since, paste_id);

CREATE TABLE paste_similarity (
    paste_id  text      PRIMARY KEY REFERENCES discovery (paste_id) ON DELETE CASCADE,
    sim_v     smallint  NOT NULL CHECK (sim_v >= 1),
    sig       bytea     NOT NULL CHECK (octet_length(sig) = 256),
    bands     bigint[]  NOT NULL CHECK (cardinality(bands) = 16)
);
CREATE INDEX paste_similarity_bands ON paste_similarity USING gin (bands);

CREATE TABLE paste_milestones (
    paste_id    text        NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    threshold   integer     NOT NULL CHECK (threshold IN (10, 100, 1000, 10000)),
    reached_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (paste_id, threshold)
);

CREATE TABLE user_stats (
    user_id      uuid        PRIMARY KEY REFERENCES user_directory (user_id) ON DELETE CASCADE,
    pastes       integer     NOT NULL CHECK (pastes >= 0),
    views        bigint      NOT NULL CHECK (views >= 0),
    reactions    integer     NOT NULL CHECK (reactions >= 0),
    followers    integer     NOT NULL CHECK (followers >= 0),
    following    integer     NOT NULL CHECK (following >= 0),
    per_month    integer[]   NOT NULL CHECK (cardinality(per_month) = 12),
    top          text[]      NOT NULL CHECK (cardinality(top) <= 5),
    dirty        boolean     NOT NULL DEFAULT false,
    computed_at  timestamptz NOT NULL
);
CREATE INDEX user_stats_dirty ON user_stats (computed_at) WHERE dirty;

CREATE TABLE user_badges (
    user_id     uuid        NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    badge       text        NOT NULL CHECK (badge IN ('first_paste', 'ten_pastes', 'views_100', 'views_1000', 'well_liked',
                                                      'ascii_artist', 'conversation', 'helpful', 'weekly_best',
                                                      'contest_entrant', 'contest_podium', 'contest_winner')),
    times       integer     NOT NULL DEFAULT 1 CHECK (times BETWEEN 1 AND 10000),
    earned_at   timestamptz NOT NULL DEFAULT now(),
    revoked_at  timestamptz,
    PRIMARY KEY (user_id, badge)
);

CREATE TABLE weekly_best (
    week      date          NOT NULL CHECK (extract(isodow FROM week) = 1),
    position  smallint      NOT NULL CHECK (position BETWEEN 1 AND 10),
    paste_id  text          NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    score     numeric(9, 4) NOT NULL CHECK (score > 0),
    PRIMARY KEY (week, position),
    UNIQUE (week, paste_id)
);

CREATE TABLE weekly_runs (
    week       date        PRIMARY KEY CHECK (extract(isodow FROM week) = 1),
    frozen_at  timestamptz NOT NULL
);

CREATE TABLE contests (
    week          date        PRIMARY KEY CHECK (extract(isodow FROM week) = 1),
    theme         text        NOT NULL CHECK (theme ~ '^[a-z_]{2,32}$'),
    theme_set_by  uuid,
    state         text        NOT NULL DEFAULT 'scheduled'
                              CHECK (state IN ('scheduled', 'entry', 'voting', 'counting', 'final')),
    finalized_at  timestamptz,
    CHECK ((state = 'final') = (finalized_at IS NOT NULL))
);

CREATE TABLE contest_entries (
    week         date        NOT NULL REFERENCES contests (week),
    paste_id     text        NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    user_id      uuid        NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    state        text        NOT NULL CHECK (state IN ('pending', 'accepted', 'rejected', 'withdrawn', 'disqualified')),
    votes        integer     NOT NULL DEFAULT 0 CHECK (votes >= 0),
    place        smallint    CHECK (place >= 1),
    entered_at   timestamptz NOT NULL DEFAULT now(),
    accepted_at  timestamptz,
    PRIMARY KEY (week, paste_id)
);
CREATE UNIQUE INDEX contest_entries_one ON contest_entries (week, user_id) WHERE state IN ('pending', 'accepted');
CREATE INDEX contest_entries_user ON contest_entries (user_id, week);
CREATE INDEX contest_entries_paste ON contest_entries (paste_id);

CREATE TABLE contest_entry_changes (
    week     date     NOT NULL REFERENCES contests (week),
    user_id  uuid     NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    changes  smallint NOT NULL CHECK (changes BETWEEN 1 AND 3),
    PRIMARY KEY (week, user_id)
);

CREATE TABLE contest_votes (
    id            uuid        PRIMARY KEY DEFAULT uuidv7(),
    week          date        NOT NULL REFERENCES contests (week),
    vote_tag      bytea       NOT NULL CHECK (octet_length(vote_tag) = 32),
    voter_sealed  bytea       NOT NULL CHECK (octet_length(voter_sealed) = 67
                                              AND substr(voter_sealed, 1, 4) = '\x44585331'::bytea),
    tag_v         smallint    NOT NULL CHECK (tag_v >= 1),
    paste_id      text        NOT NULL CHECK (paste_id ~ '^[0-9A-Za-z]{12}$'),
    state         text        NOT NULL CHECK (state IN ('counted', 'held', 'void')),
    ip_tag        bytea       CHECK (octet_length(ip_tag) = 16),
    changes       smallint    NOT NULL DEFAULT 0 CHECK (changes BETWEEN 0 AND 3),
    cast_at       timestamptz NOT NULL DEFAULT now(),
    UNIQUE (week, vote_tag)
);
CREATE INDEX contest_votes_entry ON contest_votes (week, paste_id) WHERE state = 'counted';
CREATE INDEX contest_votes_held ON contest_votes (week, ip_tag) WHERE state = 'held';
CREATE INDEX contest_votes_tag ON contest_votes (week, ip_tag) WHERE ip_tag IS NOT NULL;

CREATE TABLE profile_banners (
    user_id     uuid        PRIMARY KEY,
    paste_id    text        NOT NULL UNIQUE REFERENCES pastes (id) ON DELETE CASCADE,
    updated_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE social_cursors (
    name        text        PRIMARY KEY CHECK (name IN ('discovery', 'badges', 'stats', 'similar')),
    seq         bigint      NOT NULL DEFAULT 0 CHECK (seq >= 0),
    at          timestamptz NOT NULL DEFAULT now()
);
INSERT INTO social_cursors (name) VALUES ('discovery'), ('badges'), ('stats'), ('similar');

CREATE TABLE social_fanout (
    paste_id   text        PRIMARY KEY REFERENCES pastes (id) ON DELETE CASCADE,
    owner_id   uuid        NOT NULL,
    after_id   uuid,
    queued_at  timestamptz NOT NULL DEFAULT now(),
    done_at    timestamptz
);
CREATE INDEX social_fanout_pending ON social_fanout (queued_at, paste_id) WHERE done_at IS NULL;

CREATE INDEX notifications_mentions ON notifications (actor_id, created_at) WHERE type = 'mention';
CREATE INDEX notifications_following ON notifications (user_id, created_at) WHERE type = 'following_paste';

INSERT INTO job_schedules (kind, every_seconds, lease_seconds) VALUES
    ('discovery.sync', 5, 30), ('social.fanout', 10, 60), ('similar.index', 30, 120), ('best.compute', 900, 600),
    ('contest.tick', 60, 120), ('badges.award', 600, 300), ('stats.users', 600, 300), ('notify.prune', 3600, 600);

ALTER TABLE comments
    ADD COLUMN parent_id uuid,
    ADD COLUMN root_id   uuid,
    ADD COLUMN depth     smallint NOT NULL DEFAULT 0,
    ADD CONSTRAINT comments_parent_fk FOREIGN KEY (parent_id) REFERENCES comments (id) ON DELETE SET NULL NOT VALID,
    ADD CONSTRAINT comments_thread
        CHECK (depth BETWEEN 0 AND 3
               AND (depth = 0) = (root_id IS NULL)
               AND (parent_id IS NULL OR root_id IS NOT NULL)) NOT VALID;

ALTER TABLE reports
    ADD COLUMN target_user_id uuid,
    DROP CONSTRAINT reports_reason_check,
    ADD CONSTRAINT reports_reason_check
        CHECK (reason IN ('spam', 'malware', 'phishing', 'personal_data', 'copyright', 'harassment', 'illegal', 'other',
                          'impersonation')) NOT VALID,
    DROP CONSTRAINT reports_target,
    ADD CONSTRAINT reports_target
        CHECK (num_nonnulls(paste_id, collection_id, target_user_id) = 1
               AND (collection_id IS NULL OR collection_id ~ '^[0-9A-Za-z]{12}$')
               AND (comment_id IS NULL OR paste_id IS NOT NULL)
               AND (target_user_id IS NULL OR reason IN ('harassment', 'spam', 'impersonation', 'other'))
               AND (reason <> 'impersonation' OR target_user_id IS NOT NULL)) NOT VALID;

ALTER TABLE pastes
    DROP CONSTRAINT pastes_purpose,
    ADD CONSTRAINT pastes_purpose
        CHECK (purpose IS NULL
               OR (purpose IN ('bio', 'banner') AND owner_id IS NOT NULL AND visibility = 'unlisted' AND NOT encrypted
                   AND NOT burn_after_read AND max_views IS NULL AND NOT comments_enabled
                   AND password_hash IS NULL AND expires_at IS NULL AND forked_from IS NULL
                   AND size_bytes <= CASE purpose WHEN 'bio' THEN 2000 ELSE 3900 END)) NOT VALID;

ALTER TABLE mod_audit
    DROP CONSTRAINT mod_audit_target_type_check,
    ADD CONSTRAINT mod_audit_target_type_check
        CHECK (target_type IN ('paste', 'comment', 'report', 'flag', 'blocklist', 'ban', 'job', 'appeal', 'note',
                               'collection', 'channel', 'contest', 'badge', 'user')) NOT VALID;

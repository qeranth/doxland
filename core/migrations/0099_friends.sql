CREATE TABLE friends (
    owner_id       uuid     NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    pair_tag       bytea    NOT NULL CHECK (octet_length(pair_tag) = 32),
    friend_sealed  bytea    NOT NULL CHECK (octet_length(friend_sealed) = 67
                                            AND substr(friend_sealed, 1, 4) = '\x44585331'::bytea),
    since_day      date     NOT NULL DEFAULT CURRENT_DATE,
    tag_v          smallint NOT NULL CHECK (tag_v >= 1),
    PRIMARY KEY (owner_id, pair_tag)
);
CREATE INDEX friends_since ON friends (owner_id, since_day DESC, pair_tag);

CREATE TABLE friend_requests (
    owner_id      uuid     NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    pair_tag      bytea    NOT NULL CHECK (octet_length(pair_tag) = 32),
    party_sealed  bytea    NOT NULL CHECK (octet_length(party_sealed) = 67
                                           AND substr(party_sealed, 1, 4) = '\x44585331'::bytea),
    direction     text     NOT NULL CHECK (direction IN ('in', 'out')),
    created_day   date     NOT NULL DEFAULT CURRENT_DATE,
    expires_day   date     NOT NULL,
    tag_v         smallint NOT NULL CHECK (tag_v >= 1),
    PRIMARY KEY (owner_id, pair_tag),
    CHECK (expires_day > created_day)
);
CREATE INDEX friend_requests_owner ON friend_requests (owner_id, direction, created_day DESC, pair_tag);
CREATE INDEX friend_requests_expiry ON friend_requests (expires_day);

CREATE TABLE friend_holds (
    pair_tag   bytea    PRIMARY KEY CHECK (octet_length(pair_tag) = 32),
    until_day  date     NOT NULL,
    tag_v      smallint NOT NULL CHECK (tag_v >= 1)
);
CREATE INDEX friend_holds_until ON friend_holds (until_day);

CREATE TABLE friend_settings (
    user_id     uuid        PRIMARY KEY REFERENCES user_directory (user_id) ON DELETE CASCADE,
    requests    text        NOT NULL DEFAULT 'everyone' CHECK (requests IN ('everyone', 'following', 'nobody')),
    list        text        NOT NULL DEFAULT 'me' CHECK (list IN ('everyone', 'friends', 'me')),
    group_adds  boolean     NOT NULL DEFAULT true,
    updated_at  timestamptz NOT NULL DEFAULT date_trunc('minute', now())
);

CREATE TABLE friend_daily (
    user_id   uuid     NOT NULL,
    day       date     NOT NULL,
    requests  smallint NOT NULL DEFAULT 0 CHECK (requests BETWEEN 0 AND 1000),
    PRIMARY KEY (user_id, day)
);

INSERT INTO job_schedules (kind, every_seconds, lease_seconds) VALUES ('friends.prune', 3600, 300);

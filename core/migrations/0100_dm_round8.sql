ALTER TABLE dm_settings DROP CONSTRAINT dm_settings_who_check;
ALTER TABLE dm_settings ADD CONSTRAINT dm_settings_who_check
    CHECK (who IN ('everyone', 'following', 'friends', 'nobody'));
ALTER TABLE dm_settings ALTER COLUMN who SET DEFAULT 'everyone';

CREATE TABLE dm_waits (
    pair_tag     bytea       PRIMARY KEY CHECK (octet_length(pair_tag) = 32),
    notified_at  timestamptz NOT NULL,
    tag_v        smallint    NOT NULL CHECK (tag_v >= 1)
);
CREATE INDEX dm_waits_notified ON dm_waits (notified_at);

CREATE TABLE dm_wait_daily (
    user_id  uuid     NOT NULL,
    day      date     NOT NULL,
    notices  smallint NOT NULL DEFAULT 0 CHECK (notices BETWEEN 0 AND 5),
    PRIMARY KEY (user_id, day)
);

CREATE TABLE dm_served_keys (
    tag         bytea       PRIMARY KEY CHECK (octet_length(tag) = 32),
    expires_at  timestamptz NOT NULL,
    tag_v       smallint    NOT NULL CHECK (tag_v >= 1)
);
CREATE INDEX dm_served_keys_expiry ON dm_served_keys (expires_at);

CREATE TABLE dm_bundle_pairs (
    pair_tag    bytea       PRIMARY KEY CHECK (octet_length(pair_tag) = 32),
    expires_at  timestamptz NOT NULL,
    tag_v       smallint    NOT NULL CHECK (tag_v >= 1)
);
CREATE INDEX dm_bundle_pairs_expiry ON dm_bundle_pairs (expires_at);

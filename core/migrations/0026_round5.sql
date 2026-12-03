ALTER TABLE pastes
    ADD COLUMN purpose text,
    ADD CONSTRAINT pastes_purpose
        CHECK (purpose IS NULL
               OR (purpose = 'bio' AND owner_id IS NOT NULL AND visibility = 'unlisted' AND NOT encrypted
                   AND NOT burn_after_read AND max_views IS NULL AND NOT comments_enabled
                   AND password_hash IS NULL AND expires_at IS NULL AND forked_from IS NULL
                   AND size_bytes <= 2000)) NOT VALID;

ALTER TABLE mod_audit
    DROP CONSTRAINT mod_audit_target_type_check,
    ADD CONSTRAINT mod_audit_target_type_check
        CHECK (target_type IN ('paste', 'comment', 'report', 'flag', 'blocklist', 'ban', 'job', 'appeal', 'note',
                               'collection', 'channel')) NOT VALID;

CREATE TABLE user_ranks (
    user_id     uuid        PRIMARY KEY,
    rank        text        NOT NULL CHECK (rank IN ('none', 'rich', 'elite')),
    version     bigint      NOT NULL CHECK (version >= 1),
    changed_at  timestamptz NOT NULL,
    applied_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX user_ranks_paid ON user_ranks (rank, user_id) WHERE rank <> 'none';

CREATE TABLE profile_bios (
    user_id     uuid        PRIMARY KEY,
    paste_id    text        NOT NULL UNIQUE REFERENCES pastes (id) ON DELETE CASCADE,
    updated_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE profile_pins (
    user_id    uuid        NOT NULL,
    paste_id   text        NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    position   smallint    NOT NULL CHECK (position BETWEEN 1 AND 5),
    pinned_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, paste_id),
    CONSTRAINT profile_pins_position UNIQUE (user_id, position) DEFERRABLE INITIALLY DEFERRED
);
CREATE INDEX profile_pins_paste ON profile_pins (paste_id);

CREATE TABLE scan_verdicts (
    paste_id      text        NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    blob_hash     bytea       NOT NULL CHECK (octet_length(blob_hash) = 32),
    title_sha256  bytea       NOT NULL CHECK (octet_length(title_sha256) = 32),
    ruleset       text        NOT NULL CHECK (ruleset ~ '^[0-9]{4}\.[0-9]{1,2}\.[0-9]{1,3}$'),
    revision      integer     NOT NULL CHECK (revision BETWEEN 1 AND 100),
    outcome       text        NOT NULL CHECK (outcome IN ('clean', 'flagged', 'incomplete')),
    findings      smallint    NOT NULL CHECK (findings BETWEEN 0 AND 1000),
    families      text[]      NOT NULL CHECK (families <@ ARRAY['secret', 'link', 'spam', 'pii', 'title']::text[]
                                              AND cardinality(families) <= 5),
    scanned_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (paste_id, blob_hash, title_sha256, ruleset),
    CHECK ((outcome = 'clean' AND findings = 0 AND cardinality(families) = 5)
           OR (outcome = 'flagged' AND findings > 0)
           OR (outcome = 'incomplete' AND findings = 0 AND cardinality(families) < 5))
);
CREATE INDEX scan_verdicts_age ON scan_verdicts (scanned_at);

CREATE TABLE channel_feed (
    seq         bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    paste_id    text        CHECK (paste_id ~ '^[0-9A-Za-z]{12}$'),
    user_id     uuid,
    cause       text        NOT NULL CHECK (cause IN ('created', 'edited', 'status', 'deleted', 'flag', 'verdict',
                                                       'report', 'suppression', 'rank', 'ban', 'restriction')),
    created_at  timestamptz NOT NULL DEFAULT now(),
    CHECK ((paste_id IS NULL) <> (user_id IS NULL)),
    CHECK ((user_id IS NOT NULL) = (cause IN ('rank', 'ban', 'restriction')))
);
CREATE INDEX channel_feed_age ON channel_feed (created_at);

CREATE TABLE channel_feed_state (
    id              smallint PRIMARY KEY CHECK (id = 1),
    pruned_through  bigint   NOT NULL DEFAULT 0 CHECK (pruned_through >= 0)
);
INSERT INTO channel_feed_state (id) VALUES (1);

CREATE TABLE channel_restrictions (
    id          uuid        PRIMARY KEY DEFAULT uuidv7(),
    user_id     uuid        NOT NULL,
    reason      text        NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 500),
    created_by  uuid        NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz,
    lifted_at   timestamptz,
    lifted_by   uuid,
    CHECK ((lifted_at IS NULL) = (lifted_by IS NULL)),
    CHECK (expires_at IS NULL OR expires_at > created_at)
);
CREATE UNIQUE INDEX channel_restrictions_open ON channel_restrictions (user_id) WHERE lifted_at IS NULL;
CREATE INDEX channel_restrictions_list ON channel_restrictions (created_at DESC, id DESC);

CREATE TABLE channel_suppressions (
    paste_id    text        PRIMARY KEY REFERENCES pastes (id) ON DELETE CASCADE,
    reason      text        NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 500),
    created_by  uuid        NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);

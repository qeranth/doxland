CREATE TABLE crews (
    crew_id             uuid        PRIMARY KEY DEFAULT uuidv7(),
    tag                 text        NOT NULL CHECK (tag ~ '^[a-z][a-z0-9]{1,4}$'),
    name_sealed         bytea       NOT NULL CHECK (substr(name_sealed, 1, 4) = '\x44585331'::bytea
                                                    AND octet_length(name_sealed) BETWEEN 111 AND 223),
    description_sealed  bytea       CHECK (description_sealed IS NULL OR (substr(description_sealed, 1, 4) = '\x44585331'::bytea
                                                                          AND octet_length(description_sealed) BETWEEN 111 AND 2095)),
    text_v              integer     NOT NULL DEFAULT 1 CHECK (text_v >= 1),
    text_state          text        NOT NULL CHECK (text_state IN ('checking', 'clear', 'held')),
    state               text        NOT NULL CHECK (state IN ('active', 'hidden')),
    join_policy         text        NOT NULL DEFAULT 'anyone' CHECK (join_policy IN ('anyone', 'invite')),
    owner_id            uuid        NOT NULL,
    members             smallint    NOT NULL CHECK (members BETWEEN 1 AND 100),
    key_epoch           integer     NOT NULL DEFAULT 0 CHECK (key_epoch >= 0),
    rotation_due        boolean     NOT NULL DEFAULT false,
    log_head            bigint      NOT NULL DEFAULT 0 CHECK (log_head BETWEEN 0 AND 20000),
    epoch_since         timestamptz NOT NULL DEFAULT now(),
    tag_changed_at      timestamptz,
    membership_v        bigint      NOT NULL DEFAULT 1 CHECK (membership_v >= 1),
    text_sent_at        timestamptz,
    created_at          timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX crews_tag ON crews (tag);
CREATE INDEX crews_text_state ON crews (text_state, created_at) WHERE text_state <> 'clear';
CREATE INDEX crews_rotation ON crews (epoch_since) WHERE NOT rotation_due;

CREATE TABLE crew_tag_holds (
    tag    text        PRIMARY KEY CHECK (tag ~ '^[a-z][a-z0-9]{1,4}$'),
    until  timestamptz NOT NULL
);
CREATE INDEX crew_tag_holds_until ON crew_tag_holds (until);

CREATE TABLE crew_created (
    user_id     uuid        PRIMARY KEY,
    created_at  timestamptz NOT NULL
);

CREATE TABLE crew_settings (
    user_id     uuid        PRIMARY KEY REFERENCES user_directory (user_id) ON DELETE CASCADE,
    invites     boolean     NOT NULL DEFAULT true,
    updated_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE crew_members (
    user_id    uuid        PRIMARY KEY REFERENCES user_directory (user_id) ON DELETE CASCADE,
    crew_id    uuid        NOT NULL REFERENCES crews (crew_id) ON DELETE CASCADE,
    role       text        NOT NULL CHECK (role IN ('owner', 'admin', 'member')),
    joined_day date        NOT NULL DEFAULT current_date
);
CREATE INDEX crew_members_crew ON crew_members (crew_id, role, joined_day, user_id);
CREATE UNIQUE INDEX crew_members_owner ON crew_members (crew_id) WHERE role = 'owner';

CREATE TABLE crew_invites (
    crew_id     uuid        NOT NULL REFERENCES crews (crew_id) ON DELETE CASCADE,
    user_id     uuid        NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    invited_by  uuid        NOT NULL,
    signed      boolean     NOT NULL DEFAULT false,
    created_at  timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz NOT NULL,
    PRIMARY KEY (crew_id, user_id),
    CHECK (expires_at > created_at)
);
CREATE INDEX crew_invites_user ON crew_invites (user_id, expires_at);
CREATE INDEX crew_invites_expiry ON crew_invites (expires_at);

CREATE TABLE crew_requests (
    crew_id     uuid        NOT NULL REFERENCES crews (crew_id) ON DELETE CASCADE,
    user_id     uuid        NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    created_at  timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz NOT NULL,
    PRIMARY KEY (crew_id, user_id),
    CHECK (expires_at > created_at)
);
CREATE UNIQUE INDEX crew_requests_user ON crew_requests (user_id);
CREATE INDEX crew_requests_crew ON crew_requests (crew_id, created_at);
CREATE INDEX crew_requests_expiry ON crew_requests (expires_at);

CREATE TABLE crew_holds (
    crew_id  uuid        NOT NULL REFERENCES crews (crew_id) ON DELETE CASCADE,
    user_id  uuid        NOT NULL,
    until    timestamptz NOT NULL,
    PRIMARY KEY (crew_id, user_id)
);
CREATE INDEX crew_holds_until ON crew_holds (until);

CREATE TABLE crew_log (
    crew_id       uuid    NOT NULL REFERENCES crews (crew_id) ON DELETE CASCADE,
    seq           bigint  NOT NULL CHECK (seq BETWEEN 0 AND 19999),
    entry_sealed  bytea   NOT NULL CHECK (substr(entry_sealed, 1, 4) = '\x44585331'::bytea
                                          AND octet_length(entry_sealed) = 282),
    PRIMARY KEY (crew_id, seq)
);

CREATE TABLE crew_epochs (
    crew_id        uuid        NOT NULL REFERENCES crews (crew_id) ON DELETE CASCADE,
    epoch          integer     NOT NULL CHECK (epoch >= 1),
    record_sealed  bytea       NOT NULL CHECK (substr(record_sealed, 1, 4) = '\x44585331'::bytea
                                               AND octet_length(record_sealed) IN (181, 241)),
    created_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (crew_id, epoch)
);

CREATE TABLE crew_grants (
    crew_id       uuid    NOT NULL REFERENCES crews (crew_id) ON DELETE CASCADE,
    epoch         integer NOT NULL CHECK (epoch >= 1),
    user_id       uuid    NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    grant_sealed  bytea   NOT NULL CHECK (substr(grant_sealed, 1, 4) = '\x44585331'::bytea
                                          AND octet_length(grant_sealed) = 140),
    PRIMARY KEY (crew_id, epoch, user_id)
);
CREATE INDEX crew_grants_user ON crew_grants (user_id, crew_id);

CREATE TABLE crew_keys (
    crew_id       uuid    NOT NULL REFERENCES crews (crew_id) ON DELETE CASCADE,
    epoch         integer NOT NULL CHECK (epoch >= 1),
    user_id       uuid    NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    entry_sealed  bytea   NOT NULL CHECK (substr(entry_sealed, 1, 4) = '\x44585331'::bytea
                                          AND octet_length(entry_sealed) = 120),
    PRIMARY KEY (crew_id, epoch, user_id)
);
CREATE INDEX crew_keys_user ON crew_keys (user_id, crew_id);

CREATE TABLE crew_pastes (
    paste_id      text        PRIMARY KEY REFERENCES pastes (id) ON DELETE CASCADE,
    crew_id       uuid        NOT NULL REFERENCES crews (crew_id) ON DELETE CASCADE,
    mode          text        NOT NULL CHECK (mode IN ('public', 'members')),
    epoch         integer     CHECK (epoch >= 1),
    entry_sealed  bytea       CHECK (entry_sealed IS NULL OR (substr(entry_sealed, 1, 4) = '\x44585331'::bytea
                                                              AND octet_length(entry_sealed) = 637)),
    entry_v       integer     CHECK (entry_v >= 1),
    added_at      timestamptz NOT NULL DEFAULT now(),
    CHECK ((mode = 'members') = (epoch IS NOT NULL AND entry_sealed IS NOT NULL AND entry_v IS NOT NULL))
);
CREATE INDEX crew_pastes_list ON crew_pastes (crew_id, added_at DESC, paste_id DESC);

CREATE TABLE crew_daily (
    user_id    uuid    NOT NULL,
    day        date    NOT NULL,
    invites    integer NOT NULL DEFAULT 0 CHECK (invites BETWEEN 0 AND 1000),
    requests   integer NOT NULL DEFAULT 0 CHECK (requests BETWEEN 0 AND 1000),
    renames    integer NOT NULL DEFAULT 0 CHECK (renames BETWEEN 0 AND 1000),
    PRIMARY KEY (user_id, day)
);

CREATE TABLE crew_activity (
    crew_id   uuid    NOT NULL REFERENCES crews (crew_id) ON DELETE CASCADE,
    day       date    NOT NULL,
    invites   integer NOT NULL DEFAULT 0 CHECK (invites BETWEEN 0 AND 1000),
    renames   integer NOT NULL DEFAULT 0 CHECK (renames BETWEEN 0 AND 1000),
    PRIMARY KEY (crew_id, day)
);

ALTER TABLE pastes
    DROP CONSTRAINT pastes_tombstone_reason_check,
    ADD CONSTRAINT pastes_tombstone_reason_check
        CHECK (tombstone_reason IN ('expired', 'burned', 'owner', 'token', 'purged', 'view_limit', 'crew')) NOT VALID,
    DROP CONSTRAINT pastes_visibility_check,
    ADD CONSTRAINT pastes_visibility_check CHECK (visibility IN ('public', 'unlisted', 'private', 'crew')) NOT VALID,
    ADD CONSTRAINT pastes_crew CHECK (visibility <> 'crew' OR status = 'deleted'
                                      OR (owner_id IS NOT NULL AND encrypted AND purpose IS NULL
                                          AND NOT burn_after_read AND max_views IS NULL)) NOT VALID;

INSERT INTO job_schedules (kind, every_seconds, lease_seconds) VALUES ('crew.sweep', 3600, 300);

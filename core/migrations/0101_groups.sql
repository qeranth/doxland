CREATE TABLE groups (
    group_id       uuid        PRIMARY KEY DEFAULT gen_random_uuid(),
    family         smallint    NOT NULL CHECK (family IN (1, 2)),
    crew_id        uuid        UNIQUE REFERENCES crews (crew_id) ON DELETE SET NULL,
    state          text        NOT NULL DEFAULT 'active' CHECK (state IN ('active', 'deleted', 'closed')),
    epoch          integer     NOT NULL DEFAULT 1 CHECK (epoch >= 1),
    rotation_due   boolean     NOT NULL DEFAULT false,
    log_head       bigint      NOT NULL DEFAULT 0 CHECK (log_head BETWEEN 0 AND 19999),
    state_version  integer     NOT NULL DEFAULT 0 CHECK (state_version >= 0),
    members        smallint    NOT NULL DEFAULT 0 CHECK (members BETWEEN 0 AND 100),
    admins         smallint    NOT NULL DEFAULT 0 CHECK (admins BETWEEN 0 AND 10),
    next_seq       bigint      NOT NULL DEFAULT 1 CHECK (next_seq >= 1),
    created_day    date        NOT NULL DEFAULT CURRENT_DATE,
    ended_at       timestamptz,
    activity_min   timestamptz NOT NULL DEFAULT date_trunc('minute', now()),
    CHECK (group_id <> '00000000-0000-0000-0000-000000000000'::uuid),
    CHECK ((family = 1 AND crew_id IS NULL) OR (family = 2 AND (crew_id IS NOT NULL OR state <> 'active'))),
    CHECK (family = 1 OR state_version = 0),
    CHECK ((state = 'active') = (ended_at IS NULL)),
    CHECK (activity_min = date_trunc('minute', activity_min))
);
CREATE INDEX groups_ended ON groups (ended_at) WHERE ended_at IS NOT NULL;

CREATE TABLE group_members (
    group_id        uuid        NOT NULL REFERENCES groups (group_id) ON DELETE CASCADE,
    member_tag      bytea       NOT NULL CHECK (octet_length(member_tag) = 32),
    member_sealed   bytea       NOT NULL CHECK (octet_length(member_sealed) = 67
                                                AND substr(member_sealed, 1, 4) = '\x44585331'::bytea),
    role            text        NOT NULL CHECK (role IN ('owner', 'admin', 'member')),
    state           text        NOT NULL CHECK (state IN ('member', 'invited')),
    joined_day      date        NOT NULL DEFAULT CURRENT_DATE,
    invite_expires  timestamptz,
    tag_v           smallint    NOT NULL CHECK (tag_v >= 1),
    PRIMARY KEY (group_id, member_tag),
    CHECK ((state = 'invited') = (invite_expires IS NOT NULL)),
    CHECK (state = 'member' OR role = 'member')
);
CREATE UNIQUE INDEX group_members_owner ON group_members (group_id) WHERE role = 'owner';
CREATE INDEX group_members_invites ON group_members (invite_expires) WHERE state = 'invited';

CREATE TABLE user_groups (
    user_id       uuid        NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    tag           bytea       NOT NULL CHECK (octet_length(tag) = 32),
    group_sealed  bytea       CHECK (group_sealed IS NULL OR (octet_length(group_sealed) = 67
                                                              AND substr(group_sealed, 1, 4) = '\x44585331'::bytea)),
    state         text        NOT NULL CHECK (state IN ('member', 'invited', 'refused')),
    muted         boolean     NOT NULL DEFAULT false,
    refused_until timestamptz,
    tag_v         smallint    NOT NULL CHECK (tag_v >= 1),
    PRIMARY KEY (user_id, tag),
    CHECK ((state = 'refused') = (group_sealed IS NULL)),
    CHECK (state = 'refused' OR refused_until IS NULL)
);

CREATE TABLE group_log (
    group_id  uuid   NOT NULL REFERENCES groups (group_id) ON DELETE CASCADE,
    seq       bigint NOT NULL CHECK (seq BETWEEN 0 AND 19999),
    entry     bytea  NOT NULL CHECK (octet_length(entry) = 282 AND substr(entry, 1, 4) = '\x44585331'::bytea),
    PRIMARY KEY (group_id, seq)
);

CREATE TABLE group_epochs (
    group_id  uuid    NOT NULL REFERENCES groups (group_id) ON DELETE CASCADE,
    e         integer NOT NULL CHECK (e >= 1),
    record    bytea   NOT NULL CHECK (octet_length(record) BETWEEN 235 AND 1843
                                      AND substr(record, 1, 4) = '\x44585331'::bytea),
    PRIMARY KEY (group_id, e)
);

CREATE TABLE group_states (
    group_id       uuid    NOT NULL REFERENCES groups (group_id) ON DELETE CASCADE,
    e              integer NOT NULL CHECK (e >= 1),
    state_version  integer NOT NULL CHECK (state_version >= 1),
    record         bytea   NOT NULL CHECK (octet_length(record) = 2156 AND substr(record, 1, 4) = '\x44585331'::bytea),
    PRIMARY KEY (group_id, e, state_version)
);

CREATE TABLE group_messages (
    group_id    uuid        NOT NULL REFERENCES groups (group_id) ON DELETE CASCADE,
    seq         bigint      NOT NULL CHECK (seq >= 1),
    envelope    bytea       NOT NULL CHECK (octet_length(envelope) BETWEEN 130 AND 22145
                                            AND substr(envelope, 1, 4) = '\x44585331'::bytea),
    meta        bytea       NOT NULL CHECK (octet_length(meta) BETWEEN 111 AND 1135
                                            AND substr(meta, 1, 4) = '\x44585331'::bytea),
    photos      smallint    NOT NULL DEFAULT 0 CHECK (photos IN (0, 1, 2, 4)),
    minute      timestamptz NOT NULL CHECK (minute = date_trunc('minute', minute)),
    expires_at  timestamptz NOT NULL,
    PRIMARY KEY (group_id, seq)
);
CREATE INDEX group_messages_expiry ON group_messages (expires_at);

CREATE TABLE group_key_copies (
    copy_id           uuid        NOT NULL DEFAULT uuidv7() UNIQUE,
    recipient_device  uuid        NOT NULL REFERENCES dm_devices (device_id) ON DELETE CASCADE,
    group_tag         bytea       NOT NULL CHECK (octet_length(group_tag) = 32),
    e                 integer     NOT NULL CHECK (e >= 1),
    carries_state     boolean     NOT NULL,
    envelope          bytea       NOT NULL CHECK (octet_length(envelope) BETWEEN 94 AND 2653
                                                  AND substr(envelope, 1, 4) = '\x44585331'::bytea),
    acked_at          timestamptz,
    expires_at        timestamptz NOT NULL,
    PRIMARY KEY (recipient_device, copy_id)
);
CREATE INDEX group_key_copies_pending ON group_key_copies (recipient_device, copy_id) WHERE acked_at IS NULL;
CREATE INDEX group_key_copies_group ON group_key_copies (group_tag, e);
CREATE INDEX group_key_copies_expiry ON group_key_copies (expires_at);

CREATE TABLE group_cursors (
    cursor_tag  bytea  PRIMARY KEY CHECK (octet_length(cursor_tag) = 32),
    seq         bigint NOT NULL CHECK (seq >= 0),
    tag_v       smallint NOT NULL CHECK (tag_v >= 1)
);

CREATE TABLE group_send_positions (
    session_id     bytea   PRIMARY KEY CHECK (octet_length(session_id) = 32),
    sender_device  uuid    NOT NULL REFERENCES dm_devices (device_id) ON DELETE CASCADE,
    group_tag      bytea   NOT NULL CHECK (octet_length(group_tag) = 32),
    e              integer NOT NULL CHECK (e >= 1),
    highest_index  bigint  NOT NULL CHECK (highest_index >= 0)
);
CREATE INDEX group_send_positions_group ON group_send_positions (group_tag, e);

CREATE TABLE group_sends (
    sending_device  uuid        NOT NULL REFERENCES dm_devices (device_id) ON DELETE CASCADE,
    client_id       uuid        NOT NULL,
    group_tag       bytea       NOT NULL CHECK (octet_length(group_tag) = 32),
    seq             bigint      NOT NULL CHECK (seq >= 1),
    expires_at      timestamptz NOT NULL,
    PRIMARY KEY (sending_device, client_id)
);
CREATE INDEX group_sends_expiry ON group_sends (expires_at);

CREATE TABLE group_photos (
    group_id      uuid        NOT NULL REFERENCES groups (group_id) ON DELETE CASCADE,
    seq           bigint      NOT NULL CHECK (seq >= 0),
    att_id        bytea       NOT NULL CHECK (octet_length(att_id) = 16),
    variant       smallint    NOT NULL CHECK (variant BETWEEN 1 AND 4),
    stored_bytes  integer     NOT NULL CHECK (stored_bytes BETWEEN 1 AND 67108864),
    body_len      integer     NOT NULL CHECK (body_len BETWEEN 1 AND 67108864),
    file_tag      bytea       NOT NULL CHECK (octet_length(file_tag) = 32),
    expires_at    timestamptz,
    PRIMARY KEY (group_id, att_id, variant),
    CHECK ((seq = 0) = (expires_at IS NULL)),
    CHECK (seq > 0 OR variant IN (1, 3))
);
CREATE INDEX group_photos_expiry ON group_photos (expires_at) WHERE expires_at IS NOT NULL;
CREATE INDEX group_photos_message ON group_photos (group_id, seq);

CREATE TABLE group_daily (
    user_id   uuid     NOT NULL,
    day       date     NOT NULL,
    created   smallint NOT NULL DEFAULT 0 CHECK (created BETWEEN 0 AND 100),
    invites   smallint NOT NULL DEFAULT 0 CHECK (invites BETWEEN 0 AND 1000),
    PRIMARY KEY (user_id, day)
);

CREATE TABLE group_suspensions (
    user_id    uuid        PRIMARY KEY REFERENCES user_directory (user_id) ON DELETE CASCADE,
    since      timestamptz NOT NULL DEFAULT now(),
    lifted_at  timestamptz,
    lifted_by  uuid,
    CHECK ((lifted_at IS NULL) = (lifted_by IS NULL))
);

INSERT INTO job_schedules (kind, every_seconds, lease_seconds) VALUES ('groups.prune', 600, 120);

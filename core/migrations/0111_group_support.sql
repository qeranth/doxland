ALTER TABLE groups ADD COLUMN succession_due boolean NOT NULL DEFAULT false;
ALTER TABLE groups ADD COLUMN epoch_since timestamptz NOT NULL DEFAULT now();
ALTER TABLE groups ADD COLUMN tags_left boolean NOT NULL DEFAULT false CHECK (NOT tags_left OR state <> 'active');
CREATE INDEX groups_tags_left ON groups (group_id) WHERE tags_left;
CREATE INDEX groups_succession ON groups (group_id) WHERE succession_due;
CREATE INDEX groups_epoch_since ON groups (epoch_since) WHERE state = 'active' AND NOT rotation_due;

ALTER TABLE crews ADD COLUMN succession_due boolean NOT NULL DEFAULT false;
ALTER TABLE crew_members ADD COLUMN chat_muted boolean NOT NULL DEFAULT false;
ALTER TABLE crew_members ADD COLUMN add_seq bigint CHECK (add_seq IS NULL OR add_seq BETWEEN 0 AND 19999);
ALTER TABLE crew_invites ADD COLUMN add_seq bigint CHECK (add_seq IS NULL OR add_seq BETWEEN 0 AND 19999);
CREATE INDEX crews_succession ON crews (crew_id) WHERE succession_due;

CREATE TABLE group_windows (
    group_id  uuid        NOT NULL REFERENCES groups (group_id) ON DELETE CASCADE,
    kind      text        NOT NULL CHECK (kind IN ('invites', 'states', 'changes', 'rotations')),
    start     timestamptz NOT NULL,
    n         smallint    NOT NULL CHECK (n BETWEEN 0 AND 1000),
    PRIMARY KEY (group_id, kind, start)
);
CREATE INDEX group_windows_start ON group_windows (start);

CREATE TABLE group_holders (
    group_tag  bytea   NOT NULL CHECK (octet_length(group_tag) = 32),
    e          integer NOT NULL CHECK (e >= 1),
    device_id  uuid    NOT NULL REFERENCES dm_devices (device_id) ON DELETE CASCADE,
    PRIMARY KEY (group_tag, e, device_id)
);

CREATE TABLE group_volume (
    group_id  uuid    NOT NULL REFERENCES groups (group_id) ON DELETE CASCADE,
    day       date    NOT NULL,
    messages  integer NOT NULL CHECK (messages BETWEEN 0 AND 10000000),
    PRIMARY KEY (group_id, day)
);
CREATE INDEX group_volume_day ON group_volume (day);

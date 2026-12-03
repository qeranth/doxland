CREATE TABLE dm_settings (
    user_id     uuid        PRIMARY KEY REFERENCES user_directory (user_id) ON DELETE CASCADE,
    who         text        NOT NULL DEFAULT 'following' CHECK (who IN ('everyone', 'following', 'nobody')),
    updated_at  timestamptz NOT NULL DEFAULT date_trunc('minute', now())
);

CREATE TABLE dm_identities (
    user_id           uuid        PRIMARY KEY REFERENCES user_directory (user_id) ON DELETE CASCADE,
    aik_version       integer     NOT NULL CHECK (aik_version >= 1),
    roster_version    integer     NOT NULL CHECK (roster_version >= 0),
    identity_sealed   bytea       NOT NULL CHECK (substr(identity_sealed, 1, 4) = '\x44585331'::bytea
                                                  AND octet_length(identity_sealed) = 305),
    roster_sealed     bytea       CHECK (roster_sealed IS NULL OR (substr(roster_sealed, 1, 4) = '\x44585331'::bytea
                                                                   AND octet_length(roster_sealed) BETWEEN 233 AND 569)),
    previous_version  integer     CHECK (previous_version >= 1),
    previous_sealed   bytea       CHECK (previous_sealed IS NULL OR (substr(previous_sealed, 1, 4) = '\x44585331'::bytea
                                                                     AND octet_length(previous_sealed) = 305)),
    previous_until    timestamptz,
    updated_at        timestamptz NOT NULL DEFAULT date_trunc('minute', now()),
    CHECK ((previous_sealed IS NULL) = (previous_version IS NULL)),
    CHECK ((previous_sealed IS NULL) = (previous_until IS NULL)),
    CHECK (previous_version IS NULL OR previous_version < aik_version),
    CHECK (roster_version > 0 OR roster_sealed IS NULL)
);

CREATE TABLE dm_devices (
    device_id       uuid    PRIMARY KEY,
    user_id         uuid    NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    ik              bytea   NOT NULL CHECK (octet_length(ik) = 32),
    sk              bytea   NOT NULL CHECK (octet_length(sk) = 32),
    added_day       date    NOT NULL,
    last_fetch_day  date,
    fallback_day    date    NOT NULL,
    CHECK (device_id <> '00000000-0000-0000-0000-000000000000'::uuid)
);
CREATE INDEX dm_devices_user ON dm_devices (user_id);

CREATE TABLE dm_prekeys (
    device_id  uuid     NOT NULL REFERENCES dm_devices (device_id) ON DELETE CASCADE,
    key_id     integer  NOT NULL CHECK (key_id >= 0),
    kind       smallint NOT NULL CHECK (kind IN (1, 2)),
    dxok       bytea    NOT NULL CHECK (octet_length(dxok) = 102 AND substr(dxok, 1, 4) = '\x44584f4b'::bytea
                                        AND get_byte(dxok, 5) = kind),
    PRIMARY KEY (device_id, key_id)
);
CREATE UNIQUE INDEX dm_prekeys_fallback ON dm_prekeys (device_id) WHERE kind = 2;
CREATE UNIQUE INDEX dm_prekeys_key ON dm_prekeys (device_id, substr(dxok, 7, 32));

CREATE TABLE dm_conversations (
    conv_id       uuid        PRIMARY KEY DEFAULT uuidv7(),
    user_lo       uuid        NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    user_hi       uuid        NOT NULL REFERENCES user_directory (user_id) ON DELETE CASCADE,
    state         text        NOT NULL CHECK (state IN ('request', 'open', 'declined', 'closed')),
    started_by    uuid        NOT NULL,
    next_seq      bigint      NOT NULL DEFAULT 1 CHECK (next_seq >= 1),
    activity_min  timestamptz NOT NULL DEFAULT date_trunc('minute', now()),
    lo_hidden     boolean     NOT NULL DEFAULT false,
    hi_hidden     boolean     NOT NULL DEFAULT false,
    lo_muted      boolean     NOT NULL DEFAULT false,
    hi_muted      boolean     NOT NULL DEFAULT false,
    lo_read_seq   bigint      NOT NULL DEFAULT 0 CHECK (lo_read_seq >= 0),
    hi_read_seq   bigint      NOT NULL DEFAULT 0 CHECK (hi_read_seq >= 0),
    lo_sent_seq   bigint      NOT NULL DEFAULT 0 CHECK (lo_sent_seq >= 0),
    hi_sent_seq   bigint      NOT NULL DEFAULT 0 CHECK (hi_sent_seq >= 0),
    created_at    timestamptz NOT NULL DEFAULT date_trunc('minute', now()),
    CHECK (user_lo < user_hi),
    CHECK (started_by IN (user_lo, user_hi)),
    CHECK (lo_read_seq < next_seq AND hi_read_seq < next_seq AND lo_sent_seq < next_seq AND hi_sent_seq < next_seq),
    CHECK (activity_min = date_trunc('minute', activity_min) AND created_at = date_trunc('minute', created_at)),
    UNIQUE (user_lo, user_hi)
);
CREATE INDEX dm_conversations_hi ON dm_conversations (user_hi, activity_min DESC, conv_id DESC);
CREATE INDEX dm_conversations_lo ON dm_conversations (user_lo, activity_min DESC, conv_id DESC);

CREATE TABLE dm_copies (
    copy_id           uuid        NOT NULL DEFAULT uuidv7() UNIQUE,
    conv_id           uuid        NOT NULL REFERENCES dm_conversations (conv_id) ON DELETE CASCADE,
    recipient_device  uuid        NOT NULL REFERENCES dm_devices (device_id) ON DELETE CASCADE,
    seq               bigint      NOT NULL CHECK (seq >= 1),
    envelope_sealed   bytea       NOT NULL CHECK (substr(envelope_sealed, 1, 4) = '\x44585331'::bytea
                                                  AND octet_length(envelope_sealed) BETWEEN 78 AND 22093),
    meta_sealed       bytea       NOT NULL CHECK (substr(meta_sealed, 1, 4) = '\x44585331'::bytea
                                                  AND octet_length(meta_sealed) BETWEEN 111 AND 1135),
    acked_at          timestamptz,
    expires_at        timestamptz NOT NULL,
    PRIMARY KEY (recipient_device, conv_id, seq)
);
CREATE INDEX dm_copies_expiry ON dm_copies (expires_at);
CREATE INDEX dm_copies_pending ON dm_copies (recipient_device, conv_id, seq) WHERE acked_at IS NULL;
CREATE INDEX dm_copies_conv ON dm_copies (conv_id);

CREATE TABLE dm_photos (
    conv_id      uuid        NOT NULL REFERENCES dm_conversations (conv_id) ON DELETE CASCADE,
    seq          bigint      NOT NULL CHECK (seq >= 1),
    att_id       bytea       NOT NULL CHECK (octet_length(att_id) = 16),
    variant      smallint    NOT NULL CHECK (variant BETWEEN 1 AND 4),
    stored_bytes integer     NOT NULL CHECK (stored_bytes BETWEEN 1 AND 67108864),
    body_len     integer     NOT NULL CHECK (body_len BETWEEN 1 AND 67108864),
    file_tag     bytea       NOT NULL CHECK (octet_length(file_tag) = 32),
    expires_at   timestamptz NOT NULL,
    PRIMARY KEY (conv_id, att_id, variant)
);
CREATE INDEX dm_photos_expiry ON dm_photos (expires_at);
CREATE INDEX dm_photos_message ON dm_photos (conv_id, seq);

CREATE TABLE dm_send_positions (
    sending_device    uuid    NOT NULL REFERENCES dm_devices (device_id) ON DELETE CASCADE,
    receiving_device  uuid    NOT NULL REFERENCES dm_devices (device_id) ON DELETE CASCADE,
    ratchet_key       bytea   NOT NULL CHECK (octet_length(ratchet_key) = 32),
    chain_index       integer NOT NULL CHECK (chain_index >= 0),
    last_seq          bigint  NOT NULL CHECK (last_seq >= 1),
    PRIMARY KEY (sending_device, receiving_device, ratchet_key)
);
CREATE INDEX dm_send_positions_receiver ON dm_send_positions (receiving_device);

CREATE TABLE dm_sends (
    sending_device  uuid        NOT NULL REFERENCES dm_devices (device_id) ON DELETE CASCADE,
    client_id       uuid        NOT NULL,
    conv_id         uuid        NOT NULL REFERENCES dm_conversations (conv_id) ON DELETE CASCADE,
    seq             bigint      NOT NULL CHECK (seq >= 1),
    minute          timestamptz NOT NULL CHECK (minute = date_trunc('minute', minute)),
    kind            text        NOT NULL CHECK (kind IN ('message', 'request')),
    expires_at      timestamptz NOT NULL,
    PRIMARY KEY (sending_device, client_id),
    UNIQUE (conv_id, seq)
);
CREATE INDEX dm_sends_expiry ON dm_sends (expires_at);

CREATE TABLE dm_holds (
    requester  uuid        NOT NULL,
    recipient  uuid        NOT NULL,
    until      timestamptz NOT NULL,
    PRIMARY KEY (requester, recipient),
    CHECK (requester <> recipient)
);
CREATE INDEX dm_holds_until ON dm_holds (until);

CREATE TABLE dm_daily (
    user_id   uuid    NOT NULL,
    day       date    NOT NULL,
    started   integer NOT NULL DEFAULT 0 CHECK (started BETWEEN 0 AND 1000),
    messages  integer NOT NULL DEFAULT 0 CHECK (messages BETWEEN 0 AND 100000),
    PRIMARY KEY (user_id, day)
);

CREATE TABLE dm_notices (
    user_id      uuid        PRIMARY KEY REFERENCES user_directory (user_id) ON DELETE CASCADE,
    notified_at  timestamptz NOT NULL
);

INSERT INTO job_schedules (kind, every_seconds, lease_seconds) VALUES ('dm.prune', 600, 120);

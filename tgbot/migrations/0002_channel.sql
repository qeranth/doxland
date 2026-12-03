CREATE TABLE channel_messages (
    id                uuid        PRIMARY KEY DEFAULT uuidv7(),
    chat_id           bigint      NOT NULL,
    kind              text        NOT NULL CHECK (kind IN ('single', 'digest')),
    tg_message_id     bigint      CHECK (tg_message_id > 0),
    state             text        NOT NULL CHECK (state IN ('sending', 'ambiguous', 'live', 'retracted', 'deleted',
                                                             'vanished', 'orphaned')),
    items             smallint    NOT NULL CHECK (items BETWEEN 1 AND 10),
    rendered_hash     bytea       NOT NULL CHECK (octet_length(rendered_hash) = 32),
    floor_message_id  bigint      CHECK (floor_message_id >= 0),
    created_at        timestamptz NOT NULL DEFAULT now(),
    sent_at           timestamptz,
    ended_at          timestamptz,
    UNIQUE (chat_id, tg_message_id),
    CHECK ((kind = 'single') = (items = 1)),
    CHECK (state NOT IN ('live', 'retracted', 'deleted') OR tg_message_id IS NOT NULL),
    CHECK ((state IN ('retracted', 'deleted', 'vanished', 'orphaned')) = (ended_at IS NOT NULL))
);
CREATE INDEX channel_messages_live ON channel_messages (sent_at DESC) WHERE state = 'live';
CREATE INDEX channel_messages_ambiguous ON channel_messages (created_at) WHERE state = 'ambiguous';

CREATE TABLE announcements (
    paste_id            text        PRIMARY KEY CHECK (paste_id ~ '^[0-9A-Za-z]{12}$'),
    state               text        NOT NULL CHECK (state IN ('tracking', 'queued', 'live', 'retracting', 'retracted',
                                                               'skipped', 'dropped')),
    reason              text        CHECK (reason ~ '^[a-z][a-z_]{1,31}$'),
    author_user_id      uuid,
    network_tag         text        CHECK (network_tag ~ '^[0-9a-f]{16}$'),
    paste_created_at    timestamptz NOT NULL,
    due_at              timestamptz,
    dirty               boolean     NOT NULL DEFAULT true,
    counted_at          timestamptz,
    posted_at           timestamptz,
    message_id          uuid        REFERENCES channel_messages (id),
    item_position       smallint    CHECK (item_position BETWEEN 1 AND 10),
    rendered_hash       bytea       CHECK (octet_length(rendered_hash) = 32),
    scan_pending_since  timestamptz,
    final_at            timestamptz,
    updated_at          timestamptz NOT NULL DEFAULT now(),
    CHECK ((state IN ('retracted', 'skipped', 'dropped')) = (final_at IS NOT NULL)),
    CHECK ((state IN ('queued', 'live', 'retracting')) <= (counted_at IS NOT NULL)),
    CHECK ((state IN ('live', 'retracting')) <= (message_id IS NOT NULL AND posted_at IS NOT NULL))
);
CREATE INDEX announcements_work ON announcements (due_at) WHERE state IN ('tracking', 'queued', 'live', 'retracting');
CREATE INDEX announcements_dirty ON announcements (updated_at) WHERE dirty AND final_at IS NULL;
CREATE INDEX announcements_queue ON announcements (counted_at) WHERE state = 'queued';
CREATE INDEX announcements_author ON announcements (author_user_id, counted_at) WHERE author_user_id IS NOT NULL;
CREATE INDEX announcements_network ON announcements (network_tag, counted_at) WHERE network_tag IS NOT NULL;
CREATE INDEX announcements_counted ON announcements (counted_at) WHERE counted_at IS NOT NULL;
CREATE INDEX announcements_message ON announcements (message_id) WHERE message_id IS NOT NULL;
CREATE INDEX announcements_log ON announcements (updated_at DESC, paste_id DESC);

CREATE TABLE ops (
    id          bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind        text        NOT NULL CHECK (kind IN ('send', 'edit', 'delete', 'edit_removed', 'probe', 'probe_cleanup',
                                                       'dm', 'refund')),
    scope       text        NOT NULL CHECK (scope IN ('channel', 'probe', 'private')),
    chat_id     bigint      NOT NULL,
    message_id  uuid        REFERENCES channel_messages (id),
    idem_key    text        NOT NULL UNIQUE CHECK (char_length(idem_key) BETWEEN 8 AND 160),
    payload     jsonb       NOT NULL CHECK (jsonb_typeof(payload) = 'object' AND pg_column_size(payload) <= 16384),
    state       text        NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'inflight', 'done', 'failed', 'cancelled')),
    attempts    integer     NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 50),
    not_before  timestamptz NOT NULL DEFAULT now(),
    lease_until timestamptz,
    last_error  text        CHECK (last_error ~ '^[a-z][a-z0-9_]{0,63}$'),
    created_at  timestamptz NOT NULL DEFAULT now(),
    done_at     timestamptz,
    CHECK ((state = 'inflight') = (lease_until IS NOT NULL)),
    CHECK ((state IN ('done', 'failed', 'cancelled')) = (done_at IS NOT NULL))
);
CREATE INDEX ops_due ON ops (scope, not_before, id) WHERE state = 'queued';
CREATE INDEX ops_inflight ON ops (lease_until) WHERE state = 'inflight';
CREATE INDEX ops_finished ON ops (done_at) WHERE done_at IS NOT NULL;

CREATE TABLE pay_reports (
    id          bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind        text        NOT NULL CHECK (kind IN ('refund_result', 'refunded', 'reconciled_payment')),
    idem_key    text        NOT NULL UNIQUE CHECK (char_length(idem_key) BETWEEN 8 AND 160),
    payload     jsonb       NOT NULL CHECK (jsonb_typeof(payload) = 'object' AND pg_column_size(payload) <= 4096),
    state       text        NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'done', 'dead')),
    attempts    integer     NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 100),
    next_at     timestamptz NOT NULL DEFAULT now(),
    last_error  text        CHECK (last_error ~ '^[a-z][a-z0-9_]{0,63}$'),
    created_at  timestamptz NOT NULL DEFAULT now(),
    done_at     timestamptz
);
CREATE INDEX pay_reports_due ON pay_reports (next_at, id) WHERE state = 'queued';

GRANT SELECT, INSERT, UPDATE ON bot_state TO doxland_tg;
GRANT SELECT, INSERT, UPDATE, DELETE ON users, updates, links, link_tokens, widget_replays, invoice_links, ops, pay_reports,
    channel_messages, announcements TO doxland_tg;
GRANT USAGE, SELECT ON SEQUENCE ops_id_seq, pay_reports_id_seq TO doxland_tg;

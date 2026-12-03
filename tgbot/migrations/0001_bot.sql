CREATE TABLE bot_state (
    id                    smallint    PRIMARY KEY CHECK (id = 1),
    bot_id                bigint      NOT NULL CHECK (bot_id > 0),
    bot_username          text        NOT NULL CHECK (bot_username ~ '^[A-Za-z0-9_]{5,32}$'),
    channel_id            bigint,
    channel_rights_ok     boolean     NOT NULL DEFAULT false,
    update_offset         bigint      NOT NULL DEFAULT 0 CHECK (update_offset >= 0),
    commands_hash         bytea       CHECK (octet_length(commands_hash) = 32),
    feed_after            bigint      NOT NULL DEFAULT 0 CHECK (feed_after >= 0),
    feed_synced_at        timestamptz,
    stars_offset          integer     NOT NULL DEFAULT 0 CHECK (stars_offset >= 0),
    channel_paused_until  timestamptz,
    channel_floor_id      bigint      NOT NULL DEFAULT 0 CHECK (channel_floor_id >= 0),
    updated_at            timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE users (
    tg_user_id        bigint      PRIMARY KEY CHECK (tg_user_id > 0),
    username          text        CHECK (username ~ '^[A-Za-z0-9_]{4,32}$'),
    username_seen_at  timestamptz,
    language_code     text        CHECK (language_code ~ '^[A-Za-z]{2,3}(-[A-Za-z0-9]{1,8}){0,3}$'),
    locale_override   text        CHECK (locale_override IN ('ar', 'bn', 'cs', 'de', 'en', 'es', 'fa', 'fil', 'fr', 'hi',
                                                             'id', 'it', 'ja', 'ko', 'ms', 'nl', 'pl', 'pt-BR', 'ro',
                                                             'ru', 'sw', 'th', 'tr', 'uk', 'ur', 'vi', 'zh-CN')),
    blocked_bot       boolean     NOT NULL DEFAULT false,
    first_seen_at     timestamptz NOT NULL DEFAULT now(),
    last_seen_at      timestamptz NOT NULL DEFAULT now(),
    CHECK ((username IS NULL) OR (username_seen_at IS NOT NULL))
);
CREATE INDEX users_idle ON users (last_seen_at);
CREATE UNIQUE INDEX users_username ON users (lower(username)) WHERE username IS NOT NULL;

CREATE TABLE updates (
    update_id    bigint      PRIMARY KEY CHECK (update_id >= 0),
    kind         text        NOT NULL CHECK (kind IN ('command', 'callback', 'pre_checkout', 'payment', 'refunded',
                                                       'membership', 'ignored')),
    lane         text        NOT NULL CHECK (lane IN ('payment', 'interactive', 'background')),
    tg_user_id   bigint,
    payload      jsonb       NOT NULL CHECK (jsonb_typeof(payload) = 'object' AND pg_column_size(payload) <= 8192),
    received_at  timestamptz NOT NULL DEFAULT now(),
    state        text        NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'done', 'dead')),
    attempts     integer     NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 50),
    next_at      timestamptz NOT NULL DEFAULT now(),
    last_error   text        CHECK (last_error ~ '^[a-z][a-z0-9_]{0,63}$'),
    done_at      timestamptz,
    CHECK ((state = 'queued') = (done_at IS NULL))
);
CREATE INDEX updates_due ON updates (lane, next_at, update_id) WHERE state = 'queued';
CREATE INDEX updates_finished ON updates (done_at) WHERE state <> 'queued';

CREATE TABLE links (
    user_id           uuid        PRIMARY KEY,
    doxland_username  text        NOT NULL CHECK (doxland_username ~ '^[a-z0-9_]{3,24}$'),
    tg_user_id        bigint      NOT NULL UNIQUE REFERENCES users (tg_user_id),
    hidden            boolean     NOT NULL DEFAULT false,
    method            text        NOT NULL CHECK (method IN ('deep_link', 'widget')),
    linked_at         timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE link_tokens (
    token_hash        bytea       PRIMARY KEY CHECK (octet_length(token_hash) = 32),
    user_id           uuid        NOT NULL UNIQUE,
    doxland_username  text        NOT NULL CHECK (doxland_username ~ '^[a-z0-9_]{3,24}$'),
    created_at        timestamptz NOT NULL DEFAULT now(),
    expires_at        timestamptz NOT NULL,
    claim_id          text        UNIQUE CHECK (claim_id ~ '^[A-Za-z0-9_-]{22}$'),
    claimed_by        bigint,
    claimed_at        timestamptz,
    CHECK (expires_at > created_at AND expires_at <= created_at + interval '10 minutes'),
    CHECK ((claimed_by IS NULL) = (claimed_at IS NULL) AND (claimed_by IS NULL) = (claim_id IS NULL))
);
CREATE INDEX link_tokens_expiry ON link_tokens (expires_at);

CREATE TABLE widget_replays (
    hash        bytea       PRIMARY KEY CHECK (octet_length(hash) = 32),
    expires_at  timestamptz NOT NULL
);
CREATE INDEX widget_replays_expiry ON widget_replays (expires_at);

CREATE TABLE invoice_links (
    order_id          uuid        PRIMARY KEY,
    user_id           uuid        NOT NULL,
    doxland_username  text        NOT NULL CHECK (doxland_username ~ '^[a-z0-9_]{3,24}$'),
    rank_to           text        NOT NULL CHECK (rank_to IN ('rich', 'elite')),
    stars             integer     NOT NULL CHECK (stars BETWEEN 1 AND 100000),
    payload     text        NOT NULL UNIQUE CHECK (payload ~ '^s1\.[A-Za-z0-9_-]{22}\.[0-9]{10}\.[A-Za-z0-9_-]{22}$'),
    origin      text        NOT NULL CHECK (origin IN ('site', 'bot')),
    tg_user_id  bigint      CHECK (tg_user_id > 0),
    link        text        CHECK (link ~ '^https://t\.me/(\$|invoice/)[A-Za-z0-9_-]{1,128}$'),
    expires_at  timestamptz NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    CHECK ((origin = 'bot') = (tg_user_id IS NOT NULL)),
    CHECK (origin = 'bot' OR link IS NOT NULL)
);
CREATE INDEX invoice_links_expiry ON invoice_links (expires_at);

GRANT SELECT, INSERT, UPDATE ON bot_state TO doxland_tg;
GRANT SELECT, INSERT, UPDATE, DELETE ON users, updates, links, link_tokens, widget_replays, invoice_links TO doxland_tg;

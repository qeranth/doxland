CREATE TABLE network_switches (
    network     text        PRIMARY KEY CHECK (network IN ('bitcoin', 'litecoin', 'ethereum', 'bsc', 'polygon',
                                                             'arbitrum', 'base', 'tron', 'solana', 'ton')),
    enabled     boolean     NOT NULL DEFAULT false,
    assets_off  text[]      NOT NULL DEFAULT '{}'::text[]
                            CHECK (assets_off <@ ARRAY['BTC', 'LTC', 'ETH', 'BNB', 'POL', 'TRX', 'SOL', 'TON', 'USDT', 'USDC']::text[]),
    version     bigint      NOT NULL DEFAULT 1 CHECK (version >= 1),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    updated_by  text        CHECK (char_length(updated_by) BETWEEN 1 AND 64),
    reason      text        CHECK (char_length(reason) BETWEEN 1 AND 500)
);
INSERT INTO network_switches (network) VALUES ('bitcoin'), ('litecoin'), ('ethereum'), ('bsc'), ('polygon'),
    ('arbitrum'), ('base'), ('tron'), ('solana'), ('ton');

CREATE TABLE receiving_addresses (
    id            uuid        PRIMARY KEY DEFAULT uuidv7(),
    network       text        NOT NULL CHECK (network IN ('ethereum', 'bsc', 'polygon', 'arbitrum', 'base', 'tron',
                                                          'solana', 'ton')),
    address       text        NOT NULL CHECK (char_length(address) BETWEEN 32 AND 66),
    fingerprint   text        NOT NULL CHECK (fingerprint ~ '^[0-9A-HJKMNP-TV-Z]{4}(-[0-9A-HJKMNP-TV-Z]{4}){3}$'),
    state         text        NOT NULL CHECK (state IN ('pending', 'active', 'retired')),
    reason        text        NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 500),
    created_at    timestamptz NOT NULL DEFAULT now(),
    activated_at  timestamptz,
    retired_at    timestamptz,
    watch_until   timestamptz,
    mac           bytea       NOT NULL CHECK (octet_length(mac) = 32),
    CHECK ((state = 'pending') = (activated_at IS NULL)),
    CHECK ((state = 'retired') = (retired_at IS NOT NULL AND watch_until IS NOT NULL))
);
CREATE UNIQUE INDEX receiving_addresses_active ON receiving_addresses (network) WHERE state = 'active';
CREATE UNIQUE INDEX receiving_addresses_pending ON receiving_addresses (network) WHERE state = 'pending';

CREATE TABLE xpubs (
    id            uuid        PRIMARY KEY DEFAULT uuidv7(),
    network       text        NOT NULL CHECK (network IN ('bitcoin', 'litecoin')),
    xpub          text        NOT NULL CHECK (xpub ~ '^[1-9A-HJ-NP-Za-km-z]{107,115}$'),
    fingerprint   text        NOT NULL CHECK (fingerprint ~ '^[0-9A-HJKMNP-TV-Z]{4}(-[0-9A-HJKMNP-TV-Z]{4}){3}$'),
    state         text        NOT NULL CHECK (state IN ('pending', 'active', 'retired')),
    gap_limit     integer     NOT NULL CHECK (gap_limit BETWEEN 1 AND 1000),
    next_index    integer     NOT NULL DEFAULT 0 CHECK (next_index BETWEEN 0 AND 2147483647),
    reason        text        NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 500),
    created_at    timestamptz NOT NULL DEFAULT now(),
    activated_at  timestamptz,
    retired_at    timestamptz,
    mac           bytea       NOT NULL CHECK (octet_length(mac) = 32),
    CHECK ((state = 'pending') = (activated_at IS NULL)),
    CHECK ((state = 'retired') = (retired_at IS NOT NULL))
);
CREATE UNIQUE INDEX xpubs_active ON xpubs (network) WHERE state = 'active';
CREATE UNIQUE INDEX xpubs_pending ON xpubs (network) WHERE state = 'pending';

CREATE TABLE derived_addresses (
    xpub_id      uuid        NOT NULL REFERENCES xpubs (id),
    idx          integer     NOT NULL CHECK (idx BETWEEN 0 AND 2147483647),
    network      text        NOT NULL CHECK (network IN ('bitcoin', 'litecoin')),
    address      text        NOT NULL UNIQUE CHECK (address ~ '^(bc1q|ltc1q)[02-9ac-hj-np-z]{38}$'),
    state        text        NOT NULL CHECK (state IN ('assigned', 'unused', 'used')),
    invoice_id   uuid        NOT NULL UNIQUE,
    assigned_at  timestamptz NOT NULL DEFAULT now(),
    watch_until  timestamptz NOT NULL,
    used_at      timestamptz,
    PRIMARY KEY (xpub_id, idx),
    CHECK ((state = 'used') = (used_at IS NOT NULL)),
    CHECK (watch_until > assigned_at)
);
CREATE INDEX derived_addresses_watch ON derived_addresses (network, watch_until);
CREATE INDEX derived_addresses_used ON derived_addresses (xpub_id, idx DESC) WHERE state = 'used';

CREATE TABLE quotes (
    id           uuid        PRIMARY KEY DEFAULT uuidv7(),
    asset_key    text        NOT NULL CHECK (asset_key ~ '^[a-z]{3,8}\.[A-Z]{3,4}$'),
    rate_e8      bigint      NOT NULL CHECK (rate_e8 BETWEEN 1 AND 100000000000000000),
    spread_bps   integer     NOT NULL CHECK (spread_bps BETWEEN 0 AND 500),
    sources      text[]      NOT NULL CHECK (cardinality(sources) BETWEEN 1 AND 4
                                             AND sources <@ ARRAY['coinbase', 'kraken', 'binance', 'coingecko', 'peg']::text[]),
    snapshot_at  timestamptz NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE invoices (
    id             uuid          PRIMARY KEY DEFAULT uuidv7(),
    order_id       uuid          NOT NULL REFERENCES orders (id),
    seq            smallint      NOT NULL CHECK (seq BETWEEN 1 AND 3),
    network        text          NOT NULL,
    asset          text          NOT NULL,
    address        text          NOT NULL CHECK (char_length(address) BETWEEN 32 AND 66),
    address_id     uuid          REFERENCES receiving_addresses (id),
    xpub_id        uuid,
    xpub_idx       integer,
    quote_id       uuid          NOT NULL REFERENCES quotes (id),
    due_cents      bigint        NOT NULL CHECK (due_cents BETWEEN 1 AND 1000000),
    amount_atomic  numeric(78,0) NOT NULL CHECK (amount_atomic > 0),
    suffix         integer       NOT NULL CHECK (suffix BETWEEN 0 AND 9999),
    ton_comment    text          CHECK (ton_comment ~ '^dx[0-9a-hjkmnp-tv-z]{16}$'),
    sol_reference  text          CHECK (sol_reference ~ '^[1-9A-HJ-NP-Za-km-z]{32,44}$'),
    state          text          NOT NULL DEFAULT 'open'
                                 CHECK (state IN ('open', 'confirming', 'paid', 'partial', 'expired', 'cancelled')),
    created_at     timestamptz   NOT NULL DEFAULT now(),
    expires_at     timestamptz   NOT NULL,
    watch_until    timestamptz   NOT NULL,
    settled_at     timestamptz,
    UNIQUE (order_id, seq),
    FOREIGN KEY (xpub_id, xpub_idx) REFERENCES derived_addresses (xpub_id, idx),
    CHECK (network || '.' || asset IN ('bitcoin.BTC', 'litecoin.LTC', 'ethereum.ETH', 'ethereum.USDT', 'ethereum.USDC',
        'bsc.BNB', 'bsc.USDT', 'bsc.USDC', 'polygon.POL', 'polygon.USDT', 'polygon.USDC', 'arbitrum.ETH',
        'arbitrum.USDT', 'arbitrum.USDC', 'base.ETH', 'base.USDT', 'base.USDC', 'tron.TRX', 'tron.USDT',
        'solana.SOL', 'solana.USDT', 'solana.USDC', 'ton.TON', 'ton.USDT')),
    CHECK ((network IN ('bitcoin', 'litecoin')) = (xpub_id IS NOT NULL AND xpub_idx IS NOT NULL)),
    CHECK ((network IN ('bitcoin', 'litecoin')) = (address_id IS NULL)),
    CHECK ((network IN ('bitcoin', 'litecoin')) = (suffix = 0)),
    CHECK ((network = 'ton') = (ton_comment IS NOT NULL)),
    CHECK ((network = 'solana') = (sol_reference IS NOT NULL)),
    CHECK ((state IN ('paid', 'partial', 'expired', 'cancelled')) = (settled_at IS NOT NULL)),
    CHECK (expires_at > created_at AND watch_until >= expires_at)
);
CREATE INDEX invoices_watch ON invoices (network, asset, watch_until);
CREATE INDEX invoices_address ON invoices (address, created_at);
CREATE INDEX invoices_live ON invoices (expires_at) WHERE state IN ('open', 'confirming');
CREATE UNIQUE INDEX invoices_ton_comment ON invoices (ton_comment) WHERE ton_comment IS NOT NULL;
CREATE UNIQUE INDEX invoices_sol_reference ON invoices (sol_reference) WHERE sol_reference IS NOT NULL;

CREATE TABLE amount_reservations (
    network           text          NOT NULL,
    asset             text          NOT NULL,
    amount_atomic     numeric(78,0) NOT NULL CHECK (amount_atomic > 0),
    invoice_id        uuid          NOT NULL UNIQUE REFERENCES invoices (id),
    reserved_at       timestamptz   NOT NULL DEFAULT now(),
    quarantine_until  timestamptz   NOT NULL,
    released_at       timestamptz,
    CHECK (quarantine_until > reserved_at),
    CHECK (released_at IS NULL OR released_at >= reserved_at)
);
CREATE UNIQUE INDEX amount_reservations_live ON amount_reservations (network, asset, amount_atomic)
    WHERE released_at IS NULL;
CREATE INDEX amount_reservations_release ON amount_reservations (quarantine_until) WHERE released_at IS NULL;

CREATE TABLE chain_cursors (
    network     text        NOT NULL,
    stream      text        NOT NULL CHECK (stream ~ '^[a-z0-9_.:-]{1,80}$'),
    position    text        NOT NULL CHECK (char_length(position) BETWEEN 1 AND 200),
    state       jsonb       NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(state) = 'object' AND pg_column_size(state) <= 2048),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (network, stream)
);

CREATE TABLE chain_blocks (
    network      text        NOT NULL,
    height       bigint      NOT NULL CHECK (height >= 0),
    hash         text        NOT NULL CHECK (char_length(hash) BETWEEN 32 AND 128),
    parent_hash  text        CHECK (char_length(parent_hash) BETWEEN 32 AND 128),
    seen_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (network, height)
);

CREATE TABLE watcher_state (
    network      text        PRIMARY KEY,
    state        text        NOT NULL CHECK (state IN ('ok', 'degraded', 'lagging', 'down', 'disabled')),
    head         bigint,
    finalized    bigint,
    last_ok_at   timestamptz,
    last_error   text        CHECK (last_error ~ '^[a-z][a-z0-9_]{0,63}$'),
    endpoints    jsonb       NOT NULL DEFAULT '[]'
                             CHECK (jsonb_typeof(endpoints) = 'array' AND pg_column_size(endpoints) <= 4096),
    updated_at   timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE transfers (
    id              uuid          PRIMARY KEY DEFAULT uuidv7(),
    network         text          NOT NULL,
    asset           text          NOT NULL,
    txid            text          NOT NULL CHECK (char_length(txid) BETWEEN 32 AND 128),
    position        text          NOT NULL CHECK (position ~ '^[a-z]{2,4}:[0-9]{1,10}$'),
    to_address      text          NOT NULL CHECK (char_length(to_address) BETWEEN 32 AND 66),
    amount_atomic   numeric(78,0) NOT NULL CHECK (amount_atomic > 0),
    memo            text          CHECK (char_length(memo) <= 256),
    reference       text          CHECK (reference ~ '^[1-9A-HJ-NP-Za-km-z]{32,44}$'),
    block_height    bigint        CHECK (block_height >= 0),
    block_hash      text          CHECK (char_length(block_hash) BETWEEN 32 AND 128),
    block_time      timestamptz,
    first_seen_at   timestamptz   NOT NULL DEFAULT now(),
    state           text          NOT NULL DEFAULT 'seen'
                                  CHECK (state IN ('seen', 'final', 'orphaned', 'reversed', 'dust')),
    finalized_at    timestamptz,
    confirmations   integer       NOT NULL DEFAULT 0 CHECK (confirmations >= 0),
    invoice_id      uuid          REFERENCES invoices (id),
    match           text          NOT NULL DEFAULT 'pending' CHECK (match IN ('pending', 'matched', 'review', 'ignored')),
    value_cents     bigint        CHECK (value_cents >= 0),
    recheck_at      timestamptz,
    UNIQUE (network, txid, position),
    CHECK (network || '.' || asset IN ('bitcoin.BTC', 'litecoin.LTC', 'ethereum.ETH', 'ethereum.USDT', 'ethereum.USDC',
        'bsc.BNB', 'bsc.USDT', 'bsc.USDC', 'polygon.POL', 'polygon.USDT', 'polygon.USDC', 'arbitrum.ETH',
        'arbitrum.USDT', 'arbitrum.USDC', 'base.ETH', 'base.USDT', 'base.USDC', 'tron.TRX', 'tron.USDT',
        'solana.SOL', 'solana.USDT', 'solana.USDC', 'ton.TON', 'ton.USDT')),
    CHECK ((state IN ('final', 'reversed')) = (finalized_at IS NOT NULL)),
    CHECK ((match = 'matched') = (invoice_id IS NOT NULL)),
    CHECK ((block_height IS NULL) = (block_hash IS NULL))
);
CREATE INDEX transfers_pending ON transfers (network, first_seen_at) WHERE state = 'seen';
CREATE INDEX transfers_invoice ON transfers (invoice_id) WHERE invoice_id IS NOT NULL;
CREATE INDEX transfers_recheck ON transfers (recheck_at) WHERE recheck_at IS NOT NULL;
CREATE INDEX transfers_list ON transfers (first_seen_at DESC, id DESC);
CREATE INDEX transfers_state ON transfers (state, first_seen_at DESC, id DESC);

CREATE TABLE claims (
    id          uuid        PRIMARY KEY DEFAULT uuidv7(),
    order_id    uuid        NOT NULL REFERENCES orders (id),
    network     text        NOT NULL,
    txid        text        NOT NULL CHECK (char_length(txid) BETWEEN 32 AND 128),
    created_at  timestamptz NOT NULL DEFAULT now(),
    checked_at  timestamptz,
    outcome     text        CHECK (outcome IN ('matched', 'review', 'not_found', 'not_ours', 'pending')),
    UNIQUE (order_id, network, txid)
);
CREATE INDEX claims_unchecked ON claims (created_at) WHERE checked_at IS NULL;

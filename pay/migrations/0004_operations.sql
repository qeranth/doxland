CREATE TABLE outbox (
    id          bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    target      text        NOT NULL CHECK (target IN ('core', 'tgbot')),
    kind        text        NOT NULL CHECK (kind IN ('rank.push', 'notify', 'stars.refund')),
    idem_key    text        NOT NULL UNIQUE CHECK (char_length(idem_key) BETWEEN 8 AND 160),
    payload     jsonb       NOT NULL CHECK (jsonb_typeof(payload) = 'object' AND pg_column_size(payload) <= 4096),
    state       text        NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'done', 'dead')),
    attempts    integer     NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 100),
    next_at     timestamptz NOT NULL DEFAULT now(),
    last_error  text        CHECK (last_error ~ '^[a-z][a-z0-9_]{0,63}$'),
    created_at  timestamptz NOT NULL DEFAULT now(),
    done_at     timestamptz,
    CHECK ((state = 'queued') = (done_at IS NULL))
);
CREATE INDEX outbox_due ON outbox (next_at, id) WHERE state = 'queued';
CREATE INDEX outbox_finished ON outbox (done_at) WHERE state <> 'queued';

CREATE TABLE audit (
    seq          bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    at           timestamptz NOT NULL,
    actor_type   text        NOT NULL CHECK (actor_type IN ('system', 'user', 'admin', 'operator', 'tgbot')),
    actor_id     text        NOT NULL CHECK (char_length(actor_id) BETWEEN 1 AND 64),
    actor_name   text        NOT NULL CHECK (char_length(actor_name) BETWEEN 1 AND 64),
    action       text        NOT NULL CHECK (action ~ '^[a-z_]+(\.[a-z_]+)+$' AND char_length(action) <= 64),
    target_type  text        NOT NULL CHECK (target_type IN ('order', 'invoice', 'transfer', 'review', 'stars_payment',
                                                              'stars_refund', 'crypto_refund', 'grant', 'account',
                                                              'price_set', 'address', 'xpub', 'network', 'watcher',
                                                              'invariants')),
    target_id    text        NOT NULL CHECK (char_length(target_id) BETWEEN 1 AND 64),
    reason       text        NOT NULL DEFAULT '' CHECK (char_length(reason) <= 500),
    details      jsonb       NOT NULL DEFAULT '{}'
                             CHECK (jsonb_typeof(details) = 'object' AND pg_column_size(details) <= 4096),
    prev_hash    bytea       NOT NULL CHECK (octet_length(prev_hash) = 32),
    hash         bytea       NOT NULL UNIQUE CHECK (octet_length(hash) = 32)
);
CREATE FUNCTION audit_append_only() RETURNS trigger LANGUAGE plpgsql SET search_path FROM CURRENT AS $$
BEGIN
    RAISE EXCEPTION 'audit is append-only';
END
$$;
CREATE TRIGGER audit_no_change BEFORE UPDATE OR DELETE ON audit FOR EACH ROW EXECUTE FUNCTION audit_append_only();
CREATE TRIGGER audit_no_truncate BEFORE TRUNCATE ON audit FOR EACH STATEMENT EXECUTE FUNCTION audit_append_only();

CREATE TABLE nonces (
    key_id      text        NOT NULL CHECK (key_id ~ '^(web|tgbot)-[0-9]{1,4}$'),
    nonce       text        NOT NULL CHECK (nonce ~ '^[A-Za-z0-9_-]{22}$'),
    expires_at  timestamptz NOT NULL,
    PRIMARY KEY (key_id, nonce)
);
CREATE INDEX nonces_expiry ON nonces (expires_at);

CREATE TABLE rate_samples (
    asset        text        NOT NULL CHECK (asset IN ('BTC', 'LTC', 'ETH', 'BNB', 'POL', 'TRX', 'SOL', 'TON', 'USDT', 'USDC')),
    source       text        NOT NULL CHECK (source IN ('coinbase', 'kraken', 'binance', 'coingecko')),
    rate_e8      bigint      NOT NULL CHECK (rate_e8 BETWEEN 1 AND 100000000000000000),
    observed_at  timestamptz NOT NULL,
    PRIMARY KEY (asset, source, observed_at)
);
CREATE INDEX rate_samples_age ON rate_samples (observed_at);

CREATE TABLE rate_snapshots (
    asset           text        PRIMARY KEY CHECK (asset IN ('BTC', 'LTC', 'ETH', 'BNB', 'POL', 'TRX', 'SOL', 'TON', 'USDT', 'USDC')),
    median_e8       bigint      NOT NULL CHECK (median_e8 > 0),
    sources         text[]      NOT NULL CHECK (cardinality(sources) BETWEEN 0 AND 4),
    dispersion_bps  integer     NOT NULL CHECK (dispersion_bps >= 0),
    state           text        NOT NULL CHECK (state IN ('live', 'stale', 'disagree', 'depeg')),
    computed_at     timestamptz NOT NULL
);

CREATE TABLE invariant_runs (
    id               bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    started_at       timestamptz NOT NULL,
    finished_at      timestamptz NOT NULL,
    ok               boolean     NOT NULL,
    checked          jsonb       NOT NULL CHECK (jsonb_typeof(checked) = 'object' AND pg_column_size(checked) <= 4096),
    violations       jsonb       NOT NULL DEFAULT '[]'
                                 CHECK (jsonb_typeof(violations) = 'array' AND pg_column_size(violations) <= 65536),
    acknowledged_at  timestamptz,
    acknowledged_by  text        CHECK (char_length(acknowledged_by) BETWEEN 1 AND 64),
    ack_reason       text        CHECK (char_length(ack_reason) BETWEEN 1 AND 500),
    CHECK (finished_at >= started_at),
    CHECK ((acknowledged_at IS NULL) = (ack_reason IS NULL)),
    CHECK (ok OR jsonb_array_length(violations) > 0)
);
CREATE INDEX invariant_runs_unacked ON invariant_runs (id) WHERE NOT ok AND acknowledged_at IS NULL;

REVOKE ALL ON FUNCTION ledger_append_only(), ledger_account_opened(), ledger_entry_applied(), ledger_txn_balanced(),
    ledger_balance_bounds(), audit_append_only() FROM PUBLIC;
GRANT SELECT, INSERT ON ledger_txns, ledger_entries, ledger_accounts, audit, price_sets, quotes, crypto_refunds
    TO doxland_pay;
GRANT SELECT ON ledger_balances, schema_migrations TO doxland_pay;
GRANT SELECT, INSERT, UPDATE, DELETE ON nonces, rate_samples, chain_blocks, outbox, claims TO doxland_pay;
GRANT SELECT, INSERT, UPDATE ON account_state, entitlements, orders, rank_grants, network_switches, receiving_addresses,
    xpubs, derived_addresses, invoices, amount_reservations, watcher_state, transfers, stars_payments, stars_refunds,
    review_items, rate_snapshots, invariant_runs, chain_cursors TO doxland_pay;
DO $$
BEGIN
    EXECUTE format('GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA %I TO doxland_pay', current_schema());
END
$$;

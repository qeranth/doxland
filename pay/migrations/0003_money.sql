CREATE TABLE stars_payments (
    id                  uuid        PRIMARY KEY DEFAULT uuidv7(),
    charge_id           text        NOT NULL UNIQUE CHECK (charge_id ~ '^[A-Za-z0-9_.:-]{1,128}$'),
    provider_charge_id  text        CHECK (char_length(provider_charge_id) <= 128),
    order_id            uuid        NOT NULL REFERENCES orders (id),
    payer_tg_id         bigint      NOT NULL CHECK (payer_tg_id > 0),
    stars               integer     NOT NULL CHECK (stars BETWEEN 1 AND 100000),
    source              text        NOT NULL CHECK (source IN ('update', 'reconcile')),
    state               text        NOT NULL CHECK (state IN ('credited', 'refund_requested', 'refunded',
                                                               'auto_refund', 'auto_refunded')),
    received_at         timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX stars_payments_one_per_order ON stars_payments (order_id)
    WHERE state IN ('credited', 'refund_requested', 'refunded');
CREATE INDEX stars_payments_list ON stars_payments (received_at DESC, id DESC);

CREATE TABLE stars_refunds (
    id                uuid        PRIMARY KEY DEFAULT uuidv7(),
    stars_payment_id  uuid        NOT NULL UNIQUE REFERENCES stars_payments (id),
    kind              text        NOT NULL CHECK (kind IN ('admin', 'auto', 'external')),
    requested_by      uuid,
    reason            text        CHECK (char_length(reason) BETWEEN 1 AND 500),
    state             text        NOT NULL CHECK (state IN ('requested', 'done', 'failed')),
    attempts          integer     NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 100),
    last_error        text        CHECK (last_error ~ '^[a-z][a-z0-9_]{0,63}$'),
    created_at        timestamptz NOT NULL DEFAULT now(),
    done_at           timestamptz,
    CHECK ((kind = 'admin') = (requested_by IS NOT NULL AND reason IS NOT NULL)),
    CHECK ((state = 'done') = (done_at IS NOT NULL))
);

CREATE TABLE review_items (
    id                  uuid        PRIMARY KEY DEFAULT uuidv7(),
    kind                text        NOT NULL CHECK (kind IN ('underpaid', 'overpaid', 'late', 'wrong_asset',
                                                              'wrong_amount', 'unmatched', 'ambiguous',
                                                              'account_closed', 'superseded', 'disputed',
                                                              'unattributed', 'post_final_reorg', 'large',
                                                              'claim', 'stars_external_refund')),
    state               text        NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'waiting_customer', 'resolved', 'auto')),
    transfer_id         uuid        REFERENCES transfers (id),
    order_id            uuid        REFERENCES orders (id),
    stars_payment_id    uuid        REFERENCES stars_payments (id),
    suggested_order_id  uuid        REFERENCES orders (id),
    details             jsonb       NOT NULL DEFAULT '{}'
                                    CHECK (jsonb_typeof(details) = 'object' AND pg_column_size(details) <= 4096),
    created_at          timestamptz NOT NULL DEFAULT now(),
    resolution          text        CHECK (resolution IN ('credit_order', 'to_credit', 'accept_shortfall', 'refunded',
                                                          'ignored', 'reversed', 'dismissed', 'auto_credit',
                                                          'remainder_paid', 'auto_fulfilled')),
    resolved_at         timestamptz,
    resolved_by         uuid,
    resolution_reason   text        CHECK (char_length(resolution_reason) BETWEEN 1 AND 500),
    CHECK ((state IN ('resolved', 'auto')) = (resolution IS NOT NULL AND resolved_at IS NOT NULL)),
    CHECK (state <> 'resolved' OR (resolved_by IS NOT NULL AND resolution_reason IS NOT NULL)
           OR resolution IN ('remainder_paid', 'auto_fulfilled')),
    CHECK (transfer_id IS NOT NULL OR order_id IS NOT NULL OR stars_payment_id IS NOT NULL)
);
CREATE UNIQUE INDEX review_items_open_transfer ON review_items (transfer_id, kind)
    WHERE state IN ('open', 'waiting_customer') AND transfer_id IS NOT NULL;
CREATE UNIQUE INDEX review_items_open_order ON review_items (order_id, kind)
    WHERE state IN ('open', 'waiting_customer') AND order_id IS NOT NULL AND transfer_id IS NULL;
CREATE INDEX review_items_queue ON review_items (state, created_at, id);

CREATE TABLE crypto_refunds (
    id               uuid          PRIMARY KEY DEFAULT uuidv7(),
    order_id         uuid          REFERENCES orders (id),
    review_item_id   uuid          REFERENCES review_items (id),
    user_id          uuid,
    network          text          NOT NULL,
    asset            text          NOT NULL,
    amount_atomic    numeric(78,0) NOT NULL CHECK (amount_atomic > 0),
    value_cents      bigint        NOT NULL CHECK (value_cents > 0),
    txid             text          NOT NULL CHECK (char_length(txid) BETWEEN 32 AND 128),
    recorded_by      uuid          NOT NULL,
    reason           text          NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 500),
    created_at       timestamptz   NOT NULL DEFAULT now(),
    UNIQUE (network, txid),
    CHECK (order_id IS NOT NULL OR review_item_id IS NOT NULL OR user_id IS NOT NULL)
);

CREATE TABLE ledger_accounts (
    id           bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    code         text        NOT NULL UNIQUE CHECK (code ~ '^[a-z]+(:[A-Za-z0-9.-]{1,40}){1,2}$'),
    currency     text        NOT NULL CHECK (currency IN ('USD', 'XTR')),
    kind         text        NOT NULL CHECK (kind IN ('receipts', 'order', 'revenue', 'credit', 'refunds',
                                                       'writeoff', 'forfeit')),
    user_id      uuid,
    order_id     uuid        REFERENCES orders (id),
    lower_bound  bigint,
    upper_bound  bigint,
    created_at   timestamptz NOT NULL DEFAULT now(),
    CHECK ((kind = 'credit') = (user_id IS NOT NULL)),
    CHECK ((kind = 'order') = (order_id IS NOT NULL)),
    CHECK (kind <> 'credit' OR currency = 'USD'),
    CHECK ((kind IN ('receipts', 'writeoff')) = (lower_bound IS NOT NULL AND lower_bound = 0)),
    CHECK ((kind IN ('revenue', 'credit', 'refunds', 'forfeit')) = (upper_bound IS NOT NULL AND upper_bound = 0))
);
CREATE UNIQUE INDEX ledger_accounts_credit ON ledger_accounts (user_id) WHERE kind = 'credit';
CREATE UNIQUE INDEX ledger_accounts_order ON ledger_accounts (order_id) WHERE kind = 'order';

CREATE TABLE ledger_balances (
    account_id   bigint      PRIMARY KEY REFERENCES ledger_accounts (id),
    currency     text        NOT NULL CHECK (currency IN ('USD', 'XTR')),
    balance      bigint      NOT NULL DEFAULT 0,
    lower_bound  bigint,
    upper_bound  bigint,
    updated_at   timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE ledger_txns (
    id                bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind              text        NOT NULL CHECK (kind IN ('credit.reserve', 'credit.release', 'payment.crypto',
                                                            'payment.credit', 'payment.stars', 'order.fulfil',
                                                            'order.to_credit', 'review.shortfall', 'refund.crypto',
                                                            'refund.unfulfilled', 'refund.stars',
                                                            'refund.stars_unfulfilled', 'credit.refund',
                                                            'credit.forfeit', 'payment.reverse', 'order.unfulfil',
                                                            'reversal.writeoff')),
    idem_key          text        NOT NULL UNIQUE CHECK (char_length(idem_key) BETWEEN 8 AND 160),
    order_id          uuid        REFERENCES orders (id),
    transfer_id       uuid        REFERENCES transfers (id),
    stars_payment_id  uuid        REFERENCES stars_payments (id),
    created_at        timestamptz NOT NULL DEFAULT now(),
    created_xid       xid8        NOT NULL DEFAULT pg_current_xact_id()
);
CREATE INDEX ledger_txns_order ON ledger_txns (order_id, id) WHERE order_id IS NOT NULL;
CREATE INDEX ledger_txns_transfer ON ledger_txns (transfer_id) WHERE transfer_id IS NOT NULL;
CREATE INDEX ledger_txns_stars ON ledger_txns (stars_payment_id) WHERE stars_payment_id IS NOT NULL;

CREATE TABLE ledger_entries (
    txn_id      bigint NOT NULL REFERENCES ledger_txns (id),
    line        smallint NOT NULL CHECK (line BETWEEN 1 AND 16),
    account_id  bigint NOT NULL REFERENCES ledger_accounts (id),
    currency    text   NOT NULL CHECK (currency IN ('USD', 'XTR')),
    amount      bigint NOT NULL CHECK (amount <> 0 AND amount BETWEEN -100000000000 AND 100000000000),
    PRIMARY KEY (txn_id, line)
);
CREATE INDEX ledger_entries_account ON ledger_entries (account_id, txn_id);

CREATE FUNCTION ledger_append_only() RETURNS trigger LANGUAGE plpgsql SET search_path FROM CURRENT AS $$
BEGIN
    RAISE EXCEPTION 'ledger is append-only';
END
$$;
CREATE TRIGGER ledger_txns_no_change BEFORE UPDATE OR DELETE ON ledger_txns
    FOR EACH ROW EXECUTE FUNCTION ledger_append_only();
CREATE TRIGGER ledger_txns_no_truncate BEFORE TRUNCATE ON ledger_txns
    FOR EACH STATEMENT EXECUTE FUNCTION ledger_append_only();
CREATE TRIGGER ledger_entries_no_change BEFORE UPDATE OR DELETE ON ledger_entries
    FOR EACH ROW EXECUTE FUNCTION ledger_append_only();
CREATE TRIGGER ledger_entries_no_truncate BEFORE TRUNCATE ON ledger_entries
    FOR EACH STATEMENT EXECUTE FUNCTION ledger_append_only();

CREATE FUNCTION ledger_account_opened() RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER
    SET search_path FROM CURRENT AS $$
BEGIN
    INSERT INTO ledger_balances (account_id, currency, lower_bound, upper_bound)
    VALUES (NEW.id, NEW.currency, NEW.lower_bound, NEW.upper_bound);
    RETURN NEW;
END
$$;
CREATE TRIGGER ledger_accounts_open AFTER INSERT ON ledger_accounts
    FOR EACH ROW EXECUTE FUNCTION ledger_account_opened();

CREATE FUNCTION ledger_entry_applied() RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER
    SET search_path FROM CURRENT AS $$
DECLARE
    txn_xid xid8;
    account_currency text;
BEGIN
    SELECT created_xid INTO txn_xid FROM ledger_txns WHERE id = NEW.txn_id;
    IF txn_xid IS DISTINCT FROM pg_current_xact_id() THEN
        RAISE EXCEPTION 'ledger entry for a committed transaction';
    END IF;
    SELECT currency INTO account_currency FROM ledger_accounts WHERE id = NEW.account_id;
    IF account_currency IS DISTINCT FROM NEW.currency THEN
        RAISE EXCEPTION 'ledger entry currency mismatch';
    END IF;
    UPDATE ledger_balances SET balance = balance + NEW.amount, updated_at = now()
    WHERE account_id = NEW.account_id;
    RETURN NEW;
END
$$;
CREATE TRIGGER ledger_entries_apply BEFORE INSERT ON ledger_entries
    FOR EACH ROW EXECUTE FUNCTION ledger_entry_applied();

CREATE FUNCTION ledger_txn_balanced() RETURNS trigger LANGUAGE plpgsql SET search_path FROM CURRENT AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM ledger_entries WHERE txn_id = NEW.txn_id
               GROUP BY currency HAVING sum(amount) <> 0)
       OR (SELECT count(*) FROM ledger_entries WHERE txn_id = NEW.txn_id) < 2 THEN
        RAISE EXCEPTION 'ledger transaction is not balanced';
    END IF;
    RETURN NULL;
END
$$;
CREATE CONSTRAINT TRIGGER ledger_entries_balanced AFTER INSERT ON ledger_entries
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION ledger_txn_balanced();

CREATE FUNCTION ledger_balance_bounds() RETURNS trigger LANGUAGE plpgsql SET search_path FROM CURRENT AS $$
DECLARE
    current_balance bigint;
    lo bigint;
    hi bigint;
BEGIN
    SELECT balance, lower_bound, upper_bound INTO current_balance, lo, hi
    FROM ledger_balances WHERE account_id = NEW.account_id;
    IF (lo IS NOT NULL AND current_balance < lo) OR (hi IS NOT NULL AND current_balance > hi) THEN
        RAISE EXCEPTION 'ledger balance out of bounds';
    END IF;
    RETURN NULL;
END
$$;
CREATE CONSTRAINT TRIGGER ledger_balances_bounded AFTER INSERT OR UPDATE ON ledger_balances
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION ledger_balance_bounds();

INSERT INTO ledger_accounts (code, currency, kind, lower_bound, upper_bound) VALUES
    ('receipts:stars', 'XTR', 'receipts', 0, NULL),
    ('refunds:stars', 'XTR', 'refunds', NULL, 0),
    ('revenue:usd:rich', 'USD', 'revenue', NULL, 0),
    ('revenue:usd:elite', 'USD', 'revenue', NULL, 0),
    ('revenue:usd:upgrade', 'USD', 'revenue', NULL, 0),
    ('revenue:xtr:rich', 'XTR', 'revenue', NULL, 0),
    ('revenue:xtr:elite', 'XTR', 'revenue', NULL, 0),
    ('revenue:xtr:upgrade', 'XTR', 'revenue', NULL, 0),
    ('writeoff:shortfall', 'USD', 'writeoff', 0, NULL),
    ('writeoff:reversal', 'USD', 'writeoff', 0, NULL),
    ('forfeit:credit', 'USD', 'forfeit', NULL, 0);

INSERT INTO ledger_accounts (code, currency, kind, lower_bound, upper_bound)
SELECT 'receipts:' || replace(pair, '.', ':'), 'USD', 'receipts', 0, NULL
FROM unnest(ARRAY['bitcoin.BTC', 'litecoin.LTC', 'ethereum.ETH', 'ethereum.USDT', 'ethereum.USDC', 'bsc.BNB',
                  'bsc.USDT', 'bsc.USDC', 'polygon.POL', 'polygon.USDT', 'polygon.USDC', 'arbitrum.ETH', 'arbitrum.USDT',
                  'arbitrum.USDC', 'base.ETH', 'base.USDT', 'base.USDC', 'tron.TRX', 'tron.USDT', 'solana.SOL',
                  'solana.USDT', 'solana.USDC', 'ton.TON', 'ton.USDT']) AS p (pair)
UNION ALL
SELECT 'refunds:' || replace(pair, '.', ':'), 'USD', 'refunds', NULL, 0
FROM unnest(ARRAY['bitcoin.BTC', 'litecoin.LTC', 'ethereum.ETH', 'ethereum.USDT', 'ethereum.USDC', 'bsc.BNB',
                  'bsc.USDT', 'bsc.USDC', 'polygon.POL', 'polygon.USDT', 'polygon.USDC', 'arbitrum.ETH', 'arbitrum.USDT',
                  'arbitrum.USDC', 'base.ETH', 'base.USDT', 'base.USDC', 'tron.TRX', 'tron.USDT', 'solana.SOL',
                  'solana.USDT', 'solana.USDC', 'ton.TON', 'ton.USDT']) AS p (pair);

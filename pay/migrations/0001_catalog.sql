CREATE TABLE price_sets (
    version          bigint      PRIMARY KEY CHECK (version >= 1),
    rich_usd_cents   integer     NOT NULL CHECK (rich_usd_cents BETWEEN 100 AND 100000),
    elite_usd_cents  integer     NOT NULL CHECK (elite_usd_cents BETWEEN 200 AND 200000),
    stars_per_usd    integer     NOT NULL CHECK (stars_per_usd BETWEEN 50 AND 500),
    created_at       timestamptz NOT NULL DEFAULT now(),
    created_by       uuid,
    reason           text        NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 500),
    CHECK (elite_usd_cents >= rich_usd_cents + 100)
);
INSERT INTO price_sets (version, rich_usd_cents, elite_usd_cents, stars_per_usd, created_by, reason)
VALUES (1, 1000, 2500, 100, NULL, 'initial');

CREATE TABLE account_state (
    user_id        uuid        PRIMARY KEY,
    frozen_at      timestamptz,
    frozen_reason  text        CHECK (char_length(frozen_reason) BETWEEN 1 AND 500),
    erased_at      timestamptz,
    updated_at     timestamptz NOT NULL DEFAULT now(),
    CHECK ((frozen_at IS NULL) = (frozen_reason IS NULL))
);

CREATE TABLE entitlements (
    user_id         uuid        PRIMARY KEY,
    rank            text        NOT NULL CHECK (rank IN ('none', 'rich', 'elite')),
    version         bigint      NOT NULL CHECK (version >= 1),
    changed_at      timestamptz NOT NULL DEFAULT now(),
    pushed_version  bigint      NOT NULL DEFAULT 0,
    CHECK (pushed_version BETWEEN 0 AND version)
);
CREATE INDEX entitlements_unpushed ON entitlements (changed_at) WHERE pushed_version < version;
CREATE INDEX entitlements_paid ON entitlements (rank, user_id) WHERE rank <> 'none';

CREATE TABLE orders (
    id                    uuid        PRIMARY KEY DEFAULT uuidv7(),
    ref                   text        NOT NULL UNIQUE CHECK (ref ~ '^[0-9a-hjkmnp-tv-z]{16}$'),
    user_id               uuid        NOT NULL,
    product               text        NOT NULL CHECK (product IN ('rich', 'elite', 'upgrade')),
    rank_from             text        NOT NULL CHECK (rank_from IN ('none', 'rich')),
    rank_to               text        NOT NULL CHECK (rank_to IN ('rich', 'elite')),
    method                text        NOT NULL CHECK (method IN ('crypto', 'stars', 'credit')),
    origin                text        NOT NULL CHECK (origin IN ('site', 'bot')),
    currency              text        NOT NULL CHECK (currency IN ('USD', 'XTR')),
    price_version         bigint      NOT NULL REFERENCES price_sets (version),
    price                 bigint      NOT NULL CHECK (price BETWEEN 1 AND 100000000),
    credit_applied_cents  bigint      NOT NULL DEFAULT 0 CHECK (credit_applied_cents >= 0),
    state                 text        NOT NULL DEFAULT 'open'
                                      CHECK (state IN ('open', 'underpaid', 'review', 'fulfilled', 'expired',
                                                       'cancelled', 'credited', 'refunded', 'reversed')),
    idempotency_key       text        NOT NULL CHECK (idempotency_key ~ '^[A-Za-z0-9_-]{16,64}$'),
    request_hash          bytea       NOT NULL CHECK (octet_length(request_hash) = 32),
    created_at            timestamptz NOT NULL DEFAULT now(),
    expires_at            timestamptz NOT NULL,
    settled_at            timestamptz,
    UNIQUE (user_id, idempotency_key),
    CHECK ((product = 'upgrade') = (rank_from = 'rich')),
    CHECK ((product = 'rich') = (rank_to = 'rich')),
    CHECK ((method = 'stars') = (currency = 'XTR')),
    CHECK (method <> 'stars' OR credit_applied_cents = 0),
    CHECK (method <> 'credit' OR credit_applied_cents = price),
    CHECK (credit_applied_cents <= price),
    CHECK (origin = 'site' OR method = 'stars'),
    CHECK ((state IN ('open', 'underpaid', 'review')) = (settled_at IS NULL)),
    CHECK (expires_at > created_at)
);
CREATE INDEX orders_user ON orders (user_id, created_at DESC, id DESC);
CREATE INDEX orders_live ON orders (expires_at) WHERE state IN ('open', 'underpaid');
CREATE INDEX orders_state ON orders (state, created_at DESC, id DESC);
CREATE INDEX orders_created ON orders (created_at DESC, id DESC);

CREATE TABLE rank_grants (
    id             uuid        PRIMARY KEY DEFAULT uuidv7(),
    user_id        uuid        NOT NULL,
    rank           text        NOT NULL CHECK (rank IN ('rich', 'elite')),
    kind           text        NOT NULL CHECK (kind IN ('purchase', 'upgrade', 'admin')),
    order_id       uuid        UNIQUE REFERENCES orders (id),
    granted_at     timestamptz NOT NULL DEFAULT now(),
    granted_by     uuid,
    grant_reason   text        CHECK (char_length(grant_reason) BETWEEN 1 AND 500),
    revoked_at     timestamptz,
    revoked_by     uuid,
    revoke_kind    text        CHECK (revoke_kind IN ('refund', 'reversal', 'admin', 'erase')),
    revoke_reason  text        CHECK (char_length(revoke_reason) BETWEEN 1 AND 500),
    CHECK ((kind = 'admin') = (order_id IS NULL)),
    CHECK ((kind = 'admin') = (granted_by IS NOT NULL AND grant_reason IS NOT NULL)),
    CHECK (kind <> 'upgrade' OR rank = 'elite'),
    CHECK ((revoked_at IS NULL) = (revoke_kind IS NULL)),
    CHECK (revoke_kind IS DISTINCT FROM 'admin' OR (revoked_by IS NOT NULL AND revoke_reason IS NOT NULL))
);
CREATE INDEX rank_grants_user ON rank_grants (user_id, granted_at DESC, id DESC);
CREATE INDEX rank_grants_active ON rank_grants (user_id) WHERE revoked_at IS NULL;

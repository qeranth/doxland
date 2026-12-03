CREATE TABLE api_idempotency (
    scope        text        NOT NULL CHECK (scope ~ '^(k|u):[0-9a-f-]{36}$' OR scope ~ '^ip:[0-9a-f]{32}$'),
    key_hash     bytea       NOT NULL CHECK (octet_length(key_hash) = 32),
    operation    text        NOT NULL CHECK (operation ~ '^[a-z][A-Za-z0-9]{1,63}$'),
    fingerprint  bytea       NOT NULL CHECK (octet_length(fingerprint) = 32),
    state        text        NOT NULL CHECK (state IN ('pending', 'done')),
    status       smallint    CHECK (status IS NULL OR status BETWEEN 200 AND 299),
    sealed_day   text        CHECK (sealed_day IS NULL OR sealed_day ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$'),
    response     bytea       CHECK (response IS NULL OR (octet_length(response) <= 70000
                                                         AND substr(response, 1, 4) = '\x44585331'::bytea)),
    created_at   timestamptz NOT NULL DEFAULT now(),
    lease_until  timestamptz NOT NULL,
    expires_at   timestamptz NOT NULL,
    PRIMARY KEY (scope, key_hash),
    CHECK ((state = 'pending' AND status IS NULL AND response IS NULL)
           OR (state = 'done' AND status IS NOT NULL AND response IS NOT NULL AND sealed_day IS NOT NULL)),
    CHECK (expires_at > created_at AND expires_at <= created_at + interval '25 hours'),
    CHECK (lease_until <= expires_at)
);

CREATE INDEX api_idempotency_expiry ON api_idempotency (expires_at);

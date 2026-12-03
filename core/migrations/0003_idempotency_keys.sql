CREATE TABLE idempotency_keys (
    scope         text        NOT NULL CHECK (scope ~ '^(k|u):[0-9a-f-]{36}$' OR scope ~ '^ip:[0-9a-f]{32}$'),
    key_hash      bytea       NOT NULL CHECK (octet_length(key_hash) = 32),
    fingerprint   bytea       NOT NULL CHECK (octet_length(fingerprint) = 32),
    paste_id      text        NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    response      jsonb       NOT NULL CHECK (jsonb_typeof(response) = 'object'),
    token_box     bytea       CHECK (token_box IS NULL OR octet_length(token_box) = 32),
    created_at    timestamptz NOT NULL DEFAULT now(),
    expires_at    timestamptz NOT NULL,
    PRIMARY KEY (scope, key_hash),
    CHECK (expires_at > created_at AND expires_at <= created_at + interval '25 hours')
);
CREATE INDEX idempotency_keys_expiry ON idempotency_keys (expires_at);

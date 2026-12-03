CREATE TABLE audit (
    seq          bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    at           timestamptz NOT NULL,
    actor_type   text        NOT NULL CHECK (actor_type IN ('system', 'user', 'admin', 'tgbot_user', 'pay')),
    actor_id     text        NOT NULL CHECK (char_length(actor_id) BETWEEN 1 AND 64),
    actor_name   text        NOT NULL CHECK (char_length(actor_name) BETWEEN 1 AND 64),
    action       text        NOT NULL CHECK (action ~ '^[a-z_]+(\.[a-z_]+)+$' AND char_length(action) <= 64),
    target_type  text        NOT NULL CHECK (target_type IN ('link', 'link_token', 'channel_message', 'announcement',
                                                              'stars_refund', 'bot')),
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
REVOKE ALL ON FUNCTION audit_append_only() FROM PUBLIC;

CREATE TABLE nonces (
    key_id      text        NOT NULL CHECK (key_id ~ '^(web|pay)-[0-9]{1,4}$'),
    nonce       text        NOT NULL CHECK (nonce ~ '^[A-Za-z0-9_-]{22}$'),
    expires_at  timestamptz NOT NULL,
    PRIMARY KEY (key_id, nonce)
);
CREATE INDEX nonces_expiry ON nonces (expires_at);

GRANT SELECT, INSERT ON audit TO doxland_tg;
GRANT SELECT, INSERT, UPDATE ON bot_state TO doxland_tg;
GRANT SELECT, INSERT, UPDATE, DELETE ON users, updates, links, link_tokens, widget_replays, invoice_links, ops, pay_reports,
    channel_messages, announcements, nonces TO doxland_tg;
GRANT USAGE, SELECT ON SEQUENCE ops_id_seq, pay_reports_id_seq, audit_seq_seq TO doxland_tg;

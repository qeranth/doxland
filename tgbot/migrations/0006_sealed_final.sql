UPDATE users SET last_seen_at = date_trunc('day', last_seen_at, 'UTC');
ALTER TABLE links DROP COLUMN tg_user_id;
ALTER TABLE links ALTER COLUMN tg_tag SET NOT NULL;
ALTER TABLE users DROP COLUMN tg_user_id, DROP COLUMN username;
ALTER TABLE users ALTER COLUMN tag SET NOT NULL, ALTER COLUMN tg_user_id_sealed SET NOT NULL;
ALTER TABLE users ADD PRIMARY KEY (tag);
ALTER TABLE users
    ADD CONSTRAINT users_tg_user_id_sealed_check
        CHECK (substr(tg_user_id_sealed, 1, 7) = '\x4458533101'::bytea || '\x4101'::bytea AND octet_length(tg_user_id_sealed) = 59),
    ADD CONSTRAINT users_username_sealed_check
        CHECK (substr(username_sealed, 1, 7) = '\x4458533101'::bytea || '\x4102'::bytea AND octet_length(username_sealed) = 111),
    ADD CONSTRAINT users_username_pair CHECK ((username_sealed IS NULL) = (username_tag IS NULL)),
    ADD CONSTRAINT users_username_seen CHECK (username_sealed IS NULL OR username_seen_at IS NOT NULL),
    ADD CONSTRAINT users_last_seen_day CHECK (last_seen_at = date_trunc('day', last_seen_at, 'UTC'));
CREATE UNIQUE INDEX users_username_tag ON users (username_tag) WHERE username_tag IS NOT NULL;
ALTER TABLE links ADD CONSTRAINT links_tg_tag_key UNIQUE (tg_tag),
    ADD CONSTRAINT links_tg_tag_fkey FOREIGN KEY (tg_tag) REFERENCES users (tag);

ALTER TABLE link_tokens DROP COLUMN claimed_by;
ALTER TABLE link_tokens ADD CONSTRAINT link_tokens_claim_pair
    CHECK ((claimed_tag IS NULL) = (claimed_at IS NULL) AND (claimed_tag IS NULL) = (claim_id IS NULL));

ALTER TABLE invoice_links DROP COLUMN tg_user_id;
ALTER TABLE invoice_links ADD CONSTRAINT invoice_links_origin_tag CHECK ((origin = 'bot') = (tg_tag IS NOT NULL));

ALTER TABLE updates DROP COLUMN tg_user_id, DROP COLUMN payload;
ALTER TABLE updates ALTER COLUMN key_day SET NOT NULL;
ALTER TABLE updates
    ADD CONSTRAINT updates_payload_sealed_check
        CHECK (substr(payload_sealed, 1, 7) = '\x4458533101'::bytea || '\x4001'::bytea
               AND octet_length(payload_sealed) BETWEEN 111 AND 270383),
    ADD CONSTRAINT updates_payload_kept CHECK (state <> 'queued' OR payload_sealed IS NOT NULL);
CREATE INDEX updates_user ON updates (tg_tag, update_id) WHERE state = 'queued' AND lane = 'interactive';
CREATE INDEX updates_key_day ON updates (key_day) WHERE payload_sealed IS NOT NULL;

ALTER TABLE ops DROP COLUMN payload;
ALTER TABLE ops ALTER COLUMN chat_id DROP NOT NULL;
UPDATE ops SET chat_id = NULL WHERE scope = 'private';
ALTER TABLE ops ALTER COLUMN key_day SET NOT NULL;
ALTER TABLE ops
    ADD CONSTRAINT ops_chat_kind CHECK ((scope = 'private') = (chat_tag IS NOT NULL) AND (scope = 'private') = (chat_id IS NULL)),
    ADD CONSTRAINT ops_payload_sealed_check
        CHECK (substr(payload_sealed, 1, 7) = '\x4458533101'::bytea || '\x4002'::bytea
               AND octet_length(payload_sealed) BETWEEN 111 AND 270383),
    ADD CONSTRAINT ops_payload_kept CHECK (state NOT IN ('queued', 'inflight') OR payload_sealed IS NOT NULL),
    ADD CONSTRAINT ops_resend_scope CHECK (resend_of IS NULL OR kind = 'send');
CREATE INDEX ops_private_chat ON ops (chat_tag, id) WHERE scope = 'private' AND state IN ('queued', 'inflight');
CREATE INDEX ops_resend ON ops USING gin (resend_of) WHERE resend_of IS NOT NULL;
CREATE INDEX ops_key_day ON ops (key_day) WHERE payload_sealed IS NOT NULL;

ALTER TABLE pay_reports DROP COLUMN payload;
ALTER TABLE pay_reports ALTER COLUMN key_day SET NOT NULL;
ALTER TABLE pay_reports
    ADD CONSTRAINT pay_reports_payload_sealed_check
        CHECK (substr(payload_sealed, 1, 7) = '\x4458533101'::bytea || '\x4003'::bytea
               AND octet_length(payload_sealed) BETWEEN 111 AND 67631),
    ADD CONSTRAINT pay_reports_payload_kept CHECK (state <> 'queued' OR payload_sealed IS NOT NULL),
    ADD CONSTRAINT pay_reports_outcome_kind CHECK (outcome IS NULL OR kind = 'refund_result');
CREATE INDEX pay_reports_key_day ON pay_reports (key_day) WHERE payload_sealed IS NOT NULL;

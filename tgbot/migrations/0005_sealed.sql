CREATE TABLE object_keys (
    domain      smallint    NOT NULL CHECK (domain BETWEEN 64 AND 95),
    ref         text        NOT NULL CHECK (ref ~ '^[0-9A-Za-z_./:-]{1,64}$'),
    gen         integer     NOT NULL CHECK (gen >= 1),
    wrapped     bytea       NOT NULL CHECK (octet_length(wrapped) = 81 AND substr(wrapped, 1, 4) = '\x44585731'::bytea
                                            AND get_byte(wrapped, 4) = 1
                                            AND gen = (get_byte(wrapped, 5) << 24 | get_byte(wrapped, 6) << 16
                                                       | get_byte(wrapped, 7) << 8 | get_byte(wrapped, 8))),
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (domain, ref)
);
CREATE INDEX object_keys_gen ON object_keys (gen, domain);

ALTER TABLE users
    ADD COLUMN tag               bytea   CHECK (octet_length(tag) = 32),
    ADD COLUMN tg_user_id_sealed bytea,
    ADD COLUMN username_sealed   bytea,
    ADD COLUMN username_tag      bytea   CHECK (octet_length(username_tag) = 32),
    ADD COLUMN username_v        integer NOT NULL DEFAULT 0 CHECK (username_v >= 0);
ALTER TABLE links ADD COLUMN tg_tag bytea CHECK (octet_length(tg_tag) = 32);
ALTER TABLE link_tokens ADD COLUMN claimed_tag bytea CHECK (octet_length(claimed_tag) = 32);
ALTER TABLE invoice_links ADD COLUMN tg_tag bytea CHECK (octet_length(tg_tag) = 32);
ALTER TABLE updates
    ADD COLUMN tg_tag         bytea CHECK (octet_length(tg_tag) = 32),
    ADD COLUMN payload_sealed bytea,
    ADD COLUMN key_day        date;
ALTER TABLE ops
    ADD COLUMN chat_tag       bytea CHECK (octet_length(chat_tag) = 32),
    ADD COLUMN payload_sealed bytea,
    ADD COLUMN key_day        date,
    ADD COLUMN resend_of      uuid[] CHECK (cardinality(resend_of) BETWEEN 1 AND 64),
    ADD COLUMN retracts       boolean NOT NULL DEFAULT false;
ALTER TABLE pay_reports
    ADD COLUMN payload_sealed bytea,
    ADD COLUMN key_day        date,
    ADD COLUMN outcome        text CHECK (outcome ~ '^[a-z][a-z_]{0,31}$');

GRANT SELECT, INSERT, UPDATE, DELETE ON object_keys TO doxland_tg;

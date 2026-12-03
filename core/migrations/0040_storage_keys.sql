CREATE TABLE object_keys (
    domain      smallint    NOT NULL CHECK (domain BETWEEN 1 AND 31),
    ref         text        NOT NULL CHECK (ref ~ '^[0-9A-Za-z_./:-]{1,64}$'),
    gen         integer     NOT NULL CHECK (gen >= 1),
    wrapped     bytea       NOT NULL CHECK (octet_length(wrapped) = 81 AND substr(wrapped, 1, 4) = '\x44585731'::bytea
                                            AND get_byte(wrapped, 4) = 1 AND substr(wrapped, 6, 4) = int4send(gen)),
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (domain, ref)
);
CREATE INDEX object_keys_gen ON object_keys (gen, domain);

CREATE TABLE vault_entries (
    user_id       uuid        NOT NULL,
    paste_id      text        NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    version       integer     NOT NULL CHECK (version >= 1),
    entry_sealed  bytea       NOT NULL CHECK (octet_length(entry_sealed) = 682 AND substr(entry_sealed, 1, 4) = '\x44585331'::bytea),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, paste_id)
);
CREATE INDEX vault_entries_paste ON vault_entries (paste_id);

ALTER TABLE pastes
    ADD COLUMN title_sealed    bytea,
    ADD COLUMN message_sealed  bytea,
    ADD COLUMN e2e_sealed      bytea,
    ADD COLUMN e2e_root        bytea,
    ADD COLUMN legacy_until    timestamptz;

ALTER TABLE paste_revisions
    ADD COLUMN title_sealed    bytea,
    ADD COLUMN message_sealed  bytea,
    ADD COLUMN e2e_sealed      bytea;

ALTER TABLE blobs
    ADD COLUMN sealed boolean NOT NULL DEFAULT false;

UPDATE pastes SET visibility = 'unlisted'
 WHERE purpose IS NULL AND encrypted AND visibility = 'public' AND status <> 'deleted';

UPDATE pastes SET legacy_until = now() + interval '30 days'
 WHERE purpose IS NULL AND NOT encrypted AND status <> 'deleted'
   AND (visibility <> 'public' OR password_hash IS NOT NULL OR burn_after_read OR max_views IS NOT NULL);

ALTER TABLE pastes
    ADD CONSTRAINT pastes_title_sealed
        CHECK (title_sealed IS NULL OR (substr(title_sealed, 1, 4) = '\x44585331'::bytea
                                        AND octet_length(title_sealed) BETWEEN 111 AND 1024)) NOT VALID,
    ADD CONSTRAINT pastes_message_sealed
        CHECK (message_sealed IS NULL OR (substr(message_sealed, 1, 4) = '\x44585331'::bytea
                                          AND octet_length(message_sealed) BETWEEN 111 AND 1024)) NOT VALID,
    ADD CONSTRAINT pastes_e2e_sealed
        CHECK (e2e_sealed IS NULL OR (encrypted AND substr(e2e_sealed, 1, 4) = '\x44585331'::bytea
                                      AND octet_length(e2e_sealed) BETWEEN 52 AND 1100)) NOT VALID,
    ADD CONSTRAINT pastes_e2e_root
        CHECK (e2e_root IS NULL OR (encrypted AND octet_length(e2e_root) = 32)) NOT VALID,
    ADD CONSTRAINT pastes_sealed_plain
        CHECK ((title_sealed IS NULL OR title = '') AND (message_sealed IS NULL OR revision_message = '')
               AND (e2e_sealed IS NULL OR revision_e2e IS NULL)) NOT VALID,
    ADD CONSTRAINT pastes_tombstone_sealed
        CHECK (status <> 'deleted' OR (title_sealed IS NULL AND message_sealed IS NULL AND e2e_sealed IS NULL
                                       AND e2e_root IS NULL AND legacy_until IS NULL)) NOT VALID,
    ADD CONSTRAINT pastes_legacy
        CHECK (legacy_until IS NULL OR (purpose IS NULL AND NOT encrypted)) NOT VALID,
    ADD CONSTRAINT pastes_e2e_mandatory
        CHECK (purpose IS NOT NULL OR status = 'deleted' OR legacy_until IS NOT NULL
               OR encrypted = NOT (visibility = 'public' AND password_hash IS NULL AND NOT burn_after_read
                                   AND max_views IS NULL)) NOT VALID;

ALTER TABLE paste_revisions
    ADD CONSTRAINT paste_revisions_sealed
        CHECK ((title_sealed IS NULL OR (title = '' AND substr(title_sealed, 1, 4) = '\x44585331'::bytea
                                         AND octet_length(title_sealed) BETWEEN 111 AND 1024))
               AND (message_sealed IS NULL OR (message = '' AND substr(message_sealed, 1, 4) = '\x44585331'::bytea
                                               AND octet_length(message_sealed) BETWEEN 111 AND 1024))
               AND (e2e_sealed IS NULL OR (e2e IS NULL AND substr(e2e_sealed, 1, 4) = '\x44585331'::bytea
                                           AND octet_length(e2e_sealed) BETWEEN 52 AND 1100))
               AND (removed_at IS NULL OR (title_sealed IS NULL AND message_sealed IS NULL AND e2e_sealed IS NULL))) NOT VALID;

ALTER TABLE comments
    ADD COLUMN body_sealed      bytea,
    ADD COLUMN envelope_sealed  bytea,
    DROP CONSTRAINT comments_body_check,
    ADD CONSTRAINT comments_body_check
        CHECK ((body_sealed IS NOT NULL AND body = '' AND envelope IS NULL AND envelope_sealed IS NULL)
               OR (envelope_sealed IS NOT NULL AND body = '' AND envelope IS NULL AND body_sealed IS NULL)
               OR (body_sealed IS NULL AND envelope_sealed IS NULL
                   AND ((envelope IS NULL AND char_length(body) BETWEEN 1 AND 2000)
                        OR (envelope IS NOT NULL AND body = '')))) NOT VALID,
    ADD CONSTRAINT comments_sealed
        CHECK ((body_sealed IS NULL OR (substr(body_sealed, 1, 4) = '\x44585331'::bytea
                                        AND octet_length(body_sealed) BETWEEN 111 AND 8239))
               AND (envelope_sealed IS NULL OR (substr(envelope_sealed, 1, 4) = '\x44585331'::bytea
                                                AND octet_length(envelope_sealed) BETWEEN 542 AND 11123))) NOT VALID;

ALTER TABLE pastes ADD COLUMN title_tag bytea;
ALTER TABLE paste_revisions ADD COLUMN title_tag bytea;
ALTER TABLE blobs ADD COLUMN block_tag bytea;
ALTER TABLE blocked_hashes ADD COLUMN keyed boolean NOT NULL DEFAULT false;

ALTER TABLE scan_verdicts RENAME COLUMN title_sha256 TO title_tag;
ALTER TABLE scan_verdicts RENAME CONSTRAINT scan_verdicts_title_sha256_check TO scan_verdicts_title_tag_check;

ALTER TABLE pastes
    ADD CONSTRAINT pastes_title_tag
        CHECK (title_tag IS NULL OR (octet_length(title_tag) = 32 AND status <> 'deleted')) NOT VALID;
ALTER TABLE paste_revisions
    ADD CONSTRAINT paste_revisions_title_tag
        CHECK (title_tag IS NULL OR (octet_length(title_tag) = 32 AND removed_at IS NULL)) NOT VALID;
ALTER TABLE blobs
    ADD CONSTRAINT blobs_block_tag
        CHECK (block_tag IS NULL OR (octet_length(block_tag) = 32 AND sealed)) NOT VALID;

ALTER TABLE pastes
    DROP CONSTRAINT pastes_e2e_sealed,
    ADD CONSTRAINT pastes_e2e_sealed
        CHECK (e2e_sealed IS NULL OR (encrypted AND substr(e2e_sealed, 1, 4) = '\x44585331'::bytea
                                      AND octet_length(e2e_sealed) BETWEEN 52 AND 4147)) NOT VALID;
ALTER TABLE paste_revisions
    DROP CONSTRAINT paste_revisions_sealed,
    ADD CONSTRAINT paste_revisions_sealed
        CHECK ((title_sealed IS NULL OR (title = '' AND substr(title_sealed, 1, 4) = '\x44585331'::bytea
                                         AND octet_length(title_sealed) BETWEEN 111 AND 1024))
               AND (message_sealed IS NULL OR (message = '' AND substr(message_sealed, 1, 4) = '\x44585331'::bytea
                                               AND octet_length(message_sealed) BETWEEN 111 AND 1024))
               AND (e2e_sealed IS NULL OR (e2e IS NULL AND substr(e2e_sealed, 1, 4) = '\x44585331'::bytea
                                           AND octet_length(e2e_sealed) BETWEEN 52 AND 4147))
               AND (removed_at IS NULL OR (title_sealed IS NULL AND message_sealed IS NULL AND e2e_sealed IS NULL))) NOT VALID;

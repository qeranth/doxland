ALTER TABLE reports
    ADD COLUMN details_sealed     bytea,
    ADD COLUMN resolution_sealed  bytea,
    ADD CONSTRAINT reports_details_sealed
        CHECK (details_sealed IS NULL OR (details = '' AND substr(details_sealed, 1, 4) = '\x44585331'::bytea
                                          AND octet_length(details_sealed) BETWEEN 111 AND 4143)) NOT VALID,
    ADD CONSTRAINT reports_resolution_sealed
        CHECK (resolution_sealed IS NULL OR (resolution_note IS NULL AND substr(resolution_sealed, 1, 4) = '\x44585331'::bytea
                                             AND octet_length(resolution_sealed) BETWEEN 111 AND 2095)) NOT VALID;

ALTER TABLE mod_notes
    ADD COLUMN body_sealed bytea,
    DROP CONSTRAINT mod_notes_body_check,
    ADD CONSTRAINT mod_notes_body_check
        CHECK ((body_sealed IS NULL AND char_length(body) BETWEEN 1 AND 2000)
               OR (body_sealed IS NOT NULL AND body = '' AND substr(body_sealed, 1, 4) = '\x44585331'::bytea
                   AND octet_length(body_sealed) BETWEEN 111 AND 8239)) NOT VALID;

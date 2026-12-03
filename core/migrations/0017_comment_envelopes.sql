ALTER TABLE comments
    ADD COLUMN envelope text,
    DROP CONSTRAINT comments_body_check,
    ADD CONSTRAINT comments_body_check
        CHECK ((envelope IS NULL AND char_length(body) BETWEEN 1 AND 2000)
               OR (envelope IS NOT NULL AND body = '')) NOT VALID,
    ADD CONSTRAINT comments_envelope
        CHECK (envelope IS NULL
               OR (body = '' AND char_length(envelope) BETWEEN 491 AND 11072
                   AND envelope ~ '^[A-Za-z0-9_-]+$')) NOT VALID;

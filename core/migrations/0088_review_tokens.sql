UPDATE reports SET review_token_sealed = NULL
WHERE review_token_sealed IS NOT NULL AND substr(review_token_sealed, 1, 4) <> '\x44585331'::bytea;

ALTER TABLE reports
    DROP CONSTRAINT reports_review_token,
    ADD CONSTRAINT reports_review_token
        CHECK (review_token_sealed IS NULL OR (substr(review_token_sealed, 1, 4) = '\x44585331'::bytea
                                               AND octet_length(review_token_sealed) IN (120, 184)
                                               AND paste_id IS NOT NULL AND status = 'open')) NOT VALID;

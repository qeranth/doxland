ALTER TABLE reports
    ADD COLUMN review_token_sealed bytea,
    ADD CONSTRAINT reports_review_token
        CHECK (review_token_sealed IS NULL
               OR (octet_length(review_token_sealed) IN (97, 161) AND paste_id IS NOT NULL
                   AND status = 'open')) NOT VALID;

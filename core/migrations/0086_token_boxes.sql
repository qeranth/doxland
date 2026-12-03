DELETE FROM idempotency_keys WHERE token_box IS NOT NULL;

ALTER TABLE idempotency_keys
    DROP COLUMN token_box,
    ADD COLUMN token_box_sealed bytea,
    ADD CONSTRAINT idempotency_keys_token_box_sealed
        CHECK (token_box_sealed IS NULL OR (substr(token_box_sealed, 1, 4) = '\x44585331'::bytea
                                            AND octet_length(token_box_sealed) = 111)) NOT VALID;

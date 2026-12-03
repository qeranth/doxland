ALTER TABLE idempotency_keys
    ADD COLUMN response_sealed bytea,
    ADD CONSTRAINT idempotency_keys_response_sealed
        CHECK (response_sealed IS NULL OR (response = '{}'::jsonb AND substr(response_sealed, 1, 4) = '\x44585331'::bytea
                                           AND octet_length(response_sealed) BETWEEN 111 AND 67663)) NOT VALID;

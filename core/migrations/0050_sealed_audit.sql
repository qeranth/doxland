ALTER TABLE mod_audit
    ADD COLUMN reason_sealed  bytea,
    ADD COLUMN details_sealed bytea,
    ADD CONSTRAINT mod_audit_reason_sealed
        CHECK (reason_sealed IS NULL OR (details_sealed IS NOT NULL AND reason = ''
                                         AND substr(reason_sealed, 1, 4) = '\x44585331'::bytea
                                         AND octet_length(reason_sealed) BETWEEN 111 AND 2095)) NOT VALID,
    ADD CONSTRAINT mod_audit_details_sealed
        CHECK (details_sealed IS NULL OR (details = '{}'::jsonb AND reason = ''
                                          AND substr(details_sealed, 1, 4) = '\x44585331'::bytea
                                          AND octet_length(details_sealed) BETWEEN 111 AND 67631)) NOT VALID;

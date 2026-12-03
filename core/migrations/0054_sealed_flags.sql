ALTER TABLE scan_flags
    ADD COLUMN summary_sealed    bytea,
    ADD COLUMN evidence_sealed   bytea,
    ADD COLUMN resolution_sealed bytea,
    DROP CONSTRAINT scan_flags_summary_check,
    ADD CONSTRAINT scan_flags_summary_check
        CHECK ((summary_sealed IS NULL AND evidence_sealed IS NULL AND char_length(summary) BETWEEN 1 AND 200)
               OR (summary_sealed IS NOT NULL AND evidence_sealed IS NOT NULL AND summary = '' AND evidence = '[]'::jsonb
                   AND substr(summary_sealed, 1, 4) = '\x44585331'::bytea AND octet_length(summary_sealed) BETWEEN 111 AND 911
                   AND substr(evidence_sealed, 1, 4) = '\x44585331'::bytea AND octet_length(evidence_sealed) BETWEEN 111 AND 67663)) NOT VALID,
    ADD CONSTRAINT scan_flags_resolution_sealed
        CHECK (resolution_sealed IS NULL OR (resolution_note IS NULL AND substr(resolution_sealed, 1, 4) = '\x44585331'::bytea
                                             AND octet_length(resolution_sealed) BETWEEN 111 AND 2095)) NOT VALID;

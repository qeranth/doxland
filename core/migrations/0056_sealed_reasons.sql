ALTER TABLE appeals
    ADD COLUMN reason_sealed   bytea,
    ADD COLUMN decision_sealed bytea,
    DROP CONSTRAINT appeals_reason_check,
    DROP CONSTRAINT appeals_check3,
    ADD CONSTRAINT appeals_denied_note
        CHECK (status <> 'denied' OR char_length(decision_note) >= 1 OR decision_sealed IS NOT NULL) NOT VALID,
    ADD CONSTRAINT appeals_reason_check
        CHECK ((reason_sealed IS NULL AND char_length(reason) BETWEEN 10 AND 2000)
               OR (reason_sealed IS NOT NULL AND reason = '' AND substr(reason_sealed, 1, 4) = '\x44585331'::bytea
                   AND octet_length(reason_sealed) BETWEEN 111 AND 8239)) NOT VALID,
    ADD CONSTRAINT appeals_decision_sealed
        CHECK (decision_sealed IS NULL OR (decision_note = '' AND substr(decision_sealed, 1, 4) = '\x44585331'::bytea
                                           AND octet_length(decision_sealed) BETWEEN 111 AND 4143)) NOT VALID;

ALTER TABLE banned_actors
    ADD COLUMN reason_sealed bytea,
    DROP CONSTRAINT banned_actors_reason_check,
    ADD CONSTRAINT banned_actors_reason_check
        CHECK ((reason_sealed IS NULL AND char_length(reason) BETWEEN 1 AND 500)
               OR (reason_sealed IS NOT NULL AND reason = '' AND substr(reason_sealed, 1, 4) = '\x44585331'::bytea
                   AND octet_length(reason_sealed) BETWEEN 111 AND 2095)) NOT VALID;

ALTER TABLE channel_restrictions
    ADD COLUMN reason_sealed bytea,
    DROP CONSTRAINT channel_restrictions_reason_check,
    ADD CONSTRAINT channel_restrictions_reason_check
        CHECK ((reason_sealed IS NULL AND char_length(reason) BETWEEN 1 AND 500)
               OR (reason_sealed IS NOT NULL AND reason = '' AND substr(reason_sealed, 1, 4) = '\x44585331'::bytea
                   AND octet_length(reason_sealed) BETWEEN 111 AND 2095)) NOT VALID;

ALTER TABLE channel_suppressions
    ADD COLUMN reason_sealed bytea,
    DROP CONSTRAINT channel_suppressions_reason_check,
    ADD CONSTRAINT channel_suppressions_reason_check
        CHECK ((reason_sealed IS NULL AND char_length(reason) BETWEEN 1 AND 500)
               OR (reason_sealed IS NOT NULL AND reason = '' AND substr(reason_sealed, 1, 4) = '\x44585331'::bytea
                   AND octet_length(reason_sealed) BETWEEN 111 AND 2095)) NOT VALID;

ALTER TABLE blocked_hashes
    ADD COLUMN reason_sealed bytea,
    DROP CONSTRAINT blocked_hashes_reason_check,
    ADD CONSTRAINT blocked_hashes_reason_check
        CHECK ((reason_sealed IS NULL AND char_length(reason) BETWEEN 1 AND 500)
               OR (reason_sealed IS NOT NULL AND reason = '' AND substr(reason_sealed, 1, 4) = '\x44585331'::bytea
                   AND octet_length(reason_sealed) BETWEEN 111 AND 2095)) NOT VALID;

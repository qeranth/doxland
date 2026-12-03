DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pastes WHERE legacy_until IS NOT NULL OR password_hash IS NOT NULL) THEN
        RAISE EXCEPTION 'pastes from before mandatory end-to-end encryption remain; production starts fresh (STORAGE 19.1), rebuild this database from the seed';
    END IF;
END $$;

ALTER TABLE pastes
    DROP CONSTRAINT pastes_e2e_mandatory,
    DROP CONSTRAINT pastes_legacy,
    DROP CONSTRAINT pastes_tombstone_sealed,
    DROP CONSTRAINT pastes_purpose,
    DROP CONSTRAINT pastes_check5,
    DROP CONSTRAINT pastes_check8,
    DROP CONSTRAINT pastes_password_hash_check;

ALTER TABLE pastes
    DROP COLUMN legacy_until,
    DROP COLUMN password_hash;

ALTER TABLE pastes
    ADD CONSTRAINT pastes_tombstone_clear
        CHECK (status <> 'deleted' OR (title = '' AND delete_token_hash IS NULL AND creator_ip_hash IS NULL
                                       AND search_tsv IS NULL AND size_bytes = 0 AND line_count = 0
                                       AND status_changed_at IS NOT NULL)) NOT VALID,
    ADD CONSTRAINT pastes_search_public
        CHECK (search_tsv IS NULL OR (visibility = 'public' AND NOT burn_after_read)) NOT VALID,
    ADD CONSTRAINT pastes_purpose
        CHECK (purpose IS NULL
               OR (purpose IN ('bio', 'banner') AND owner_id IS NOT NULL AND visibility = 'unlisted' AND NOT encrypted
                   AND NOT burn_after_read AND max_views IS NULL AND NOT comments_enabled
                   AND expires_at IS NULL AND forked_from IS NULL
                   AND size_bytes <= CASE purpose WHEN 'bio' THEN 2000 ELSE 3900 END)) NOT VALID,
    ADD CONSTRAINT pastes_tombstone_sealed
        CHECK (status <> 'deleted' OR (title_sealed IS NULL AND message_sealed IS NULL AND e2e_sealed IS NULL
                                       AND e2e_root IS NULL)) NOT VALID,
    ADD CONSTRAINT pastes_e2e_mandatory
        CHECK (purpose IS NOT NULL OR status = 'deleted'
               OR encrypted = NOT (visibility = 'public' AND NOT burn_after_read AND max_views IS NULL)) NOT VALID;

ALTER TABLE pastes
    VALIDATE CONSTRAINT pastes_tombstone_clear,
    VALIDATE CONSTRAINT pastes_search_public,
    VALIDATE CONSTRAINT pastes_purpose,
    VALIDATE CONSTRAINT pastes_tombstone_sealed,
    VALIDATE CONSTRAINT pastes_e2e_mandatory;

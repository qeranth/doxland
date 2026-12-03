ALTER TABLE pastes
    VALIDATE CONSTRAINT pastes_title_sealed,
    VALIDATE CONSTRAINT pastes_message_sealed,
    VALIDATE CONSTRAINT pastes_e2e_sealed,
    VALIDATE CONSTRAINT pastes_e2e_root,
    VALIDATE CONSTRAINT pastes_sealed_plain,
    VALIDATE CONSTRAINT pastes_tombstone_sealed,
    VALIDATE CONSTRAINT pastes_legacy,
    VALIDATE CONSTRAINT pastes_e2e_mandatory;
ALTER TABLE paste_revisions VALIDATE CONSTRAINT paste_revisions_sealed;
ALTER TABLE comments
    VALIDATE CONSTRAINT comments_body_check,
    VALIDATE CONSTRAINT comments_sealed;

ALTER TABLE pastes
    VALIDATE CONSTRAINT pastes_title_tag,
    VALIDATE CONSTRAINT pastes_e2e_sealed;
ALTER TABLE paste_revisions
    VALIDATE CONSTRAINT paste_revisions_title_tag,
    VALIDATE CONSTRAINT paste_revisions_sealed;
ALTER TABLE blobs VALIDATE CONSTRAINT blobs_block_tag;

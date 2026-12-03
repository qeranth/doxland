ALTER TABLE staged_uploads
    DROP CONSTRAINT staged_uploads_purpose_check,
    ADD CONSTRAINT staged_uploads_purpose_check
        CHECK (purpose IN ('paste_photo', 'message_photo', 'group_photo', 'group_avatar')) NOT VALID,
    ADD CONSTRAINT staged_uploads_avatar_variants
        CHECK (purpose <> 'group_avatar' OR variant IN (1, 3)) NOT VALID;

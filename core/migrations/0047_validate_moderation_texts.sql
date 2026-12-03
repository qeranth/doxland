ALTER TABLE reports
    VALIDATE CONSTRAINT reports_details_sealed,
    VALIDATE CONSTRAINT reports_resolution_sealed;
ALTER TABLE mod_notes VALIDATE CONSTRAINT mod_notes_body_check;

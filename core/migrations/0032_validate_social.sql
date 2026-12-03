ALTER TABLE comments VALIDATE CONSTRAINT comments_parent_fk, VALIDATE CONSTRAINT comments_thread;
ALTER TABLE reports VALIDATE CONSTRAINT reports_reason_check, VALIDATE CONSTRAINT reports_target;
ALTER TABLE pastes VALIDATE CONSTRAINT pastes_purpose;
ALTER TABLE mod_audit VALIDATE CONSTRAINT mod_audit_target_type_check;

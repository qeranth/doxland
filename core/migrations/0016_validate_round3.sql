ALTER TABLE pastes
    VALIDATE CONSTRAINT pastes_tombstone_reason_check,
    VALIDATE CONSTRAINT pastes_revision_range,
    VALIDATE CONSTRAINT pastes_revision_updated,
    VALIDATE CONSTRAINT pastes_revision_changes,
    VALIDATE CONSTRAINT pastes_revision_message,
    VALIDATE CONSTRAINT pastes_revision_e2e,
    VALIDATE CONSTRAINT pastes_syntax_detected,
    VALIDATE CONSTRAINT pastes_fork,
    VALIDATE CONSTRAINT pastes_max_views,
    VALIDATE CONSTRAINT pastes_views_consumed,
    VALIDATE CONSTRAINT pastes_view_limit_rules,
    VALIDATE CONSTRAINT pastes_consumed,
    VALIDATE CONSTRAINT pastes_ephemeral_single_revision,
    VALIDATE CONSTRAINT pastes_tombstone_round3;
ALTER TABLE reports VALIDATE CONSTRAINT reports_target;
ALTER TABLE mod_audit VALIDATE CONSTRAINT mod_audit_target_type_check;

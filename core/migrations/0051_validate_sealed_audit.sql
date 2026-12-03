ALTER TABLE mod_audit
    VALIDATE CONSTRAINT mod_audit_reason_sealed,
    VALIDATE CONSTRAINT mod_audit_details_sealed;

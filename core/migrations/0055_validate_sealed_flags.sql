ALTER TABLE scan_flags
    VALIDATE CONSTRAINT scan_flags_summary_check,
    VALIDATE CONSTRAINT scan_flags_resolution_sealed;

ALTER TABLE appeals
    VALIDATE CONSTRAINT appeals_reason_check,
    VALIDATE CONSTRAINT appeals_denied_note,
    VALIDATE CONSTRAINT appeals_decision_sealed;
ALTER TABLE banned_actors VALIDATE CONSTRAINT banned_actors_reason_check;
ALTER TABLE channel_restrictions VALIDATE CONSTRAINT channel_restrictions_reason_check;
ALTER TABLE channel_suppressions VALIDATE CONSTRAINT channel_suppressions_reason_check;
ALTER TABLE blocked_hashes VALIDATE CONSTRAINT blocked_hashes_reason_check;

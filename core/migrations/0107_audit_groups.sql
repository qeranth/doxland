ALTER TABLE mod_audit
    DROP CONSTRAINT mod_audit_target_type_check,
    ADD CONSTRAINT mod_audit_target_type_check
        CHECK (target_type IN ('paste', 'comment', 'report', 'flag', 'blocklist', 'ban', 'job', 'appeal', 'note',
                               'collection', 'channel', 'contest', 'badge', 'user', 'photo', 'crew', 'message',
                               'today', 'group')) NOT VALID;

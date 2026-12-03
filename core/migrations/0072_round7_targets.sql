ALTER TABLE reports
    ADD COLUMN att_id          bytea CHECK (octet_length(att_id) = 16),
    ADD COLUMN conv_id         uuid,
    ADD COLUMN crew_id         uuid,
    ADD COLUMN evidence_sealed bytea CHECK (evidence_sealed IS NULL OR (substr(evidence_sealed, 1, 4) = '\x44585331'::bytea
                                                                       AND octet_length(evidence_sealed) BETWEEN 111 AND 335919)),
    DROP CONSTRAINT reports_target,
    ADD CONSTRAINT reports_target
        CHECK (num_nonnulls(paste_id, collection_id, target_user_id, conv_id, crew_id) = 1
               AND (collection_id IS NULL OR collection_id ~ '^[0-9A-Za-z]{12}$')
               AND (comment_id IS NULL OR paste_id IS NOT NULL)
               AND (att_id IS NULL OR (paste_id IS NOT NULL AND comment_id IS NULL))
               AND (target_user_id IS NULL OR reason IN ('harassment', 'spam', 'impersonation', 'other'))
               AND (conv_id IS NULL OR (reason IN ('harassment', 'spam', 'illegal', 'other') AND evidence_sealed IS NOT NULL))
               AND (evidence_sealed IS NULL OR conv_id IS NOT NULL)
               AND (crew_id IS NULL OR reason IN ('spam', 'harassment', 'impersonation', 'inappropriate', 'other'))
               AND (reason <> 'impersonation' OR target_user_id IS NOT NULL OR crew_id IS NOT NULL)
               AND (reason <> 'inappropriate' OR crew_id IS NOT NULL)) NOT VALID,
    DROP CONSTRAINT reports_reason_check,
    ADD CONSTRAINT reports_reason_check
        CHECK (reason IN ('spam', 'malware', 'phishing', 'personal_data', 'copyright', 'harassment', 'illegal', 'other',
                          'impersonation', 'inappropriate')) NOT VALID;

ALTER TABLE mod_audit
    DROP CONSTRAINT mod_audit_target_type_check,
    ADD CONSTRAINT mod_audit_target_type_check
        CHECK (target_type IN ('paste', 'comment', 'report', 'flag', 'blocklist', 'ban', 'job', 'appeal', 'note',
                               'collection', 'channel', 'contest', 'badge', 'user', 'photo', 'crew', 'message',
                               'today')) NOT VALID;

ALTER TABLE notifications
    DROP CONSTRAINT notifications_type_check,
    ADD CONSTRAINT notifications_type_check
        CHECK (type IN ('comment', 'reply', 'mention', 'reaction', 'follow', 'milestone', 'following_paste',
                        'following_more', 'badge', 'contest', 'moderation', 'legacy', 'crew_invite', 'crew_request',
                        'crew_joined', 'crew_removed', 'crew_role', 'today', 'photo', 'message')) NOT VALID,
    ADD COLUMN crew_id uuid,
    ADD COLUMN att_id  bytea CHECK (octet_length(att_id) = 16),
    ADD CONSTRAINT notifications_crew CHECK ((type LIKE 'crew\_%') = (crew_id IS NOT NULL)) NOT VALID,
    ADD CONSTRAINT notifications_photo CHECK ((type = 'photo') = (att_id IS NOT NULL)) NOT VALID,
    ADD CONSTRAINT notifications_message CHECK (type <> 'message' OR (paste_id IS NULL AND actor_id IS NULL
                                                                     AND comment_id IS NULL)) NOT VALID;

ALTER TABLE notification_prefs
    DROP CONSTRAINT notification_prefs_site_check,
    DROP CONSTRAINT notification_prefs_telegram_check,
    ADD CONSTRAINT notification_prefs_site_check
        CHECK (site <@ ARRAY['comment', 'reply', 'mention', 'reaction', 'follow', 'milestone', 'following_paste', 'badge',
                             'contest', 'moderation', 'legacy', 'crew', 'today', 'photo', 'message']::text[]) NOT VALID,
    ADD CONSTRAINT notification_prefs_telegram_check
        CHECK (telegram <@ ARRAY['comment', 'reply', 'mention', 'reaction', 'follow', 'milestone', 'following_paste',
                                 'badge', 'contest', 'moderation', 'legacy', 'crew', 'today', 'photo',
                                 'message']::text[]) NOT VALID;

ALTER TABLE user_directory
    ADD COLUMN role text NOT NULL DEFAULT 'user' CHECK (role IN ('user', 'moderator', 'admin'));

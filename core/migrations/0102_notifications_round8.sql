ALTER TABLE notifications ADD COLUMN actor_sealed bytea
    CHECK (actor_sealed IS NULL OR (octet_length(actor_sealed) = 67 AND substr(actor_sealed, 1, 4) = '\x44585331'::bytea));
ALTER TABLE notifications
    DROP CONSTRAINT notifications_type_check,
    ADD CONSTRAINT notifications_type_check
        CHECK (type IN ('comment', 'reply', 'mention', 'reaction', 'follow', 'milestone', 'following_paste',
                        'following_more', 'badge', 'contest', 'moderation', 'legacy', 'crew_invite',
                        'crew_request', 'crew_joined', 'crew_removed', 'crew_role', 'today', 'photo',
                        'message', 'message_waiting', 'friend_request', 'friend_accepted',
                        'group', 'group_invite', 'group_added', 'group_removed', 'group_role')) NOT VALID,
    ADD CONSTRAINT notifications_sealed_actor
        CHECK ((type IN ('message_waiting', 'friend_request', 'friend_accepted', 'group_invite', 'group_added'))
               = (actor_sealed IS NOT NULL)
               AND (actor_sealed IS NULL OR actor_id IS NULL)) NOT VALID,
    ADD CONSTRAINT notifications_group_plain
        CHECK (type NOT LIKE 'group\_%' OR (paste_id IS NULL AND comment_id IS NULL AND crew_id IS NULL)) NOT VALID,
    ADD CONSTRAINT notifications_group_notice
        CHECK (type <> 'group' OR (actor_id IS NULL AND paste_id IS NULL AND comment_id IS NULL AND crew_id IS NULL)) NOT VALID;

CREATE TABLE group_notices (
    user_id      uuid        PRIMARY KEY REFERENCES user_directory (user_id) ON DELETE CASCADE,
    notified_at  timestamptz NOT NULL
);

ALTER TABLE notification_prefs
    DROP CONSTRAINT notification_prefs_site_check,
    DROP CONSTRAINT notification_prefs_telegram_check,
    ADD CONSTRAINT notification_prefs_site_check
        CHECK (site <@ ARRAY['comment', 'reply', 'mention', 'reaction', 'follow', 'milestone', 'following_paste', 'badge',
                             'contest', 'moderation', 'legacy', 'crew', 'today', 'photo', 'message', 'friend',
                             'group']::text[]) NOT VALID,
    ADD CONSTRAINT notification_prefs_telegram_check
        CHECK (telegram <@ ARRAY['comment', 'reply', 'mention', 'reaction', 'follow', 'milestone', 'following_paste',
                                 'badge', 'contest', 'moderation', 'legacy', 'crew', 'today', 'photo', 'message',
                                 'friend', 'group']::text[]) NOT VALID;

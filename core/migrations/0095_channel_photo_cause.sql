ALTER TABLE channel_feed
    DROP CONSTRAINT channel_feed_cause_check,
    ADD CONSTRAINT channel_feed_cause_check
        CHECK (cause IN ('created', 'edited', 'status', 'deleted', 'flag', 'verdict', 'report', 'suppression',
                         'photo', 'rank', 'ban', 'restriction')) NOT VALID;

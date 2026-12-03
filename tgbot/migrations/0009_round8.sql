ALTER TABLE notify_throttle DROP CONSTRAINT notify_throttle_kind_check;
ALTER TABLE notify_throttle ADD CONSTRAINT notify_throttle_kind_check
    CHECK (kind IN ('message', 'group', 'friend'));

-- no-transaction
CREATE INDEX CONCURRENTLY groups_created ON groups (created_day DESC, group_id DESC) WHERE state = 'active';

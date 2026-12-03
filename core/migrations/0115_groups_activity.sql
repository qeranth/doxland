-- no-transaction
CREATE INDEX CONCURRENTLY groups_activity ON groups (activity_min DESC) WHERE state = 'active';

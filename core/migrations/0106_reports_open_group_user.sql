-- no-transaction
CREATE UNIQUE INDEX CONCURRENTLY reports_open_group_user ON reports (group_id, reporter_id) WHERE status = 'open' AND group_id IS NOT NULL;

-- no-transaction
CREATE UNIQUE INDEX CONCURRENTLY reports_open_crew_user ON reports (crew_id, reporter_id) WHERE status = 'open' AND crew_id IS NOT NULL AND reporter_id IS NOT NULL;

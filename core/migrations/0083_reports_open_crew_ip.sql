-- no-transaction
CREATE UNIQUE INDEX CONCURRENTLY reports_open_crew_ip ON reports (crew_id, reporter_ip_hash) WHERE status = 'open' AND crew_id IS NOT NULL AND reporter_ip_hash IS NOT NULL;

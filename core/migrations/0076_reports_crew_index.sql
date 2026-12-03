-- no-transaction
CREATE INDEX CONCURRENTLY reports_crew ON reports (crew_id, created_at DESC) WHERE crew_id IS NOT NULL;

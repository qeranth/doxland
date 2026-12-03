-- no-transaction
CREATE INDEX CONCURRENTLY crews_created ON crews (created_at DESC, crew_id DESC);

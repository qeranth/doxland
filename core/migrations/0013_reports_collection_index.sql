-- no-transaction
CREATE INDEX CONCURRENTLY reports_collection ON reports (collection_id, created_at DESC) WHERE collection_id IS NOT NULL;

-- no-transaction
CREATE UNIQUE INDEX CONCURRENTLY reports_open_collection_user ON reports (collection_id, reporter_id) WHERE status = 'open' AND collection_id IS NOT NULL AND reporter_id IS NOT NULL;

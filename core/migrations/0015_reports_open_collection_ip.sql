-- no-transaction
CREATE UNIQUE INDEX CONCURRENTLY reports_open_collection_ip ON reports (collection_id, reporter_ip_hash) WHERE status = 'open' AND collection_id IS NOT NULL AND reporter_ip_hash IS NOT NULL;

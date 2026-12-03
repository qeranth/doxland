-- no-transaction
CREATE INDEX CONCURRENTLY pastes_consumed ON pastes (consumed_at) WHERE consumed_at IS NOT NULL;

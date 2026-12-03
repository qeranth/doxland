-- no-transaction
CREATE INDEX CONCURRENTLY pastes_intel_backlog_covering ON pastes ((coalesce(intel_engine, 0)), created_at DESC, id DESC) INCLUDE (intel_engine) WHERE NOT encrypted AND status <> 'deleted';

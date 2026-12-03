-- no-transaction
CREATE INDEX CONCURRENTLY pastes_intel_backlog ON pastes ((coalesce(intel_engine, 0)), created_at DESC, id DESC) WHERE NOT encrypted AND status <> 'deleted';

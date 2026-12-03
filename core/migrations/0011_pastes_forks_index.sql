-- no-transaction
CREATE INDEX CONCURRENTLY pastes_forks ON pastes (forked_from, created_at DESC, id DESC) WHERE forked_from IS NOT NULL;

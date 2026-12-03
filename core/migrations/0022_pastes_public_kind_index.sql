-- no-transaction
CREATE INDEX CONCURRENTLY pastes_public_kind ON pastes (kind, created_at DESC, id DESC) WHERE status = 'active' AND visibility = 'public' AND kind IS NOT NULL;

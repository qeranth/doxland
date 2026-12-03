CREATE INDEX pastes_created       ON pastes (created_at DESC, id DESC);
CREATE INDEX reports_created      ON reports (created_at DESC, id DESC);
CREATE INDEX reports_resolved_age ON reports (resolved_at) WHERE resolved_at IS NOT NULL;
CREATE INDEX scan_flags_created   ON scan_flags (created_at DESC, id DESC);
CREATE INDEX scan_flags_resolved_age ON scan_flags (resolved_at) WHERE resolved_at IS NOT NULL;

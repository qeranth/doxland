CREATE STATISTICS pastes_intel_backlog_stats (mcv) ON (coalesce(intel_engine, 0)), encrypted, status FROM pastes;

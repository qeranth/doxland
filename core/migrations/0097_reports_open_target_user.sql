-- no-transaction
CREATE UNIQUE INDEX CONCURRENTLY reports_open_target_user ON reports (target_user_id, reporter_id) WHERE status = 'open' AND target_user_id IS NOT NULL AND reporter_id IS NOT NULL;

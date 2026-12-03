-- no-transaction
CREATE UNIQUE INDEX CONCURRENTLY reports_open_target_ip ON reports (target_user_id, reporter_ip_hash) WHERE status = 'open' AND target_user_id IS NOT NULL AND reporter_ip_hash IS NOT NULL;

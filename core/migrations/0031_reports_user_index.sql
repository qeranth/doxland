-- no-transaction
CREATE INDEX CONCURRENTLY reports_target_user ON reports (target_user_id, created_at DESC) WHERE target_user_id IS NOT NULL;

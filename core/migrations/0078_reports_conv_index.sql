-- no-transaction
CREATE INDEX CONCURRENTLY reports_conv ON reports (conv_id, created_at DESC) WHERE conv_id IS NOT NULL;

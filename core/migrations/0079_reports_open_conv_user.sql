-- no-transaction
CREATE UNIQUE INDEX CONCURRENTLY reports_open_conv_user ON reports (conv_id, reporter_id) WHERE status = 'open' AND conv_id IS NOT NULL;

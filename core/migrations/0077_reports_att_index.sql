-- no-transaction
CREATE INDEX CONCURRENTLY reports_att ON reports (att_id) WHERE att_id IS NOT NULL;

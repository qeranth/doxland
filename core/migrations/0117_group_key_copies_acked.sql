-- no-transaction
CREATE INDEX CONCURRENTLY group_key_copies_acked ON group_key_copies (acked_at) WHERE acked_at IS NOT NULL;

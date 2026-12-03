-- no-transaction
CREATE INDEX CONCURRENTLY comments_parent ON comments (parent_id) WHERE parent_id IS NOT NULL;

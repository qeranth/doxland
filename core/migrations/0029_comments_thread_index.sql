-- no-transaction
CREATE INDEX CONCURRENTLY comments_thread ON comments (paste_id, (coalesce(root_id, id)), id);

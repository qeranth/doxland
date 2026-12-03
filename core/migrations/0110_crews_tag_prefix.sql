-- no-transaction
CREATE INDEX CONCURRENTLY crews_tag_prefix ON crews (tag text_pattern_ops);

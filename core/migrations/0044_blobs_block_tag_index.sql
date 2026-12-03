-- no-transaction
CREATE INDEX CONCURRENTLY blobs_block_tag ON blobs (block_tag) WHERE block_tag IS NOT NULL;

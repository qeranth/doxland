-- no-transaction
CREATE INDEX CONCURRENTLY photos_pending_created ON photos (created_at) WHERE state = 'pending';

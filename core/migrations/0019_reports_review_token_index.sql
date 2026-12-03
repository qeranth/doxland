-- no-transaction
CREATE INDEX CONCURRENTLY reports_review_token_age ON reports (created_at) WHERE review_token_sealed IS NOT NULL;

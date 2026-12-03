SET LOCAL statement_timeout = 0;

CREATE FUNCTION title_bigrams(title text) RETURNS text[]
    LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE
BEGIN ATOMIC
    SELECT coalesce(array_agg(DISTINCT pairs.pair ORDER BY pairs.pair), '{}'::text[])
    FROM (SELECT substr(title, position, 2) AS pair
          FROM generate_series(1, char_length(title) - 1) AS position) AS pairs
    WHERE pairs.pair ~ '^[฀-๿ᄀ-ᇿ぀-ヿ㄰-㆏ㇰ-ㇿ㐀-䶿一-鿿ꥠ-꥿가-힯ힰ-퟿豈-﫿ｦ-ﾟﾡ-ￜ\U0001B000-\U0001B16F\U00020000-\U0003134F]{2}$';
END;

CREATE INDEX pastes_title_bigrams ON pastes USING gin (title_bigrams(title)) WHERE search_tsv IS NOT NULL;
CREATE INDEX pastes_status_expiry ON pastes (status, expires_at) WHERE status <> 'deleted';
CREATE INDEX idempotency_keys_paste ON idempotency_keys (paste_id);
CREATE INDEX jobs_list ON jobs (state, created_at DESC, id DESC);

ALTER TABLE mod_audit
    DROP CONSTRAINT mod_audit_target_type_check,
    ADD CONSTRAINT mod_audit_target_type_check
        CHECK (target_type IN ('paste', 'comment', 'report', 'flag', 'blocklist', 'ban', 'job'));

CREATE TABLE search_index (
    paste_id      text        PRIMARY KEY REFERENCES pastes (id) ON DELETE CASCADE,
    search_v      smallint    NOT NULL CHECK (search_v >= 1),
    search_config text        NOT NULL,
    body          bigint[]    NOT NULL CHECK (cardinality(body) <= 8192),
    title         bigint[]    NOT NULL CHECK (cardinality(title) <= 64),
    grams         bigint[]    NOT NULL CHECK (cardinality(grams) <= 512),
    created_at    timestamptz NOT NULL,
    indexed_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX search_index_body ON search_index USING gin (body);
CREATE INDEX search_index_title ON search_index USING gin (title);
CREATE INDEX search_index_grams ON search_index USING gin (grams);
CREATE INDEX search_index_recent ON search_index (created_at DESC, paste_id DESC);

UPDATE pastes SET search_tsv = ''::tsvector WHERE search_tsv IS NOT NULL;

INSERT INTO job_schedules (kind, every_seconds, lease_seconds) VALUES ('seal.migrate', 60, 55);

ALTER TABLE pastes
    ADD COLUMN display       text    NOT NULL DEFAULT 'auto',
    ADD COLUMN kind          text,
    ADD COLUMN lang          text,
    ADD COLUMN dir           text,
    ADD COLUMN intel_engine  integer,
    ADD COLUMN search_config text    NOT NULL DEFAULT 'simple';

ALTER TABLE pastes
    ADD CONSTRAINT pastes_display
        CHECK (display IN ('auto', 'text', 'code') AND (display <> 'text' OR syntax = 'text')) NOT VALID,
    ADD CONSTRAINT pastes_kind
        CHECK (kind IN ('text', 'code', 'mixed', 'data', 'log', 'diff', 'markdown', 'art')) NOT VALID,
    ADD CONSTRAINT pastes_lang
        CHECK (lang IN ('ar', 'bn', 'cs', 'de', 'en', 'es', 'fa', 'fil', 'fr', 'hi', 'id', 'it', 'ja', 'ko',
                        'ms', 'nl', 'pl', 'pt-BR', 'ro', 'ru', 'sw', 'th', 'tr', 'uk', 'ur', 'vi', 'zh-CN', 'und')) NOT VALID,
    ADD CONSTRAINT pastes_dir CHECK (dir IN ('ltr', 'rtl')) NOT VALID,
    ADD CONSTRAINT pastes_intel
        CHECK ((kind IS NULL) = (lang IS NULL) AND (kind IS NULL) = (dir IS NULL)
               AND (kind IS NULL) = (intel_engine IS NULL)
               AND (intel_engine IS NULL OR intel_engine BETWEEN 1 AND 65535)) NOT VALID,
    ADD CONSTRAINT pastes_intel_encrypted CHECK (NOT encrypted OR (kind IS NULL AND display = 'auto')) NOT VALID,
    ADD CONSTRAINT pastes_search_config
        CHECK (search_config IN ('simple', 'arabic', 'dutch', 'english', 'french', 'german', 'hindi', 'indonesian',
                                 'italian', 'portuguese', 'romanian', 'russian', 'spanish', 'turkish')
               AND (search_tsv IS NOT NULL OR search_config = 'simple')) NOT VALID,
    ADD CONSTRAINT pastes_intel_tombstone CHECK (status <> 'deleted' OR kind IS NULL) NOT VALID,
    DROP CONSTRAINT pastes_revision_changes,
    ADD CONSTRAINT pastes_revision_changes
        CHECK (revision_changes <@ ARRAY['created', 'title', 'content', 'syntax', 'display', 'visibility', 'expiry']::text[]
               AND cardinality(revision_changes) BETWEEN 1 AND 6
               AND (revision = 1) = (revision_changes = ARRAY['created']::text[])) NOT VALID;

ALTER TABLE paste_revisions
    ADD COLUMN display text NOT NULL DEFAULT 'auto',
    ADD CONSTRAINT paste_revisions_display
        CHECK (display IN ('auto', 'text', 'code') AND (display <> 'text' OR syntax = 'text')) NOT VALID,
    DROP CONSTRAINT paste_revisions_changes_check,
    ADD CONSTRAINT paste_revisions_changes_check
        CHECK (changes <@ ARRAY['created', 'title', 'content', 'syntax', 'display', 'visibility', 'expiry']::text[]
               AND cardinality(changes) BETWEEN 1 AND 6) NOT VALID;

CREATE TABLE blob_intel (
    blob_hash        bytea       NOT NULL REFERENCES blobs (hash) ON DELETE CASCADE,
    engine           integer     NOT NULL CHECK (engine BETWEEN 1 AND 65535),
    kind             text        NOT NULL CHECK (kind IN ('text', 'code', 'mixed', 'data', 'log', 'diff', 'markdown', 'art')),
    confidence       smallint    NOT NULL CHECK (confidence BETWEEN 0 AND 100),
    lang             text        NOT NULL CHECK (lang IN ('ar', 'bn', 'cs', 'de', 'en', 'es', 'fa', 'fil', 'fr', 'hi', 'id', 'it',
                                                          'ja', 'ko', 'ms', 'nl', 'pl', 'pt-BR', 'ro', 'ru', 'sw', 'th', 'tr',
                                                          'uk', 'ur', 'vi', 'zh-CN', 'und')),
    lang_confidence  smallint    NOT NULL CHECK (lang_confidence BETWEEN 0 AND 100),
    script           text        NOT NULL CHECK (script ~ '^[A-Z][a-z]{3}$'),
    dir              text        NOT NULL CHECK (dir IN ('ltr', 'rtl')),
    code_lang        text        NOT NULL CHECK (code_lang ~ '^[a-z0-9]{1,16}$'),
    stats            jsonb       NOT NULL CHECK (jsonb_typeof(stats) = 'object' AND pg_column_size(stats) <= 512),
    observations     jsonb       NOT NULL CHECK (jsonb_typeof(observations) = 'object' AND pg_column_size(observations) <= 1024),
    degraded         text        CHECK (degraded IN ('size', 'budget', 'time', 'spans')),
    computed_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (blob_hash, engine)
);
CREATE INDEX blob_intel_engine ON blob_intel (engine);

INSERT INTO job_schedules (kind, every_seconds, lease_seconds) VALUES ('intel.backfill', 10, 30);

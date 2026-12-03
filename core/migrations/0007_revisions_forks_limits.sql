ALTER TABLE pastes
    ADD COLUMN revision         integer     NOT NULL DEFAULT 1,
    ADD COLUMN updated_at       timestamptz,
    ADD COLUMN revision_changes text[]      NOT NULL DEFAULT ARRAY['created']::text[],
    ADD COLUMN revision_message text        NOT NULL DEFAULT '',
    ADD COLUMN revision_e2e     jsonb,
    ADD COLUMN syntax_detected  boolean     NOT NULL DEFAULT false,
    ADD COLUMN forked_from      text,
    ADD COLUMN forked_from_rev  integer,
    ADD COLUMN max_views        integer,
    ADD COLUMN views_consumed   integer     NOT NULL DEFAULT 0,
    ADD COLUMN consumed_at      timestamptz;

ALTER TABLE pastes
    DROP CONSTRAINT pastes_tombstone_reason_check,
    ADD CONSTRAINT pastes_tombstone_reason_check
        CHECK (tombstone_reason IN ('expired', 'burned', 'owner', 'token', 'purged', 'view_limit')) NOT VALID,
    ADD CONSTRAINT pastes_revision_range CHECK (revision BETWEEN 1 AND 100) NOT VALID,
    ADD CONSTRAINT pastes_revision_updated
        CHECK ((revision = 1) = (updated_at IS NULL) AND (updated_at IS NULL OR updated_at >= created_at)) NOT VALID,
    ADD CONSTRAINT pastes_revision_changes
        CHECK (revision_changes <@ ARRAY['created', 'title', 'content', 'syntax', 'visibility', 'expiry']::text[]
               AND cardinality(revision_changes) BETWEEN 1 AND 5
               AND (revision = 1) = (revision_changes = ARRAY['created']::text[])) NOT VALID,
    ADD CONSTRAINT pastes_revision_message CHECK (char_length(revision_message) <= 200) NOT VALID,
    ADD CONSTRAINT pastes_revision_e2e
        CHECK (revision_e2e IS NULL OR (encrypted AND jsonb_typeof(revision_e2e) = 'object'
                                        AND pg_column_size(revision_e2e) <= 4096)) NOT VALID,
    ADD CONSTRAINT pastes_syntax_detected CHECK (NOT (syntax_detected AND encrypted)) NOT VALID,
    ADD CONSTRAINT pastes_fork
        CHECK ((forked_from IS NULL) = (forked_from_rev IS NULL)
               AND (forked_from IS NULL OR (forked_from ~ '^[0-9A-Za-z]{12}$' AND forked_from <> id
                                            AND forked_from_rev BETWEEN 1 AND 100))) NOT VALID,
    ADD CONSTRAINT pastes_max_views CHECK (max_views IS NULL OR max_views BETWEEN 1 AND 1000) NOT VALID,
    ADD CONSTRAINT pastes_views_consumed
        CHECK (views_consumed >= 0 AND ((max_views IS NULL AND views_consumed = 0)
                                        OR (max_views IS NOT NULL AND views_consumed <= max_views))) NOT VALID,
    ADD CONSTRAINT pastes_view_limit_rules
        CHECK (max_views IS NULL OR (NOT burn_after_read AND NOT comments_enabled AND search_tsv IS NULL)) NOT VALID,
    ADD CONSTRAINT pastes_consumed
        CHECK (consumed_at IS NULL OR (status <> 'deleted' AND consumed_at >= created_at
                                       AND (burn_after_read OR (max_views IS NOT NULL AND views_consumed = max_views)))) NOT VALID,
    ADD CONSTRAINT pastes_ephemeral_single_revision
        CHECK (NOT (burn_after_read OR max_views IS NOT NULL) OR revision = 1) NOT VALID,
    ADD CONSTRAINT pastes_tombstone_round3
        CHECK (status <> 'deleted' OR (revision_e2e IS NULL AND revision_message = '' AND consumed_at IS NULL)) NOT VALID;

CREATE TABLE paste_revisions (
    paste_id         text        NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    rev              integer     NOT NULL CHECK (rev BETWEEN 1 AND 99),
    blob_hash        bytea       REFERENCES blobs (hash),
    title            text        NOT NULL DEFAULT '' CHECK (char_length(title) <= 120),
    syntax           text        NOT NULL CHECK (syntax ~ '^[a-z0-9]{1,16}$'),
    syntax_detected  boolean     NOT NULL DEFAULT false,
    visibility       text        NOT NULL CHECK (visibility IN ('public', 'unlisted', 'private')),
    expires_at       timestamptz,
    size_bytes       integer     NOT NULL CHECK (size_bytes BETWEEN 0 AND 2097152),
    line_count       integer     NOT NULL CHECK (line_count >= 0),
    changes          text[]      NOT NULL CHECK (changes <@ ARRAY['created', 'title', 'content', 'syntax', 'visibility', 'expiry']::text[]
                                                 AND cardinality(changes) BETWEEN 1 AND 5),
    message          text        NOT NULL DEFAULT '' CHECK (char_length(message) <= 200),
    e2e              jsonb       CHECK (e2e IS NULL OR (jsonb_typeof(e2e) = 'object' AND pg_column_size(e2e) <= 4096)),
    created_at       timestamptz NOT NULL,
    superseded_at    timestamptz NOT NULL,
    removed_at       timestamptz,
    removed_by       text        CHECK (removed_by IN ('owner', 'staff')),
    PRIMARY KEY (paste_id, rev),
    CHECK (superseded_at >= created_at),
    CHECK ((rev = 1) = (changes = ARRAY['created']::text[])),
    CHECK ((removed_at IS NULL) = (removed_by IS NULL)),
    CHECK ((removed_at IS NULL) = (blob_hash IS NOT NULL)),
    CHECK (removed_at IS NULL OR (title = '' AND message = '' AND e2e IS NULL AND size_bytes = 0 AND line_count = 0))
);
CREATE INDEX paste_revisions_blob ON paste_revisions (blob_hash) WHERE blob_hash IS NOT NULL;

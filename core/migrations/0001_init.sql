CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA core;

CREATE TABLE blobs (
    hash          bytea       PRIMARY KEY CHECK (octet_length(hash) = 32),
    size_bytes    integer     NOT NULL CHECK (size_bytes BETWEEN 1 AND 2097152),
    stored_bytes  integer     NOT NULL CHECK (stored_bytes > 0),
    storage       text        NOT NULL CHECK (storage IN ('inline', 'file')),
    data          bytea,
    refcount      integer     NOT NULL CHECK (refcount >= 0),
    zero_since    timestamptz,
    created_at    timestamptz NOT NULL DEFAULT now(),
    CHECK ((storage = 'inline') = (data IS NOT NULL)),
    CHECK (storage <> 'inline' OR (octet_length(data) = stored_bytes AND stored_bytes < 65536)),
    CHECK ((refcount = 0) = (zero_since IS NOT NULL))
);
CREATE INDEX blobs_gc ON blobs (zero_since) WHERE refcount = 0;

CREATE TABLE pastes (
    id                 text        PRIMARY KEY CHECK (id ~ '^[0-9A-Za-z]{12}$'),
    owner_id           uuid,
    owner_name         text        CHECK (owner_name ~ '^[a-z0-9_]{3,24}$'),
    title              text        NOT NULL DEFAULT '' CHECK (char_length(title) <= 120),
    syntax             text        NOT NULL DEFAULT 'text' CHECK (syntax ~ '^[a-z0-9]{1,16}$'),
    visibility         text        NOT NULL CHECK (visibility IN ('public', 'unlisted', 'private')),
    status             text        NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'hidden', 'removed', 'deleted')),
    tombstone_reason   text        CHECK (tombstone_reason IN ('expired', 'burned', 'owner', 'token', 'purged')),
    encrypted          boolean     NOT NULL DEFAULT false,
    burn_after_read    boolean     NOT NULL DEFAULT false,
    password_hash      text        CHECK (password_hash LIKE '$argon2id$%'),
    comments_enabled   boolean     NOT NULL DEFAULT true,
    blob_hash          bytea       REFERENCES blobs (hash),
    size_bytes         integer     NOT NULL CHECK (size_bytes BETWEEN 0 AND 2097152),
    line_count         integer     NOT NULL CHECK (line_count >= 0),
    views              bigint      NOT NULL DEFAULT 0 CHECK (views >= 0),
    comment_count      integer     NOT NULL DEFAULT 0 CHECK (comment_count >= 0),
    delete_token_hash  bytea       CHECK (octet_length(delete_token_hash) = 32),
    creator_ip_hash    bytea       CHECK (octet_length(creator_ip_hash) = 16),
    creator_api_key    uuid,
    search_tsv         tsvector,
    created_at         timestamptz NOT NULL DEFAULT now(),
    expires_at         timestamptz,
    status_changed_at  timestamptz,
    CHECK ((owner_id IS NULL) = (owner_name IS NULL)),
    CHECK (visibility <> 'private' OR owner_id IS NOT NULL),
    CHECK (owner_id IS NULL OR delete_token_hash IS NULL),
    CHECK ((status = 'deleted') = (tombstone_reason IS NOT NULL)),
    CHECK ((status = 'deleted') = (blob_hash IS NULL)),
    CHECK (status <> 'deleted' OR (title = '' AND password_hash IS NULL AND delete_token_hash IS NULL
                                   AND creator_ip_hash IS NULL AND search_tsv IS NULL AND size_bytes = 0
                                   AND line_count = 0 AND status_changed_at IS NOT NULL)),
    CHECK (NOT (encrypted AND (search_tsv IS NOT NULL OR syntax <> 'text'))),
    CHECK (NOT (burn_after_read AND comments_enabled)),
    CHECK (search_tsv IS NULL OR (visibility = 'public' AND password_hash IS NULL AND NOT burn_after_read)),
    CHECK (expires_at IS NULL OR expires_at > created_at)
);
CREATE INDEX pastes_public_feed  ON pastes (created_at DESC, id DESC) WHERE status = 'active' AND visibility = 'public';
CREATE INDEX pastes_owner_feed   ON pastes (owner_id, created_at DESC, id DESC) WHERE owner_id IS NOT NULL AND status <> 'deleted';
CREATE INDEX pastes_status_feed  ON pastes (status, created_at DESC, id DESC);
CREATE INDEX pastes_expiry       ON pastes (expires_at) WHERE expires_at IS NOT NULL AND status <> 'deleted';
CREATE INDEX pastes_state_age    ON pastes (status, status_changed_at) WHERE status IN ('removed', 'deleted');
CREATE INDEX pastes_blob         ON pastes (blob_hash) WHERE blob_hash IS NOT NULL;
CREATE INDEX pastes_creator_ip   ON pastes (created_at) WHERE creator_ip_hash IS NOT NULL;
CREATE INDEX pastes_search       ON pastes USING gin (search_tsv) WHERE search_tsv IS NOT NULL;
CREATE INDEX pastes_title_trgm   ON pastes USING gin (title gin_trgm_ops) WHERE search_tsv IS NOT NULL;

CREATE TABLE pins (
    paste_id   text        PRIMARY KEY REFERENCES pastes (id) ON DELETE CASCADE,
    pinned_by  uuid        NOT NULL,
    pinned_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE paste_views (
    paste_id  text   NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    day       date   NOT NULL,
    views     bigint NOT NULL CHECK (views >= 0),
    PRIMARY KEY (paste_id, day)
);
CREATE INDEX paste_views_day ON paste_views (day);

CREATE TABLE comments (
    id                 uuid        PRIMARY KEY DEFAULT uuidv7(),
    paste_id           text        NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    author_id          uuid        NOT NULL,
    author_name        text        NOT NULL CHECK (author_name ~ '^[a-z0-9_]{3,24}$'),
    body               text        NOT NULL CHECK (char_length(body) BETWEEN 1 AND 2000),
    status             text        NOT NULL DEFAULT 'visible' CHECK (status IN ('visible', 'hidden')),
    ip_hash            bytea       CHECK (octet_length(ip_hash) = 16),
    created_at         timestamptz NOT NULL DEFAULT now(),
    status_changed_at  timestamptz
);
CREATE INDEX comments_paste  ON comments (paste_id, created_at, id);
CREATE INDEX comments_author ON comments (author_id, created_at DESC);
CREATE INDEX comments_ip_age ON comments (created_at) WHERE ip_hash IS NOT NULL;

CREATE TABLE reports (
    id                uuid        PRIMARY KEY DEFAULT uuidv7(),
    paste_id          text        NOT NULL CHECK (paste_id ~ '^[0-9A-Za-z]{12}$'),
    comment_id        uuid,
    reason            text        NOT NULL CHECK (reason IN ('spam', 'malware', 'phishing', 'personal_data', 'copyright', 'harassment', 'illegal', 'other')),
    details           text        NOT NULL DEFAULT '' CHECK (char_length(details) <= 1000),
    reporter_id       uuid,
    reporter_ip_hash  bytea       CHECK (octet_length(reporter_ip_hash) = 16),
    status            text        NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'resolved', 'dismissed')),
    created_at        timestamptz NOT NULL DEFAULT now(),
    resolved_at       timestamptz,
    resolved_by       uuid,
    resolution_note   text        CHECK (char_length(resolution_note) <= 500),
    CHECK (reporter_id IS NULL OR reporter_ip_hash IS NULL),
    CHECK ((status = 'open') = (resolved_at IS NULL)),
    CHECK ((status = 'open') = (resolved_by IS NULL))
);
CREATE INDEX reports_queue ON reports (status, created_at DESC, id DESC);
CREATE INDEX reports_paste ON reports (paste_id, created_at DESC);
CREATE UNIQUE INDEX reports_open_user ON reports (paste_id, coalesce(comment_id, '00000000-0000-0000-0000-000000000000'::uuid), reporter_id)
    WHERE status = 'open' AND reporter_id IS NOT NULL;
CREATE UNIQUE INDEX reports_open_ip ON reports (paste_id, coalesce(comment_id, '00000000-0000-0000-0000-000000000000'::uuid), reporter_ip_hash)
    WHERE status = 'open' AND reporter_ip_hash IS NOT NULL;

CREATE TABLE scan_flags (
    id               uuid        PRIMARY KEY DEFAULT uuidv7(),
    paste_id         text        NOT NULL CHECK (paste_id ~ '^[0-9A-Za-z]{12}$'),
    blob_hash        bytea       NOT NULL CHECK (octet_length(blob_hash) = 32),
    flag_type        text        NOT NULL CHECK (flag_type IN ('secret_leak', 'malicious_link', 'spam', 'personal_data', 'blocked_hash_match')),
    severity         text        NOT NULL CHECK (severity IN ('low', 'medium', 'high', 'critical')),
    detector         text        NOT NULL CHECK (detector ~ '^[a-z0-9_]+(\.[a-z0-9_]+)*$' AND char_length(detector) <= 64),
    summary          text        NOT NULL CHECK (char_length(summary) BETWEEN 1 AND 200),
    evidence         jsonb       NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(evidence) = 'array' AND pg_column_size(evidence) <= 16384),
    status           text        NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'confirmed', 'dismissed')),
    created_at       timestamptz NOT NULL DEFAULT now(),
    resolved_at      timestamptz,
    resolved_by      uuid,
    resolution_note  text        CHECK (char_length(resolution_note) <= 500),
    UNIQUE (paste_id, blob_hash, detector),
    CHECK ((status = 'open') = (resolved_at IS NULL)),
    CHECK ((status = 'open') = (resolved_by IS NULL))
);
CREATE INDEX scan_flags_queue ON scan_flags (status, created_at DESC, id DESC);
CREATE INDEX scan_flags_paste ON scan_flags (paste_id);

CREATE TABLE blocked_hashes (
    id            uuid        PRIMARY KEY DEFAULT uuidv7(),
    kind          text        NOT NULL CHECK (kind IN ('exact', 'normalized')),
    hash          bytea       NOT NULL CHECK (octet_length(hash) = 32),
    reason        text        NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 500),
    source_paste  text        CHECK (source_paste ~ '^[0-9A-Za-z]{12}$'),
    created_by    uuid        NOT NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (kind, hash)
);
CREATE INDEX blocked_hashes_list ON blocked_hashes (created_at DESC, id DESC);

CREATE TABLE api_keys (
    id            uuid        PRIMARY KEY DEFAULT uuidv7(),
    owner_id      uuid        NOT NULL,
    owner_name    text        NOT NULL CHECK (owner_name ~ '^[a-z0-9_]{3,24}$'),
    name          text        NOT NULL CHECK (char_length(name) BETWEEN 1 AND 64),
    prefix        text        NOT NULL CHECK (prefix ~ '^doxland_[0-9A-Za-z]{4}$'),
    key_hash      bytea       NOT NULL UNIQUE CHECK (octet_length(key_hash) = 32),
    created_at    timestamptz NOT NULL DEFAULT now(),
    last_used_at  timestamptz,
    revoked_at    timestamptz
);
CREATE INDEX api_keys_owner ON api_keys (owner_id, created_at DESC) WHERE revoked_at IS NULL;

CREATE TABLE banned_actors (
    id          uuid        PRIMARY KEY DEFAULT uuidv7(),
    kind        text        NOT NULL CHECK (kind IN ('user', 'ip')),
    subject     text        NOT NULL,
    reason      text        NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 500),
    created_by  uuid        NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz,
    lifted_at   timestamptz,
    lifted_by   uuid,
    CHECK (kind <> 'user' OR subject ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'),
    CHECK (kind <> 'ip' OR subject ~ '^[0-9a-f]{32}$'),
    CHECK ((lifted_at IS NULL) = (lifted_by IS NULL)),
    CHECK (expires_at IS NULL OR expires_at > created_at)
);
CREATE UNIQUE INDEX banned_actors_open ON banned_actors (kind, subject) WHERE lifted_at IS NULL;
CREATE INDEX banned_actors_list ON banned_actors (created_at DESC, id DESC);

CREATE TABLE outbox (
    id            bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    event_type    text        NOT NULL CHECK (event_type IN ('paste.created', 'paste.deleted', 'paste.updated')),
    paste_id      text        NOT NULL CHECK (paste_id ~ '^[0-9A-Za-z]{12}$'),
    payload       jsonb       NOT NULL CHECK (jsonb_typeof(payload) = 'object'),
    created_at    timestamptz NOT NULL DEFAULT now(),
    published_at  timestamptz
);
CREATE INDEX outbox_pending   ON outbox (id) WHERE published_at IS NULL;
CREATE INDEX outbox_published ON outbox (published_at) WHERE published_at IS NOT NULL;

CREATE TABLE mod_audit (
    seq          bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    at           timestamptz NOT NULL,
    actor_id     uuid        NOT NULL,
    actor_name   text        NOT NULL CHECK (actor_name ~ '^[a-z0-9_]{3,24}$'),
    actor_role   text        NOT NULL CHECK (actor_role IN ('moderator', 'admin')),
    action       text        NOT NULL CHECK (action ~ '^[a-z_]+\.[a-z_]+$'),
    target_type  text        NOT NULL CHECK (target_type IN ('paste', 'comment', 'report', 'flag', 'blocklist', 'ban')),
    target_id    text        NOT NULL CHECK (char_length(target_id) BETWEEN 1 AND 64),
    reason       text        NOT NULL DEFAULT '' CHECK (char_length(reason) <= 500),
    details      jsonb       NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(details) = 'object'),
    prev_hash    bytea       NOT NULL CHECK (octet_length(prev_hash) = 32),
    hash         bytea       NOT NULL UNIQUE CHECK (octet_length(hash) = 32)
);

CREATE FUNCTION mod_audit_append_only() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'mod_audit is append-only';
END
$$;
CREATE TRIGGER mod_audit_no_update BEFORE UPDATE OR DELETE ON mod_audit
    FOR EACH ROW EXECUTE FUNCTION mod_audit_append_only();
CREATE TRIGGER mod_audit_no_truncate BEFORE TRUNCATE ON mod_audit
    FOR EACH STATEMENT EXECUTE FUNCTION mod_audit_append_only();

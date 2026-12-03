CREATE TABLE staged_uploads (
    id              uuid        PRIMARY KEY,
    user_id         uuid        NOT NULL,
    purpose         text        NOT NULL CHECK (purpose IN ('paste_photo', 'message_photo')),
    mode            text        NOT NULL CHECK (mode IN ('e2e', 'public')),
    declared_bytes  bigint      NOT NULL,
    att_id          bytea       CHECK (octet_length(att_id) = 16),
    variant         smallint    CHECK (variant BETWEEN 1 AND 4),
    orientation     smallint    CHECK (orientation BETWEEN 1 AND 8),
    token_tag       bytea       NOT NULL CHECK (octet_length(token_tag) = 32),
    ids_v           integer     NOT NULL CHECK (ids_v >= 1),
    chunks          integer[]   NOT NULL DEFAULT '{}' CHECK (cardinality(chunks) <= 21),
    state           text        NOT NULL CHECK (state IN ('open', 'complete', 'processing', 'ready', 'bound', 'discarded', 'failed', 'expired')),
    failure         text        CHECK (failure IN ('format', 'too_large', 'pixels', 'decode', 'timeout', 'worker', 'blocked')),
    attempts        smallint    NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 10),
    retry_at        timestamptz,
    content_type    smallint    CHECK (content_type IN (1, 2)),
    width           integer     CHECK (width BETWEEN 1 AND 16384),
    height          integer     CHECK (height BETWEEN 1 AND 16384),
    exact_tag       bytea       CHECK (octet_length(exact_tag) = 32),
    phash_sealed    bytea       CHECK (phash_sealed IS NULL OR substr(phash_sealed, 1, 4) = '\x44585331'::bytea),
    hold_document   boolean,
    created_at      timestamptz NOT NULL DEFAULT now(),
    expires_at      timestamptz NOT NULL,
    CONSTRAINT staged_uploads_mode
        CHECK ((mode = 'e2e') = (att_id IS NOT NULL AND variant IS NOT NULL AND orientation IS NULL)),
    CONSTRAINT staged_uploads_public
        CHECK ((mode = 'public') = (orientation IS NOT NULL AND purpose = 'paste_photo')),
    CONSTRAINT staged_uploads_bytes
        CHECK (declared_bytes >= 1 AND declared_bytes <= CASE mode WHEN 'e2e' THEN 12586091 ELSE 20971520 END),
    CONSTRAINT staged_uploads_failure CHECK ((state = 'failed') = (failure IS NOT NULL)),
    CONSTRAINT staged_uploads_ready
        CHECK ((state = 'ready') = (content_type IS NOT NULL AND width IS NOT NULL AND height IS NOT NULL
                                    AND exact_tag IS NOT NULL AND phash_sealed IS NOT NULL
                                    AND hold_document IS NOT NULL)),
    CONSTRAINT staged_uploads_ready_public CHECK (state <> 'ready' OR mode = 'public'),
    CONSTRAINT staged_uploads_expiry CHECK (expires_at > created_at)
);
CREATE INDEX staged_uploads_user ON staged_uploads (user_id, created_at DESC);
CREATE INDEX staged_uploads_expiry ON staged_uploads (expires_at) WHERE state IN ('open', 'complete', 'processing', 'ready');
CREATE INDEX staged_uploads_settled ON staged_uploads (expires_at) WHERE state IN ('bound', 'discarded', 'failed', 'expired');
CREATE INDEX staged_uploads_queue ON staged_uploads (created_at, id) WHERE state = 'complete' AND mode = 'public';
CREATE INDEX staged_uploads_stuck ON staged_uploads (retry_at) WHERE state = 'processing';

CREATE TABLE staged_variants (
    upload_id     uuid     NOT NULL REFERENCES staged_uploads (id) ON DELETE CASCADE,
    variant       smallint NOT NULL CHECK (variant BETWEEN 1 AND 4),
    width         integer  NOT NULL CHECK (width BETWEEN 1 AND 4096),
    height        integer  NOT NULL CHECK (height BETWEEN 1 AND 4096),
    stored_bytes  integer  NOT NULL CHECK (stored_bytes BETWEEN 1 AND 12582908),
    file_tag      bytea    NOT NULL CHECK (octet_length(file_tag) = 32),
    PRIMARY KEY (upload_id, variant)
);

CREATE TABLE photos (
    paste_id      text        NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    att_id        bytea       NOT NULL CHECK (octet_length(att_id) = 16),
    position      smallint    NOT NULL CHECK (position BETWEEN 0 AND 31),
    world         text        NOT NULL CHECK (world IN ('e2e', 'public')),
    state         text        NOT NULL CHECK (state IN ('pending', 'review', 'public', 'blocked', 'removed')),
    hold_reason   text        CHECK (hold_reason IN ('document', 'personal_data')),
    block_reason  text        CHECK (block_reason IN ('hash', 'child_safety', 'staff')),
    exact_tag     bytea       CHECK (octet_length(exact_tag) = 32),
    phash         bigint,
    phash_sealed  bytea       CHECK (phash_sealed IS NULL OR substr(phash_sealed, 1, 4) = '\x44585331'::bytea),
    content_type  smallint    CHECK (content_type IN (1, 2)),
    width         integer     CHECK (width BETWEEN 1 AND 16384),
    height        integer     CHECK (height BETWEEN 1 AND 16384),
    alt_sealed    bytea       CHECK (alt_sealed IS NULL OR substr(alt_sealed, 1, 4) = '\x44585331'::bytea),
    alt_v         integer     NOT NULL DEFAULT 0 CHECK (alt_v >= 0),
    serve_tag     bytea       CHECK (octet_length(serve_tag) = 16),
    hold_until    timestamptz,
    event_at      timestamptz,
    events        smallint    NOT NULL DEFAULT 0 CHECK (events BETWEEN 0 AND 200),
    created_at    timestamptz NOT NULL DEFAULT now(),
    decided_at    timestamptz,
    decided_by    uuid,
    PRIMARY KEY (paste_id, att_id),
    CONSTRAINT photos_position UNIQUE (paste_id, position) DEFERRABLE INITIALLY DEFERRED,
    CONSTRAINT photos_e2e
        CHECK (world = 'public' OR (state = 'public' AND hold_reason IS NULL AND exact_tag IS NULL AND phash IS NULL
                                    AND phash_sealed IS NULL AND content_type IS NULL AND width IS NULL
                                    AND height IS NULL AND alt_sealed IS NULL AND serve_tag IS NULL
                                    AND event_at IS NULL)),
    CONSTRAINT photos_public
        CHECK (world = 'e2e' OR (exact_tag IS NOT NULL AND content_type IS NOT NULL AND width IS NOT NULL
                                 AND height IS NOT NULL AND serve_tag IS NOT NULL)),
    CONSTRAINT photos_phash CHECK (phash IS NULL OR state = 'public'),
    CONSTRAINT photos_phash_sealed CHECK (phash_sealed IS NULL OR state IN ('pending', 'review')),
    CONSTRAINT photos_hold CHECK (hold_reason IS NULL OR state IN ('pending', 'review')),
    CONSTRAINT photos_review CHECK (state <> 'review' OR hold_reason IS NOT NULL),
    CONSTRAINT photos_hold_until CHECK (hold_until IS NULL OR block_reason = 'child_safety'),
    CONSTRAINT photos_block_reason CHECK ((block_reason IS NOT NULL) = (state = 'blocked')),
    CONSTRAINT photos_decided CHECK ((decided_at IS NULL) = (decided_by IS NULL))
);
CREATE UNIQUE INDEX photos_serve ON photos (serve_tag) WHERE serve_tag IS NOT NULL;
CREATE INDEX photos_queue ON photos (created_at, paste_id, position)
    WHERE state = 'review' OR (block_reason = 'child_safety' AND decided_at IS NULL);
CREATE INDEX photos_pending ON photos (event_at) WHERE state = 'pending';
CREATE INDEX photos_exact ON photos (exact_tag) WHERE exact_tag IS NOT NULL;
CREATE INDEX photos_hold_until ON photos (hold_until) WHERE hold_until IS NOT NULL;

CREATE TABLE photo_variants (
    paste_id      text     NOT NULL,
    att_id        bytea    NOT NULL,
    variant       smallint NOT NULL CHECK (variant BETWEEN 1 AND 4),
    stored_bytes  integer  NOT NULL CHECK (stored_bytes BETWEEN 1 AND 12586091),
    body_len      integer  CHECK (body_len BETWEEN 4096 AND 12582912),
    width         integer  CHECK (width BETWEEN 1 AND 4096),
    height        integer  CHECK (height BETWEEN 1 AND 4096),
    file_tag      bytea    NOT NULL CHECK (octet_length(file_tag) = 32),
    PRIMARY KEY (paste_id, att_id, variant),
    FOREIGN KEY (paste_id, att_id) REFERENCES photos (paste_id, att_id) ON DELETE CASCADE,
    CONSTRAINT photo_variants_world CHECK ((body_len IS NULL) = (width IS NOT NULL AND height IS NOT NULL))
);

CREATE TABLE photo_manifests (
    paste_id         text    NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    revision         integer NOT NULL CHECK (revision >= 1),
    manifest_sealed  bytea   NOT NULL CHECK (substr(manifest_sealed, 1, 4) = '\x44585331'::bytea
                                             AND octet_length(manifest_sealed) BETWEEN 450 AND 39106),
    PRIMARY KEY (paste_id, revision)
);

CREATE TABLE photo_blocklist (
    id             uuid        PRIMARY KEY,
    kind           text        NOT NULL CHECK (kind IN ('exact', 'perceptual')),
    exact_tag      bytea       CHECK (octet_length(exact_tag) = 32),
    phash          bigint,
    reason_sealed  bytea       NOT NULL CHECK (substr(reason_sealed, 1, 4) = '\x44585331'::bytea),
    created_by     uuid        NOT NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT photo_blocklist_exact_kind CHECK ((kind = 'exact') = (exact_tag IS NOT NULL AND phash IS NULL)),
    CONSTRAINT photo_blocklist_perceptual_kind CHECK ((kind = 'perceptual') = (phash IS NOT NULL AND exact_tag IS NULL))
);
CREATE UNIQUE INDEX photo_blocklist_exact ON photo_blocklist (exact_tag) WHERE kind = 'exact';
CREATE UNIQUE INDEX photo_blocklist_perceptual ON photo_blocklist (phash) WHERE kind = 'perceptual';

CREATE TABLE photo_quota (
    user_id  uuid    NOT NULL,
    day      date    NOT NULL,
    photos   integer NOT NULL DEFAULT 0 CHECK (photos BETWEEN 0 AND 100000),
    slots    integer NOT NULL DEFAULT 0 CHECK (slots BETWEEN 0 AND 100000),
    bytes    bigint  NOT NULL DEFAULT 0 CHECK (bytes >= 0),
    PRIMARY KEY (user_id, day)
);

CREATE TABLE media_suspensions (
    user_id   uuid        PRIMARY KEY,
    since     timestamptz NOT NULL DEFAULT now(),
    lifted_at timestamptz,
    lifted_by uuid,
    CONSTRAINT media_suspensions_lifted CHECK ((lifted_at IS NULL) = (lifted_by IS NULL))
);

CREATE TABLE media_sweep (
    file_tag  bytea       PRIMARY KEY CHECK (octet_length(file_tag) = 32),
    kind      text        NOT NULL CHECK (kind IN ('media', 'chunk')),
    due_at    timestamptz NOT NULL
);
CREATE INDEX media_sweep_due ON media_sweep (due_at);

ALTER TABLE pastes
    ADD COLUMN photo_count smallint NOT NULL DEFAULT 0 CHECK (photo_count BETWEEN 0 AND 32);

ALTER TABLE blobs
    DROP CONSTRAINT blobs_size_bytes_check,
    ADD CONSTRAINT blobs_size_bytes_check CHECK (size_bytes BETWEEN 0 AND 2097152) NOT VALID;

ALTER TABLE outbox
    DROP CONSTRAINT outbox_event_type_check,
    ADD CONSTRAINT outbox_event_type_check
        CHECK (event_type IN ('paste.created', 'paste.deleted', 'paste.updated', 'photo.created')) NOT VALID;

INSERT INTO job_schedules (kind, every_seconds, lease_seconds) VALUES
    ('media.process', 5, 120),
    ('media.expire', 300, 240),
    ('media.quota', 86400, 300);

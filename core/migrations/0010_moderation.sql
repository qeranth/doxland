CREATE TABLE appeals (
    id                  uuid        PRIMARY KEY DEFAULT uuidv7(),
    paste_id            text        NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    owner_id            uuid        NOT NULL,
    owner_name          text        NOT NULL CHECK (owner_name ~ '^[a-z0-9_]{3,24}$'),
    against_status      text        NOT NULL CHECK (against_status IN ('hidden', 'removed')),
    against_changed_at  timestamptz NOT NULL,
    reason              text        NOT NULL CHECK (char_length(reason) BETWEEN 10 AND 2000),
    status              text        NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'granted', 'denied', 'closed')),
    created_at          timestamptz NOT NULL DEFAULT now(),
    decided_at          timestamptz,
    decided_by          uuid,
    decided_by_name     text        CHECK (decided_by_name ~ '^[a-z0-9_]{3,24}$'),
    decision_note       text        NOT NULL DEFAULT '' CHECK (char_length(decision_note) <= 1000),
    UNIQUE (paste_id, against_changed_at),
    CHECK ((status = 'open') = (decided_at IS NULL)),
    CHECK ((status IN ('granted', 'denied')) = (decided_by IS NOT NULL)),
    CHECK ((decided_by IS NULL) = (decided_by_name IS NULL)),
    CHECK (status <> 'denied' OR char_length(decision_note) >= 1)
);
CREATE UNIQUE INDEX appeals_open ON appeals (paste_id) WHERE status = 'open';
CREATE INDEX appeals_queue ON appeals (status, created_at DESC, id DESC);
CREATE INDEX appeals_created ON appeals (created_at DESC, id DESC);
CREATE INDEX appeals_owner ON appeals (owner_id, created_at DESC, id DESC);

CREATE TABLE mod_notes (
    id           uuid        PRIMARY KEY DEFAULT uuidv7(),
    target_type  text        NOT NULL CHECK (target_type IN ('paste', 'user', 'collection')),
    target_id    text        NOT NULL,
    author_id    uuid        NOT NULL,
    author_name  text        NOT NULL CHECK (author_name ~ '^[a-z0-9_]{3,24}$'),
    body         text        NOT NULL CHECK (char_length(body) BETWEEN 1 AND 2000),
    created_at   timestamptz NOT NULL DEFAULT now(),
    deleted_at   timestamptz,
    deleted_by   uuid,
    CHECK ((deleted_at IS NULL) = (deleted_by IS NULL)),
    CHECK (target_type <> 'user' OR target_id ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'),
    CHECK (target_type = 'user' OR target_id ~ '^[0-9A-Za-z]{12}$')
);
CREATE INDEX mod_notes_target ON mod_notes (target_type, target_id, created_at DESC, id DESC) WHERE deleted_at IS NULL;
CREATE INDEX mod_notes_deleted ON mod_notes (deleted_at) WHERE deleted_at IS NOT NULL;

ALTER TABLE reports
    ALTER COLUMN paste_id DROP NOT NULL,
    ADD COLUMN collection_id text,
    ADD CONSTRAINT reports_target
        CHECK ((paste_id IS NULL) <> (collection_id IS NULL)
               AND (collection_id IS NULL OR collection_id ~ '^[0-9A-Za-z]{12}$')
               AND (comment_id IS NULL OR paste_id IS NOT NULL)) NOT VALID;

ALTER TABLE mod_audit
    DROP CONSTRAINT mod_audit_target_type_check,
    ADD CONSTRAINT mod_audit_target_type_check
        CHECK (target_type IN ('paste', 'comment', 'report', 'flag', 'blocklist', 'ban', 'job', 'appeal', 'note', 'collection')) NOT VALID;

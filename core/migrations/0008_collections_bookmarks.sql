CREATE TABLE collections (
    id                 text        PRIMARY KEY CHECK (id ~ '^[0-9A-Za-z]{12}$'),
    owner_id           uuid        NOT NULL,
    owner_name         text        NOT NULL CHECK (owner_name ~ '^[a-z0-9_]{3,24}$'),
    title              text        NOT NULL CHECK (char_length(title) BETWEEN 1 AND 120),
    description        text        NOT NULL DEFAULT '' CHECK (char_length(description) <= 1000),
    visibility         text        NOT NULL CHECK (visibility IN ('public', 'unlisted', 'private')),
    status             text        NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'hidden')),
    created_at         timestamptz NOT NULL DEFAULT now(),
    updated_at         timestamptz NOT NULL DEFAULT now(),
    status_changed_at  timestamptz,
    CHECK (updated_at >= created_at),
    CHECK ((status = 'hidden') = (status_changed_at IS NOT NULL))
);
CREATE INDEX collections_owner  ON collections (owner_id, updated_at DESC, id DESC);
CREATE INDEX collections_public ON collections (owner_id, updated_at DESC, id DESC) WHERE visibility = 'public' AND status = 'active';
CREATE INDEX collections_status ON collections (status, created_at DESC, id DESC);
CREATE INDEX collections_created ON collections (created_at DESC, id DESC);

CREATE TABLE collection_items (
    collection_id  text        NOT NULL REFERENCES collections (id) ON DELETE CASCADE,
    paste_id       text        NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    position       integer     NOT NULL CHECK (position BETWEEN 1 AND 500),
    note           text        NOT NULL DEFAULT '' CHECK (char_length(note) <= 200),
    added_at       timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (collection_id, paste_id),
    CONSTRAINT collection_items_position UNIQUE (collection_id, position) DEFERRABLE INITIALLY DEFERRED
);
CREATE INDEX collection_items_paste ON collection_items (paste_id);

CREATE TABLE bookmarks (
    user_id     uuid        NOT NULL,
    paste_id    text        NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, paste_id)
);
CREATE INDEX bookmarks_user  ON bookmarks (user_id, created_at DESC, paste_id DESC);
CREATE INDEX bookmarks_paste ON bookmarks (paste_id);

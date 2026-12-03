CREATE TABLE notify_links (
    user_id    uuid        PRIMARY KEY,
    linked     boolean     NOT NULL,
    queued_at  timestamptz NOT NULL DEFAULT now(),
    attempts   integer     NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 1000),
    next_at    timestamptz NOT NULL DEFAULT now(),
    last_error text        CHECK (last_error ~ '^[a-z][a-z0-9_]{0,63}$')
);
CREATE INDEX notify_links_due ON notify_links (next_at);
INSERT INTO notify_links (user_id, linked) SELECT user_id, true FROM links;

ALTER TABLE bot_state
    ADD COLUMN notify_after   bigint      NOT NULL DEFAULT 0 CHECK (notify_after >= 0),
    ADD COLUMN notify_run_at  timestamptz;

GRANT SELECT, INSERT, UPDATE, DELETE ON notify_links TO doxland_tg;

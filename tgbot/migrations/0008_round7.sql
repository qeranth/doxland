CREATE TABLE notify_throttle (
    user_id uuid        NOT NULL,
    kind    text        NOT NULL CHECK (kind IN ('message')),
    sent_at timestamptz NOT NULL,
    PRIMARY KEY (user_id, kind)
);
CREATE INDEX notify_throttle_sent ON notify_throttle (sent_at);

GRANT SELECT, INSERT, UPDATE, DELETE ON notify_throttle TO doxland_tg;

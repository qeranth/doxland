CREATE TABLE stars_links (
    order_id    uuid        PRIMARY KEY REFERENCES orders (id),
    locale      text        NOT NULL CHECK (locale IN ('ar', 'bn', 'cs', 'de', 'en', 'es', 'fa', 'fil', 'fr', 'hi', 'id', 'it',
                                                       'ja', 'ko', 'ms', 'nl', 'pl', 'pt-BR', 'ro', 'ru', 'sw', 'th', 'tr',
                                                       'uk', 'ur', 'vi', 'zh-CN')),
    link        text        CHECK (link ~ '^https://t\.me/(\$|invoice/)[A-Za-z0-9_-]{1,128}$'),
    state       text        NOT NULL CHECK (state IN ('pending', 'ready', 'failed')),
    attempts    integer     NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 100),
    updated_at  timestamptz NOT NULL,
    CHECK ((state = 'ready') = (link IS NOT NULL))
);

CREATE TABLE transfer_watch (
    transfer_id    uuid        PRIMARY KEY REFERENCES transfers (id),
    missing_since  timestamptz,
    disputed_since timestamptz,
    checks         integer     NOT NULL DEFAULT 0 CHECK (checks BETWEEN 0 AND 1000000),
    updated_at     timestamptz NOT NULL
);

GRANT SELECT, INSERT, UPDATE ON stars_links TO doxland_pay;
GRANT SELECT, INSERT, UPDATE, DELETE ON transfer_watch TO doxland_pay;

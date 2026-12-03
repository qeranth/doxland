CREATE TABLE paste_uniques (
    paste_id  text    NOT NULL REFERENCES pastes (id) ON DELETE CASCADE,
    day       date    NOT NULL,
    uniques   integer NOT NULL CHECK (uniques BETWEEN 1 AND 500),
    PRIMARY KEY (paste_id, day)
);
CREATE INDEX paste_uniques_day ON paste_uniques (day, paste_id);

CREATE TABLE trending (
    rank         smallint    PRIMARY KEY CHECK (rank BETWEEN 1 AND 100),
    paste_id     text        NOT NULL UNIQUE REFERENCES pastes (id) ON DELETE CASCADE,
    score        float8      NOT NULL CHECK (score > 0 AND score < 1000000),
    uniques      integer     NOT NULL CHECK (uniques BETWEEN 1 AND 2000),
    computed_at  timestamptz NOT NULL
);

CREATE TABLE daily_stats (
    day            date        PRIMARY KEY,
    pastes         integer     NOT NULL CHECK (pastes >= 0),
    public_pastes  integer     NOT NULL CHECK (public_pastes BETWEEN 0 AND pastes),
    computed_at    timestamptz NOT NULL
);

CREATE TABLE daily_syntax_stats (
    day     date    NOT NULL REFERENCES daily_stats (day) ON DELETE CASCADE,
    syntax  text    NOT NULL CHECK (syntax ~ '^[a-z0-9]{1,16}$'),
    pastes  integer NOT NULL CHECK (pastes > 0),
    PRIMARY KEY (day, syntax)
);

INSERT INTO job_schedules (kind, every_seconds, lease_seconds) VALUES
    ('trending.compute', 300, 240), ('stats.rollup', 600, 300);

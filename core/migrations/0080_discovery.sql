CREATE TABLE live_events (
    seq         bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind        text        NOT NULL CHECK (kind IN ('posted', 'today', 'contest_voting', 'contest_results', 'best')),
    paste_id    text        REFERENCES pastes (id) ON DELETE CASCADE,
    week        date        CHECK (week IS NULL OR extract(isodow FROM week) = 1),
    created_at  timestamptz NOT NULL DEFAULT now(),
    CHECK ((kind IN ('posted', 'today')) = (paste_id IS NOT NULL)),
    CHECK ((kind IN ('contest_voting', 'contest_results', 'best')) = (week IS NOT NULL))
);
CREATE INDEX live_events_age ON live_events (created_at);
CREATE INDEX live_events_paste ON live_events (paste_id) WHERE paste_id IS NOT NULL;
CREATE UNIQUE INDEX live_events_once ON live_events (kind, paste_id) WHERE kind IN ('posted', 'today');
CREATE UNIQUE INDEX live_events_week_once ON live_events (kind, week) WHERE week IS NOT NULL;

CREATE TABLE daily_picks (
    day        date        PRIMARY KEY,
    paste_id   text        CHECK (paste_id ~ '^[0-9A-Za-z]{12}$'),
    author_id  uuid,
    score      double precision CHECK (score >= 0),
    state      text        NOT NULL CHECK (state IN ('picked', 'none', 'removed')),
    picked_at  timestamptz NOT NULL DEFAULT now(),
    CHECK ((state = 'none') = (paste_id IS NULL)),
    CHECK ((state = 'none') = (score IS NULL))
);
CREATE UNIQUE INDEX daily_picks_paste ON daily_picks (paste_id) WHERE paste_id IS NOT NULL;
CREATE INDEX daily_picks_author ON daily_picks (author_id, day DESC) WHERE author_id IS NOT NULL;

CREATE TABLE daily_vetoes (
    day            date        NOT NULL,
    paste_id       text        NOT NULL CHECK (paste_id ~ '^[0-9A-Za-z]{12}$'),
    vetoed_by      uuid        NOT NULL,
    reason_sealed  bytea       NOT NULL CHECK (substr(reason_sealed, 1, 4) = '\x44585331'::bytea
                                               AND octet_length(reason_sealed) BETWEEN 111 AND 2095),
    created_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (day, paste_id)
);

CREATE TABLE random_pool (
    slot        integer     PRIMARY KEY CHECK (slot >= 1),
    paste_id    text        NOT NULL UNIQUE REFERENCES discovery (paste_id) ON DELETE CASCADE,
    created_at  timestamptz NOT NULL
);
CREATE INDEX random_pool_age ON random_pool (created_at);

INSERT INTO random_pool (slot, paste_id, created_at)
SELECT row_number() OVER (ORDER BY d.created_at, d.paste_id), d.paste_id, d.created_at
FROM discovery d
WHERE d.created_at > now() - interval '30 days';

ALTER TABLE user_badges
    DROP CONSTRAINT user_badges_badge_check,
    ADD CONSTRAINT user_badges_badge_check
        CHECK (badge IN ('first_paste', 'ten_pastes', 'views_100', 'views_1000', 'well_liked', 'ascii_artist',
                         'conversation', 'helpful', 'weekly_best', 'contest_entrant', 'contest_podium',
                         'contest_winner', 'paste_of_the_day'));

INSERT INTO job_schedules (kind, every_seconds, lease_seconds) VALUES
    ('today.pick', 60, 55), ('live.prune', 3600, 300);

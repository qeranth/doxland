CREATE TABLE jobs (
    id            bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind          text        NOT NULL CHECK (kind ~ '^[a-z][a-z0-9_.]{1,47}$'),
    dedupe_key    text        CHECK (char_length(dedupe_key) BETWEEN 1 AND 128),
    payload       jsonb       NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(payload) = 'object' AND pg_column_size(payload) <= 16384),
    state         text        NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'running', 'done', 'dead')),
    attempts      integer     NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts  integer     NOT NULL DEFAULT 8 CHECK (max_attempts BETWEEN 1 AND 50),
    run_at        timestamptz NOT NULL DEFAULT now(),
    lease_owner   text        CHECK (char_length(lease_owner) BETWEEN 1 AND 64),
    lease_until   timestamptz,
    last_error    text        CHECK (last_error ~ '^[a-z][a-z0-9_]{0,63}$'),
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    finished_at   timestamptz,
    CHECK ((state = 'running') = (lease_owner IS NOT NULL AND lease_until IS NOT NULL)),
    CHECK ((state IN ('done', 'dead')) = (finished_at IS NOT NULL))
);
CREATE UNIQUE INDEX jobs_dedupe ON jobs (kind, dedupe_key) WHERE dedupe_key IS NOT NULL AND state IN ('queued', 'running');
CREATE INDEX jobs_ready    ON jobs (run_at, id) WHERE state = 'queued';
CREATE INDEX jobs_leases   ON jobs (lease_until) WHERE state = 'running';
CREATE INDEX jobs_finished ON jobs (finished_at) WHERE state IN ('done', 'dead');

CREATE TABLE job_schedules (
    kind           text        PRIMARY KEY CHECK (kind ~ '^[a-z][a-z0-9_.]{1,47}$'),
    every_seconds  integer     NOT NULL CHECK (every_seconds BETWEEN 1 AND 86400),
    lease_seconds  integer     NOT NULL CHECK (lease_seconds BETWEEN 1 AND 3600),
    next_run_at    timestamptz NOT NULL DEFAULT now()
);
INSERT INTO job_schedules (kind, every_seconds, lease_seconds) VALUES
    ('views.flush', 30, 25), ('outbox.relay', 1, 5), ('retention.run', 60, 55), ('blobs.gc', 600, 540);

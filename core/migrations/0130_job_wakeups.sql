ALTER TABLE jobs ADD COLUMN rerun boolean NOT NULL DEFAULT false;

CREATE FUNCTION job_wake() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('doxland_core_jobs', TG_ARGV[0]);
    RETURN NULL;
END
$$;

CREATE FUNCTION job_wake_rows() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM woken) THEN
        PERFORM pg_notify('doxland_core_jobs', TG_ARGV[0]);
    END IF;
    RETURN NULL;
END
$$;

CREATE TRIGGER jobs_wake AFTER INSERT ON jobs REFERENCING NEW TABLE AS woken
    FOR EACH STATEMENT EXECUTE FUNCTION job_wake_rows('');
CREATE TRIGGER outbox_wake AFTER INSERT ON outbox REFERENCING NEW TABLE AS woken
    FOR EACH STATEMENT EXECUTE FUNCTION job_wake_rows('outbox.relay');
CREATE TRIGGER channel_feed_wake AFTER INSERT ON channel_feed REFERENCING NEW TABLE AS woken
    FOR EACH STATEMENT EXECUTE FUNCTION job_wake_rows('discovery.sync');
CREATE TRIGGER social_fanout_wake AFTER INSERT ON social_fanout REFERENCING NEW TABLE AS woken
    FOR EACH STATEMENT EXECUTE FUNCTION job_wake_rows('social.fanout');
CREATE TRIGGER discovery_wake AFTER INSERT ON discovery REFERENCING NEW TABLE AS woken
    FOR EACH STATEMENT EXECUTE FUNCTION job_wake_rows('similar.index');
CREATE TRIGGER staged_uploads_wake AFTER UPDATE OF state ON staged_uploads
    FOR EACH ROW WHEN (NEW.state = 'complete' AND NEW.mode = 'public' AND OLD.state <> 'complete')
    EXECUTE FUNCTION job_wake('media.process');
CREATE TRIGGER pastes_intel_wake AFTER INSERT OR UPDATE OF intel_engine, blob_hash ON pastes
    FOR EACH ROW WHEN (NEW.intel_engine IS NULL AND NOT NEW.encrypted AND NEW.status <> 'deleted')
    EXECUTE FUNCTION job_wake('intel.backfill');

UPDATE job_schedules SET every_seconds = 60 WHERE kind = 'outbox.relay' AND every_seconds = 1;
UPDATE job_schedules SET every_seconds = 60 WHERE kind = 'media.process' AND every_seconds = 5;
UPDATE job_schedules SET every_seconds = 300 WHERE kind = 'discovery.sync' AND every_seconds = 5;
UPDATE job_schedules SET every_seconds = 300 WHERE kind IN ('social.fanout', 'intel.backfill') AND every_seconds = 10;
UPDATE job_schedules SET every_seconds = 300 WHERE kind = 'similar.index' AND every_seconds = 30;
UPDATE job_schedules SET every_seconds = 300 WHERE kind IN ('today.pick', 'keys.rewrap', 'search.reindex') AND every_seconds = 60;
UPDATE job_schedules SET every_seconds = 600 WHERE kind = 'seal.migrate' AND every_seconds = 60;

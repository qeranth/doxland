CREATE FUNCTION api_event(kind text, body jsonb) RETURNS void
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('doxland_api_events', (jsonb_build_object('t', kind) || body)::text);
END
$$;

CREATE FUNCTION api_event_comment() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.status = 'visible' THEN
        PERFORM api_event('paste.comment', jsonb_build_object('p', NEW.paste_id, 'c', NEW.id));
    END IF;
    RETURN NULL;
END
$$;

CREATE TRIGGER comments_api_event AFTER INSERT ON comments
    FOR EACH ROW EXECUTE FUNCTION api_event_comment();

CREATE FUNCTION api_event_paste_reaction() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    row_paste text := COALESCE(NEW.paste_id, OLD.paste_id);
BEGIN
    PERFORM api_event('paste.reaction', jsonb_build_object('p', row_paste));
    RETURN NULL;
END
$$;

CREATE TRIGGER paste_reactions_api_event AFTER INSERT OR DELETE ON paste_reactions
    FOR EACH ROW EXECUTE FUNCTION api_event_paste_reaction();

CREATE FUNCTION api_event_comment_reaction() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    row_paste text := COALESCE(NEW.paste_id, OLD.paste_id);
    row_comment uuid := COALESCE(NEW.comment_id, OLD.comment_id);
BEGIN
    PERFORM api_event('paste.reaction', jsonb_build_object('p', row_paste, 'c', row_comment));
    RETURN NULL;
END
$$;

CREATE TRIGGER comment_reactions_api_event AFTER INSERT OR DELETE ON comment_reactions
    FOR EACH ROW EXECUTE FUNCTION api_event_comment_reaction();

CREATE FUNCTION api_event_revision() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM api_event('paste.revision', jsonb_build_object('p', NEW.paste_id, 'r', NEW.rev));
    RETURN NULL;
END
$$;

CREATE TRIGGER paste_revisions_api_event AFTER INSERT ON paste_revisions
    FOR EACH ROW EXECUTE FUNCTION api_event_revision();

CREATE FUNCTION api_event_photo() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.state IS DISTINCT FROM OLD.state THEN
        PERFORM api_event(
            'photo.state',
            jsonb_build_object(
                'p', NEW.paste_id,
                'n', NEW.position,
                'x', NEW.state,
                'o', (SELECT owner_id FROM pastes WHERE id = NEW.paste_id)
            )
        );
    END IF;
    RETURN NULL;
END
$$;

CREATE TRIGGER photos_api_event AFTER UPDATE OF state ON photos
    FOR EACH ROW EXECUTE FUNCTION api_event_photo();

CREATE FUNCTION api_event_notification() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        PERFORM api_event(
            'notification',
            jsonb_build_object('u', NEW.user_id, 'i', NEW.id, 'k', NEW.type)
        );
    ELSIF NEW.read_at IS DISTINCT FROM OLD.read_at THEN
        PERFORM api_event('account', jsonb_build_object('u', NEW.user_id));
    END IF;
    RETURN NULL;
END
$$;

CREATE TRIGGER notifications_api_event AFTER INSERT OR UPDATE OF read_at ON notifications
    FOR EACH ROW EXECUTE FUNCTION api_event_notification();

CREATE FUNCTION api_event_account() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    row_user uuid := CASE WHEN TG_OP = 'DELETE' THEN OLD.owner_id ELSE NEW.owner_id END;
BEGIN
    PERFORM api_event('account', jsonb_build_object('u', row_user));
    RETURN NULL;
END
$$;

CREATE TRIGGER friend_requests_api_event AFTER INSERT OR DELETE ON friend_requests
    FOR EACH ROW EXECUTE FUNCTION api_event_account();

CREATE FUNCTION api_event_crew_invite() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    row_user uuid := CASE WHEN TG_OP = 'DELETE' THEN OLD.user_id ELSE NEW.user_id END;
BEGIN
    PERFORM api_event('account', jsonb_build_object('u', row_user));
    RETURN NULL;
END
$$;

CREATE TRIGGER crew_invites_api_event AFTER INSERT OR DELETE ON crew_invites
    FOR EACH ROW EXECUTE FUNCTION api_event_crew_invite();

CREATE FUNCTION api_event_dm_copy() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    owner uuid := (SELECT user_id FROM dm_devices WHERE device_id = NEW.recipient_device);
BEGIN
    IF TG_OP = 'INSERT' THEN
        PERFORM api_event(
            'dm.message',
            jsonb_build_object('d', NEW.recipient_device, 'u', owner)
        );
    ELSIF NEW.acked_at IS DISTINCT FROM OLD.acked_at THEN
        PERFORM api_event('account', jsonb_build_object('u', owner));
    END IF;
    RETURN NULL;
END
$$;

CREATE TRIGGER dm_copies_api_event AFTER INSERT OR UPDATE OF acked_at ON dm_copies
    FOR EACH ROW EXECUTE FUNCTION api_event_dm_copy();

CREATE FUNCTION api_event_group_message() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM api_event('group.message', jsonb_build_object('g', NEW.group_id));
    RETURN NULL;
END
$$;

CREATE TRIGGER group_messages_api_event AFTER INSERT ON group_messages
    FOR EACH ROW EXECUTE FUNCTION api_event_group_message();

CREATE FUNCTION api_event_group_state() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    row_group uuid := CASE WHEN TG_OP = 'DELETE' THEN OLD.group_id ELSE NEW.group_id END;
BEGIN
    PERFORM api_event('group.state', jsonb_build_object('g', row_group));
    RETURN NULL;
END
$$;

CREATE TRIGGER group_log_api_event AFTER INSERT ON group_log
    FOR EACH ROW EXECUTE FUNCTION api_event_group_state();
CREATE TRIGGER group_epochs_api_event AFTER INSERT ON group_epochs
    FOR EACH ROW EXECUTE FUNCTION api_event_group_state();
CREATE TRIGGER group_states_api_event AFTER INSERT OR UPDATE ON group_states
    FOR EACH ROW EXECUTE FUNCTION api_event_group_state();
CREATE TRIGGER group_members_api_event AFTER INSERT OR UPDATE OR DELETE ON group_members
    FOR EACH ROW EXECUTE FUNCTION api_event_group_state();

CREATE FUNCTION api_event_live() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM api_event('live.item', jsonb_build_object('q', NEW.seq));
    RETURN NULL;
END
$$;

CREATE TRIGGER live_events_api_event AFTER INSERT ON live_events
    FOR EACH ROW EXECUTE FUNCTION api_event_live();

CREATE FUNCTION api_event_staff() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' OR NEW.status IS DISTINCT FROM OLD.status THEN
        PERFORM api_event('staff.queue', '{}'::jsonb);
    END IF;
    RETURN NULL;
END
$$;

CREATE TRIGGER reports_api_event AFTER INSERT OR UPDATE OF status ON reports
    FOR EACH ROW EXECUTE FUNCTION api_event_staff();
CREATE TRIGGER scan_flags_api_event AFTER INSERT OR UPDATE OF status ON scan_flags
    FOR EACH ROW EXECUTE FUNCTION api_event_staff();
CREATE TRIGGER appeals_api_event AFTER INSERT OR UPDATE OF status ON appeals
    FOR EACH ROW EXECUTE FUNCTION api_event_staff();

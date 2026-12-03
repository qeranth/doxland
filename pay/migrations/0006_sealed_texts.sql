CREATE TABLE object_keys (
    domain     smallint    NOT NULL CHECK (domain = 96),
    ref        text        NOT NULL CHECK (ref ~ '^[0-9]{4}-(0[1-9]|1[0-2])$'),
    gen        integer     NOT NULL CHECK (gen >= 1),
    wrapped    bytea       NOT NULL CHECK (octet_length(wrapped) = 81 AND substr(wrapped, 1, 4) = '\x44585731'::bytea
                                           AND get_byte(wrapped, 4) = 1
                                           AND gen = (get_byte(wrapped, 5) << 24 | get_byte(wrapped, 6) << 16
                                                      | get_byte(wrapped, 7) << 8 | get_byte(wrapped, 8))),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (domain, ref)
);
CREATE INDEX object_keys_gen ON object_keys (gen, domain);

ALTER TABLE price_sets
    ALTER COLUMN reason DROP NOT NULL,
    ADD COLUMN reason_sealed bytea,
    ADD CONSTRAINT price_sets_reason_once CHECK ((reason IS NULL) <> (reason_sealed IS NULL)),
    ADD CONSTRAINT price_sets_reason_sealed
        CHECK (substr(reason_sealed, 1, 7) = '\x44585331016001'::bytea AND octet_length(reason_sealed) BETWEEN 111 AND 2095);

ALTER TABLE account_state
    DROP CONSTRAINT account_state_check,
    ADD COLUMN frozen_reason_sealed bytea,
    ADD CONSTRAINT account_state_frozen
        CHECK ((frozen_at IS NULL) = (frozen_reason IS NULL AND frozen_reason_sealed IS NULL)
               AND (frozen_reason IS NULL OR frozen_reason_sealed IS NULL)),
    ADD CONSTRAINT account_state_frozen_reason_sealed
        CHECK (substr(frozen_reason_sealed, 1, 7) = '\x44585331016001'::bytea
               AND octet_length(frozen_reason_sealed) BETWEEN 111 AND 2095);

ALTER TABLE rank_grants
    DROP CONSTRAINT rank_grants_check1,
    DROP CONSTRAINT rank_grants_check4,
    ADD COLUMN grant_reason_sealed bytea,
    ADD COLUMN revoke_reason_sealed bytea,
    ADD CONSTRAINT rank_grants_admin_grant
        CHECK ((kind = 'admin') = (granted_by IS NOT NULL AND (grant_reason IS NOT NULL OR grant_reason_sealed IS NOT NULL))),
    ADD CONSTRAINT rank_grants_admin_revoke
        CHECK (revoke_kind IS DISTINCT FROM 'admin'
               OR (revoked_by IS NOT NULL AND (revoke_reason IS NOT NULL OR revoke_reason_sealed IS NOT NULL))),
    ADD CONSTRAINT rank_grants_reasons_once
        CHECK ((grant_reason IS NULL OR grant_reason_sealed IS NULL) AND (revoke_reason IS NULL OR revoke_reason_sealed IS NULL)),
    ADD CONSTRAINT rank_grants_grant_reason_sealed
        CHECK (substr(grant_reason_sealed, 1, 7) = '\x44585331016001'::bytea
               AND octet_length(grant_reason_sealed) BETWEEN 111 AND 2095),
    ADD CONSTRAINT rank_grants_revoke_reason_sealed
        CHECK (substr(revoke_reason_sealed, 1, 7) = '\x44585331016001'::bytea
               AND octet_length(revoke_reason_sealed) BETWEEN 111 AND 2095);

ALTER TABLE network_switches
    ADD COLUMN reason_sealed bytea,
    ADD CONSTRAINT network_switches_reason_once CHECK (reason IS NULL OR reason_sealed IS NULL),
    ADD CONSTRAINT network_switches_reason_sealed
        CHECK (substr(reason_sealed, 1, 7) = '\x44585331016001'::bytea AND octet_length(reason_sealed) BETWEEN 111 AND 2095);

ALTER TABLE receiving_addresses
    ALTER COLUMN reason DROP NOT NULL,
    ADD COLUMN reason_sealed bytea,
    ADD CONSTRAINT receiving_addresses_reason_once CHECK ((reason IS NULL) <> (reason_sealed IS NULL)),
    ADD CONSTRAINT receiving_addresses_reason_sealed
        CHECK (substr(reason_sealed, 1, 7) = '\x44585331016001'::bytea AND octet_length(reason_sealed) BETWEEN 111 AND 2095);

ALTER TABLE xpubs
    ALTER COLUMN reason DROP NOT NULL,
    ADD COLUMN reason_sealed bytea,
    ADD CONSTRAINT xpubs_reason_once CHECK ((reason IS NULL) <> (reason_sealed IS NULL)),
    ADD CONSTRAINT xpubs_reason_sealed
        CHECK (substr(reason_sealed, 1, 7) = '\x44585331016001'::bytea AND octet_length(reason_sealed) BETWEEN 111 AND 2095);

ALTER TABLE stars_refunds
    DROP CONSTRAINT stars_refunds_check,
    ADD COLUMN reason_sealed bytea,
    ADD CONSTRAINT stars_refunds_admin
        CHECK ((kind = 'admin') = (requested_by IS NOT NULL AND (reason IS NOT NULL OR reason_sealed IS NOT NULL))),
    ADD CONSTRAINT stars_refunds_reason_once CHECK (reason IS NULL OR reason_sealed IS NULL),
    ADD CONSTRAINT stars_refunds_reason_sealed
        CHECK (substr(reason_sealed, 1, 7) = '\x44585331016001'::bytea AND octet_length(reason_sealed) BETWEEN 111 AND 2095);

ALTER TABLE review_items
    DROP CONSTRAINT review_items_check1,
    ADD COLUMN resolution_reason_sealed bytea,
    ADD CONSTRAINT review_items_resolved_reason
        CHECK (state <> 'resolved'
               OR (resolved_by IS NOT NULL AND (resolution_reason IS NOT NULL OR resolution_reason_sealed IS NOT NULL))
               OR resolution IN ('remainder_paid', 'auto_fulfilled')),
    ADD CONSTRAINT review_items_reason_once CHECK (resolution_reason IS NULL OR resolution_reason_sealed IS NULL),
    ADD CONSTRAINT review_items_reason_sealed
        CHECK (substr(resolution_reason_sealed, 1, 7) = '\x44585331016001'::bytea
               AND octet_length(resolution_reason_sealed) BETWEEN 111 AND 2095);

ALTER TABLE crypto_refunds
    ALTER COLUMN reason DROP NOT NULL,
    ADD COLUMN reason_sealed bytea,
    ADD CONSTRAINT crypto_refunds_reason_once CHECK ((reason IS NULL) <> (reason_sealed IS NULL)),
    ADD CONSTRAINT crypto_refunds_reason_sealed
        CHECK (substr(reason_sealed, 1, 7) = '\x44585331016001'::bytea AND octet_length(reason_sealed) BETWEEN 111 AND 2095);

ALTER TABLE invariant_runs
    DROP CONSTRAINT invariant_runs_check1,
    ADD COLUMN ack_reason_sealed bytea,
    ADD CONSTRAINT invariant_runs_acknowledged
        CHECK ((acknowledged_at IS NULL) = (ack_reason IS NULL AND ack_reason_sealed IS NULL)
               AND (ack_reason IS NULL OR ack_reason_sealed IS NULL)),
    ADD CONSTRAINT invariant_runs_ack_reason_sealed
        CHECK (substr(ack_reason_sealed, 1, 7) = '\x44585331016001'::bytea AND octet_length(ack_reason_sealed) BETWEEN 111 AND 2095);

ALTER TABLE audit
    ADD COLUMN reason_sealed bytea,
    ADD CONSTRAINT audit_reason_sealed
        CHECK (reason_sealed IS NULL
               OR (reason = '' AND substr(reason_sealed, 1, 7) = '\x44585331016002'::bytea
                   AND octet_length(reason_sealed) BETWEEN 111 AND 2095));

CREATE FUNCTION reason_seal_only() RETURNS trigger LANGUAGE plpgsql SET search_path FROM CURRENT AS $$
BEGIN
    IF OLD.reason IS NOT NULL AND OLD.reason_sealed IS NULL AND NEW.reason IS NULL AND NEW.reason_sealed IS NOT NULL THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'only sealing a clear reason may change this row';
END
$$;
CREATE TRIGGER price_sets_seal_only BEFORE UPDATE ON price_sets FOR EACH ROW EXECUTE FUNCTION reason_seal_only();
CREATE TRIGGER crypto_refunds_seal_only BEFORE UPDATE ON crypto_refunds FOR EACH ROW EXECUTE FUNCTION reason_seal_only();
REVOKE ALL ON FUNCTION reason_seal_only() FROM PUBLIC;

GRANT UPDATE (reason, reason_sealed) ON price_sets, crypto_refunds TO doxland_pay;
GRANT SELECT, INSERT, UPDATE ON object_keys TO doxland_pay;

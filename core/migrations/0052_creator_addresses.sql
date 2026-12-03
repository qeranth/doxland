ALTER TABLE pastes
    ADD COLUMN creator_ip_sealed bytea,
    ADD CONSTRAINT pastes_creator_ip_sealed
        CHECK (creator_ip_sealed IS NULL OR (substr(creator_ip_sealed, 1, 4) = '\x44585331'::bytea
                                             AND octet_length(creator_ip_sealed) BETWEEN 111 AND 151)) NOT VALID;
